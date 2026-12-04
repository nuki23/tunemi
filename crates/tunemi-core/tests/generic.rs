use std::fs;
use std::path::Path;
use tunemi_core::{detect, ChargeState, Profile, Sysfs};

fn w(root: &Path, rel: &str, content: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, content).unwrap();
}

#[test]
fn reads_fake_tree() {
    let dir = std::env::temp_dir().join(format!("tunemi-test-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let r = dir.as_path();

    w(r, "sys/firmware/acpi/platform_profile", "performance\n");
    w(r, "sys/firmware/acpi/platform_profile_choices", "quiet balanced performance\n");
    w(r, "sys/class/hwmon/hwmon0/name", "coretemp\n");
    w(r, "sys/class/hwmon/hwmon0/temp1_label", "Package id 0\n");
    w(r, "sys/class/hwmon/hwmon0/temp1_input", "53000\n");
    w(r, "sys/class/hwmon/hwmon0/temp2_label", "Core 0\n");
    w(r, "sys/class/hwmon/hwmon0/temp2_input", "46000\n");
    w(r, "sys/class/hwmon/hwmon1/name", "asus\n");
    w(r, "sys/class/hwmon/hwmon1/fan1_input", "2000\n");
    w(r, "sys/class/hwmon/hwmon1/fan1_label", "cpu_fan\n");
    w(r, "sys/class/power_supply/BAT0/type", "Battery\n");
    w(r, "sys/class/power_supply/BAT0/status", "Charging\n");
    w(r, "sys/class/power_supply/BAT0/capacity", "80\n");
    w(r, "sys/class/power_supply/BAT0/energy_full", "48000000\n");
    w(r, "sys/class/power_supply/BAT0/energy_full_design", "56000000\n");
    w(r, "sys/class/power_supply/BAT0/charge_control_end_threshold", "80\n");
    w(r, "sys/class/power_supply/mouse/type", "Battery\n");
    w(r, "sys/class/power_supply/mouse/scope", "Device\n");
    w(r, "sys/class/power_supply/ADP0/type", "Mains\n");
    w(r, "sys/class/power_supply/ADP0/online", "1\n");
    w(r, "sys/class/leds/asus::kbd_backlight/brightness", "2\n");
    w(r, "sys/class/leds/asus::kbd_backlight/max_brightness", "3\n");

    w(r, "sys/bus/pci/devices/0000:01:00.0/vendor", "0x10de\n");
    w(r, "sys/bus/pci/devices/0000:01:00.0/class", "0x030000\n");
    w(r, "sys/bus/pci/devices/0000:01:00.0/power/runtime_status", "suspended\n");

    let s = detect(Sysfs::new(r)).status();
    let g = s.dgpu.clone().unwrap();
    assert!(!g.is_active());
    assert_eq!(s.backend, "Genérico");
    assert_eq!(s.profile, Some(Profile::Performance));
    assert_eq!(s.capabilities.profiles.len(), 3);
    assert_eq!(s.temperatures.len(), 1);
    assert_eq!(s.temperatures[0].celsius, 53.0);
    assert_eq!(s.fans[0].rpm, 2000);
    let b = s.battery.unwrap();
    assert_eq!((b.percent, b.state, b.charge_limit), (80, ChargeState::Charging, Some(80)));
    assert_eq!(b.ac_online, Some(true));
    assert!((b.health_percent.unwrap() - 85.7).abs() < 0.1);
    let k = s.keyboard.unwrap();
    assert_eq!((k.brightness, k.max_brightness), (2, 3));

    fs::remove_dir_all(&dir).unwrap();
}
