use std::fs;
use std::path::{Path, PathBuf};
use std::str::FromStr;

/// Acceso a sysfs con raíz configurable.
#[derive(Debug, Clone)]
pub struct Sysfs {
    root: PathBuf,
}

impl Default for Sysfs {
    fn default() -> Self {
        Self::new("/")
    }
}

impl Sysfs {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Ruta absoluta (`/sys/...`) llevada a la raíz configurada.
    pub fn path(&self, p: &str) -> PathBuf {
        self.root.join(p.trim_start_matches('/'))
    }

    pub fn exists(&self, p: &str) -> bool {
        self.path(p).exists()
    }

    /// Contenido sin espacios finales. `None` si no existe o no se puede leer.
    pub fn read(&self, p: &str) -> Option<String> {
        read_trim(&self.path(p))
    }

    pub fn read_parse<T: FromStr>(&self, p: &str) -> Option<T> {
        self.read(p)?.parse().ok()
    }

    /// Escribe `value` en `p`. Solo lo usa el daemon (módulo `control`).
    pub fn write(&self, p: &str, value: &str) -> std::io::Result<()> {
        fs::write(self.path(p), value)
    }

    /// Subdirectorios (o enlaces) de `dir`, ordenados por nombre.
    pub fn list(&self, dir: &str) -> Vec<PathBuf> {
        let Ok(rd) = fs::read_dir(self.path(dir)) else {
            return Vec::new();
        };
        let mut v: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        v.sort();
        v
    }
}

pub fn read_trim(p: &Path) -> Option<String> {
    fs::read_to_string(p).ok().map(|s| s.trim().to_string())
}

pub fn read_parse_at<T: FromStr>(p: &Path) -> Option<T> {
    read_trim(p)?.parse().ok()
}
