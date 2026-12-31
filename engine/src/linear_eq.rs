// SPDX-License-Identifier: AGPL-3.0-or-later
//! Fase lineal del EQ Avanzado: FIR de fase cero retrasado N/2 y convolución
//! FFT particionada. El kernel se calcula en un hilo aparte.
//! Las bandas dinámicas no entran aquí (siguen como IIR).
use lanzadera_core::eq_pro::{design, magnitude, Coeffs, Place, ProEq, SECTIONS};
use std::sync::{Arc, Mutex, Weak};

const B: usize = 1024;
const F: usize = 2 * B;
const MAX_P: usize = 16;
type C = (f32, f32);

/// Longitud del FIR según el modo (1 Low, 2 Medium, 3 High).
fn length(phase: u8) -> usize { 2048usize << phase.clamp(1, 3) }
/// Latencia en muestras: 3072, 5120 o 9216.
pub fn latency_of(phase: u8) -> usize { if phase == 0 { 0 } else { B + length(phase) / 2 } }

fn twiddles(n: usize) -> Vec<C> {
    (0..n / 2).map(|i| {
        let a = -std::f64::consts::TAU * i as f64 / n as f64;
        (a.cos() as f32, a.sin() as f32)
    }).collect()
}

/// Radix-2 in situ; `inv` no normaliza.
fn fft(x: &mut [C], tw: &[C], inv: bool) {
    let n = x.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 { j ^= bit; bit >>= 1; }
        j |= bit;
        if i < j { x.swap(i, j); }
    }
    let mut len = 2;
    while len <= n {
        for start in (0..n).step_by(len) {
            for k in 0..len / 2 {
                let (wr, mut wi) = tw[k * n / len];
                if inv { wi = -wi; }
                let (a, b) = (x[start + k], x[start + k + len / 2]);
                let t = (b.0 * wr - b.1 * wi, b.0 * wi + b.1 * wr);
                x[start + k] = (a.0 + t.0, a.1 + t.1);
                x[start + k + len / 2] = (a.0 - t.0, a.1 - t.1);
            }
        }
        len *= 2;
    }
}

/// Matriz 2×2 (LL, LR, RL, RR) en particiones espectrales.
struct Kernel { phase: u8, parts: usize, h: [Vec<C>; 4], cross: bool }

fn build(eq: &ProEq, sr: f32) -> Box<Kernel> {
    let n = length(eq.phase);
    let bands: Vec<(Place, Vec<Coeffs>)> = eq.bands.iter()
        .filter(|b| eq.on && b.used && b.on && !b.is_dynamic())
        .map(|b| {
            let mut s = [[0.0; 5]; SECTIONS];
            let count = design(b, sr, &mut s);
            (b.place, s[..count].to_vec())
        }).collect();
    let gain = if eq.on { 10f64.powf(eq.output_db as f64 / 20.0) } else { 1.0 };
    let mut spec = [vec![(0.0f32, 0.0f32); n], vec![(0.0, 0.0); n], vec![(0.0, 0.0); n], vec![(0.0, 0.0); n]];
    for k in 0..=n / 2 {
        let w = std::f64::consts::TAU * k as f64 / n as f64;
        let [mut l, mut r, mut m, mut s] = [1.0f64; 4];
        for (place, sec) in &bands {
            let g = magnitude(sec, w);
            match place {
                Place::Stereo => { l *= g; r *= g; }
                Place::Left => l *= g,
                Place::Right => r *= g,
                Place::Mid => m *= g,
                Place::Side => s *= g,
            }
        }
        // Primero L/R y después M/S.
        let (a, b) = ((m + s) * 0.5 * gain, (m - s) * 0.5 * gain);
        for (h, v) in spec.iter_mut().zip([a * l, b * r, b * l, a * r]) {
            h[k] = (v as f32, 0.0);
            h[(n - k) % n] = (v as f32, 0.0);
        }
    }
    let cross = bands.iter().any(|(p, _)| matches!(p, Place::Mid | Place::Side));
    let (tw_n, tw_f) = (twiddles(n), twiddles(F));
    let parts = n / B;
    let h = spec.map(|mut x| {
        fft(&mut x, &tw_n, true);
        // Centrar en N/2 y enventanar (Hann).
        let fir: Vec<f32> = (0..n).map(|i| {
            let win = 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / n as f32).cos();
            x[(i + n / 2) % n].0 / n as f32 * win
        }).collect();
        let mut out = vec![(0.0, 0.0); parts * F];
        for (chunk, block) in fir.chunks(B).zip(out.chunks_mut(F)) {
            for (d, v) in block.iter_mut().zip(chunk) { d.0 = *v; }
            fft(block, &tw_f, false);
        }
        out
    });
    Box::new(Kernel { phase: eq.phase, parts, h, cross })
}

#[derive(Default)]
struct Mail { job: Option<(ProEq, f32)>, fresh: Option<Box<Kernel>>, old: Option<Box<Kernel>> }

/// Estado de convolución de una pista; todo reservado al crearlo.
pub struct Linear {
    mail: Arc<Mutex<Mail>>,
    cur: Option<Box<Kernel>>,
    tw: Vec<C>,
    input: [Vec<f32>; 2],
    fdl: [Vec<C>; 2],
    out: [Vec<f32>; 2],
    acc: Vec<C>,
    head: usize,
    pos: usize,
    phase: u8,
}

impl Linear {
    fn new() -> Self {
        let two = |n: usize| [vec![0.0; n], vec![0.0; n]];
        Linear {
            mail: Default::default(), cur: None, tw: twiddles(F), input: two(F),
            fdl: [vec![(0.0, 0.0); MAX_P * F], vec![(0.0, 0.0); MAX_P * F]],
            out: two(B), acc: vec![(0.0, 0.0); F], head: 0, pos: 0, phase: 0,
        }
    }

    pub fn latency(&self) -> usize { latency_of(self.phase) }

    pub fn set_mode(&mut self, phase: u8) {
        if phase != self.phase {
            self.phase = phase;
            for v in self.input.iter_mut().chain(&mut self.out) { v.fill(0.0); }
            for v in &mut self.fdl { v.fill((0.0, 0.0)); }
            (self.head, self.pos) = (0, 0);
        }
    }

    /// Pide un kernel nuevo sin bloquear; `false` = reintentar.
    pub fn request(&self, eq: &ProEq, sr: f32) -> bool {
        self.mail.try_lock().map(|mut m| m.job = Some((*eq, sr))).is_ok()
    }

    #[inline]
    pub fn process(&mut self, l: f32, r: f32) -> (f32, f32) {
        let y = (self.out[0][self.pos], self.out[1][self.pos]);
        self.input[0][B + self.pos] = l;
        self.input[1][B + self.pos] = r;
        self.pos += 1;
        if self.pos == B {
            self.pos = 0;
            self.block();
        }
        y
    }

    fn block(&mut self) {
        self.head = (self.head + 1) % MAX_P;
        for c in 0..2 {
            let slot = &mut self.fdl[c][self.head * F..][..F];
            for (d, v) in slot.iter_mut().zip(&self.input[c]) { *d = (*v, 0.0); }
            fft(slot, &self.tw, false);
            self.input[c].copy_within(B.., 0);
            self.out[c].fill(0.0);
        }
        let mail = self.mail.clone();
        let mut guard = mail.try_lock().ok();
        let fresh = guard.as_mut().filter(|m| m.old.is_none()).and_then(|m| m.fresh.take_if(|k| k.phase == self.phase));
        let had = self.cur.as_ref().is_some_and(|k| k.phase == self.phase);
        if had {
            // Con kernel nuevo, fundido lineal durante un bloque.
            self.render(None, if fresh.is_some() { Some(false) } else { None });
        }
        if let Some(k) = fresh {
            self.render(Some(&k), had.then_some(true));
            if let (Some(old), Some(m)) = (self.cur.replace(k), guard.as_mut()) { m.old = Some(old); }
        }
    }

    /// Suma en `out` la salida del kernel. `fade`: Some(true) entra, Some(false) sale.
    fn render(&mut self, other: Option<&Kernel>, fade: Option<bool>) {
        let Some(k) = other.or(self.cur.as_deref()) else { return };
        for o in 0..2 {
            self.acc.fill((0.0, 0.0));
            for i in 0..2 {
                if o != i && !k.cross { continue; }
                for p in 0..k.parts {
                    let x = &self.fdl[i][(self.head + MAX_P - p) % MAX_P * F..][..F];
                    let h = &k.h[o * 2 + i][p * F..][..F];
                    for ((a, x), h) in self.acc.iter_mut().zip(x).zip(h) {
                        a.0 += x.0 * h.0 - x.1 * h.1;
                        a.1 += x.0 * h.1 + x.1 * h.0;
                    }
                }
            }
            fft(&mut self.acc, &self.tw, true);
            for n in 0..B {
                let t = n as f32 / B as f32;
                let g = match fade { Some(true) => t, Some(false) => 1.0 - t, None => 1.0 };
                self.out[o][n] += self.acc[B + n].0 / F as f32 * g;
            }
        }
    }
}

/// Un solo hilo calcula los kernels de todas las pistas y libera los viejos.
pub fn spawn(n: usize) -> Vec<Box<Linear>> {
    let all: Vec<Box<Linear>> = (0..n).map(|_| Box::new(Linear::new())).collect();
    let mails: Vec<Weak<Mutex<Mail>>> = all.iter().map(|l| Arc::downgrade(&l.mail)).collect();
    std::thread::spawn(move || loop {
        let mut alive = false;
        for mail in mails.iter().filter_map(Weak::upgrade) {
            alive = true;
            let lock = || mail.lock().unwrap_or_else(|e| e.into_inner());
            let (job, old) = { let mut m = lock(); (m.job.take(), m.old.take()) };
            drop(old);
            if let Some((eq, sr)) = job {
                let kernel = build(&eq, sr);
                let replaced = lock().fresh.replace(kernel);
                drop(replaced);
            }
        }
        if !alive { break; }
        std::thread::sleep(std::time::Duration::from_millis(10));
    });
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plano_es_un_retardo_exacto() {
        for phase in 1..=3 {
            let mut lin = Linear::new();
            lin.set_mode(phase);
            lin.mail.lock().unwrap().fresh = Some(build(&ProEq { phase, ..ProEq::default() }, 48000.0));
            let lat = latency_of(phase);
            let out: Vec<f32> = (0..lat + 3 * B).map(|i| lin.process(if i == 2 * B { 1.0 } else { 0.0 }, 0.0).0).collect();
            assert!((out[2 * B + lat] - 1.0).abs() < 1e-3, "modo {phase}");
            assert!(out.iter().enumerate().all(|(i, v)| i == 2 * B + lat || v.abs() < 1e-3));
        }
    }

    #[test]
    fn campana_en_fase_lineal_sube_6_db() {
        let mut eq = ProEq { phase: 2, ..ProEq::default() };
        eq.bands[0] = lanzadera_core::eq_pro::Band { used: true, gain: 6.0, place: Place::Mid, ..Default::default() };
        let mut lin = Linear::new();
        lin.set_mode(2);
        lin.mail.lock().unwrap().fresh = Some(build(&eq, 48000.0));
        let peak = (0..48000).fold(0.0f32, |p, i| {
            let x = 0.25 * (std::f32::consts::TAU * 1000.0 * i as f32 / 48000.0).sin();
            let y = lin.process(x, x).0;
            if i > 24000 { p.max(y.abs()) } else { p }
        });
        assert!((20.0 * (peak / 0.25).log10() - 6.0).abs() < 0.2, "{peak}");
    }
}
