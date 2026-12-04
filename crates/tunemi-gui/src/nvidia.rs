//! Datos de la NVIDIA con NVML, solo si la GPU ya está despierta.
//!
//! Abrir NVML abre /dev/nvidia* y eso despierta la GPU, así que antes de
//! cada lectura se comprueba `runtime_status`. NVML se abre y se cierra en
//! cada muestra (en un hilo aparte): mantenerlo abierto podría impedir que la
//! GPU vuelva a dormirse. Nunca se ejecuta nvidia-smi.

use nvml_wrapper::enum_wrappers::device::TemperatureSensor;
use nvml_wrapper::Nvml;
use tunemi_core::{detect, Sysfs};

#[derive(Debug, Clone, Default)]
pub struct GpuSample {
    pub name: Option<String>,
    pub temp_c: Option<u32>,
    pub util_percent: Option<u32>,
    pub mem_used: Option<u64>,
    pub mem_total: Option<u64>,
    /// Procesos que usan la GPU (gráficos y cómputo), sin repetir.
    pub pids: Vec<u32>,
}

/// ¿Está la NVIDIA despierta? Solo lee sysfs.
pub fn is_active(sysfs: &Sysfs) -> bool {
    detect(sysfs.clone()).dgpu().is_some_and(|g| g.is_active())
}

/// Muestra de la GPU, o `None` si está dormida o NVML no está disponible.
/// Bloquea: llamar desde un hilo aparte.
pub fn sample(sysfs: &Sysfs) -> Option<GpuSample> {
    // Comprobar justo antes de abrir NVML para no despertarla.
    if !is_active(sysfs) {
        return None;
    }
    let nvml = Nvml::init().ok()?;
    let dev = nvml.device_by_index(0).ok()?;
    let mem = dev.memory_info().ok();
    let mut pids: Vec<u32> = dev
        .running_graphics_processes()
        .unwrap_or_default()
        .into_iter()
        .chain(dev.running_compute_processes().unwrap_or_default())
        .map(|p| p.pid)
        .collect();
    pids.sort_unstable();
    pids.dedup();
    Some(GpuSample {
        name: dev.name().ok(),
        temp_c: dev.temperature(TemperatureSensor::Gpu).ok(),
        util_percent: dev.utilization_rates().ok().map(|u| u.gpu),
        mem_used: mem.as_ref().map(|m| m.used),
        mem_total: mem.as_ref().map(|m| m.total),
        pids,
    })
    // `nvml` se cierra aquí (nvmlShutdown).
}
