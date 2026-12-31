// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! EQ de 3 bandas + HPF/LPF por pista (biquads RBJ, Direct Form I).
//! Coeficientes recalculados solo cuando cambian los parámetros.
//! El audio thread no reserva memoria: todo es aritmética sobre arrays fijos.
use lanzadera_core::eq_pro::{design, Band, Coeffs, Place, ProEq, Shape, BANDS, SECTIONS};
use lanzadera_core::MAX_TRACKS;
use std::sync::atomic::{AtomicU32, Ordering};

#[derive(Clone, Copy, Default)]
pub struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    x1: f32,
    x2: f32,
    y1: f32,
    y2: f32,
}

impl Biquad {
    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.b1 * self.x1 + self.b2 * self.x2
            - self.a1 * self.y1
            - self.a2 * self.y2;
        self.x2 = self.x1;
        self.x1 = x;
        self.y2 = self.y1;
        self.y1 = y;
        y
    }
    fn norm(&mut self, b0: f32, b1: f32, b2: f32, a0: f32, a1: f32, a2: f32) {
        let inv = 1.0 / a0;
        self.b0 = b0 * inv;
        self.b1 = b1 * inv;
        self.b2 = b2 * inv;
        self.a1 = a1 * inv;
        self.a2 = a2 * inv;
    }
    pub fn peaking(&mut self, sr: f32, f0: f32, q: f32, gain_db: f32) {
        let a = 10.0f32.powf(gain_db / 40.0);
        let w = 2.0 * std::f32::consts::PI * (f0 / sr).clamp(1e-5, 0.45);
        let (s, c) = w.sin_cos();
        let al = s / (2.0 * q);
        self.norm(
            1.0 + al * a,
            -2.0 * c,
            1.0 - al * a,
            1.0 + al / a,
            -2.0 * c,
            1.0 - al / a,
        );
    }
    pub fn highpass(&mut self, sr: f32, f0: f32, q: f32) {
        let w = 2.0 * std::f32::consts::PI * (f0 / sr).clamp(1e-5, 0.45);
        let (s, c) = w.sin_cos();
        let al = s / (2.0 * q);
        self.norm(
            (1.0 + c) * 0.5,
            -(1.0 + c),
            (1.0 + c) * 0.5,
            1.0 + al,
            -2.0 * c,
            1.0 - al,
        );
    }
    pub fn lowpass(&mut self, sr: f32, f0: f32, q: f32) {
        let w = 2.0 * std::f32::consts::PI * (f0 / sr).clamp(1e-5, 0.45);
        let (s, c) = w.sin_cos();
        let al = s / (2.0 * q);
        self.norm(
            (1.0 - c) * 0.5,
            1.0 - c,
            (1.0 - c) * 0.5,
            1.0 + al,
            -2.0 * c,
            1.0 - al,
        );
    }
}

#[derive(Clone, Copy, PartialEq)]
pub struct EqParams {
    pub sr: f32,
    pub low: f32,
    pub mid: f32,
    pub high: f32,
    pub mid_f: f32,
    pub mid_q: f32,
    pub hpf_on: bool,
    pub lpf_on: bool,
    pub hpf_hz: f32,
    pub lpf_hz: f32,
}

/// Orden de bandas: 0 HPF · 1 low 120 Hz · 2 mid (freq/Q variables) · 3 high 6 kHz · 4 LPF.
pub struct TrackEq {
    ch: [[Biquad; 5]; 2],
    on: [bool; 5],
    cache: Option<EqParams>,
    /// En el heap y reservado al crear el motor, nunca en el hilo de audio.
    pro: Box<ProRt>,
}

/// Transpuesta directa II en doble precisión (estable en graves).
#[derive(Clone, Copy, Default)]
struct Sec {
    k: Coeffs,
    z: [f64; 2],
}

impl Sec {
    #[inline]
    fn run(&mut self, x: f64) -> f64 {
        let [b0, b1, b2, a1, a2] = self.k;
        let y = b0 * x + self.z[0];
        self.z = [b1 * x - a1 * y + self.z[1], b2 * x - a2 * y];
        // Corta denormales en las colas.
        for z in &mut self.z {
            if z.abs() < 1e-20 {
                *z = 0.0;
            }
        }
        y
    }
}

#[inline]
fn chain(secs: &mut [Sec], x: f64) -> f64 {
    secs.iter_mut().fold(x, |y, s| s.run(y))
}

/// Ganancia dinámica actual (dB, bits de f32) de la pista que se está mirando.
static LIVE: [AtomicU32; BANDS] = [const { AtomicU32::new(0) }; BANDS];

pub fn live_offset(band: usize) -> f32 {
    f32::from_bits(LIVE[band].load(Ordering::Relaxed))
}

/// Muestras entre recálculos de coeficientes de una banda dinámica.
const CONTROL: u32 = 32;

#[derive(Clone, Copy, Default)]
struct Dyn {
    on: bool,
    band: Band,
    sr: f32,
    det: [Sec; 2],
    env: f64,
    /// Nivel medio lento, referencia del umbral automático.
    slow: f64,
    atk: f64,
    rel: f64,
    slow_c: f64,
    offset: f64,
    count: u32,
}

impl Dyn {
    fn setup(&mut self, b: &Band, sr: f32, on: bool) {
        if !on {
            *self = Dyn::default();
            return;
        }
        (self.on, self.band, self.sr) = (true, *b, sr);
        // El detector escucha solo la zona que toca la banda.
        let (shape, q) = match b.shape {
            Shape::LowShelf => (Shape::HighCut, 0.707),
            Shape::HighShelf => (Shape::LowCut, 1.0),
            _ => (Shape::BandPass, b.q),
        };
        let mut k = [[0.0; 5]; SECTIONS];
        design(&Band { shape, q, order: 1, ..*b }, sr, &mut k);
        for d in &mut self.det {
            d.k = k[0];
        }
        let coef = |ms: f64| (-1000.0 / (ms * sr as f64)).exp();
        self.atk = coef(0.5 * 400f64.powf(b.attack as f64));
        self.rel = coef(20.0 * 50f64.powf(b.release as f64));
        self.slow_c = coef(1500.0);
    }

    fn current(&self) -> Band {
        Band { gain: (self.band.gain + self.offset as f32).clamp(-30.0, 30.0), ..self.band }
    }

    /// Alimenta el detector; devuelve coeficientes nuevos cuando cambia la ganancia.
    #[inline]
    fn tick(&mut self, l: f64, r: f64) -> Option<Coeffs> {
        let x = self.det[0].run(l).abs().max(self.det[1].run(r).abs());
        let c = if x > self.env { self.atk } else { self.rel };
        self.env = x + c * (self.env - x);
        self.slow = self.env + self.slow_c * (self.slow - self.env);
        self.count += 1;
        if self.count < CONTROL {
            return None;
        }
        self.count = 0;
        let db = |v: f64| 20.0 * v.max(1e-9).log10();
        let level = db(self.env);
        let thr = if self.band.auto_thr { db(self.slow) } else { self.band.threshold as f64 };
        // Codo suave: empieza 3 dB bajo el umbral y llega al Range 9 dB por encima.
        let t = if level < -80.0 { 0.0 } else { ((level - thr + 3.0) / 12.0).clamp(0.0, 1.0) };
        let target = self.band.range as f64 * t * t * (3.0 - 2.0 * t);
        if (target - self.offset).abs() < 0.05 {
            return None;
        }
        self.offset = target;
        let mut k = [[0.0; 5]; SECTIONS];
        design(&self.current(), self.sr, &mut k);
        Some(k[0])
    }
}

struct ProRt {
    /// Solo las pistas lo tienen (no el bus Groove).
    lin: Option<Box<crate::linear_eq::Linear>>,
    dy: [Dyn; BANDS],
    ch: [[[Sec; SECTIONS]; BANDS]; 2],
    place: [Place; BANDS],
    len: [u8; BANDS],
    gain: f32,
    cache: Option<(ProEq, f32)>,
}

impl TrackEq {
    pub fn new() -> Self {
        TrackEq {
            ch: [[Biquad::default(); 5]; 2],
            on: [false; 5],
            cache: None,
            pro: Box::new(ProRt {
                lin: None,
                dy: [Dyn::default(); BANDS],
                ch: [[[Sec::default(); SECTIONS]; BANDS]; 2],
                place: [Place::Stereo; BANDS],
                len: [0; BANDS],
                gain: 1.0,
                cache: None,
            }),
        }
    }

    pub fn update_pro(&mut self, eq: &ProEq, sr: f32) {
        let pro = &mut *self.pro;
        if pro.cache == Some((*eq, sr)) {
            return;
        }
        pro.cache = Some((*eq, sr));
        let linear = eq.phase > 0 && pro.lin.is_some();
        if let Some(lin) = &mut pro.lin {
            lin.set_mode(eq.phase);
            if linear && !lin.request(eq, sr) {
                pro.cache = None;
            }
        }
        // En fase lineal la ganancia de salida va dentro del kernel.
        pro.gain = if eq.on && !linear { 10f32.powf(eq.output_db / 20.0) } else { 1.0 };
        for (i, b) in eq.bands.iter().enumerate() {
            let mut sec = [[0.0; 5]; SECTIONS];
            let live = eq.on && b.used && b.on;
            pro.dy[i].setup(b, sr, live && b.is_dynamic());
            // Una banda dinámica conserva su ganancia actual al editarla.
            let shown = if pro.dy[i].on { pro.dy[i].current() } else { *b };
            let n = if live && (!linear || pro.dy[i].on) { design(&shown, sr, &mut sec) } else { 0 };
            for c in 0..2 {
                for k in 0..SECTIONS {
                    let q = &mut pro.ch[c][i][k];
                    if k >= n {
                        *q = Sec::default();
                        continue;
                    }
                    // Al cambiar de colocación el estado anterior no sirve.
                    if pro.place[i] != b.place {
                        q.z = [0.0; 2];
                    }
                    q.k = sec[k];
                }
            }
            pro.len[i] = n as u8;
            pro.place[i] = b.place;
        }
    }

    pub fn latency(&self) -> usize {
        self.pro.lin.as_ref().map_or(0, |l| l.latency())
    }

    /// Publica la ganancia dinámica para la curva en vivo (sin bloqueos).
    pub fn publish_dyn(&self) {
        for (slot, d) in LIVE.iter().zip(&self.pro.dy) {
            slot.store((d.offset as f32).to_bits(), Ordering::Relaxed);
        }
    }

    /// EQ Avanzado: necesita el par estéreo para Mid/Side.
    #[inline]
    pub fn process_pro(&mut self, l: f32, r: f32, key: impl Fn(usize) -> (f32, f32)) -> (f32, f32) {
        let pro = &mut *self.pro;
        let (l, r) = match &mut pro.lin {
            Some(lin) if lin.latency() > 0 => lin.process(l, r),
            _ => (l, r),
        };
        let (mut l, mut r) = (l as f64, r as f64);
        let [c0, c1] = &mut pro.ch;
        for i in 0..BANDS {
            let n = pro.len[i] as usize;
            if n == 0 {
                continue;
            }
            let (a, b) = (&mut c0[i][..n], &mut c1[i][..n]);
            let d = &mut pro.dy[i];
            if d.on {
                let (kl, kr) = match d.band.key {
                    0 => (l, r),
                    n => {
                        let (a, b) = key(n as usize - 1);
                        (a as f64, b as f64)
                    }
                };
                let (m, s) = ((kl + kr) * 0.5, (kl - kr) * 0.5);
                let (x, y) = match pro.place[i] {
                    Place::Stereo => (kl, kr),
                    Place::Left => (kl, kl),
                    Place::Right => (kr, kr),
                    Place::Mid => (m, m),
                    Place::Side => (s, s),
                };
                if let Some(k) = d.tick(x, y) {
                    a[0].k = k;
                    b[0].k = k;
                }
            }
            match pro.place[i] {
                Place::Stereo => (l, r) = (chain(a, l), chain(b, r)),
                Place::Left => l = chain(a, l),
                Place::Right => r = chain(b, r),
                Place::Mid => {
                    let (m, s) = ((l + r) * 0.5, (l - r) * 0.5);
                    let m = chain(a, m);
                    (l, r) = (m + s, m - s);
                }
                Place::Side => {
                    let (m, s) = ((l + r) * 0.5, (l - r) * 0.5);
                    let s = chain(b, s);
                    (l, r) = (m + s, m - s);
                }
            }
        }
        (l as f32 * pro.gain, r as f32 * pro.gain)
    }

    pub fn update(&mut self, p: EqParams) {
        if self.cache == Some(p) {
            return;
        }
        self.cache = Some(p);
        self.on = [
            p.hpf_on,
            p.low.abs() > 0.01,
            p.mid.abs() > 0.01,
            p.high.abs() > 0.01,
            p.lpf_on,
        ];
        let mid_f = p.mid_f.clamp(80.0, 12000.0);
        let mid_q = p.mid_q.clamp(0.15, 8.0);
        for c in 0..2 {
            self.ch[c][0].highpass(p.sr, p.hpf_hz.clamp(20.0, 2000.0), 0.707);
            self.ch[c][1].peaking(p.sr, 120.0, 0.7, p.low.clamp(-15.0, 15.0));
            self.ch[c][2].peaking(p.sr, mid_f, mid_q, p.mid.clamp(-15.0, 15.0));
            self.ch[c][3].peaking(p.sr, 6000.0, 0.7, p.high.clamp(-15.0, 15.0));
            self.ch[c][4].lowpass(p.sr, p.lpf_hz.clamp(200.0, 20000.0), 0.707);
        }
    }

    #[inline]
    pub fn process(&mut self, c: usize, x: f32) -> f32 {
        let mut y = x;
        for i in 0..5 {
            if self.on[i] {
                y = self.ch[c][i].process(y);
            }
        }
        y
    }
}

pub struct EqBank {
    pub bands: [TrackEq; MAX_TRACKS],
}
impl EqBank {
    pub fn new() -> Self {
        let mut bands: [TrackEq; MAX_TRACKS] = std::array::from_fn(|_| TrackEq::new());
        for (eq, lin) in bands.iter_mut().zip(crate::linear_eq::spawn(MAX_TRACKS)) {
            eq.pro.lin = Some(lin);
        }
        EqBank { bands }
    }
}

#[cfg(test)]
mod pro_tests {
    use super::*;

    fn level(amp: f32, range: f32) -> f32 {
        let mut eq = ProEq::default();
        eq.bands[0] = Band { used: true, range, auto_thr: false, threshold: -24.0, ..Band::default() };
        let mut t = TrackEq::new();
        t.update_pro(&eq, 48000.0);
        (0..48000).fold(0.0, |peak, i| {
            let x = amp * (std::f32::consts::TAU * 1000.0 * i as f32 / 48000.0).sin();
            let (y, _) = t.process_pro(x, x, |_| (0.0, 0.0));
            if i > 40000 { y.abs().max(peak) } else { peak }
        })
    }

    #[test]
    fn la_dinamica_solo_actua_sobre_el_umbral() {
        let loud = 20.0 * (level(0.5, -12.0) / 0.5).log10();
        let quiet = 20.0 * (level(0.01, -12.0) / 0.01).log10();
        assert!((loud + 12.0).abs() < 1.0, "fuerte: {loud}");
        assert!(quiet.abs() < 0.1, "suave: {quiet}");
    }
}
