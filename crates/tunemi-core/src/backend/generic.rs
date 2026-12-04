//! Backend genérico: solo interfaces estándar del kernel
//! (`platform_profile`, hwmon, `power_supply`, `leds`).

use crate::sysfs::{read_parse_at, read_trim};
use crate::{
    Battery, Capabilities, ChargeState, Dgpu, Fan, Keyboard, Laptop, Profile, Sysfs, Temperature,
};
use std::path::Path;

const PROFILE: &str = "/sys/firmware/acpi/platform_profile";
const PROFILE_CHOICES: &str = "/sys/firmware/acpi/platform_profile_choices";
const HWMON: &str = "/sys/class/hwmon";
const POWER_SUPPLY: &str = "/sys/class/power_supply";
const LEDS: &str = "/sys/class/leds";
const PCI: &str = "/sys/bus/pci/devices";

pub struct Generic {
    pub(crate) sysfs: Sysfs,
}

impl Generic {
    pub fn new(sysfs: Sysfs) -> Self {
        Self { sysfs }
    }

    pub(crate) fn keyboard_led(&self) -> Option<std::path::PathBuf> {
        self.sysfs
            .list(LEDS)
            .into_iter()
            .find(|p| p.file_name().is_some_and(|n| n.to_string_lossy().contains("kbd_backlight")))
    }

    pub(crate) fn battery_dir(&self) -> Option<std::path::PathBuf> {
        self.sysfs.list(POWER_SUPPLY).into_iter().find(|p| {
            read_trim(&p.join("type")).as_deref() == Some("Battery")
                // Descarta baterías de periféricos (ratón, teclado inalámbrico).
                && read_trim(&p.join("scope")).as_deref() != Some("Device")
        })
    }

    /// Ventiladores de los hwmon cuyo nombre cumple `filter`.
    pub(crate) fn fans_where(&self, filter: impl Fn(&str) -> bool) -> Vec<Fan> {
        let mut fans = Vec::new();
        for hw in self.sysfs.list(HWMON) {
            let name = read_trim(&hw.join("name")).unwrap_or_default();
            if !filter(&name) {
                continue;
            }
            for n in 1..=8 {
                let Some(rpm) = read_parse_at::<u32>(&hw.join(format!("fan{n}_input"))) else {
                    continue;
                };
                let label = read_trim(&hw.join(format!("fan{n}_label")))
                    .unwrap_or_else(|| format!("{name} fan{n}"));
                fans.push(Fan { label, rpm });
            }
        }
        fans
    }
}

fn milli_celsius(p: &Path) -> Option<f32> {
    read_parse_at::<i32>(p).map(|v| v as f32 / 1000.0)
}

impl Laptop for Generic {
    fn name(&self) -> &'static str {
        "Genérico"
    }

    fn capabilities(&self) -> Capabilities {
        let profiles = self
            .sysfs
            .read(PROFILE_CHOICES)
            .map(|s| s.split_whitespace().filter_map(Profile::from_kernel).collect())
            .unwrap_or_default();
        let battery_limit = self
            .battery_dir()
            .is_some_and(|b| b.join("charge_control_end_threshold").exists());
        Capabilities {
            profiles,
            battery_limit,
            keyboard_backlight: self.keyboard_led().is_some(),
            ..Capabilities::default()
        }
    }

    fn profile(&self) -> Option<Profile> {
        Profile::from_kernel(&self.sysfs.read(PROFILE)?)
    }

    fn temperatures(&self) -> Vec<Temperature> {
        let mut out = Vec::new();
        for hw in self.sysfs.list(HWMON) {
            let name = read_trim(&hw.join("name")).unwrap_or_default();
            match name.as_str() {
                // De coretemp solo el paquete: los núcleos sobran.
                "coretemp" => {
                    for n in 1..=32 {
                        let label = read_trim(&hw.join(format!("temp{n}_label")));
                        if label.as_deref().is_some_and(|l| l.starts_with("Package")) {
                            if let Some(c) = milli_celsius(&hw.join(format!("temp{n}_input"))) {
                                out.push(Temperature { label: "CPU".into(), celsius: c });
                            }
                        }
                    }
                }
                "k10temp" => {
                    if let Some(c) = milli_celsius(&hw.join("temp1_input")) {
                        out.push(Temperature { label: "CPU".into(), celsius: c });
                    }
                }
                "acpitz" => {
                    if let Some(c) = milli_celsius(&hw.join("temp1_input")) {
                        out.push(Temperature { label: "Placa (ACPI)".into(), celsius: c });
                    }
                }
                "nvme" => {
                    if let Some(c) = milli_celsius(&hw.join("temp1_input")) {
                        out.push(Temperature { label: "SSD".into(), celsius: c });
                    }
                }
                _ => {}
            }
        }
        out
    }

    fn fans(&self) -> Vec<Fan> {
        // acpi_fan duplicaría el ventilador que ya reporta el driver de la marca.
        self.fans_where(|n| n != "acpi_fan")
    }

    fn battery(&self) -> Option<Battery> {
        let b = self.battery_dir()?;
        let rd = |f: &str| read_trim(&b.join(f));
        let num = |f: &str| read_parse_at::<f64>(&b.join(f));

        let health_percent = match (num("energy_full"), num("energy_full_design")) {
            (Some(f), Some(d)) if d > 0.0 => Some((f / d * 100.0) as f32),
            _ => match (num("charge_full"), num("charge_full_design")) {
                (Some(f), Some(d)) if d > 0.0 => Some((f / d * 100.0) as f32),
                _ => None,
            },
        };
        let power_watts = num("power_now").map(|uw| (uw / 1_000_000.0) as f32);
        let ac_online = self
            .sysfs
            .list(POWER_SUPPLY)
            .into_iter()
            .filter(|p| read_trim(&p.join("type")).as_deref() == Some("Mains"))
            .find_map(|p| read_parse_at::<u8>(&p.join("online")))
            .map(|v| v == 1);

        Some(Battery {
            state: rd("status").map_or(ChargeState::Unknown, |s| ChargeState::from_kernel(&s)),
            percent: read_parse_at::<u8>(&b.join("capacity"))?.min(100),
            charge_limit: read_parse_at(&b.join("charge_control_end_threshold")),
            health_percent,
            power_watts,
            cycles: read_parse_at::<u32>(&b.join("cycle_count")).filter(|&c| c > 0),
            ac_online,
        })
    }

    fn keyboard(&self) -> Option<Keyboard> {
        let led = self.keyboard_led()?;
        Some(Keyboard {
            brightness: read_parse_at(&led.join("brightness"))?,
            max_brightness: read_parse_at(&led.join("max_brightness"))?,
            rgb: led.join("kbd_rgb_mode").exists(),
        })
    }

    fn dgpu(&self) -> Option<Dgpu> {
        // Función de pantalla (clase 0x03xx) con fabricante NVIDIA (0x10de).
        let dev = self.sysfs.list(PCI).into_iter().find(|p| {
            read_trim(&p.join("vendor")).as_deref() == Some("0x10de")
                && read_trim(&p.join("class")).is_some_and(|c| c.starts_with("0x03"))
        })?;
        let runtime_status = read_trim(&dev.join("power/runtime_status"))?;
        Some(Dgpu { runtime_status })
    }
}
