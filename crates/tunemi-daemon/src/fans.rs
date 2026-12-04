//! Curvas de ventilador en el daemon: aplicar la curva del modo actual,
//! vigilar cambios de modo (sin sondeo), vigilancia de temperatura solo con
//! curva propia activa, y captura de las curvas de fábrica.
//!
//! Orden de bloqueo: `fan_guard` → `watchdog` → `saved`. Toda operación sobre
//! el hardware de ventiladores se hace con `fan_guard` tomado.

use crate::state::Overheat;
use crate::Inner;
use std::os::fd::AsRawFd;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tunemi_core::control::ControlError;
use tunemi_core::fan::{validate_user_curve, CurvePoint, FanId};
use tunemi_core::{detect, Profile};

/// Sobre esta temperatura de CPU, vuelta inmediata a la curva de fábrica.
pub const OVERHEAT_CELSIUS: f32 = 95.0;
/// Tras un sobrecalentamiento, no se reactiva una curva propia hasta bajar de aquí.
pub const REARM_CELSIUS: f32 = 85.0;
/// Intervalo de la vigilancia (solo con curva propia activa).
const WATCHDOG_PERIOD: Duration = Duration::from_secs(5);
const PROFILE_PATH: &str = "/sys/firmware/acpi/platform_profile";

/// Qué quedó funcionando tras `apply_current`.
#[derive(Debug, PartialEq, Eq)]
pub enum Applied {
    NoHardware,
    Factory,
    Custom(Profile),
}

impl Inner {
    pub fn current_profile(&self) -> Option<Profile> {
        detect(self.sysfs.clone()).profile()
    }

    pub fn cpu_temp(&self) -> Option<f32> {
        detect(self.sysfs.clone())
            .temperatures()
            .into_iter()
            .find(|t| t.label == "CPU")
            .map(|t| t.celsius)
    }

    fn set_armed(&self, armed: bool) {
        let (lock, cvar) = &self.watchdog;
        *lock.lock().unwrap() = armed;
        cvar.notify_all();
    }

    pub fn is_armed(&self) -> bool {
        *self.watchdog.0.lock().unwrap()
    }

    /// Vuelve a la curva de fábrica y desarma la vigilancia. Requiere `fan_guard`.
    pub fn restore_factory_locked(&self) -> Result<(), ControlError> {
        self.set_armed(false);
        match &self.fan_curves {
            Some(fc) => fc.restore_factory(),
            None => Ok(()),
        }
    }

    /// Curvas de fábrica del modo, una por ventilador, o error si falta alguna.
    pub fn factory_for(&self, profile: Profile) -> Result<Vec<Vec<CurvePoint>>, ControlError> {
        let fans = self.fan_curves.as_ref().map(|f| f.fans()).unwrap_or_default();
        let saved = self.saved.lock().unwrap();
        let by_fan = saved.fan.factory.get(&profile);
        fans.iter()
            .map(|fan| {
                by_fan
                    .and_then(|m| m.get(fan))
                    .cloned()
                    .ok_or_else(|| {
                        ControlError::Invalid(format!(
                            "no hay curva de fábrica de {} en modo {} (ejecuta `tunemi fan capture`)",
                            fan.label(),
                            profile.label()
                        ))
                    })
            })
            .collect()
    }

    /// Aplica la curva guardada del modo actual, o la de fábrica si no hay, si
    /// hubo sobrecalentamiento o si algo no cuadra. Requiere `fan_guard`.
    pub fn apply_current_locked(&self) -> Result<Applied, ControlError> {
        let Some(fc) = &self.fan_curves else { return Ok(Applied::NoHardware) };
        let profile = self.current_profile();
        let (user, locked_out) = {
            let saved = self.saved.lock().unwrap();
            (profile.and_then(|p| saved.fan.user.get(&p).cloned()), saved.fan.locked_out)
        };
        let (Some(profile), Some(user), false) = (profile, user, locked_out) else {
            // Solo escribir si hay algo que deshacer: enable=2 reescribe la política térmica.
            if self.is_armed() || fc.fans().iter().any(|f| fc.enable_state(*f) == Some(1)) {
                self.restore_factory_locked()?;
            }
            return Ok(Applied::Factory);
        };

        let result = (|| {
            if self.cpu_temp().is_none() {
                return Err(ControlError::Unsupported("sensor de temperatura de CPU (necesario para vigilar)"));
            }
            let factory = self.factory_for(profile)?;
            let refs: Vec<&[CurvePoint]> = factory.iter().map(Vec::as_slice).collect();
            let curve = validate_user_curve(&user, &refs)?;
            for fan in fc.fans() {
                fc.apply(fan, &curve)?;
            }
            Ok(())
        })();
        match result {
            Ok(()) => {
                self.set_armed(true);
                Ok(Applied::Custom(profile))
            }
            Err(e) => {
                let _ = self.restore_factory_locked();
                Err(e)
            }
        }
    }

    /// `apply_current_locked` tomando el candado desde un hilo normal.
    pub fn apply_current_blocking(&self, why: &str) {
        let _g = self.fan_guard.lock_blocking();
        match self.apply_current_locked() {
            Ok(Applied::Custom(p)) => eprintln!("ventiladores ({why}): curva propia de {} aplicada", p.label()),
            Ok(_) => {}
            Err(e) => eprintln!("ventiladores ({why}): se usa la curva de fábrica: {e}"),
        }
    }

    /// Permite volver a usar curvas propias tras un sobrecalentamiento, si la
    /// CPU ya bajó de `REARM_CELSIUS` (histéresis).
    pub fn clear_lockout(&self) -> Result<(), ControlError> {
        if !self.saved.lock().unwrap().fan.locked_out {
            return Ok(());
        }
        match self.cpu_temp() {
            Some(t) if t < REARM_CELSIUS => {}
            Some(t) => {
                return Err(ControlError::Invalid(format!(
                    "la CPU está a {t:.0} °C; espera a que baje de {REARM_CELSIUS:.0} °C"
                )))
            }
            None => return Err(ControlError::Unsupported("sensor de temperatura de CPU")),
        }
        let mut saved = self.saved.lock().unwrap();
        saved.fan.locked_out = false;
        self.persist(&saved);
        Ok(())
    }

    /// Paso de la vigilancia. Devuelve verdadero si hubo que volver a fábrica.
    pub fn watchdog_check(&self) -> bool {
        let temp = self.cpu_temp();
        let hot = temp.is_none_or(|t| t > OVERHEAT_CELSIUS);
        if !hot {
            return false;
        }
        let _g = self.fan_guard.lock_blocking();
        if !self.is_armed() {
            return false;
        }
        let restored = self.restore_factory_locked();
        let profile = self.current_profile();
        let mut saved = self.saved.lock().unwrap();
        saved.fan.locked_out = true;
        saved.fan.last_overheat = Some(Overheat {
            unix_time: SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()),
            celsius: temp.unwrap_or(f32::NAN),
            profile,
        });
        self.persist(&saved);
        match temp {
            Some(t) => eprintln!(
                "AVISO: CPU a {t:.1} °C (> {OVERHEAT_CELSIUS} °C): curva de fábrica restaurada; \
                 la curva propia no se reaplicará hasta `tunemi fan apply`"
            ),
            None => eprintln!("AVISO: sin lectura de temperatura de CPU: curva de fábrica restaurada"),
        }
        if let Err(e) = restored {
            eprintln!("AVISO: fallo al restaurar la curva de fábrica: {e}");
        }
        true
    }
}

/// Vigilancia de temperatura: dormida (sin lecturas) mientras no haya curva
/// propia activa; con curva activa, una lectura cada 5 s.
pub fn spawn_watchdog(inner: Arc<Inner>) {
    std::thread::spawn(move || loop {
        let (lock, cvar) = &inner.watchdog;
        {
            let armed = lock.lock().unwrap();
            let armed = cvar.wait_while(armed, |a| !*a).unwrap();
            // Esperar el periodo, despertando antes si se desarma.
            let (armed, _) = cvar.wait_timeout_while(armed, WATCHDOG_PERIOD, |a| *a).unwrap();
            if !*armed {
                continue;
            }
        }
        inner.watchdog_check();
    });
}

/// Vigila `platform_profile` con poll(POLLPRI): el kernel lo notifica en cada
/// cambio (F5, power-profiles-daemon o cualquier escritura). Sin sondeo.
pub fn spawn_profile_watcher(inner: Arc<Inner>) {
    std::thread::spawn(move || {
        let path = inner.sysfs.path(PROFILE_PATH);
        let mut file = match std::fs::File::open(&path) {
            Ok(f) => f,
            Err(e) => {
                eprintln!("no se puede vigilar {}: {e}", path.display());
                return;
            }
        };
        let read = |f: &mut std::fs::File| -> Option<String> {
            use std::io::{Read, Seek};
            f.seek(std::io::SeekFrom::Start(0)).ok()?;
            let mut s = String::new();
            f.read_to_string(&mut s).ok()?;
            Some(s.trim().to_string())
        };
        let mut last = read(&mut file);
        loop {
            let mut pfd = libc::pollfd { fd: file.as_raw_fd(), events: libc::POLLPRI | libc::POLLERR, revents: 0 };
            // SAFETY: un único pollfd válido mientras `file` vive.
            let r = unsafe { libc::poll(&mut pfd, 1, -1) };
            if r < 0 {
                if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                eprintln!("poll sobre platform_profile falló; se deja de vigilar");
                return;
            }
            // Evita girar en vacío si el archivo notificara sin parar.
            std::thread::sleep(Duration::from_millis(200));
            let now = read(&mut file);
            if now != last {
                last = now;
                inner.apply_current_blocking("cambio de modo");
                inner.evaluate_boost_blocking("cambio de modo");
            }
        }
    });
}

/// Espera (acotada) a que `platform_profile` muestre `target`.
pub async fn wait_profile(inner: &Inner, target: Profile) -> Result<(), ControlError> {
    for _ in 0..50 {
        if inner.current_profile() == Some(target) {
            return Ok(());
        }
        async_io::Timer::after(Duration::from_millis(100)).await;
    }
    Err(ControlError::Io(format!("el modo no cambió a {}", target.label())))
}

/// Lee la curva de fábrica de cada ventilador en el modo actual.
pub fn read_factory_now(inner: &Inner) -> Result<Vec<(FanId, Vec<CurvePoint>)>, ControlError> {
    let fc = inner.fan_curves.as_ref().ok_or(ControlError::Unsupported("curvas de ventilador"))?;
    fc.fans().into_iter().map(|fan| Ok((fan, fc.reload_factory(fan)?))).collect()
}
