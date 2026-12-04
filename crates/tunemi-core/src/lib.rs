//! Lógica y acceso al hardware de tunemi.
//!
//! Lectura libre; la escritura (módulo [`control`]) valida todo antes de tocar sysfs y solo la usa el daemon. Todo el acceso a sysfs pasa por [`Sysfs`], que
//! permite apuntar a otra raíz (útil para pruebas).

pub mod backend;
pub mod control;
pub mod fan;
pub mod firmware_attr;
pub mod sysfs;
pub mod types;

pub use sysfs::Sysfs;
pub use types::*;

/// Lo que sabe hacer un equipo. Cada backend implementa lo que su hardware ofrece.
pub trait Laptop {
    /// Nombre legible del backend ("ASUS", "Genérico").
    fn name(&self) -> &'static str;
    /// Funciones disponibles, detectadas al iniciar.
    fn capabilities(&self) -> Capabilities;
    /// Modo de rendimiento actual (`platform_profile`).
    fn profile(&self) -> Option<Profile>;
    fn temperatures(&self) -> Vec<Temperature>;
    fn fans(&self) -> Vec<Fan>;
    fn battery(&self) -> Option<Battery>;
    fn keyboard(&self) -> Option<Keyboard>;
    /// GPU NVIDIA dedicada. Solo lee `runtime_status`; nunca la despierta.
    fn dgpu(&self) -> Option<Dgpu>;
    /// Modo Ahorro/Híbrido, si el equipo lo permite.
    fn gpu_switch(&self) -> Option<GpuSwitch> {
        None
    }

    /// Foto completa del estado.
    fn status(&self) -> Status {
        Status {
            backend: self.name(),
            capabilities: self.capabilities(),
            profile: self.profile(),
            temperatures: self.temperatures(),
            fans: self.fans(),
            battery: self.battery(),
            keyboard: self.keyboard(),
            dgpu: self.dgpu(),
            gpu_switch: self.gpu_switch(),
        }
    }
}

/// Elige el backend: ASUS si existe `asus-nb-wmi`, si no el genérico.
pub fn detect(sysfs: Sysfs) -> Box<dyn Laptop> {
    if backend::asus::Asus::is_present(&sysfs) {
        Box::new(backend::asus::Asus::new(sysfs))
    } else {
        Box::new(backend::generic::Generic::new(sysfs))
    }
}
