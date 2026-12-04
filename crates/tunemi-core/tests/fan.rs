use std::fs;
use std::path::{Path, PathBuf};
use tunemi_core::fan::*;
use tunemi_core::Sysfs;

const HW: &str = "sys/class/hwmon/hwmon7";
/// Valores reales de la CPU en balanced (TUF F16).
const BALANCED_CPU: [(u8, u8); 8] = [(52, 2), (55, 30), (58, 71), (61, 94), (64, 119), (66, 137), (68, 173), (97, 255)];

fn w(root: &Path, rel: &str, content: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, content).unwrap();
}

fn r(root: &Path, rel: &str) -> String {
    fs::read_to_string(root.join(rel)).unwrap().trim().to_string()
}

fn fake(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("tunemi-fan-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    w(&dir, &format!("{HW}/name"), "asus_custom_fan_curve\n");
    w(&dir, "sys/class/hwmon/hwmon0/name", "coretemp\n");
    for n in 1..=2 {
        w(&dir, &format!("{HW}/pwm{n}_enable"), "2\n");
        for (i, (t, p)) in BALANCED_CPU.iter().enumerate() {
            w(&dir, &format!("{HW}/pwm{n}_auto_point{}_temp", i + 1), &format!("{t}\n"));
            w(&dir, &format!("{HW}/pwm{n}_auto_point{}_pwm", i + 1), &format!("{p}\n"));
        }
    }
    dir
}

#[test]
fn finds_reads_and_converts() {
    let d = fake("read");
    let fc = FanCurves::find(&Sysfs::new(&d)).unwrap();
    assert_eq!(fc.fans(), vec![FanId::Cpu, FanId::Gpu]);
    let c = fc.read(FanId::Cpu).unwrap();
    assert_eq!(c[0], CurvePoint { temp: 52, percent: 1 });
    assert_eq!(c[1], CurvePoint { temp: 55, percent: 12 });
    assert_eq!(c[7], CurvePoint { temp: 97, percent: 100 });
    assert_eq!(fc.enable_state(FanId::Cpu), Some(2));
    // reload_factory escribe enable=3 (en el kernel recarga; aquí solo se registra).
    let f = fc.reload_factory(FanId::Gpu).unwrap();
    assert_eq!(f, c);
    assert_eq!(r(&d, &format!("{HW}/pwm2_enable")), "3");
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn applies_and_restores() {
    let d = fake("apply");
    let fc = FanCurves::find(&Sysfs::new(&d)).unwrap();
    let factory = fc.read(FanId::Cpu).unwrap();
    let user: Vec<CurvePoint> = [(50, 15), (60, 40), (70, 75), (80, 90), (88, 100)]
        .iter()
        .map(|&(temp, percent)| CurvePoint { temp, percent })
        .collect();
    let curve = validate_user_curve(&user, &[&factory]).unwrap();
    fc.apply(FanId::Cpu, &curve).unwrap();

    assert_eq!(r(&d, &format!("{HW}/pwm1_enable")), "1");
    assert_eq!(r(&d, &format!("{HW}/pwm1_auto_point1_temp")), "50");
    // 15 % -> ceil(15*255/100) = 39; el firmware recibe 100*39/255 = 15 %.
    assert_eq!(r(&d, &format!("{HW}/pwm1_auto_point1_pwm")), "39");
    assert_eq!(r(&d, &format!("{HW}/pwm1_auto_point8_temp")), "91");
    assert_eq!(r(&d, &format!("{HW}/pwm1_auto_point8_pwm")), "255");
    // La GPU no se tocó.
    assert_eq!(r(&d, &format!("{HW}/pwm2_enable")), "2");
    assert_eq!(firmware_percent(39), 15);

    fc.restore_factory().unwrap();
    assert_eq!(r(&d, &format!("{HW}/pwm1_enable")), "2");
    assert_eq!(r(&d, &format!("{HW}/pwm2_enable")), "2");
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn apply_failure_falls_back_to_factory() {
    let d = fake("fail");
    let fc = FanCurves::find(&Sysfs::new(&d)).unwrap();
    let factory = fc.read(FanId::Cpu).unwrap();
    let curve = validate_user_curve(
        &[(50, 20), (60, 45), (68, 70), (85, 100)].map(|(temp, percent)| CurvePoint { temp, percent }),
        &[&factory],
    )
    .unwrap();
    fs::write(d.join(format!("{HW}/pwm1_enable")), "1\n").unwrap();
    // Un punto que no se puede escribir (directorio en su lugar).
    let bad = d.join(format!("{HW}/pwm1_auto_point5_pwm"));
    fs::remove_file(&bad).unwrap();
    fs::create_dir(&bad).unwrap();
    assert!(fc.apply(FanId::Cpu, &curve).is_err());
    assert_eq!(r(&d, &format!("{HW}/pwm1_enable")), "2");
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn no_hwmon_no_curves() {
    let d = std::env::temp_dir().join(format!("tunemi-fan-none-{}", std::process::id()));
    fs::create_dir_all(&d).unwrap();
    assert!(FanCurves::find(&Sysfs::new(&d)).is_none());
    fs::remove_dir_all(&d).unwrap();
}
