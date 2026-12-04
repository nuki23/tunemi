//! Dynamic Boost (nvidia-powerd) y qué procesos tienen abierta la NVIDIA.
//!
//! nvidia-powerd pasa energía del procesador a la NVIDIA para más FPS, pero
//! la mantiene despierta (~5 W en reposo). Está desactivado en systemd y el
//! daemon lo inicia o lo detiene según el modo y el cargador, por eventos:
//! cambio de `platform_profile`, señal de UPower (`OnBattery`), reanudación e
//! inicio. Sin sondeo.

use crate::Inner;
use futures_util::StreamExt;
use serde::Serialize;
use std::sync::Arc;
use tunemi_core::control::{boost_wanted, BoostMode};
use tunemi_core::{detect, firmware_attr, Profile};
use zbus::zvariant::OwnedValue;
use zbus::Connection;

const UNIT: &str = "nvidia-powerd.service";
const NV_BOOST_ATTR: &str = "nv_dynamic_boost";

const SYSTEMD: &str = "org.freedesktop.systemd1";
const SYSTEMD_PATH: &str = "/org/freedesktop/systemd1";
const SYSTEMD_MANAGER: &str = "org.freedesktop.systemd1.Manager";

async fn unit_property(conn: &Connection, prop: &str) -> zbus::Result<String> {
    let path: zbus::zvariant::OwnedObjectPath = conn
        .call_method(Some(SYSTEMD), SYSTEMD_PATH, Some(SYSTEMD_MANAGER), "LoadUnit", &(UNIT,))
        .await?
        .body()
        .deserialize()?;
    let v: OwnedValue = conn
        .call_method(
            Some(SYSTEMD),
            path.as_str(),
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &("org.freedesktop.systemd1.Unit", prop),
        )
        .await?
        .body()
        .deserialize()?;
    String::try_from(v).map_err(Into::into)
}

/// ¿Existe el servicio nvidia-powerd?
async fn unit_available(conn: &Connection) -> bool {
    unit_property(conn, "LoadState").await.is_ok_and(|s| s == "loaded")
}

async fn unit_active(conn: &Connection) -> bool {
    unit_property(conn, "ActiveState").await.is_ok_and(|s| s == "active" || s == "activating")
}

async fn set_unit(conn: &Connection, start: bool) -> zbus::Result<()> {
    let method = if start { "StartUnit" } else { "StopUnit" };
    conn.call_method(Some(SYSTEMD), SYSTEMD_PATH, Some(SYSTEMD_MANAGER), method, &(UNIT, "replace"))
        .await
        .map(|_| ())
}

#[derive(Serialize)]
pub struct BoostStatus {
    pub available: bool,
    pub active: bool,
    pub wanted: bool,
    pub mode: BoostMode,
    pub on_ac: bool,
    pub profile: Option<Profile>,
}

impl Inner {
    /// Con cargador. Sin batería (equipo de escritorio) se considera que sí.
    pub fn on_ac(&self) -> bool {
        detect(self.sysfs.clone()).battery().and_then(|b| b.ac_online).unwrap_or(true)
    }

    fn boost_wanted_now(&self) -> bool {
        let mode = self.saved.lock().unwrap().boost_mode;
        // El modo juego llegará en el paso 6: por ahora no hay juego detectado.
        boost_wanted(mode, self.current_profile(), self.on_ac(), false)
    }

    pub async fn boost_status(&self) -> BoostStatus {
        // En modo dev el daemon está en el bus de sesión: el estado se lee de
        // systemd del sistema (solo lectura; en dev nunca se cambia nada).
        let system = if self.dev { Connection::system().await.ok() } else { None };
        let conn = system.as_ref().or(self.conn.get());
        let available = match conn {
            Some(c) => unit_available(c).await,
            None => false,
        };
        let active = match conn {
            Some(c) if available => unit_active(c).await,
            _ => false,
        };
        BoostStatus {
            available,
            active,
            wanted: self.boost_wanted_now(),
            mode: self.saved.lock().unwrap().boost_mode,
            on_ac: self.on_ac(),
            profile: self.current_profile(),
        }
    }

    /// Inicia o detiene nvidia-powerd según el modo, el cargador y la opción
    /// guardada. Idempotente.
    pub async fn evaluate_boost(&self, why: &str) {
        if self.dev {
            return;
        }
        let Some(conn) = self.conn.get() else { return };
        let _g = self.boost_guard.lock().await;
        if !unit_available(conn).await {
            return;
        }
        let wanted = self.boost_wanted_now();
        if unit_active(conn).await != wanted {
            match set_unit(conn, wanted).await {
                Ok(()) => eprintln!(
                    "Dynamic Boost ({why}): {}",
                    if wanted { "nvidia-powerd iniciado" } else { "nvidia-powerd detenido" }
                ),
                Err(e) => eprintln!("Dynamic Boost ({why}): no se pudo cambiar nvidia-powerd: {e}"),
            }
        }
        // Límite de boost del firmware: solo si el driver da su rango.
        if let Some((min, max)) = firmware_attr::range(&self.sysfs, NV_BOOST_ATTR) {
            let target = if wanted { max } else { min };
            if firmware_attr::read_parse::<i64>(&self.sysfs, NV_BOOST_ATTR) != Some(target) {
                if let Err(e) = firmware_attr::write(&self.sysfs, NV_BOOST_ATTR, &target.to_string()) {
                    eprintln!("Dynamic Boost: no se pudo escribir {NV_BOOST_ATTR}={target}: {e}");
                }
            }
        }
    }

    /// `evaluate_boost` desde un hilo normal (vigilante de modo, reanudación).
    pub fn evaluate_boost_blocking(&self, why: &str) {
        zbus::block_on(self.evaluate_boost(why));
    }
}

/// Reevalúa Dynamic Boost cuando UPower avisa de que cambió `OnBattery`.
pub async fn watch_power(conn: Connection, inner: Arc<Inner>) -> zbus::Result<()> {
    let props = zbus::fdo::PropertiesProxy::builder(&conn)
        .destination("org.freedesktop.UPower")?
        .path("/org/freedesktop/UPower")?
        .build()
        .await?;
    let mut changes = props.receive_properties_changed().await?;
    while let Some(sig) = changes.next().await {
        let Ok(args) = sig.args() else { continue };
        if args.changed_properties().contains_key("OnBattery") {
            inner.evaluate_boost("cargador").await;
        }
    }
    Ok(())
}

/// Un proceso con algún `/dev/nvidia*` abierto (como `fuser -v /dev/nvidia*`).
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct Holder {
    pub pid: u32,
    pub comm: String,
    pub uid: u32,
    pub devices: Vec<String>,
}

/// Recorre /proc/*/fd. Necesita root para ver los procesos de otros usuarios.
pub fn nvidia_holders(proc_root: &std::path::Path) -> Vec<Holder> {
    use std::os::unix::fs::MetadataExt;
    let Ok(dir) = std::fs::read_dir(proc_root) else { return Vec::new() };
    let mut out: Vec<Holder> = dir
        .flatten()
        .filter_map(|e| {
            let pid: u32 = e.file_name().to_str()?.parse().ok()?;
            let base = e.path();
            let mut devices: Vec<String> = std::fs::read_dir(base.join("fd"))
                .ok()?
                .flatten()
                .filter_map(|fd| std::fs::read_link(fd.path()).ok())
                .filter_map(|t| t.to_str().map(str::to_string))
                .filter(|t| t.starts_with("/dev/nvidia"))
                .collect();
            if devices.is_empty() {
                return None;
            }
            devices.sort();
            devices.dedup();
            let comm = std::fs::read_to_string(base.join("comm")).ok()?.trim().to_string();
            let uid = std::fs::metadata(&base).ok()?.uid();
            Some(Holder { pid, comm, uid, devices })
        })
        .collect();
    out.sort_by_key(|h| h.pid);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_processes_with_nvidia_open() {
        let d = std::env::temp_dir().join(format!("tunemi-holders-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let mk = |pid: u32, comm: &str, links: &[&str]| {
            let p = d.join(pid.to_string());
            std::fs::create_dir_all(p.join("fd")).unwrap();
            std::fs::write(p.join("comm"), format!("{comm}\n")).unwrap();
            for (i, l) in links.iter().enumerate() {
                std::os::unix::fs::symlink(l, p.join("fd").join(i.to_string())).unwrap();
            }
        };
        mk(10, "gnome-shell", &["/dev/nvidia0", "/dev/nvidiactl", "/dev/nvidia0", "/dev/null"]);
        mk(20, "bash", &["/dev/pts/0"]);
        mk(30, "steam", &["/dev/nvidia-modeset"]);
        std::fs::create_dir_all(d.join("self")).unwrap();
        let h = nvidia_holders(&d);
        assert_eq!(h.len(), 2);
        assert_eq!(h[0].comm, "gnome-shell");
        assert_eq!(h[0].devices, vec!["/dev/nvidia0", "/dev/nvidiactl"]);
        assert_eq!(h[1].pid, 30);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
