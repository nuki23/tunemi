//! Estado persistente en `state.toml`. `kbd_rgb_mode` no se puede leer, así
//! que el daemon guarda lo último que aplicó para reaplicarlo después.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use tunemi_core::control::{BoostMode, GpuMode, Rgb};
use tunemi_core::fan::{CurvePoint, FanId};
use tunemi_core::Profile;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub battery_limit: Option<u8>,
    /// Modo de gráfica que se escribirá al apagar el equipo (sin sesión gráfica).
    pub gpu_pending: Option<GpuMode>,
    /// Dynamic Boost: automático (según modo y cargador), siempre o apagado.
    #[serde(default)]
    pub boost_mode: BoostMode,
    pub rgb: Option<Rgb>,
    #[serde(default)]
    pub fan: FanState,
}

/// Evento de sobrecalentamiento: la vigilancia volvió a la curva de fábrica.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Overheat {
    /// Segundos desde 1970 (UTC).
    pub unix_time: u64,
    pub celsius: f32,
    pub profile: Option<Profile>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FanState {
    /// Tras un sobrecalentamiento no se reaplican curvas propias hasta que el
    /// usuario lo pida.
    #[serde(default)]
    pub locked_out: bool,
    pub last_overheat: Option<Overheat>,
    /// Curva de fábrica de cada modo y ventilador, leída del hardware
    /// (`tunemi fan capture`). Es el mínimo permitido.
    #[serde(default)]
    pub factory: BTreeMap<Profile, BTreeMap<FanId, Vec<CurvePoint>>>,
    /// Curva del usuario por modo (la misma para todos los ventiladores).
    #[serde(default)]
    pub user: BTreeMap<Profile, Vec<CurvePoint>>,
}

pub struct Store {
    path: PathBuf,
}

impl Store {
    pub fn new(dir: &Path) -> Self {
        Self { path: dir.join("state.toml") }
    }

    /// Si el archivo no existe o está dañado, empieza vacío.
    pub fn load(&self) -> Saved {
        match std::fs::read_to_string(&self.path) {
            Ok(s) => toml::from_str(&s).unwrap_or_else(|e| {
                eprintln!("state.toml dañado, se ignora: {e}");
                Saved::default()
            }),
            Err(_) => Saved::default(),
        }
    }

    /// Escritura atómica (archivo temporal + rename).
    pub fn save(&self, saved: &Saved) -> std::io::Result<()> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = self.path.with_extension("toml.tmp");
        let text = toml::to_string_pretty(saved).map_err(std::io::Error::other)?;
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, &self.path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tunemi_core::control::RgbMode;

    #[test]
    fn roundtrip_and_corrupt() {
        let dir = std::env::temp_dir().join(format!("tunemi-state-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store::new(&dir);
        assert_eq!(store.load(), Saved::default());

        let pts = |v: &[(u8, u8)]| v.iter().map(|&(temp, percent)| CurvePoint { temp, percent }).collect::<Vec<_>>();
        let mut fan = FanState {
            locked_out: true,
            last_overheat: Some(Overheat { unix_time: 1_800_000_000, celsius: 96.5, profile: Some(Profile::Performance) }),
            ..FanState::default()
        };
        fan.factory.insert(
            Profile::Balanced,
            BTreeMap::from([(FanId::Cpu, pts(&[(52, 1), (97, 100)])), (FanId::Gpu, pts(&[(52, 1), (97, 100)]))]),
        );
        fan.user.insert(Profile::Balanced, pts(&[(50, 20), (85, 100)]));
        let s = Saved {
            battery_limit: Some(80),
            gpu_pending: Some(GpuMode::Eco),
            boost_mode: BoostMode::Always,
            rgb: Some(Rgb { mode: RgbMode::Cycle, color: [255, 0, 128], speed: 2 }),
            fan,
        };
        store.save(&s).unwrap();
        assert_eq!(store.load(), s);

        // Un archivo del paso 2 (sin [fan]) sigue cargando.
        std::fs::write(dir.join("state.toml"), "battery_limit = 60\n").unwrap();
        assert_eq!(store.load().battery_limit, Some(60));

        std::fs::write(dir.join("state.toml"), "esto no es toml {{").unwrap();
        assert_eq!(store.load(), Saved::default());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
