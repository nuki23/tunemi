//! Escrituras al hardware con validación previa.
//!
//! Nada de esto toca las curvas de ventilador. Solo lo usa el daemon.

use crate::backend::generic::Generic;
use crate::Sysfs;
use serde::{Deserialize, Serialize};
use std::fmt;

pub const BATTERY_LIMIT_MIN: u8 = 20;
pub const BATTERY_LIMIT_MAX: u8 = 100;
pub const RGB_SPEED_MAX: u8 = 2;

const KBD_RGB_MODE: &str = "kbd_rgb_mode";
/// Primer campo de `kbd_rgb_mode` ("cmd mode red green blue speed"): 1 = aplicar.
const RGB_CMD_SET: u8 = 1;

#[derive(Debug, PartialEq, Eq)]
pub enum ControlError {
    /// El equipo no tiene esa función.
    Unsupported(&'static str),
    /// Valor fuera de rango o desconocido.
    Invalid(String),
    Io(String),
}

impl fmt::Display for ControlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported(what) => write!(f, "no disponible en este equipo: {what}"),
            Self::Invalid(msg) => write!(f, "valor no válido: {msg}"),
            Self::Io(msg) => write!(f, "error al escribir: {msg}"),
        }
    }
}

impl std::error::Error for ControlError {}

/// Modos de hardware de `kbd_rgb_mode` (no hay efectos por software).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RgbMode {
    Static,
    Breathing,
    Cycle,
    Strobe,
}

impl RgbMode {
    pub const ALL: [RgbMode; 4] = [Self::Static, Self::Breathing, Self::Cycle, Self::Strobe];

    pub fn name(self) -> &'static str {
        match self {
            Self::Static => "static",
            Self::Breathing => "breathing",
            Self::Cycle => "cycle",
            Self::Strobe => "strobe",
        }
    }

    pub fn from_name(s: &str) -> Option<Self> {
        match s.trim().to_lowercase().as_str() {
            "static" | "fijo" | "estatico" | "estático" => Some(Self::Static),
            "breathing" | "respiracion" | "respiración" => Some(Self::Breathing),
            "cycle" | "ciclo" | "arcoiris" | "arcoíris" => Some(Self::Cycle),
            "strobe" | "estroboscopico" | "estroboscópico" => Some(Self::Strobe),
            _ => None,
        }
    }

    fn code(self) -> u8 {
        match self {
            Self::Static => 0,
            Self::Breathing => 1,
            Self::Cycle => 2,
            Self::Strobe => 3,
        }
    }
}

/// Modo de la gráfica híbrida.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GpuMode {
    /// NVIDIA apagada (`dgpu_disable=1`).
    Eco,
    /// Intel + NVIDIA bajo demanda (`dgpu_disable=0`).
    Hybrid,
}

impl GpuMode {
    pub fn from_name(s: &str) -> Option<Self> {
        match s.trim() {
            "eco" | "ahorro" => Some(Self::Eco),
            "hybrid" | "hibrido" | "híbrido" => Some(Self::Hybrid),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Eco => "Ahorro",
            Self::Hybrid => "Híbrido",
        }
    }

    pub fn of(switch: &crate::GpuSwitch) -> Self {
        if switch.dgpu_disabled { Self::Eco } else { Self::Hybrid }
    }
}

/// Comprueba que se puede pasar a `mode`.
pub fn check_gpu_mode(switch: Option<&crate::GpuSwitch>, mode: GpuMode) -> Result<(), ControlError> {
    let switch = switch.ok_or(ControlError::Unsupported("cambio de gráfica"))?;
    if mode == GpuMode::Eco && switch.mux_discrete == Some(true) {
        return Err(ControlError::Invalid(
            "el MUX está en modo dedicado (pantalla por la NVIDIA): no se puede apagar la NVIDIA".into(),
        ));
    }
    Ok(())
}

/// Escribe `dgpu_disable`. Solo debe llamarse sin sesión gráfica (al apagar):
/// con el driver de NVIDIA en uso, desconectar la gráfica puede colgar el equipo.
pub fn write_gpu_mode(sysfs: &Sysfs, mode: GpuMode) -> Result<(), ControlError> {
    let switch = crate::detect(sysfs.clone()).gpu_switch();
    check_gpu_mode(switch.as_ref(), mode)?;
    let v = if mode == GpuMode::Eco { "1" } else { "0" };
    crate::firmware_attr::write(sysfs, "dgpu_disable", v).map_err(io_err)
}

/// Dynamic Boost (nvidia-powerd): pasa energía del procesador a la NVIDIA
/// para más FPS, pero la mantiene despierta y gasta batería.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BoostMode {
    /// Según el modo y el cargador (ver [`boost_wanted`]).
    #[default]
    Auto,
    /// Siempre encendido (también con batería).
    Always,
    /// Siempre apagado.
    Off,
}

impl BoostMode {
    pub fn from_name(s: &str) -> Option<Self> {
        match s.trim() {
            "auto" | "automatico" | "automático" => Some(Self::Auto),
            "always" | "siempre" => Some(Self::Always),
            "off" | "apagado" => Some(Self::Off),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Always => "always",
            Self::Off => "off",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Automático",
            Self::Always => "Siempre",
            Self::Off => "Apagado",
        }
    }
}

/// ¿Debe estar encendido Dynamic Boost?
///
/// En automático: con batería, nunca; Silencioso, nunca; Equilibrado, solo con
/// un juego abierto (modo juego); Turbo, sí.
pub fn boost_wanted(mode: BoostMode, profile: Option<crate::Profile>, on_ac: bool, game_running: bool) -> bool {
    use crate::Profile;
    match mode {
        BoostMode::Always => true,
        BoostMode::Off => false,
        BoostMode::Auto => {
            on_ac
                && match profile {
                    Some(Profile::Performance) => true,
                    Some(Profile::Balanced) => game_running,
                    Some(Profile::Quiet) | None => false,
                }
        }
    }
}

/// Parsea "RRGGBB" o "#RRGGBB".
pub fn parse_color(s: &str) -> Result<[u8; 3], ControlError> {
    let h = s.trim().trim_start_matches('#');
    if h.len() != 6 || !h.is_ascii() {
        return Err(ControlError::Invalid(format!("color «{s}» (usa RRGGBB)")));
    }
    let byte = |i: usize| {
        u8::from_str_radix(&h[i..i + 2], 16)
            .map_err(|_| ControlError::Invalid(format!("color «{s}» (usa RRGGBB)")))
    };
    Ok([byte(0)?, byte(2)?, byte(4)?])
}

pub fn format_color(c: [u8; 3]) -> String {
    format!("{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

/// Modo, color y velocidad (0 lento, 1 medio, 2 rápido) del teclado.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rgb {
    pub mode: RgbMode,
    pub color: [u8; 3],
    pub speed: u8,
}

fn io_err(e: std::io::Error) -> ControlError {
    ControlError::Io(e.to_string())
}

/// Límite de carga de la batería, entre 20 y 100.
pub fn set_battery_limit(sysfs: &Sysfs, limit: u8) -> Result<(), ControlError> {
    if !(BATTERY_LIMIT_MIN..=BATTERY_LIMIT_MAX).contains(&limit) {
        return Err(ControlError::Invalid(format!(
            "límite de batería {limit} (debe estar entre {BATTERY_LIMIT_MIN} y {BATTERY_LIMIT_MAX})"
        )));
    }
    let dir = Generic::new(sysfs.clone())
        .battery_dir()
        .map(|d| d.join("charge_control_end_threshold"))
        .filter(|p| p.exists())
        .ok_or(ControlError::Unsupported("límite de carga"))?;
    std::fs::write(dir, limit.to_string()).map_err(io_err)
}

/// Brillo del teclado, entre 0 y `max_brightness`.
pub fn set_kbd_brightness(sysfs: &Sysfs, value: u32) -> Result<(), ControlError> {
    let led = Generic::new(sysfs.clone())
        .keyboard_led()
        .ok_or(ControlError::Unsupported("luz del teclado"))?;
    let max: u32 = crate::sysfs::read_parse_at(&led.join("max_brightness"))
        .ok_or(ControlError::Unsupported("luz del teclado"))?;
    if value > max {
        return Err(ControlError::Invalid(format!("brillo {value} (máximo {max})")));
    }
    std::fs::write(led.join("brightness"), value.to_string()).map_err(io_err)
}

/// Modo de hardware, color y velocidad del teclado RGB.
pub fn set_rgb(sysfs: &Sysfs, rgb: &Rgb) -> Result<(), ControlError> {
    if rgb.speed > RGB_SPEED_MAX {
        return Err(ControlError::Invalid(format!(
            "velocidad {} (0 a {RGB_SPEED_MAX})",
            rgb.speed
        )));
    }
    let led = Generic::new(sysfs.clone())
        .keyboard_led()
        .map(|l| l.join(KBD_RGB_MODE))
        .filter(|p| p.exists())
        .ok_or(ControlError::Unsupported("teclado RGB"))?;
    let [r, g, b] = rgb.color;
    let line = format!("{RGB_CMD_SET} {} {r} {g} {b} {}", rgb.mode.code(), rgb.speed);
    std::fs::write(led, line).map_err(io_err)
}
