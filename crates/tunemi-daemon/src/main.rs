//! Daemon de tunemi: aplica modos, límite de batería y RGB por D-Bus.
//! No hace sondeo: reacciona a llamadas D-Bus y a la señal de suspensión.

mod boost;
mod fans;
mod state;

use futures_util::StreamExt;
use serde::Serialize;
use state::{Saved, Store};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;
use tunemi_core::control::{self, parse_color, BoostMode, ControlError, GpuMode, Rgb, RgbMode};
use tunemi_core::fan::{CurvePoint, FanCurves};
use tunemi_core::{detect, Profile, Status, Sysfs};
use zbus::zvariant::Value;
use zbus::{fdo, interface, message::Header, Connection, Proxy};

const BUS_NAME: &str = "io.github.nuki23.Tunemi";
const OBJECT_PATH: &str = "/io/github/nuki23/Tunemi";
const STATE_DIR: &str = "/var/lib/tunemi";
const ACTION_PREFIX: &str = "io.github.nuki23.Tunemi";

/// Lo que comparte el interfaz D-Bus con el reaplicado tras suspender.
struct Inner {
    sysfs: Sysfs,
    store: Store,
    saved: Mutex<Saved>,
    /// Falso solo en modo `--dev`.
    use_polkit: bool,
    /// `None` si el equipo no tiene curvas de ventilador.
    fan_curves: Option<FanCurves>,
    /// Serializa toda operación sobre los ventiladores (ver `fans.rs`).
    fan_guard: async_lock::Mutex<()>,
    /// Verdadero mientras hay una curva propia activa (arma la vigilancia).
    watchdog: (Mutex<bool>, Condvar),
    /// Conexión al bus (para systemd y UPower); se fija al conectar.
    conn: OnceLock<Connection>,
    /// Serializa los cambios de Dynamic Boost.
    boost_guard: async_lock::Mutex<()>,
    /// Modo `--dev`: sin systemd ni polkit.
    dev: bool,
}

impl Inner {
    /// Reaplica lo guardado. Los fallos se registran y no detienen nada.
    fn reapply(&self) {
        let saved = self.saved.lock().unwrap().clone();
        if let Some(limit) = saved.battery_limit {
            if let Err(e) = control::set_battery_limit(&self.sysfs, limit) {
                eprintln!("no se pudo reaplicar el límite de batería: {e}");
            }
        }
        if let Some(rgb) = saved.rgb {
            if let Err(e) = control::set_rgb(&self.sysfs, &rgb) {
                eprintln!("no se pudo reaplicar el RGB: {e}");
            }
        }
    }

    /// Al reanudar: límite, RGB y curva del modo actual.
    fn reapply_after_resume(&self) {
        self.reapply();
        self.apply_current_blocking("reanudación");
        self.evaluate_boost_blocking("reanudación");
    }

    /// Al iniciar: si el modo pendiente ya es el actual, se aplicó al apagar.
    fn settle_gpu_pending(&self) {
        let current = detect(self.sysfs.clone()).gpu_switch().map(|s| GpuMode::of(&s));
        let mut saved = self.saved.lock().unwrap();
        match saved.gpu_pending {
            Some(p) if Some(p) == current => {
                saved.gpu_pending = None;
                self.persist(&saved);
                eprintln!("gráfica: modo {} activo", p.label());
            }
            Some(p) => eprintln!("gráfica: {} sigue pendiente (se aplica al apagar)", p.label()),
            None => {}
        }
    }

    fn persist(&self, saved: &Saved) {
        if let Err(e) = self.store.save(saved) {
            eprintln!("no se pudo guardar state.toml: {e}");
        }
    }
}

fn to_fdo(e: ControlError) -> fdo::Error {
    match e {
        ControlError::Invalid(m) => fdo::Error::InvalidArgs(m),
        ControlError::Unsupported(m) => fdo::Error::NotSupported(m.to_string()),
        ControlError::Io(m) => fdo::Error::Failed(m),
    }
}

/// Pregunta a polkit si quien llama puede hacer `action`.
async fn authorize(inner: &Inner, conn: &Connection, hdr: &Header<'_>, action: &str) -> fdo::Result<()> {
    if !inner.use_polkit {
        return Ok(());
    }
    let sender = hdr
        .sender()
        .ok_or_else(|| fdo::Error::AccessDenied("llamada sin remitente".into()))?;
    let polkit = Proxy::new(
        conn,
        "org.freedesktop.PolicyKit1",
        "/org/freedesktop/PolicyKit1/Authority",
        "org.freedesktop.PolicyKit1.Authority",
    )
    .await?;
    let mut subject_details: HashMap<&str, Value<'_>> = HashMap::new();
    subject_details.insert("name", Value::from(sender.as_str()));
    let subject = ("system-bus-name", subject_details);
    let details: HashMap<&str, &str> = HashMap::new();
    // flags 1 = permitir interacción (pedir contraseña si la política lo exige).
    let (authorized, _challenge, _): (bool, bool, HashMap<String, String>) = polkit
        .call("CheckAuthorization", &(subject, action, details, 1u32, ""))
        .await?;
    if authorized {
        Ok(())
    } else {
        Err(fdo::Error::AccessDenied(format!("no autorizado: {action}")))
    }
}

fn parse_mode(mode: &str) -> fdo::Result<Profile> {
    Profile::from_kernel(mode).ok_or_else(|| fdo::Error::InvalidArgs(format!("modo desconocido: {mode}")))
}

async fn ppd_set(conn: &Connection, profile: Profile) -> fdo::Result<()> {
    let ppd = Proxy::new(
        conn,
        "net.hadess.PowerProfiles",
        "/net/hadess/PowerProfiles",
        "net.hadess.PowerProfiles",
    )
    .await?;
    ppd.set_property("ActiveProfile", profile.ppd_name()).await?;
    Ok(())
}

#[derive(Serialize)]
struct FanReply<'a> {
    available: bool,
    fans: Vec<tunemi_core::fan::FanId>,
    current_mode: Option<Profile>,
    /// Curva propia funcionando ahora mismo.
    active: bool,
    locked_out: bool,
    last_overheat: &'a Option<state::Overheat>,
    factory: &'a std::collections::BTreeMap<Profile, std::collections::BTreeMap<tunemi_core::fan::FanId, Vec<CurvePoint>>>,
    user: &'a std::collections::BTreeMap<Profile, Vec<CurvePoint>>,
}

#[derive(Serialize)]
struct StatusReply<'a> {
    status: &'a Status,
    /// Último límite y RGB aplicados (el RGB no se puede leer del hardware).
    saved: &'a Saved,
}

struct Tunemi {
    inner: Arc<Inner>,
}

#[interface(name = "io.github.nuki23.Tunemi1")]
impl Tunemi {
    /// Estado completo en JSON.
    fn get_status(&self) -> fdo::Result<String> {
        let status = detect(self.inner.sysfs.clone()).status();
        let saved = self.inner.saved.lock().unwrap().clone();
        serde_json::to_string(&StatusReply { status: &status, saved: &saved })
            .map_err(|e| fdo::Error::Failed(e.to_string()))
    }

    /// `quiet`, `balanced` o `performance`, vía power-profiles-daemon.
    async fn set_mode(
        &self,
        mode: &str,
        #[zbus(header)] hdr: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> fdo::Result<()> {
        authorize(&self.inner, conn, &hdr, &format!("{ACTION_PREFIX}.set-mode")).await?;
        let profile = parse_mode(mode)?;
        let caps = detect(self.inner.sysfs.clone()).capabilities();
        if !caps.profiles.contains(&profile) {
            return Err(fdo::Error::NotSupported(format!("modo no disponible: {mode}")));
        }
        // La curva del nuevo modo la aplica el vigilante de platform_profile.
        ppd_set(conn, profile).await
    }

    /// Curvas de fábrica, del usuario y estado de la vigilancia, en JSON.
    fn get_fan_curves(&self) -> fdo::Result<String> {
        let inner = &self.inner;
        let fc = inner.fan_curves.as_ref();
        let fans = fc.map(|f| f.fans()).unwrap_or_default();
        let active = inner.is_armed();
        let saved = inner.saved.lock().unwrap();
        let reply = FanReply {
            available: fc.is_some(),
            active,
            fans,
            current_mode: inner.current_profile(),
            locked_out: saved.fan.locked_out,
            last_overheat: &saved.fan.last_overheat,
            factory: &saved.fan.factory,
            user: &saved.fan.user,
        };
        serde_json::to_string(&reply).map_err(|e| fdo::Error::Failed(e.to_string()))
    }

    /// Curva del usuario para `mode` (puntos °C, %). Se valida contra la curva
    /// de fábrica de cada ventilador; si es el modo actual se aplica ya.
    async fn set_fan_curve(
        &self,
        mode: &str,
        points: Vec<(u8, u8)>,
        #[zbus(header)] hdr: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> fdo::Result<()> {
        authorize(&self.inner, conn, &hdr, &format!("{ACTION_PREFIX}.set-fan-curve")).await?;
        let inner = &self.inner;
        if inner.fan_curves.is_none() {
            return Err(fdo::Error::NotSupported("curvas de ventilador".into()));
        }
        let profile = parse_mode(mode)?;
        let points: Vec<CurvePoint> = points.into_iter().map(|(temp, percent)| CurvePoint { temp, percent }).collect();
        let factory = inner.factory_for(profile).map_err(to_fdo)?;
        let refs: Vec<&[CurvePoint]> = factory.iter().map(Vec::as_slice).collect();
        tunemi_core::fan::validate_user_curve(&points, &refs).map_err(to_fdo)?;

        let _g = inner.fan_guard.lock().await;
        inner.clear_lockout().map_err(to_fdo)?;
        {
            let mut saved = inner.saved.lock().unwrap();
            saved.fan.user.insert(profile, points);
            inner.persist(&saved);
        }
        if inner.current_profile() == Some(profile) {
            inner.apply_current_locked().map_err(to_fdo)?;
        }
        Ok(())
    }

    /// Estado de Dynamic Boost (nvidia-powerd) en JSON.
    async fn get_dynamic_boost(&self) -> fdo::Result<String> {
        let s = self.inner.boost_status().await;
        serde_json::to_string(&s).map_err(|e| fdo::Error::Failed(e.to_string()))
    }

    /// `auto` (según modo y cargador), `always` o `off`.
    async fn set_dynamic_boost_mode(
        &self,
        mode: &str,
        #[zbus(header)] hdr: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> fdo::Result<()> {
        authorize(&self.inner, conn, &hdr, &format!("{ACTION_PREFIX}.set-dynamic-boost")).await?;
        let mode = BoostMode::from_name(mode)
            .ok_or_else(|| fdo::Error::InvalidArgs(format!("opción de Dynamic Boost desconocida: {mode}")))?;
        {
            let mut saved = self.inner.saved.lock().unwrap();
            saved.boost_mode = mode;
            self.inner.persist(&saved);
        }
        self.inner.evaluate_boost("opción del usuario").await;
        Ok(())
    }

    /// Procesos con algún /dev/nvidia* abierto, en JSON. Solo lectura.
    fn get_nvidia_holders(&self) -> fdo::Result<String> {
        let holders = boost::nvidia_holders(&self.inner.sysfs.path("/proc"));
        serde_json::to_string(&holders).map_err(|e| fdo::Error::Failed(e.to_string()))
    }

    /// Modo de gráfica `eco` (Ahorro) o `hybrid` (Híbrido). No se escribe ahora:
    /// queda pendiente y se aplica al apagar el equipo, cuando ya no hay sesión
    /// gráfica usando la NVIDIA. Pedir el modo actual cancela lo pendiente.
    async fn set_gpu_mode(
        &self,
        mode: &str,
        #[zbus(header)] hdr: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> fdo::Result<()> {
        authorize(&self.inner, conn, &hdr, &format!("{ACTION_PREFIX}.set-gpu-mode")).await?;
        let mode = GpuMode::from_name(mode)
            .ok_or_else(|| fdo::Error::InvalidArgs(format!("modo de gráfica desconocido: {mode}")))?;
        let switch = detect(self.inner.sysfs.clone()).gpu_switch();
        control::check_gpu_mode(switch.as_ref(), mode).map_err(to_fdo)?;
        let current = switch.map(|s| GpuMode::of(&s));
        let mut saved = self.inner.saved.lock().unwrap();
        saved.gpu_pending = (current != Some(mode)).then_some(mode);
        self.inner.persist(&saved);
        eprintln!("gráfica: {}", match saved.gpu_pending {
            Some(m) => format!("{} pendiente para el próximo reinicio", m.label()),
            None => "sin cambios pendientes".into(),
        });
        Ok(())
    }

    /// Borra la curva del usuario de `mode`: vuelve a la de fábrica.
    async fn reset_fan_curve(
        &self,
        mode: &str,
        #[zbus(header)] hdr: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> fdo::Result<()> {
        authorize(&self.inner, conn, &hdr, &format!("{ACTION_PREFIX}.set-fan-curve")).await?;
        let inner = &self.inner;
        let profile = parse_mode(mode)?;
        let _g = inner.fan_guard.lock().await;
        {
            let mut saved = inner.saved.lock().unwrap();
            saved.fan.user.remove(&profile);
            inner.persist(&saved);
        }
        if inner.current_profile() == Some(profile) {
            inner.apply_current_locked().map_err(to_fdo)?;
        }
        Ok(())
    }

    /// Tras un sobrecalentamiento, vuelve a permitir la curva propia (si la CPU
    /// ya bajó de 85 °C) y la aplica.
    async fn apply_fan_curves(
        &self,
        #[zbus(header)] hdr: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> fdo::Result<()> {
        authorize(&self.inner, conn, &hdr, &format!("{ACTION_PREFIX}.set-fan-curve")).await?;
        let _g = self.inner.fan_guard.lock().await;
        self.inner.clear_lockout().map_err(to_fdo)?;
        self.inner.apply_current_locked().map(|_| ()).map_err(to_fdo)
    }

    /// Recorre los modos, lee la curva de fábrica de cada uno y restaura el
    /// modo original. Mientras tanto los ventiladores van con curva de fábrica.
    async fn capture_factory_curves(
        &self,
        #[zbus(header)] hdr: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> fdo::Result<()> {
        authorize(&self.inner, conn, &hdr, &format!("{ACTION_PREFIX}.set-fan-curve")).await?;
        let inner = &self.inner;
        if inner.fan_curves.is_none() {
            return Err(fdo::Error::NotSupported("curvas de ventilador".into()));
        }
        let original = inner
            .current_profile()
            .ok_or_else(|| fdo::Error::NotSupported("no se puede leer el modo actual".into()))?;
        let profiles = detect(inner.sysfs.clone()).capabilities().profiles;

        let _g = inner.fan_guard.lock().await;
        inner.restore_factory_locked().map_err(to_fdo)?;
        eprintln!("captura de curvas de fábrica: inicio (modo original {})", original.label());

        let mut captured = std::collections::BTreeMap::new();
        let mut result: fdo::Result<()> = Ok(());
        for p in profiles {
            let step = async {
                ppd_set(conn, p).await?;
                fans::wait_profile(inner, p).await.map_err(to_fdo)?;
                // Margen para que el firmware termine de cambiar de política.
                async_io::Timer::after(std::time::Duration::from_secs(1)).await;
                fans::read_factory_now(inner).map_err(to_fdo)
            };
            match step.await {
                Ok(curves) => {
                    captured.insert(p, curves.into_iter().collect());
                }
                Err(e) => {
                    result = Err(e);
                    break;
                }
            }
        }

        // Restaurar siempre el modo original.
        let restored = async {
            ppd_set(conn, original).await?;
            fans::wait_profile(inner, original).await.map_err(to_fdo)
        }
        .await;

        if result.is_ok() {
            let mut saved = inner.saved.lock().unwrap();
            saved.fan.factory = captured;
            inner.persist(&saved);
            eprintln!("captura de curvas de fábrica: completa");
        } else {
            eprintln!("captura de curvas de fábrica: falló, no se guarda nada");
        }
        if let Err(e) = inner.apply_current_locked() {
            eprintln!("ventiladores (tras captura): se usa la curva de fábrica: {e}");
        }
        result.and(restored)
    }

    /// Límite de carga, 20–100. Se guarda y se reaplica al iniciar y al reanudar.
    async fn set_battery_limit(
        &self,
        limit: u8,
        #[zbus(header)] hdr: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> fdo::Result<()> {
        authorize(&self.inner, conn, &hdr, &format!("{ACTION_PREFIX}.set-battery-limit")).await?;
        control::set_battery_limit(&self.inner.sysfs, limit).map_err(to_fdo)?;
        let mut saved = self.inner.saved.lock().unwrap();
        saved.battery_limit = Some(limit);
        self.inner.persist(&saved);
        Ok(())
    }

    /// Brillo del teclado, 0–`max_brightness`.
    async fn set_keyboard_brightness(
        &self,
        level: u32,
        #[zbus(header)] hdr: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> fdo::Result<()> {
        authorize(&self.inner, conn, &hdr, &format!("{ACTION_PREFIX}.set-brightness")).await?;
        control::set_kbd_brightness(&self.inner.sysfs, level).map_err(to_fdo)
    }

    /// Modo de hardware (`static`, `breathing`, `cycle`, `strobe`), color `RRGGBB`
    /// y velocidad 0–2.
    async fn set_rgb(
        &self,
        mode: &str,
        color: &str,
        speed: u8,
        #[zbus(header)] hdr: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> fdo::Result<()> {
        authorize(&self.inner, conn, &hdr, &format!("{ACTION_PREFIX}.set-rgb")).await?;
        let mode = RgbMode::from_name(mode)
            .ok_or_else(|| fdo::Error::InvalidArgs(format!("modo RGB desconocido: {mode}")))?;
        let rgb = Rgb { mode, color: parse_color(color).map_err(to_fdo)?, speed };
        control::set_rgb(&self.inner.sysfs, &rgb).map_err(to_fdo)?;
        let mut saved = self.inner.saved.lock().unwrap();
        saved.rgb = Some(rgb);
        self.inner.persist(&saved);
        Ok(())
    }
}

/// Reaplica lo guardado cuando el equipo despierta de suspender.
async fn watch_resume(conn: &Connection, inner: Arc<Inner>) -> zbus::Result<()> {
    let login = Proxy::new(
        conn,
        "org.freedesktop.login1",
        "/org/freedesktop/login1",
        "org.freedesktop.login1.Manager",
    )
    .await?;
    let mut stream = login.receive_signal("PrepareForSleep").await?;
    while let Some(msg) = stream.next().await {
        let Ok(going_to_sleep) = msg.body().deserialize::<bool>() else { continue };
        if !going_to_sleep {
            let inner = inner.clone();
            // El firmware necesita un instante tras despertar.
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(1));
                inner.reapply_after_resume();
            });
        }
    }
    Ok(())
}

struct Args {
    dev: bool,
    restore_factory: bool,
    on_stop: bool,
    sysfs_root: String,
    state_dir: PathBuf,
}

/// `--dev [raíz_sysfs] [dir_estado]`: bus de sesión y sin polkit, para pruebas sin root.
fn parse_args() -> Args {
    let mut it = std::env::args().skip(1);
    let first = it.next();
    let dev = first.as_deref() == Some("--dev");
    let restore_factory = first.as_deref() == Some("--restore-factory");
    let on_stop = first.as_deref() == Some("--on-stop");
    if !dev {
        return Args { dev, restore_factory, on_stop, sysfs_root: "/".into(), state_dir: STATE_DIR.into() };
    }
    Args {
        dev,
        restore_factory,
        on_stop,
        sysfs_root: it.next().unwrap_or_else(|| "/".into()),
        state_dir: it.next().map(PathBuf::from).unwrap_or_else(|| std::env::temp_dir().join("tunemi-dev")),
    }
}

/// `--restore-factory`: vuelve todos los ventiladores a la curva de fábrica y
/// sale. Lo ejecuta systemd (ExecStopPost) siempre que el daemon termina.
fn restore_factory_and_exit() -> std::process::ExitCode {
    match FanCurves::find(&Sysfs::default()) {
        None => std::process::ExitCode::SUCCESS,
        Some(fc) => match fc.restore_factory() {
            Ok(()) => {
                eprintln!("ventiladores: curva de fábrica restaurada");
                std::process::ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("ventiladores: no se pudo restaurar la curva de fábrica: {e}");
                std::process::ExitCode::FAILURE
            }
        },
    }
}

/// ¿Se está apagando o reiniciando el sistema?
fn system_stopping() -> bool {
    std::process::Command::new("systemctl")
        .arg("is-system-running")
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "stopping")
}

/// `--on-stop` (ExecStopPost): curva de fábrica siempre y, si el equipo se
/// apaga, el modo de gráfica pendiente. El servicio se ordena antes de GDM y
/// de las sesiones, así que al apagar se detiene después de ellos.
fn on_stop() -> std::process::ExitCode {
    let code = restore_factory_and_exit();
    if !system_stopping() {
        return code;
    }
    let store = Store::new(std::path::Path::new(STATE_DIR));
    if let Some(mode) = store.load().gpu_pending {
        match control::write_gpu_mode(&Sysfs::default(), mode) {
            Ok(()) => eprintln!("gráfica: {} aplicado para el próximo arranque", mode.label()),
            Err(e) => eprintln!("gráfica: no se pudo aplicar {}: {e}", mode.label()),
        }
    }
    code
}

fn main() -> std::process::ExitCode {
    let args = parse_args();
    if args.restore_factory {
        return restore_factory_and_exit();
    }
    if args.on_stop {
        return on_stop();
    }
    match run(args) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("tunemi-daemon: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn run(args: Args) -> zbus::Result<()> {
    let store = Store::new(&args.state_dir);
    let sysfs = Sysfs::new(&args.sysfs_root);
    let inner = Arc::new(Inner {
        fan_curves: FanCurves::find(&sysfs),
        sysfs,
        saved: Mutex::new(store.load()),
        store,
        use_polkit: !args.dev,
        fan_guard: async_lock::Mutex::new(()),
        watchdog: (Mutex::new(false), Condvar::new()),
        conn: OnceLock::new(),
        boost_guard: async_lock::Mutex::new(()),
        dev: args.dev,
    });
    inner.reapply();
    inner.settle_gpu_pending();
    fans::spawn_watchdog(inner.clone());
    inner.apply_current_blocking("inicio");
    fans::spawn_profile_watcher(inner.clone());

    zbus::block_on(async {
        let builder = if args.dev { zbus::connection::Builder::session()? } else { zbus::connection::Builder::system()? };
        let conn = builder
            .name(BUS_NAME)?
            .serve_at(OBJECT_PATH, Tunemi { inner: inner.clone() })?
            .build()
            .await?;
        eprintln!("tunemi-daemon listo en {BUS_NAME}{}", if args.dev { " (modo dev)" } else { "" });
        let _ = inner.conn.set(conn.clone());
        if !args.dev {
            inner.evaluate_boost("inicio").await;
            let (c, i) = (conn.clone(), inner.clone());
            conn.executor()
                .spawn(
                    async move {
                        if let Err(e) = boost::watch_power(c, i).await {
                            eprintln!("no se pudo vigilar el cargador (UPower): {e}");
                        }
                    },
                    "power-watcher",
                )
                .detach();
        }
        // En modo dev el bus de sesión no tiene logind: la reanudación no aplica.
        if !args.dev {
            let sys = conn.clone();
            let inner = inner.clone();
            conn.executor()
                .spawn(
                    async move {
                        if let Err(e) = watch_resume(&sys, inner).await {
                            eprintln!("no se pudo vigilar la suspensión: {e}");
                        }
                    },
                    "resume-watcher",
                )
                .detach();
        }
        std::future::pending::<()>().await;
        Ok(())
    })
}
