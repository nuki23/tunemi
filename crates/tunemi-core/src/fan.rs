//! Curvas de ventilador de `asus_custom_fan_curve`.
//!
//! Hallazgos del driver (`asus-wmi.c`), ver también CLAUDE.md:
//! - Los archivos de sysfs son una copia en memoria del kernel. Escribir un
//!   punto no toca el firmware; `pwmN_enable=1` valida y envía la curva entera.
//! - `pwmN_enable`: 1 = curva propia, 2 = curva del firmware, 3 = recargar la
//!   curva de fábrica del modo actual en la copia del kernel (y pasar a 2).
//! - Cambiar de modo deja el firmware con su curva de fábrica del nuevo modo.
//! - El kernel guarda `255*%/100` y envía `100*pwm/255` (ambos truncan).
//!
//! Aquí todo se expresa en porcentaje (0–100) y °C.

use crate::control::ControlError;
use crate::sysfs::{read_parse_at, read_trim};
use crate::Sysfs;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Puntos que exige el hardware.
pub const FAN_POINTS: usize = 8;
/// Desde esta temperatura el ventilador va siempre al 100 %.
pub const FULL_SPEED_TEMP: u8 = 90;
/// Temperatura máxima aceptada en un punto.
pub const MAX_POINT_TEMP: u8 = 100;

const HWMON: &str = "/sys/class/hwmon";
const CURVE_HWMON_NAME: &str = "asus_custom_fan_curve";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CurvePoint {
    pub temp: u8,
    pub percent: u8,
}

/// Ventiladores posibles: pwm1 = CPU, pwm2 = GPU, pwm3 = central.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FanId {
    Cpu,
    Gpu,
    Mid,
}

impl FanId {
    pub const ALL: [FanId; 3] = [Self::Cpu, Self::Gpu, Self::Mid];

    fn pwm_index(self) -> u8 {
        match self {
            Self::Cpu => 1,
            Self::Gpu => 2,
            Self::Mid => 3,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Cpu => "CPU",
            Self::Gpu => "GPU",
            Self::Mid => "Central",
        }
    }
}

/// Lo que guarda el kernel (0–255) a partir de un porcentaje, redondeando hacia
/// arriba para que el firmware reciba al menos `percent` (`100*pwm/255` trunca).
pub fn percent_to_pwm(percent: u8) -> u8 {
    let p = u32::from(percent.min(100));
    (p * 255).div_ceil(100) as u8
}

/// Porcentaje real a partir del valor del kernel. Como el kernel guardó
/// `floor(255*%/100)`, el porcentaje original es `ceil(100*pwm/255)`.
pub fn pwm_to_percent(pwm: u8) -> u8 {
    (u32::from(pwm) * 100).div_ceil(255) as u8
}

/// Lo que de verdad recibe el firmware al escribir `pwm`.
pub fn firmware_percent(pwm: u8) -> u8 {
    (u32::from(pwm) * 100 / 255) as u8
}

/// Valor de la curva a `temp`: interpolación lineal; fuera de los extremos,
/// el valor del extremo.
pub fn curve_at(points: &[CurvePoint], temp: u8) -> f32 {
    let Some(first) = points.first() else { return 0.0 };
    if temp <= first.temp {
        return f32::from(first.percent);
    }
    for w in points.windows(2) {
        let (a, b) = (w[0], w[1]);
        if temp <= b.temp {
            if b.temp == a.temp {
                return f32::from(b.percent);
            }
            let f = f32::from(temp - a.temp) / f32::from(b.temp - a.temp);
            return f32::from(a.percent) + f * (f32::from(b.percent) - f32::from(a.percent));
        }
    }
    f32::from(points.last().unwrap().percent)
}

fn invalid(msg: impl Into<String>) -> ControlError {
    ControlError::Invalid(msg.into())
}

/// Comprueba una curva de fábrica leída del hardware.
pub fn check_factory(points: &[CurvePoint]) -> Result<(), ControlError> {
    if points.len() != FAN_POINTS {
        return Err(invalid(format!("curva de fábrica con {} puntos", points.len())));
    }
    for w in points.windows(2) {
        if w[1].temp < w[0].temp || w[1].percent < w[0].percent {
            return Err(invalid("curva de fábrica no creciente"));
        }
    }
    if points.iter().any(|p| p.percent > 100) {
        return Err(invalid("curva de fábrica por encima de 100 %"));
    }
    Ok(())
}

/// Valida la curva del usuario contra las curvas de fábrica del modo (una por
/// ventilador) y devuelve los 8 puntos que se escribirán.
///
/// Reglas: 2–8 puntos; temperaturas estrictamente crecientes y ≤ 100 °C;
/// porcentajes ≤ 100 y no decrecientes; 100 % en todo punto ≥ 90 °C; el último
/// punto en 100 % y a 90 °C como máximo; el primer punto no más tarde que el de
/// fábrica; y en ninguna temperatura por debajo de la fábrica.
pub fn validate_user_curve(
    points: &[CurvePoint],
    factory: &[&[CurvePoint]],
) -> Result<[CurvePoint; FAN_POINTS], ControlError> {
    if !(2..=FAN_POINTS).contains(&points.len()) {
        return Err(invalid(format!("la curva necesita entre 2 y {FAN_POINTS} puntos")));
    }
    if factory.is_empty() {
        return Err(invalid("no hay curva de fábrica con la que comparar"));
    }
    for p in points {
        if p.temp > MAX_POINT_TEMP {
            return Err(invalid(format!("{} °C supera el máximo de {MAX_POINT_TEMP} °C", p.temp)));
        }
        if p.percent > 100 {
            return Err(invalid(format!("{} % supera el 100 %", p.percent)));
        }
        if p.temp >= FULL_SPEED_TEMP && p.percent < 100 {
            return Err(invalid(format!(
                "a {} °C el ventilador debe ir al 100 % (desde {FULL_SPEED_TEMP} °C siempre 100 %)",
                p.temp
            )));
        }
    }
    for w in points.windows(2) {
        if w[1].temp <= w[0].temp {
            return Err(invalid(format!(
                "las temperaturas deben crecer ({} °C después de {} °C)",
                w[1].temp, w[0].temp
            )));
        }
        if w[1].percent < w[0].percent {
            return Err(invalid(format!(
                "el porcentaje no puede bajar ({} % a {} °C después de {} %)",
                w[1].percent, w[1].temp, w[0].percent
            )));
        }
    }
    let last = *points.last().unwrap();
    if last.percent != 100 || last.temp > FULL_SPEED_TEMP {
        return Err(invalid(format!(
            "la curva debe llegar al 100 % a {FULL_SPEED_TEMP} °C o antes"
        )));
    }

    for f in factory {
        check_factory(f)?;
        if points[0].temp > f[0].temp {
            return Err(invalid(format!(
                "el primer punto ({} °C) no puede empezar después del de fábrica ({} °C)",
                points[0].temp, f[0].temp
            )));
        }
        // Las dos curvas son lineales a trozos: basta comparar en la unión de
        // sus temperaturas.
        let temps = points.iter().map(|p| p.temp).chain(f.iter().map(|p| p.temp));
        for t in temps {
            let (user, min) = (curve_at(points, t), curve_at(f, t));
            if user + 0.001 < min {
                return Err(invalid(format!(
                    "a {t} °C la curva da {user:.0} % y el mínimo de fábrica es {min:.0} %"
                )));
            }
        }
    }

    // Rellenar hasta 8 con puntos al 100 % justo después del último: mismo
    // efecto y temperaturas estrictamente crecientes.
    let mut out = [last; FAN_POINTS];
    out[..points.len()].copy_from_slice(points);
    for (i, slot) in out.iter_mut().enumerate().skip(points.len()) {
        slot.temp = last.temp + (i + 1 - points.len()) as u8;
    }
    Ok(out)
}

/// Acceso al hwmon `asus_custom_fan_curve`.
pub struct FanCurves {
    dir: PathBuf,
}

impl FanCurves {
    pub fn find(sysfs: &Sysfs) -> Option<Self> {
        sysfs
            .list(HWMON)
            .into_iter()
            .find(|p| read_trim(&p.join("name")).as_deref() == Some(CURVE_HWMON_NAME))
            .map(|dir| Self { dir })
    }

    /// Ventiladores con curva disponible.
    pub fn fans(&self) -> Vec<FanId> {
        FanId::ALL
            .into_iter()
            .filter(|f| self.file(*f, "enable").exists())
            .collect()
    }

    fn file(&self, fan: FanId, suffix: &str) -> PathBuf {
        self.dir.join(format!("pwm{}_{suffix}", fan.pwm_index()))
    }

    fn point_file(&self, fan: FanId, n: usize, kind: &str) -> PathBuf {
        self.file(fan, &format!("auto_point{}_{kind}", n + 1))
    }

    /// Curva en la copia del kernel, en porcentaje. Solo es exacta para curvas
    /// de fábrica (tras `enable=3`); una curva escrita por nosotros puede leerse
    /// 1 % por encima por el redondeo.
    pub fn read(&self, fan: FanId) -> Result<Vec<CurvePoint>, ControlError> {
        (0..FAN_POINTS)
            .map(|n| {
                let temp = read_parse_at::<u8>(&self.point_file(fan, n, "temp"));
                let pwm = read_parse_at::<u8>(&self.point_file(fan, n, "pwm"));
                match (temp, pwm) {
                    (Some(temp), Some(pwm)) => Ok(CurvePoint { temp, percent: pwm_to_percent(pwm) }),
                    _ => Err(ControlError::Io(format!("no se pudo leer el punto {} de {}", n + 1, fan.label()))),
                }
            })
            .collect()
    }

    pub fn enable_state(&self, fan: FanId) -> Option<u8> {
        read_parse_at(&self.file(fan, "enable"))
    }

    fn write_enable(&self, fan: FanId, value: u8) -> Result<(), ControlError> {
        std::fs::write(self.file(fan, "enable"), value.to_string())
            .map_err(|e| ControlError::Io(format!("pwm{}_enable={value}: {e}", fan.pwm_index())))
    }

    /// Recarga en la copia del kernel la curva de fábrica del modo actual
    /// (`enable=3`) y la devuelve.
    pub fn reload_factory(&self, fan: FanId) -> Result<Vec<CurvePoint>, ControlError> {
        self.write_enable(fan, 3)?;
        let points = self.read(fan)?;
        check_factory(&points)?;
        Ok(points)
    }

    /// Escribe una curva ya validada y la activa (`enable=1`). Si algo falla,
    /// vuelve a la curva de fábrica.
    pub fn apply(&self, fan: FanId, points: &[CurvePoint; FAN_POINTS]) -> Result<(), ControlError> {
        let result = (|| {
            for (n, p) in points.iter().enumerate() {
                std::fs::write(self.point_file(fan, n, "temp"), p.temp.to_string())
                    .and_then(|_| std::fs::write(self.point_file(fan, n, "pwm"), percent_to_pwm(p.percent).to_string()))
                    .map_err(|e| ControlError::Io(format!("punto {} de {}: {e}", n + 1, fan.label())))?;
            }
            self.write_enable(fan, 1)
        })();
        if result.is_err() {
            let _ = self.write_enable(fan, 2);
        }
        result
    }

    /// Vuelve a la curva del firmware en todos los ventiladores (`enable=2`).
    /// Intenta todos aunque alguno falle.
    pub fn restore_factory(&self) -> Result<(), ControlError> {
        let mut first_err = None;
        for fan in self.fans() {
            if let Err(e) = self.write_enable(fan, 2) {
                first_err.get_or_insert(e);
            }
        }
        first_err.map_or(Ok(()), Err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pts(v: &[(u8, u8)]) -> Vec<CurvePoint> {
        v.iter().map(|&(temp, percent)| CurvePoint { temp, percent }).collect()
    }

    /// Curva de fábrica real de la CPU en balanced (TUF F16), en porcentaje.
    fn balanced_cpu() -> Vec<CurvePoint> {
        let raw = [(52, 2), (55, 30), (58, 71), (61, 94), (64, 119), (66, 137), (68, 173), (97, 255)];
        raw.iter().map(|&(t, p)| CurvePoint { temp: t, percent: pwm_to_percent(p) }).collect()
    }

    #[test]
    fn rounding_never_loses_percent() {
        for p in 0..=100u8 {
            let v = percent_to_pwm(p);
            assert_eq!(firmware_percent(v), p, "escribir {p} %");
            // Lo que el kernel guardaría desde el firmware y cómo lo recuperamos.
            let stored = (u32::from(p) * 255 / 100) as u8;
            assert_eq!(pwm_to_percent(stored), p, "recuperar {p} %");
        }
        assert_eq!(balanced_cpu()[1].percent, 12);
    }

    #[test]
    fn accepts_faster_curve_and_pads() {
        let f = balanced_cpu();
        let user = pts(&[(50, 15), (60, 40), (70, 75), (80, 90), (88, 100)]);
        let out = validate_user_curve(&user, &[&f]).unwrap();
        assert_eq!(out[4], CurvePoint { temp: 88, percent: 100 });
        assert_eq!(out[5].temp, 89);
        assert_eq!(out[7], CurvePoint { temp: 91, percent: 100 });
        assert!(out.windows(2).all(|w| w[1].temp > w[0].temp));
    }

    #[test]
    fn rejects_below_factory_between_points() {
        let f = balanced_cpu();
        // En sus propios puntos supera a fábrica, pero a 68 °C (fábrica 68 %) da 64,8 %.
        let user = pts(&[(50, 12), (65, 60), (90, 100)]);
        let e = validate_user_curve(&user, &[&f]).unwrap_err();
        assert!(e.to_string().contains("68 °C"), "{e}");
    }

    #[test]
    fn rejects_bad_shapes() {
        let f = balanced_cpu();
        let cases: &[&[(u8, u8)]] = &[
            &[(60, 100)],                                  // un punto
            &[(50, 20), (50, 50), (85, 100)],              // temperatura repetida
            &[(50, 20), (40, 50), (85, 100)],              // temperatura que baja
            &[(50, 50), (60, 40), (85, 100)],              // porcentaje que baja
            &[(50, 20), (91, 99), (95, 100)],              // menos de 100 % sobre 90 °C
            &[(50, 20), (85, 95)],                         // no llega al 100 %
            &[(50, 20), (95, 100)],                        // llega tarde
            &[(55, 30), (85, 100)],                        // empieza después que fábrica
            &[(50, 20), (85, 101)],                        // más de 100 %
            &[(50, 20), (80, 100), (101, 100)],            // temperatura imposible
        ];
        for c in cases {
            assert!(validate_user_curve(&pts(c), &[&f]).is_err(), "{c:?}");
        }
        assert!(validate_user_curve(&pts(&[(40, 50), (80, 100)]), &[]).is_err());
    }

    #[test]
    fn checks_every_fan() {
        let cpu = balanced_cpu();
        let mut gpu = cpu.clone();
        gpu[2].percent = 35; // la GPU pide más que la CPU a 58 °C
        let user = pts(&[(50, 15), (58, 30), (70, 80), (85, 100)]);
        assert!(validate_user_curve(&user, &[&cpu]).is_ok());
        assert!(validate_user_curve(&user, &[&cpu, &gpu]).is_err());
    }

    #[test]
    fn interpolation() {
        let c = pts(&[(50, 10), (60, 30)]);
        assert_eq!(curve_at(&c, 40), 10.0);
        assert_eq!(curve_at(&c, 55), 20.0);
        assert_eq!(curve_at(&c, 70), 30.0);
    }
}
