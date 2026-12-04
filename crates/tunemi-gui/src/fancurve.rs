//! Editor de "Mi curva": 4 puntos que nunca dejan la curva por debajo de la
//! de fábrica. Usa la misma validación que el daemon.

use tunemi_core::fan::{curve_at, validate_user_curve, CurvePoint, FULL_SPEED_TEMP};

pub const N: usize = 4;
const TEMPS: [u8; N] = [50, 65, 75, 85];

/// Rango del eje de la gráfica (°C).
pub const AXIS_MIN: f64 = 40.0;
pub const AXIS_MAX: f64 = 95.0;

#[derive(Debug, Clone)]
pub struct Editor {
    temps: [u8; N],
    values: [u8; N],
    factory: Vec<Vec<CurvePoint>>,
}

impl Editor {
    /// `factory`: una curva por ventilador. `saved`: curva guardada del usuario.
    /// `None` si no hay curva de fábrica.
    pub fn new(factory: Vec<Vec<CurvePoint>>, saved: Option<&[CurvePoint]>) -> Option<Self> {
        let first = factory.iter().filter_map(|f| f.first()).map(|p| p.temp).min()?;
        let mut temps = TEMPS;
        temps[0] = temps[0].min(first);
        let mut ed = Self { temps, values: [100; N], factory };
        if !ed.is_valid(&ed.values) {
            // Ni el 100 % en todo pasa: curva de fábrica incoherente.
            return None;
        }
        match saved {
            Some(user) => {
                // Muestrear la curva guardada en nuestros puntos, redondeando arriba.
                let mut v = [0u8; N];
                for (i, t) in ed.temps.iter().enumerate() {
                    v[i] = curve_at(user, *t).ceil().min(100.0) as u8;
                }
                for i in 1..N {
                    v[i] = v[i].max(v[i - 1]);
                }
                if ed.is_valid(&v) {
                    ed.values = v;
                } else {
                    ed.lower_to_minimum();
                }
            }
            None => ed.lower_to_minimum(),
        }
        Some(ed)
    }

    pub fn temps(&self) -> [u8; N] {
        self.temps
    }

    pub fn values(&self) -> [u8; N] {
        self.values
    }

    pub fn factory(&self) -> &[Vec<CurvePoint>] {
        &self.factory
    }

    fn points_for(&self, values: &[u8; N]) -> Vec<CurvePoint> {
        let mut pts: Vec<CurvePoint> = self
            .temps
            .iter()
            .zip(values)
            .map(|(&temp, &percent)| CurvePoint { temp, percent })
            .collect();
        pts.push(CurvePoint { temp: FULL_SPEED_TEMP, percent: 100 });
        pts
    }

    /// Puntos que se envían al daemon: los 4 del editor y 100 % a 90 °C.
    pub fn points(&self) -> Vec<CurvePoint> {
        self.points_for(&self.values)
    }

    fn is_valid(&self, values: &[u8; N]) -> bool {
        let refs: Vec<&[CurvePoint]> = self.factory.iter().map(Vec::as_slice).collect();
        validate_user_curve(&self.points_for(values), &refs).is_ok()
    }

    /// Valor más bajo que puede tomar el punto `i` sin tocar los demás.
    pub fn min_for(&self, i: usize) -> u8 {
        let mut v = self.values;
        for x in 0..=self.values[i] {
            v[i] = x;
            if self.is_valid(&v) {
                return x;
            }
        }
        self.values[i]
    }

    /// Mueve el punto `i` a `value`. Subir arrastra hacia arriba los puntos
    /// siguientes; bajar se detiene en el mínimo permitido. Devuelve el valor final.
    pub fn set(&mut self, i: usize, value: u8) -> u8 {
        let value = value.min(100);
        if value >= self.values[i] {
            self.values[i] = value;
            for v in &mut self.values[i + 1..] {
                *v = (*v).max(value);
            }
        } else {
            self.values[i] = value.max(self.min_for(i));
        }
        debug_assert!(self.is_valid(&self.values));
        self.values[i]
    }

    /// La curva más baja permitida (pegada a la de fábrica).
    pub fn lower_to_minimum(&mut self) {
        self.values = [100; N];
        // Dos pasadas: al bajar los siguientes, los anteriores pueden bajar más.
        for _ in 0..2 {
            for i in 0..N {
                self.values[i] = self.min_for(i);
            }
        }
    }
}

/// Curva mínima (la mayor de fábrica entre ventiladores) en `temp`.
pub fn factory_envelope(factory: &[Vec<CurvePoint>], temp: u8) -> f32 {
    factory.iter().map(|f| curve_at(f, temp)).fold(0.0, f32::max)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tunemi_core::fan::pwm_to_percent;

    fn balanced() -> Vec<Vec<CurvePoint>> {
        let mk = |raw: [(u8, u8); 8]| raw.iter().map(|&(t, p)| CurvePoint { temp: t, percent: pwm_to_percent(p) }).collect();
        vec![
            mk([(52, 2), (55, 30), (58, 71), (61, 94), (64, 119), (66, 137), (68, 173), (97, 255)]),
            mk([(52, 2), (55, 30), (58, 63), (61, 91), (64, 122), (66, 150), (68, 178), (97, 255)]),
        ]
    }

    fn valid(ed: &Editor) -> bool {
        let refs: Vec<&[CurvePoint]> = ed.factory.iter().map(Vec::as_slice).collect();
        validate_user_curve(&ed.points(), &refs).is_ok()
    }

    #[test]
    fn minimum_curve_is_valid_and_hugs_factory() {
        let ed = Editor::new(balanced(), None).unwrap();
        assert!(valid(&ed));
        let v = ed.values();
        assert!(v.windows(2).all(|w| w[1] >= w[0]));
        // A 65 °C la fábrica de la GPU da ~53 %: el mínimo no puede estar muy por encima.
        assert!(v[1] >= 50 && v[1] <= 75, "{v:?}");
    }

    #[test]
    fn cannot_go_below_minimum() {
        let mut ed = Editor::new(balanced(), None).unwrap();
        let min = ed.values()[1];
        assert_eq!(ed.set(1, 0), min);
        assert!(valid(&ed));
    }

    #[test]
    fn raising_pushes_following_points() {
        let mut ed = Editor::new(balanced(), None).unwrap();
        assert_eq!(ed.set(0, 90), 90);
        assert!(ed.values().iter().all(|&v| v >= 90));
        assert!(valid(&ed));
        // Y se puede volver a bajar hasta el mínimo.
        ed.set(0, 0);
        assert!(valid(&ed));
    }

    #[test]
    fn loads_saved_curve() {
        let saved: Vec<CurvePoint> = [(45, 20), (58, 40), (68, 75), (80, 95), (88, 100)]
            .iter()
            .map(|&(temp, percent)| CurvePoint { temp, percent })
            .collect();
        let ed = Editor::new(balanced(), Some(&saved)).unwrap();
        assert!(valid(&ed));
        assert_eq!(ed.temps()[0], 50);
        assert!(ed.values()[0] >= 24); // 20 + 5·20/13
        // Una curva guardada inválida cae al mínimo sin romper nada.
        let bad = [CurvePoint { temp: 40, percent: 0 }, CurvePoint { temp: 90, percent: 100 }];
        assert!(valid(&Editor::new(balanced(), Some(&bad)).unwrap()));
    }

    #[test]
    fn first_point_follows_early_factory() {
        let mut f = balanced();
        for c in &mut f {
            c[0].temp = 45;
        }
        let ed = Editor::new(f, None).unwrap();
        assert_eq!(ed.temps()[0], 45);
        assert!(valid(&ed));
        assert!(Editor::new(Vec::new(), None).is_none());
    }
}
