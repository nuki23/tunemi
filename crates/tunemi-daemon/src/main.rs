//! Daemon de tunemi: aplica modos, límite de batería y RGB por D-Bus.
//! No hace sondeo: reacciona a llamadas D-Bus y a la señal de suspensión.

mod state;

use futures_util::StreamExt;
use serde::Serialize;
use state::{Saved, Store};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tunemi_core::control::{self, parse_color, ControlError, Rgb, RgbMode};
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
        let profile = Profile::from_kernel(mode)
            .ok_or_else(|| fdo::Error::InvalidArgs(format!("modo desconocido: {mode}")))?;
        let caps = detect(self.inner.sysfs.clone()).capabilities();
        if !caps.profiles.contains(&profile) {
            return Err(fdo::Error::NotSupported(format!("modo no disponible: {mode}")));
        }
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
                inner.reapply();
            });
        }
    }
    Ok(())
}

struct Args {
    dev: bool,
    sysfs_root: String,
    state_dir: PathBuf,
}

/// `--dev [raíz_sysfs] [dir_estado]`: bus de sesión y sin polkit, para pruebas sin root.
fn parse_args() -> Args {
    let mut it = std::env::args().skip(1);
    let dev = it.next().as_deref() == Some("--dev");
    if !dev {
        return Args { dev, sysfs_root: "/".into(), state_dir: STATE_DIR.into() };
    }
    Args {
        dev,
        sysfs_root: it.next().unwrap_or_else(|| "/".into()),
        state_dir: it.next().map(PathBuf::from).unwrap_or_else(|| std::env::temp_dir().join("tunemi-dev")),
    }
}

fn main() -> zbus::Result<()> {
    let args = parse_args();
    let store = Store::new(&args.state_dir);
    let inner = Arc::new(Inner {
        sysfs: Sysfs::new(&args.sysfs_root),
        saved: Mutex::new(store.load()),
        store,
        use_polkit: !args.dev,
    });
    inner.reapply();

    zbus::block_on(async {
        let builder = if args.dev { zbus::connection::Builder::session()? } else { zbus::connection::Builder::system()? };
        let conn = builder
            .name(BUS_NAME)?
            .serve_at(OBJECT_PATH, Tunemi { inner: inner.clone() })?
            .build()
            .await?;
        eprintln!("tunemi-daemon listo en {BUS_NAME}{}", if args.dev { " (modo dev)" } else { "" });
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
