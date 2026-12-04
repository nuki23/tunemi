//! Llamadas al daemon por D-Bus de sistema (asíncronas, sin bloquear la
//! interfaz). La GUI nunca escribe en /sys: todo cambio pasa por aquí.

use serde::de::DeserializeOwned;
use serde::Deserialize;
use std::cell::RefCell;
use std::collections::BTreeMap;
use tunemi_core::control::{BoostMode, GpuMode, Rgb};
use tunemi_core::fan::{CurvePoint, FanId};
use tunemi_core::Profile;
use zbus::Connection;

const BUS_NAME: &str = "io.github.nuki23.Tunemi";
const OBJECT_PATH: &str = "/io/github/nuki23/Tunemi";
const INTERFACE: &str = "io.github.nuki23.Tunemi1";

thread_local! {
    static CONN: RefCell<Option<Connection>> = const { RefCell::new(None) };
}

async fn conn() -> Result<Connection, String> {
    if let Some(c) = CONN.with_borrow(|c| c.clone()) {
        return Ok(c);
    }
    // `TUNEMI_BUS=session`: daemon de desarrollo (`tunemi-daemon --dev`).
    let c = if std::env::var("TUNEMI_BUS").as_deref() == Ok("session") {
        Connection::session().await
    } else {
        Connection::system().await
    }
        .map_err(|e| format!("No se pudo conectar a D-Bus: {e}"))?;
    CONN.with_borrow_mut(|slot| *slot = Some(c.clone()));
    Ok(c)
}

fn describe(e: zbus::Error) -> String {
    match e {
        zbus::Error::MethodError(name, desc, _) => match name.as_str() {
            "org.freedesktop.DBus.Error.ServiceUnknown" | "org.freedesktop.DBus.Error.NameHasNoOwner" => {
                "El servicio tunemi-daemon no está en marcha".to_string()
            }
            "org.freedesktop.DBus.Error.AccessDenied" => "Permiso denegado".to_string(),
            _ => desc.unwrap_or_else(|| name.to_string()),
        },
        other => other.to_string(),
    }
}

async fn call_msg<B>(method: &str, body: &B) -> Result<zbus::Message, String>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
{
    conn()
        .await?
        .call_method(Some(BUS_NAME), OBJECT_PATH, Some(INTERFACE), method, body)
        .await
        .map_err(describe)
}

/// Llama a un método sin datos de vuelta.
pub async fn call<B>(method: &str, body: &B) -> Result<(), String>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
{
    call_msg(method, body).await.map(|_| ())
}

async fn call_json<T: DeserializeOwned>(method: &str) -> Result<T, String> {
    let msg = call_msg(method, &()).await?;
    let json: String = msg.body().deserialize().map_err(|e| e.to_string())?;
    serde_json::from_str(&json).map_err(|e| format!("Respuesta inesperada del daemon: {e}"))
}

/// Lo que el daemon recuerda (lo que el hardware no deja leer).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Saved {
    pub rgb: Option<Rgb>,
    pub gpu_pending: Option<GpuMode>,
}

#[derive(Deserialize)]
struct StatusReply {
    saved: Saved,
}

pub async fn saved() -> Result<Saved, String> {
    call_json::<StatusReply>("GetStatus").await.map(|r| r.saved)
}

#[derive(Debug, Clone, Deserialize)]
pub struct Overheat {
    pub celsius: f32,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct FanCurves {
    pub available: bool,
    pub locked_out: bool,
    pub last_overheat: Option<Overheat>,
    #[serde(default)]
    pub factory: BTreeMap<Profile, BTreeMap<FanId, Vec<CurvePoint>>>,
    #[serde(default)]
    pub user: BTreeMap<Profile, Vec<CurvePoint>>,
}

impl FanCurves {
    /// Curvas de fábrica de `p`, una por ventilador (vacío si no se capturaron).
    pub fn factory_for(&self, p: Profile) -> Vec<Vec<CurvePoint>> {
        self.factory.get(&p).map(|m| m.values().cloned().collect()).unwrap_or_default()
    }
}

pub async fn fan_curves() -> Result<FanCurves, String> {
    call_json("GetFanCurves").await
}

pub fn points_arg(points: &[CurvePoint]) -> Vec<(u8, u8)> {
    points.iter().map(|p| (p.temp, p.percent)).collect()
}

/// Reinicia el equipo por logind (polkit permite al usuario activo).
pub async fn reboot() -> Result<(), String> {
    conn()
        .await?
        .call_method(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1",
            Some("org.freedesktop.login1.Manager"),
            "Reboot",
            &(true,),
        )
        .await
        .map(|_| ())
        .map_err(describe)
}

#[derive(Debug, Clone, Deserialize)]
pub struct DynamicBoost {
    pub available: bool,
    pub active: bool,
    pub mode: BoostMode,
    pub on_ac: bool,
    pub profile: Option<Profile>,
}

pub async fn dynamic_boost() -> Result<DynamicBoost, String> {
    call_json("GetDynamicBoost").await
}

/// Proceso con algún /dev/nvidia* abierto (lo lee el daemon, que es root).
#[derive(Debug, Clone, Deserialize)]
pub struct Holder {
    pub pid: u32,
    pub comm: String,
    pub devices: Vec<String>,
}

pub async fn nvidia_holders() -> Result<Vec<Holder>, String> {
    call_json("GetNvidiaHolders").await
}
