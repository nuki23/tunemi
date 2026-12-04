use serde::{Deserialize, Serialize};

/// Modo de rendimiento del kernel (`platform_profile`).
#[derive(Debug, Serialize, Deserialize, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Profile {
    Quiet,
    Balanced,
    Performance,
}

impl Profile {
    pub fn from_kernel(s: &str) -> Option<Self> {
        match s.trim() {
            "quiet" | "low-power" => Some(Self::Quiet),
            "balanced" => Some(Self::Balanced),
            "performance" => Some(Self::Performance),
            _ => None,
        }
    }

    /// Nombre que ve el usuario.
    pub fn label(self) -> &'static str {
        match self {
            Self::Quiet => "Silencioso",
            Self::Balanced => "Equilibrado",
            Self::Performance => "Turbo",
        }
    }

    /// Nombre en power-profiles-daemon.
    pub fn ppd_name(self) -> &'static str {
        match self {
            Self::Quiet => "power-saver",
            Self::Balanced => "balanced",
            Self::Performance => "performance",
        }
    }

    pub const ALL: [Profile; 3] = [Self::Quiet, Self::Balanced, Self::Performance];

    pub fn kernel_name(self) -> &'static str {
        match self {
            Self::Quiet => "quiet",
            Self::Balanced => "balanced",
            Self::Performance => "performance",
        }
    }
}

#[derive(Debug, Serialize, Clone, Default)]
pub struct Capabilities {
    pub profiles: Vec<Profile>,
    pub fan_curves: bool,
    pub keyboard_backlight: bool,
    pub keyboard_rgb: bool,
    pub battery_limit: bool,
    pub gpu_mux: bool,
    pub dgpu_disable: bool,
}

#[derive(Debug, Serialize, Clone)]
pub struct Temperature {
    pub label: String,
    pub celsius: f32,
}

#[derive(Debug, Serialize, Clone)]
pub struct Fan {
    pub label: String,
    pub rpm: u32,
}

#[derive(Debug, Serialize, Clone, Copy, PartialEq, Eq)]
pub enum ChargeState {
    Charging,
    Discharging,
    Full,
    NotCharging,
    Unknown,
}

impl ChargeState {
    pub fn from_kernel(s: &str) -> Self {
        match s.trim() {
            "Charging" => Self::Charging,
            "Discharging" => Self::Discharging,
            "Full" => Self::Full,
            "Not charging" => Self::NotCharging,
            _ => Self::Unknown,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Charging => "Cargando",
            Self::Discharging => "Descargando",
            Self::Full => "Completa",
            Self::NotCharging => "Sin cargar",
            Self::Unknown => "Desconocido",
        }
    }
}

#[derive(Debug, Serialize, Clone)]
pub struct Battery {
    pub state: ChargeState,
    /// Porcentaje actual, 0–100.
    pub percent: u8,
    /// Límite de carga (`charge_control_end_threshold`), si existe.
    pub charge_limit: Option<u8>,
    /// Energía máxima actual / de diseño, en porcentaje.
    pub health_percent: Option<f32>,
    /// Consumo (descargando) o aporte (cargando), en vatios.
    pub power_watts: Option<f32>,
    pub cycles: Option<u32>,
    pub ac_online: Option<bool>,
}

#[derive(Debug, Serialize, Clone)]
pub struct Keyboard {
    pub brightness: u32,
    pub max_brightness: u32,
    /// El kernel expone `kbd_rgb_mode`. Es de solo escritura: no se puede leer el color actual.
    pub rgb: bool,
}

/// Conmutación de gráfica de ASUS (`dgpu_disable`, `gpu_mux_mode`).
#[derive(Debug, Serialize, Clone, Copy, PartialEq, Eq)]
pub struct GpuSwitch {
    /// `dgpu_disable=1`: la NVIDIA está apagada por firmware (modo Ahorro).
    pub dgpu_disabled: bool,
    /// `gpu_mux_mode=0`: la pantalla va directa a la NVIDIA (MUX dedicado).
    /// `None` si el equipo no tiene MUX.
    pub mux_discrete: Option<bool>,
}

#[derive(Debug, Serialize, Clone)]
pub struct Status {
    pub backend: &'static str,
    pub capabilities: Capabilities,
    pub profile: Option<Profile>,
    pub temperatures: Vec<Temperature>,
    pub fans: Vec<Fan>,
    pub battery: Option<Battery>,
    pub keyboard: Option<Keyboard>,
    pub dgpu: Option<Dgpu>,
    pub gpu_switch: Option<GpuSwitch>,
}

/// Estado de la GPU dedicada (NVIDIA). Se lee de sysfs sin despertarla.
#[derive(Debug, Serialize, Clone, PartialEq, Eq)]
pub struct Dgpu {
    /// Contenido de `power/runtime_status` ("active", "suspended", ...).
    pub runtime_status: String,
}

impl Dgpu {
    pub fn is_active(&self) -> bool {
        self.runtime_status == "active"
    }
}
