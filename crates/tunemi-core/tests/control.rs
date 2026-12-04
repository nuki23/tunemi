use std::fs;
use std::path::Path;
use tunemi_core::control::*;
use tunemi_core::Sysfs;

fn w(root: &Path, rel: &str, content: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, content).unwrap();
}

fn fake(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("tunemi-ctl-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let r = dir.as_path();
    w(r, "sys/class/power_supply/BAT0/type", "Battery\n");
    w(r, "sys/class/power_supply/BAT0/charge_control_end_threshold", "100\n");
    let led = "sys/class/leds/asus::kbd_backlight";
    w(r, &format!("{led}/brightness"), "1\n");
    w(r, &format!("{led}/max_brightness"), "3\n");
    w(r, &format!("{led}/kbd_rgb_mode"), "");
    dir
}

fn read(dir: &Path, rel: &str) -> String {
    fs::read_to_string(dir.join(rel)).unwrap().trim().to_string()
}

#[test]
fn battery_limit_validates_range() {
    let d = fake("bat");
    let s = Sysfs::new(&d);
    let f = "sys/class/power_supply/BAT0/charge_control_end_threshold";
    for bad in [0, 19, 101] {
        assert!(matches!(set_battery_limit(&s, bad), Err(ControlError::Invalid(_))), "{bad}");
    }
    assert_eq!(read(&d, f), "100");
    set_battery_limit(&s, 20).unwrap();
    assert_eq!(read(&d, f), "20");
    set_battery_limit(&s, 80).unwrap();
    assert_eq!(read(&d, f), "80");
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn kbd_brightness_validates_max() {
    let d = fake("kbd");
    let s = Sysfs::new(&d);
    let f = "sys/class/leds/asus::kbd_backlight/brightness";
    assert!(matches!(set_kbd_brightness(&s, 4), Err(ControlError::Invalid(_))));
    assert_eq!(read(&d, f), "1");
    set_kbd_brightness(&s, 0).unwrap();
    assert_eq!(read(&d, f), "0");
    set_kbd_brightness(&s, 3).unwrap();
    assert_eq!(read(&d, f), "3");
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn rgb_writes_hardware_format() {
    let d = fake("rgb");
    let s = Sysfs::new(&d);
    let f = "sys/class/leds/asus::kbd_backlight/kbd_rgb_mode";
    let rgb = Rgb { mode: RgbMode::Breathing, color: parse_color("#ff8000").unwrap(), speed: 1 };
    set_rgb(&s, &rgb).unwrap();
    assert_eq!(read(&d, f), "1 1 255 128 0 1");
    assert!(matches!(set_rgb(&s, &Rgb { speed: 3, ..rgb }), Err(ControlError::Invalid(_))));
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn unsupported_and_parsing() {
    let d = std::env::temp_dir().join(format!("tunemi-ctl-empty-{}", std::process::id()));
    fs::create_dir_all(&d).unwrap();
    let s = Sysfs::new(&d);
    assert!(matches!(set_battery_limit(&s, 80), Err(ControlError::Unsupported(_))));
    assert!(matches!(set_kbd_brightness(&s, 1), Err(ControlError::Unsupported(_))));
    fs::remove_dir_all(&d).unwrap();

    assert!(parse_color("ff00").is_err());
    assert!(parse_color("gg0000").is_err());
    assert!(parse_color("ñññ").is_err());
    assert_eq!(format_color([1, 2, 255]), "0102ff");
    assert_eq!(RgbMode::from_name("Ciclo"), Some(RgbMode::Cycle));
    assert_eq!(RgbMode::from_name("disco"), None);
}

#[test]
fn gpu_mode_checks_mux() {
    let d = std::env::temp_dir().join(format!("tunemi-ctl-gpu-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    let wmi = "sys/devices/platform/asus-nb-wmi";
    w(&d, &format!("{wmi}/dgpu_disable"), "0\n");
    w(&d, &format!("{wmi}/gpu_mux_mode"), "1\n");
    let s = Sysfs::new(&d);
    let sw = tunemi_core::detect(s.clone()).gpu_switch().unwrap();
    assert_eq!(GpuMode::of(&sw), GpuMode::Hybrid);
    write_gpu_mode(&s, GpuMode::Eco).unwrap();
    assert_eq!(read(&d, &format!("{wmi}/dgpu_disable")), "1");
    write_gpu_mode(&s, GpuMode::Hybrid).unwrap();
    assert_eq!(read(&d, &format!("{wmi}/dgpu_disable")), "0");

    // MUX dedicado: no se puede apagar la NVIDIA.
    fs::write(d.join(format!("{wmi}/gpu_mux_mode")), "0\n").unwrap();
    assert!(matches!(write_gpu_mode(&s, GpuMode::Eco), Err(ControlError::Invalid(_))));
    assert_eq!(read(&d, &format!("{wmi}/dgpu_disable")), "0");
    assert!(check_gpu_mode(None, GpuMode::Hybrid).is_err());
    fs::remove_dir_all(&d).unwrap();
}
