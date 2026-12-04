//! Estado persistente en `state.toml`. `kbd_rgb_mode` no se puede leer, así
//! que el daemon guarda lo último que aplicó para reaplicarlo después.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tunemi_core::control::Rgb;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub battery_limit: Option<u8>,
    pub rgb: Option<Rgb>,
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

        let s = Saved {
            battery_limit: Some(80),
            rgb: Some(Rgb { mode: RgbMode::Cycle, color: [255, 0, 128], speed: 2 }),
        };
        store.save(&s).unwrap();
        assert_eq!(store.load(), s);

        std::fs::write(dir.join("state.toml"), "esto no es toml {{").unwrap();
        assert_eq!(store.load(), Saved::default());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
