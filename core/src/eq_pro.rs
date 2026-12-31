// SPDX-License-Identifier: AGPL-3.0-or-later
//! EQ Avanzado: hasta 24 bandas. La matemática vive aquí para que el motor
//! y la curva dibujada usen exactamente los mismos coeficientes.
use serde::{Deserialize, Serialize};

pub const BANDS: usize = 24;
pub const SECTIONS: usize = 16;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Shape { #[default] Bell, LowShelf, HighShelf, LowCut, HighCut, Notch, BandPass, AllPass, Tilt }

impl Shape {
    pub const ALL: [Shape; 9] = [Shape::Bell, Shape::LowShelf, Shape::HighShelf, Shape::LowCut,
        Shape::HighCut, Shape::Notch, Shape::BandPass, Shape::AllPass, Shape::Tilt];
    pub fn is_cut(self) -> bool { matches!(self, Shape::LowCut | Shape::HighCut) }
    pub fn has_gain(self) -> bool { matches!(self, Shape::Bell | Shape::LowShelf | Shape::HighShelf | Shape::Tilt) }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Place { #[default] Stereo, Left, Right, Mid, Side }

impl Place {
    pub const ALL: [Place; 5] = [Place::Stereo, Place::Left, Place::Right, Place::Mid, Place::Side];
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Band {
    pub used: bool,
    pub on: bool,
    pub shape: Shape,
    pub freq: f32,
    pub gain: f32,
    pub q: f32,
    /// Pendiente de los cortes en pasos de 12 dB/oct (1..=16; 16 = 192 dB/oct, casi brickwall).
    pub order: u8,
    pub place: Place,
    /// Dinámica (Bell y shelves): negativo comprime, positivo expande. 0 = apagada.
    pub range: f32,
    pub auto_thr: bool,
    pub threshold: f32,
    /// 0..1
    pub attack: f32,
    pub release: f32,
    /// Detector: 0 = la propia pista; n = pista n (sidechain).
    pub key: u8,
}

impl Band {
    pub const DEFAULT: Band = Band { used: false, on: true, shape: Shape::Bell, freq: 1000.0, gain: 0.0,
        q: 1.0, order: 1, place: Place::Stereo, range: 0.0, auto_thr: true, threshold: -24.0,
        attack: 0.5, release: 0.5, key: 0 };
    pub fn is_dynamic(&self) -> bool { self.shape.has_gain() && self.range.abs() > 0.05 }
}
impl Default for Band {
    fn default() -> Self { Band::DEFAULT }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProEq { /// 0 = latencia cero; 1..3 = fase lineal.
    pub phase: u8, pub on: bool, pub output_db: f32, pub bands: [Band; BANDS] }
impl Default for ProEq {
    fn default() -> Self { ProEq { phase: 0, on: true, output_db: 0.0, bands: [Band::default(); BANDS] } }
}

/// [b0, b1, b2, a1, a2] normalizados.
pub type Coeffs = [f64; 5];

/// Diseño «matched» (Vicanek): polos por invarianza al impulso y ceros que
/// igualan la magnitud analógica en DC, en la frecuencia central y en Nyquist.
/// `None` si el polo analógico queda por encima de Nyquist.
fn matched(shape: Shape, w0: f64, a: f64, q: f64) -> Option<Coeffs> {
    let ra = a.sqrt();
    // Prototipo analógico: numerador y denominador en potencias de s/w0.
    let (num, den) = match shape {
        Shape::Bell => ([1.0, a / q, 1.0], [1.0, 1.0 / (a * q), 1.0]),
        Shape::LowShelf => ([a, a * ra / q, a * a], [a, ra / q, 1.0]),
        Shape::HighShelf => ([a * a, a * ra / q, a], [1.0, ra / q, a]),
        Shape::LowCut => ([1.0, 0.0, 0.0], [1.0, 1.0 / q, 1.0]),
        Shape::HighCut => ([0.0, 0.0, 1.0], [1.0, 1.0 / q, 1.0]),
        Shape::BandPass => ([0.0, 1.0 / q, 0.0], [1.0, 1.0 / q, 1.0]),
        Shape::Notch | Shape::AllPass | Shape::Tilt => return None,
    };
    let wp = w0 * (den[2] / den[0]).sqrt();
    if wp >= std::f64::consts::PI * 0.98 {
        return None;
    }
    let damp = den[1] / (2.0 * (den[0] * den[2]).sqrt());
    let decay = (-damp * wp).exp();
    let a1 = if damp <= 1.0 {
        -2.0 * decay * ((1.0 - damp * damp).sqrt() * wp).cos()
    } else {
        -2.0 * decay * ((damp * damp - 1.0).sqrt() * wp).cosh()
    };
    let a2 = decay * decay;
    let analog = |w: f64| {
        let x = w / w0;
        let mag = |p: [f64; 3]| (p[2] - p[0] * x * x).powi(2) + (p[1] * x).powi(2);
        mag(num) / mag(den)
    };
    let big_a = [(1.0 + a1 + a2).powi(2), (1.0 - a1 + a2).powi(2), -4.0 * a2];
    let wm = w0.min(std::f64::consts::PI * 0.9);
    let p1 = (wm / 2.0).sin().powi(2);
    let p0 = 1.0 - p1;
    let p2 = 4.0 * p0 * p1;
    let b0s = big_a[0] * analog(0.0);
    let b1s = big_a[1] * analog(std::f64::consts::PI);
    let am = big_a[0] * p0 + big_a[1] * p1 + big_a[2] * p2;
    let b2s = (analog(wm) * am - b0s * p0 - b1s * p1) / p2;
    let w = 0.5 * (b0s.sqrt() + b1s.sqrt());
    let b0 = 0.5 * (w + (w * w + b2s).max(0.0).sqrt());
    let b1 = 0.5 * (b0s.sqrt() - b1s.sqrt());
    let b2 = -b2s / (4.0 * b0);
    Some([b0, b1, b2, a1, a2])
}

/// Secciones biquad (RBJ) de una banda; devuelve cuántas se usan.
pub fn design(b: &Band, sr: f32, out: &mut [Coeffs; SECTIONS]) -> usize {
    let w = std::f64::consts::TAU * (b.freq as f64 / sr.max(8000.0) as f64).clamp(1e-5, 0.49);
    let (s, c) = w.sin_cos();
    // Tilt = shelf agudo con el doble de ganancia, bajado en -gain.
    let tilt = b.shape == Shape::Tilt;
    let shape = if tilt { Shape::HighShelf } else { b.shape };
    let a = 10f64.powf(b.gain as f64 / if tilt { 20.0 } else { 40.0 });
    let trim = if tilt { 1.0 / a } else { 1.0 };
    let n = if b.shape.is_cut() { (b.order as usize).clamp(1, SECTIONS) } else { 1 };
    for (k, slot) in out.iter_mut().enumerate().take(n) {
        let mut q = (b.q as f64).clamp(0.025, 40.0);
        if b.shape.is_cut() {
            // Butterworth; el Q del usuario (1 = plano) afecta a la sección más resonante.
            let bw = 0.5 / (std::f64::consts::PI * (2 * k + 1) as f64 / (4 * n) as f64).sin();
            q = if k == 0 { bw * q } else { bw };
        }
        if let Some([b0, b1, b2, a1, a2]) = matched(shape, w, a, q) {
            *slot = [b0 * trim, b1 * trim, b2 * trim, a1, a2];
            continue;
        }
        // Notch, All Pass y polos sobre Nyquist: RBJ.
        let al = s / (2.0 * q);
        let sh = 2.0 * a.sqrt() * al;
        let (b0, b1, b2, a0, a1, a2) = match shape {
            Shape::Tilt => unreachable!(),
            Shape::Bell => (1.0 + al * a, -2.0 * c, 1.0 - al * a, 1.0 + al / a, -2.0 * c, 1.0 - al / a),
            Shape::LowShelf => (
                a * ((a + 1.0) - (a - 1.0) * c + sh), 2.0 * a * ((a - 1.0) - (a + 1.0) * c),
                a * ((a + 1.0) - (a - 1.0) * c - sh), (a + 1.0) + (a - 1.0) * c + sh,
                -2.0 * ((a - 1.0) + (a + 1.0) * c), (a + 1.0) + (a - 1.0) * c - sh),
            Shape::HighShelf => (
                a * ((a + 1.0) + (a - 1.0) * c + sh), -2.0 * a * ((a - 1.0) + (a + 1.0) * c),
                a * ((a + 1.0) + (a - 1.0) * c - sh), (a + 1.0) - (a - 1.0) * c + sh,
                2.0 * ((a - 1.0) - (a + 1.0) * c), (a + 1.0) - (a - 1.0) * c - sh),
            Shape::LowCut => ((1.0 + c) / 2.0, -(1.0 + c), (1.0 + c) / 2.0, 1.0 + al, -2.0 * c, 1.0 - al),
            Shape::HighCut => ((1.0 - c) / 2.0, 1.0 - c, (1.0 - c) / 2.0, 1.0 + al, -2.0 * c, 1.0 - al),
            Shape::Notch => (1.0, -2.0 * c, 1.0, 1.0 + al, -2.0 * c, 1.0 - al),
            Shape::BandPass => (al, 0.0, -al, 1.0 + al, -2.0 * c, 1.0 - al),
            Shape::AllPass => (1.0 - al, -2.0 * c, 1.0 + al, 1.0 + al, -2.0 * c, 1.0 - al),
        };
        *slot = [b0 * trim / a0, b1 * trim / a0, b2 * trim / a0, a1 / a0, a2 / a0];
    }
    n
}

/// Magnitud en dB de una banda a la frecuencia `f`.
pub fn response_db(b: &Band, sr: f32, f: f32) -> f32 {
    let mut sec = [[0.0; 5]; SECTIONS];
    let n = design(b, sr, &mut sec);
    let w = std::f64::consts::TAU * f as f64 / sr as f64;
    (20.0 * magnitude(&sec[..n], w).max(1e-6).log10()) as f32
}

/// Magnitud lineal de una cascada a `w` rad/muestra.
pub fn magnitude(sec: &[Coeffs], w: f64) -> f64 {
    let (s1, c1) = w.sin_cos();
    let (s2, c2) = (2.0 * w).sin_cos();
    sec.iter().map(|&[b0, b1, b2, a1, a2]| {
        (b0 + b1 * c1 + b2 * c2).hypot(b1 * s1 + b2 * s2) / (1.0 + a1 * c1 + a2 * c2).hypot(a1 * s1 + a2 * s2)
    }).product()
}

/// Aproxima la curva `(Hz, dB)` con hasta `max` campanas (búsqueda voraz).
pub fn fit(target: &[(f32, f32)], sr: f32, max: usize) -> Vec<Band> {
    let mut rest = target.to_vec();
    let mut out = Vec::new();
    while out.len() < max {
        let Some(&(freq, db)) = rest.iter().max_by(|a, b| a.1.abs().total_cmp(&b.1.abs())) else { break };
        if db.abs() < 1.0 {
            break;
        }
        // El ancho (Q) que menos error deja.
        let error = |b: &Band| rest.iter().map(|&(f, d)| (d - response_db(b, sr, f)).powi(2)).sum::<f32>();
        let best = [0.3, 0.6, 1.0, 1.8, 3.0, 6.0]
            .map(|q| Band { used: true, freq, gain: db.clamp(-18.0, 18.0), q, ..Band::DEFAULT })
            .into_iter()
            .min_by(|a, b| error(a).total_cmp(&error(b)))
            .unwrap();
        for p in &mut rest {
            p.1 -= response_db(&best, sr, p.0);
        }
        out.push(best);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn campana_y_corte_responden_como_se_espera() {
        let bell = Band { used: true, gain: 6.0, ..Band::default() };
        assert!((response_db(&bell, 48000.0, 1000.0) - 6.0).abs() < 0.1);
        let cut = Band { used: true, shape: Shape::LowCut, order: 4, ..Band::default() };
        assert!((response_db(&cut, 48000.0, 1000.0) + 3.0).abs() < 0.2);
        assert!(response_db(&cut, 48000.0, 250.0) < -90.0);
    }
    #[test]
    fn campana_aguda_sigue_a_la_analogica() {
        let b = Band { used: true, freq: 10000.0, gain: 12.0, ..Band::default() };
        let a = 10f64.powf(12.0 / 40.0);
        for f in [5000.0f64, 10000.0, 15000.0, 20000.0] {
            let x = f / 10000.0;
            let re = (1.0 - x * x).powi(2);
            let ideal = 10.0 * ((re + (a * x).powi(2)) / (re + (x / a).powi(2))).log10();
            let got = response_db(&b, 48000.0, f as f32) as f64;
            assert!((got - ideal).abs() < 1.0, "{f} Hz: {got} vs {ideal}");
        }
    }
    #[test]
    fn tilt_inclina_alrededor_de_la_frecuencia() {
        let b = Band { used: true, shape: Shape::Tilt, gain: 6.0, ..Band::default() };
        assert!((response_db(&b, 48000.0, 20.0) + 6.0).abs() < 0.3);
        assert!(response_db(&b, 48000.0, 1000.0).abs() < 0.3);
        assert!((response_db(&b, 48000.0, 20000.0) - 6.0).abs() < 0.5);
    }
    #[test]
    fn el_ajuste_reproduce_una_campana() {
        let b = Band { used: true, freq: 800.0, gain: 8.0, q: 1.0, ..Band::DEFAULT };
        let target: Vec<_> = (0..48).map(|i| 20.0 * 1000f32.powf(i as f32 / 47.0))
            .map(|f| (f, response_db(&b, 48000.0, f))).collect();
        let fitted = fit(&target, 48000.0, 8);
        for (f, d) in target {
            let got: f32 = fitted.iter().map(|b| response_db(b, 48000.0, f)).sum();
            assert!((got - d).abs() < 1.5, "{f}: {got} vs {d}");
        }
    }
    #[test]
    fn todos_los_extremos_son_estables() {
        for shape in Shape::ALL {
            for freq in [10.0, 1000.0, 20000.0] {
                for gain in [-30.0, 30.0] {
                    for q in [0.025, 40.0] {
                        let b = Band { used: true, shape, freq, gain, q, order: 16, ..Band::default() };
                        let mut sec = [[0.0; 5]; SECTIONS];
                        let n = design(&b, 44100.0, &mut sec);
                        for [b0, b1, b2, a1, a2] in &sec[..n] {
                            assert!(b0.is_finite() && b1.is_finite() && b2.is_finite());
                            assert!(a2.abs() < 1.0 && a1.abs() < 1.0 + a2, "{b:?}");
                        }
                    }
                }
            }
        }
    }
}
