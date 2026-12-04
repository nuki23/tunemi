//! Backend ASUS: añade lo que ofrece `asus-nb-wmi` sobre el genérico.

use super::generic::Generic;
use crate::{Battery, Dgpu, GpuSwitch, Capabilities, Fan, Keyboard, Laptop, Profile, Sysfs, Temperature};

const WMI: &str = "/sys/devices/platform/asus-nb-wmi";

pub struct Asus {
    base: Generic,
}

impl Asus {
    pub fn is_present(sysfs: &Sysfs) -> bool {
        sysfs.exists(WMI)
    }

    pub fn new(sysfs: Sysfs) -> Self {
        Self { base: Generic::new(sysfs) }
    }

    fn has(&self, attr: &str) -> bool {
        crate::firmware_attr::exists(&self.base.sysfs, attr)
    }

    fn has_fan_curves(&self) -> bool {
        self.base
            .sysfs
            .list("/sys/class/hwmon")
            .iter()
            .any(|p| crate::sysfs::read_trim(&p.join("name")).as_deref() == Some("asus_custom_fan_curve"))
    }
}

impl Laptop for Asus {
    fn name(&self) -> &'static str {
        "ASUS"
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            fan_curves: self.has_fan_curves(),
            keyboard_rgb: self.base.keyboard().is_some_and(|k| k.rgb),
            gpu_mux: self.has("gpu_mux_mode"),
            dgpu_disable: self.has("dgpu_disable"),
            ..self.base.capabilities()
        }
    }

    fn profile(&self) -> Option<Profile> {
        self.base.profile()
    }

    fn temperatures(&self) -> Vec<Temperature> {
        self.base.temperatures()
    }

    fn fans(&self) -> Vec<Fan> {
        // El driver `asus` da etiquetas reales (cpu_fan, gpu_fan).
        let fans = self.base.fans_where(|n| n == "asus");
        if fans.is_empty() { self.base.fans() } else { fans }
    }

    fn battery(&self) -> Option<Battery> {
        self.base.battery()
    }

    fn keyboard(&self) -> Option<Keyboard> {
        self.base.keyboard()
    }

    fn dgpu(&self) -> Option<Dgpu> {
        self.base.dgpu()
    }

    fn gpu_switch(&self) -> Option<GpuSwitch> {
        use crate::firmware_attr::read_parse;
        let s = &self.base.sysfs;
        let dgpu_disabled = read_parse::<u8>(s, "dgpu_disable")? == 1;
        let mux_discrete = read_parse::<u8>(s, "gpu_mux_mode").map(|m| m == 0);
        Some(GpuSwitch { dgpu_disabled, mux_discrete })
    }
}
