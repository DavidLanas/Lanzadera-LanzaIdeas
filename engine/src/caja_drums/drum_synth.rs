// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Sintetizador de batería interno (fallback cuando una celda no tiene muestras).
//! RT-safe: sin alloc/locks/I/O/println en el callback. Todo prealocado en `new()`.

use caja_core::kit::NUM_PADS;
use crate::caja_drums::engine::{cutoff_hz, decay_seconds, pitch_semitones, VOICES_PER_PAD};

const FADE_MS: f32 = 4.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Kick,
    Snare,
    HatClosed,
    HatOpen,
    Clap,
    Rim,
    Ride,
    Crash,
    TomLow,
    TomMid,
    TomHigh,
    Cowbell,
    CongaHigh,
    CongaLow,
    Clave,
    TimbalHigh,
    TimbalLow,
    Guiro,
    Shaker,
    Pandereta,
}

fn kind_for_piece_id(id: &str) -> Kind {
    match id {
        "kick" | "kick2" => Kind::Kick,
        "snare" | "sn2" => Kind::Snare,
        "ch" | "ch2" => Kind::HatClosed,
        "oh" | "oh2" => Kind::HatOpen,
        "clap" => Kind::Clap,
        "rim" => Kind::Rim,
        "ride" => Kind::Ride,
        "crash" => Kind::Crash,
        "tom1" => Kind::TomHigh,
        "tom2" => Kind::TomMid,
        "tom3" => Kind::TomLow,
        "cowbell" => Kind::Cowbell,
        "conga_h" => Kind::CongaHigh,
        "conga_l" => Kind::CongaLow,
        "clave" => Kind::Clave,
        "timbal_h" => Kind::TimbalHigh,
        "timbal_l" => Kind::TimbalLow,
        "guiro" => Kind::Guiro,
        "egg" | "shaker" => Kind::Shaker,
        "pandereta" => Kind::Pandereta,
        _ => Kind::Snare,
    }
}

pub fn default_tone_punch_for_piece_id(id: &str) -> (f32, f32) {
    match kind_for_piece_id(id) {
        Kind::Kick => (0.55, 0.65),
        Kind::Snare => (0.55, 0.60),
        Kind::HatClosed => (0.60, 0.55),
        Kind::HatOpen => (0.65, 0.45),
        Kind::Clap => (0.50, 0.70),
        Kind::Rim => (0.60, 0.70),
        Kind::Ride => (0.65, 0.40),
        Kind::Crash => (0.70, 0.45),
        Kind::TomHigh => (0.50, 0.55),
        Kind::TomMid => (0.48, 0.55),
        Kind::TomLow => (0.45, 0.55),
        Kind::Cowbell => (0.60, 0.55),
        Kind::CongaHigh => (0.50, 0.55),
        Kind::CongaLow => (0.45, 0.55),
        Kind::Clave => (0.65, 0.70),
        Kind::TimbalHigh => (0.55, 0.55),
        Kind::TimbalLow => (0.50, 0.55),
        Kind::Guiro => (0.55, 0.45),
        Kind::Shaker => (0.55, 0.35),
        Kind::Pandereta => (0.65, 0.45),
    }
}

#[inline]
fn xorshift32(x: u32) -> u32 {
    let mut x = if x == 0 { 0x9E37_79B9 } else { x };
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    x
}

#[inline]
fn noise01(state: &mut u32) -> f32 {
    *state = xorshift32(*state);
    // 0..1
    (*state as f32) / (u32::MAX as f32)
}

#[inline]
fn noise_signed(state: &mut u32) -> f32 {
    noise01(state) * 2.0 - 1.0
}

#[inline]
fn soft_tanh(x: f32) -> f32 {
    // cheap-ish tanh approximation stable for audio
    let x2 = x * x;
    let n = x * (27.0 + x2);
    let d = 27.0 + 9.0 * x2;
    (n / d).clamp(-1.0, 1.0)
}

#[inline]
fn denorm(x: f32) -> f32 {
    if x.abs() < 1.0e-20 { 0.0 } else { x }
}

#[inline]
fn svf_lp(ic1: &mut f32, ic2: &mut f32, x: f32, a1: f32, a2: f32, a3: f32) -> f32 {
    let v3 = x - *ic2;
    let v1 = a1 * *ic1 + a2 * v3;
    let v2 = *ic2 + a2 * *ic1 + a3 * v3;
    *ic1 = 2.0 * v1 - *ic1;
    *ic2 = 2.0 * v2 - *ic2;
    v2
}

#[derive(Clone, Copy)]
struct Svf {
    ic1: [f32; 2],
    ic2: [f32; 2],
    a1: f32,
    a2: f32,
    a3: f32,
    on: bool,
}

impl Svf {
    const fn off() -> Self {
        Self { ic1: [0.0; 2], ic2: [0.0; 2], a1: 0.0, a2: 0.0, a3: 0.0, on: false }
    }
    fn set_lowpass(&mut self, sr: f32, cutoff: f32) {
        let fc = cutoff.clamp(40.0, sr * 0.45);
        let g = (std::f32::consts::PI * fc / sr).tan();
        self.a1 = 1.0 / (1.0 + g * (g + 1.4142));
        self.a2 = g * self.a1;
        self.a3 = g * self.a2;
        self.on = true;
    }
    #[inline]
    fn process(&mut self, mut l: f32, mut r: f32) -> (f32, f32) {
        if self.on {
            l = svf_lp(&mut self.ic1[0], &mut self.ic2[0], l, self.a1, self.a2, self.a3);
            r = svf_lp(&mut self.ic1[1], &mut self.ic2[1], r, self.a1, self.a2, self.a3);
        }
        (l, r)
    }
}

#[derive(Clone, Copy)]
struct SynthVoice {
    active: bool,
    fading: bool,
    age: u64,
    kind: Kind,
    phase: f32,
    phase2: f32,
    phase3: f32,
    phase4: f32,
    phase5: f32,
    phase6: f32,
    freq: f32,
    freq2: f32,
    freq_base: f32,
    sweep: f32,
    sweep_mul: f32,
    env: f32,
    env_mul: f32,
    body_env: f32,
    body_mul: f32,
    noise_env: f32,
    noise_mul: f32,
    click_env: f32,
    click_mul: f32,
    gl: f32,
    gr: f32,
    tone: f32,
    punch: f32,
    rng: u32,
    sr: f32,
    t: u32,
    // clap burst state
    burst_env: f32,
    burst_mul: f32,
    burst_gap: u32,
    burst_count: u8,
    // guiro
    guiro_phase: f32,
    svf: Svf,
    hp_mem: f32,
    bp_mem: f32,
}

impl SynthVoice {
    const fn idle() -> Self {
        Self {
            active: false, fading: false, age: 0, kind: Kind::Kick,
            phase: 0.0, phase2: 0.0, phase3: 0.0, phase4: 0.0, phase5: 0.0, phase6: 0.0,
            freq: 0.0, freq2: 0.0, freq_base: 50.0, sweep: 0.0, sweep_mul: 0.999,
            env: 0.0, env_mul: 1.0, body_env: 0.0, body_mul: 1.0,
            noise_env: 0.0, noise_mul: 1.0, click_env: 0.0, click_mul: 1.0,
            gl: 0.0, gr: 0.0, tone: 0.5, punch: 0.5, rng: 1, sr: 48000.0, t: 0,
            burst_env: 0.0, burst_mul: 1.0, burst_gap: 0, burst_count: 0,
            guiro_phase: 0.0, svf: Svf::off(), hp_mem: 0.0, bp_mem: 0.0,
        }
    }
}

pub struct DrumSynth {
    voices: [SynthVoice; NUM_PADS * VOICES_PER_PAD],
    sr: f32,
    clock: u64,
    fade_mul: f32,
}

impl DrumSynth {
    pub fn new(sr: f32) -> Self {
        let mut s = Self {
            voices: [SynthVoice::idle(); NUM_PADS * VOICES_PER_PAD],
            sr: sr.max(8000.0),
            clock: 0,
            fade_mul: 1.0,
        };
        s.set_sample_rate(sr);
        s
    }

    pub fn set_sample_rate(&mut self, sr: f32) {
        self.sr = sr.max(8000.0);
        self.fade_mul = (-6.9078 / (FADE_MS * 0.001 * self.sr)).exp();
    }

    pub fn reset(&mut self) {
        for v in &mut self.voices {
            v.active = false;
        }
    }

    fn voice_range(pad: usize) -> std::ops::Range<usize> {
        pad * VOICES_PER_PAD..(pad + 1) * VOICES_PER_PAD
    }

    pub fn fade_pad(&mut self, pad: usize) {
        let mul = self.fade_mul;
        for v in &mut self.voices[Self::voice_range(pad)] {
            if v.active {
                v.fading = true;
                v.env_mul = mul;
                v.body_mul = mul;
                v.noise_mul = mul;
                v.click_mul = mul;
                v.burst_mul = mul;
            }
        }
    }

    fn pick_slot(&mut self, pad: usize, poly: usize) -> usize {
        let range = Self::voice_range(pad);
        let live_count = self.voices[range.clone()].iter().filter(|v| v.active && !v.fading).count();
        if live_count >= poly {
            if let Some(oldest) = self.voices[range.clone()].iter_mut().filter(|v| v.active && !v.fading).min_by_key(|v| v.age) {
                oldest.fading = true;
                let mul = self.fade_mul;
                oldest.env_mul = mul; oldest.body_mul = mul; oldest.noise_mul = mul; oldest.click_mul = mul; oldest.burst_mul = mul;
            }
        }
        self.voices[range.clone()].iter().position(|v| !v.active).map(|i| range.start + i)
            .unwrap_or_else(|| {
                range.start + self.voices[range.clone()].iter().enumerate().min_by_key(|(_, v)| v.age).map_or(0, |(i, _)| i)
            })
    }

    pub fn trigger(
        &mut self,
        pad: usize,
        piece_id: &str,
        vel: f32,
        hp_pitch: f32,
        hp_decay: f32,
        hp_filter: f32,
        tone: f32,
        punch: f32,
        gl: f32,
        gr: f32,
        poly: usize,
    ) {
        if pad >= NUM_PADS { return; }
        self.clock = self.clock.wrapping_add(1);
        let idx = self.pick_slot(pad, poly.clamp(1, 4));
        let sr = self.sr;
        let kind = kind_for_piece_id(piece_id);
        let mut v = SynthVoice::idle();
        v.active = true;
        v.age = self.clock;
        v.kind = kind;
        v.gl = gl;
        v.gr = gr;
        v.tone = tone.clamp(0.0, 1.0);
        v.punch = punch.clamp(0.0, 1.0);
        v.sr = sr;
        // deterministic seed (pad, hit counter)
        v.rng = ((pad as u32).wrapping_mul(2654435761)) ^ (self.clock as u32).wrapping_mul(2246822519) ^ 0xA511_E9B3;
        let vel = vel.clamp(0.0, 1.0);
        let pitch_mul = (pitch_semitones(hp_pitch) / 12.0).exp2();
        let user_decay = decay_seconds(hp_decay);
        let base_decay = match kind {
            Kind::Kick => 0.28,
            Kind::Snare => 0.16,
            Kind::HatClosed => 0.04,
            Kind::HatOpen => 0.28,
            Kind::Clap => 0.18,
            Kind::Rim => 0.04,
            Kind::Ride => 0.55,
            Kind::Crash => 0.90,
            Kind::TomHigh => 0.18,
            Kind::TomMid => 0.22,
            Kind::TomLow => 0.28,
            Kind::Cowbell => 0.18,
            Kind::CongaHigh => 0.16,
            Kind::CongaLow => 0.22,
            Kind::Clave => 0.05,
            Kind::TimbalHigh => 0.22,
            Kind::TimbalLow => 0.30,
            Kind::Guiro => 0.18,
            Kind::Shaker => 0.08,
            Kind::Pandereta => 0.16,
        };
        let decay_s = user_decay.unwrap_or(base_decay * (0.7 + 0.8 * (1.0 - (1.0 - v.tone) * 0.0))).max(0.005);
        v.env = 1.0;
        v.env_mul = (-6.9078 / (decay_s * sr)).exp();
        // body/noise specific
        let noise_decay = match kind {
            Kind::Snare => 0.18 * (0.6 + 0.8 * v.tone),
            Kind::HatClosed => 0.03 + 0.02 * v.tone,
            Kind::HatOpen => 0.22 + 0.25 * v.tone,
            Kind::Clap => 0.16,
            Kind::Rim => 0.015,
            Kind::Ride => 0.45,
            Kind::Crash => 0.80,
            Kind::Guiro => 0.14,
            Kind::Shaker => 0.06 + 0.06 * v.tone,
            Kind::Pandereta => 0.14,
            _ => 0.05,
        };
        v.noise_env = 1.0;
        v.noise_mul = (-6.9078 / (noise_decay.max(0.003) * sr)).exp();
        v.body_env = 1.0;
        let body_decay = match kind {
            Kind::Kick => 0.22,
            Kind::Snare => 0.10,
            Kind::TomHigh => 0.16,
            Kind::TomMid => 0.20,
            Kind::TomLow => 0.26,
            Kind::CongaHigh => 0.14,
            Kind::CongaLow => 0.20,
            Kind::TimbalHigh => 0.20,
            Kind::TimbalLow => 0.28,
            Kind::Cowbell => 0.14,
            Kind::Clave => 0.035,
            Kind::Rim => 0.02,
            _ => decay_s,
        };
        let body_decay = user_decay.unwrap_or(body_decay);
        v.body_mul = (-6.9078 / (body_decay.max(0.003) * sr)).exp();
        v.click_env = 1.0;
        v.click_mul = (-6.9078 / (0.006 * sr)).exp();
        v.burst_env = 1.0;
        v.burst_mul = (-6.9078 / (0.010 * sr)).exp();
        v.burst_gap = (sr * 0.010) as u32;
        v.burst_count = 4;

        let base = match kind {
            Kind::Kick => 52.0,
            Kind::Snare => 185.0,
            Kind::HatClosed | Kind::HatOpen => 320.0,
            Kind::Clap => 1200.0,
            Kind::Rim => 1700.0,
            Kind::Ride => 420.0,
            Kind::Crash => 380.0,
            Kind::TomHigh => 180.0,
            Kind::TomMid => 130.0,
            Kind::TomLow => 95.0,
            Kind::Cowbell => 560.0,
            Kind::CongaHigh => 220.0,
            Kind::CongaLow => 160.0,
            Kind::Clave => 2500.0,
            Kind::TimbalHigh => 520.0,
            Kind::TimbalLow => 360.0,
            Kind::Guiro => 1800.0,
            Kind::Shaker => 4500.0,
            Kind::Pandereta => 5200.0,
        };
        v.freq_base = base * pitch_mul;
        v.freq = v.freq_base;
        v.freq2 = match kind {
            Kind::Snare => 330.0 * pitch_mul,
            Kind::Cowbell => 800.0 * pitch_mul,
            Kind::Rim => 1200.0 * pitch_mul,
            _ => v.freq_base * 1.5,
        };
        let sweep_amt = match kind {
            Kind::Kick => 4.0 + 3.0 * v.tone,
            Kind::TomHigh | Kind::TomMid | Kind::TomLow | Kind::CongaHigh | Kind::CongaLow | Kind::TimbalHigh | Kind::TimbalLow => 1.8 + 1.2 * v.tone,
            Kind::Snare => 1.2,
            _ => 1.0,
        };
        v.sweep = v.freq_base * (sweep_amt - 1.0);
        let sweep_t = match kind {
            Kind::Kick => 0.03 + 0.03 * (1.0 - v.tone),
            Kind::TomHigh | Kind::TomMid | Kind::TomLow | Kind::CongaHigh | Kind::CongaLow => 0.02,
            _ => 0.01,
        };
        v.sweep_mul = (-1.0 / (sweep_t.max(0.002) * sr)).exp();

        if let Some(fc) = cutoff_hz(hp_filter) {
            v.svf.set_lowpass(sr, fc);
        } else {
            // gentle default brightness control via tone for hats/metal
            match kind {
                Kind::HatClosed | Kind::HatOpen | Kind::Ride | Kind::Crash | Kind::Shaker | Kind::Pandereta => {
                    let fc = 4000.0 + 9000.0 * v.tone;
                    v.svf.set_lowpass(sr, fc);
                }
                _ => {}
            }
        }
        // make sure very low velocity still audible a bit but scaled
        let _ = vel;
        self.voices[idx] = v;
    }

    pub fn render(&mut self, l: &mut [f32], r: &mut [f32]) {
        let frames = l.len().min(r.len());
        let sr = self.sr.max(1.0);
        for i in 0..frames {
            let mut sl = 0.0f32;
            let mut sr_out = 0.0f32;
            for v in &mut self.voices {
                if !v.active { continue; }
                let n = noise_signed(&mut v.rng);
                let mut s = 0.0f32;
                match v.kind {
                    Kind::Kick => {
                        let freq = v.freq_base + v.sweep;
                        v.phase += freq / sr;
                        if v.phase >= 1.0 { v.phase -= 1.0; }
                        let body = (v.phase * std::f32::consts::TAU).sin() * v.body_env;
                        let click = n * v.click_env * v.punch * 0.35;
                        let sat = soft_tanh((body + click) * (1.0 + v.punch * 1.2));
                        s = sat * v.env;
                        v.sweep *= v.sweep_mul;
                        v.body_env *= v.body_mul;
                        v.click_env *= v.click_mul;
                        v.env *= v.env_mul;
                    }
                    Kind::Snare => {
                        v.phase += v.freq_base / sr; if v.phase >= 1.0 { v.phase -= 1.0; }
                        v.phase2 += v.freq2 / sr; if v.phase2 >= 1.0 { v.phase2 -= 1.0; }
                        let body = ((v.phase * std::f32::consts::TAU).sin() * 0.7 + (v.phase2 * std::f32::consts::TAU).sin() * 0.3) * v.body_env;
                        // ruido oscuro (lowpass) para que el snare quede debajo del hat en brillo
                        v.hp_mem = v.hp_mem + 0.08 * (n - v.hp_mem);
                        let noise = v.hp_mem * v.noise_env;
                        let mix = body * (0.8 - v.tone * 0.2) + noise * (0.2 + v.tone * 0.35);
                        s = soft_tanh(mix * (1.0 + v.punch * 0.5)) * v.env;
                        v.body_env *= v.body_mul;
                        v.noise_env *= v.noise_mul;
                        v.env *= v.env_mul;
                    }
                    Kind::HatClosed | Kind::HatOpen => {
                        let f = v.freq_base * (1.5 + 0.6 * v.tone);
                        let ratios = [1.0f32, 1.342, 1.618, 1.98, 2.33, 2.87];
                        let mut m = 0.0f32;
                        let phases = [&mut v.phase, &mut v.phase2, &mut v.phase3, &mut v.phase4, &mut v.phase5, &mut v.phase6];
                        for (k, ph) in phases.into_iter().enumerate() {
                            *ph += (f * ratios[k]) / sr;
                            if *ph >= 1.0 { *ph -= (*ph).floor(); }
                            m += if *ph < 0.5 { 1.0 } else { -1.0 };
                        }
                        m /= 6.0;
                        // highpass fuerte para brillo metálico
                        let lp = v.hp_mem + 0.02 * (m - v.hp_mem);
                        v.hp_mem = lp;
                        let hp = m - lp;
                        let env = if matches!(v.kind, Kind::HatClosed) { v.noise_env } else { v.env };
                        s = soft_tanh(hp * (1.8 + v.punch * 0.6)) * env;
                        v.noise_env *= v.noise_mul;
                        v.env *= v.env_mul;
                    }
                    Kind::Clap => {
                        // burst train
                        let mut burst = 0.0f32;
                        if v.burst_count > 0 {
                            if v.burst_gap == 0 {
                                v.burst_env = 1.0;
                                v.burst_gap = (sr * (0.008 + 0.004 * (1.0 - v.punch))) as u32;
                                v.burst_count -= 1;
                            } else {
                                v.burst_gap -= 1;
                            }
                            burst = v.burst_env;
                            v.burst_env *= (-6.9078 / (0.008 * sr)).exp();
                        }
                        let bp = (n - v.hp_mem) * 0.5 + v.bp_mem * 0.75;
                        v.hp_mem = n; v.bp_mem = bp;
                        let tail = v.noise_env * 0.7;
                        s = soft_tanh(bp * (burst * (0.8 + v.punch) + tail)) * v.env;
                        v.noise_env *= v.noise_mul;
                        v.env *= v.env_mul;
                    }
                    Kind::Rim => {
                        v.phase += v.freq_base / sr; if v.phase >= 1.0 { v.phase -= 1.0; }
                        let tonep = (v.phase * std::f32::consts::TAU).sin() * v.body_env;
                        let click = n * v.click_env * (0.5 + v.punch);
                        s = soft_tanh((tonep * 0.7 + click) * 1.5) * v.env;
                        v.body_env *= v.body_mul; v.click_env *= v.click_mul; v.env *= v.env_mul;
                    }
                    Kind::Clave => {
                        v.phase += v.freq_base / sr; if v.phase >= 1.0 { v.phase -= 1.0; }
                        let tonep = (v.phase * std::f32::consts::TAU).sin() * v.body_env;
                        let click = n * v.click_env * 0.2 * v.punch;
                        s = soft_tanh((tonep + click) * 1.2) * v.env;
                        v.body_env *= v.body_mul; v.click_env *= v.click_mul; v.env *= v.env_mul;
                    }
                    Kind::Cowbell => {
                        v.phase += v.freq_base / sr; if v.phase >= 1.0 { v.phase -= 1.0; }
                        v.phase2 += v.freq2 / sr; if v.phase2 >= 1.0 { v.phase2 -= 1.0; }
                        let a = if v.phase < 0.5 { 1.0 } else { -1.0 };
                        let b = if v.phase2 < 0.5 { 1.0 } else { -1.0 };
                        let bp = ((a*0.6+b*0.4) - v.hp_mem) * 0.4 + v.bp_mem * 0.8;
                        v.hp_mem = a*0.6+b*0.4; v.bp_mem = bp;
                        s = soft_tanh(bp * (1.0 + v.punch * 0.4)) * v.env;
                        v.env *= v.env_mul;
                    }
                    Kind::TomHigh | Kind::TomMid | Kind::TomLow | Kind::CongaHigh | Kind::CongaLow | Kind::TimbalHigh | Kind::TimbalLow => {
                        let freq = v.freq_base + v.sweep;
                        v.phase += freq / sr; if v.phase >= 1.0 { v.phase -= 1.0; }
                        let body = (v.phase * std::f32::consts::TAU).sin() * v.body_env;
                        let attack = n * v.click_env * 0.15 * v.punch;
                        let mut out = body + attack;
                        if matches!(v.kind, Kind::CongaHigh | Kind::CongaLow) {
                            let slap = n * v.noise_env * 0.15 * v.tone;
                            out += slap;
                            v.noise_env *= v.noise_mul;
                        }
                        s = soft_tanh(out * (1.0 + v.punch * 0.5)) * v.env;
                        v.sweep *= v.sweep_mul; v.body_env *= v.body_mul; v.click_env *= v.click_mul; v.env *= v.env_mul;
                    }
                    Kind::Ride | Kind::Crash => {
                        let f = v.freq_base * (1.0 + 0.3 * v.tone);
                        let ratios = [1.0f32, 1.342, 1.618, 1.98, 2.33, 2.87];
                        let mut m = 0.0f32;
                        let phases = [&mut v.phase, &mut v.phase2, &mut v.phase3, &mut v.phase4, &mut v.phase5, &mut v.phase6];
                        for (k, ph) in phases.into_iter().enumerate() { *ph += (f * ratios[k]) / sr; if *ph >= 1.0 { *ph -= (*ph).floor(); } m += if *ph < 0.5 { 1.0 } else { -1.0 }; }
                        m /= 6.0;
                        let hp = m - v.hp_mem * 0.99; v.hp_mem = m;
                        let noise = n * v.noise_env * 0.25;
                        s = soft_tanh((hp + noise) * (1.0 + v.punch * 0.4)) * v.env;
                        v.noise_env *= v.noise_mul; v.env *= v.env_mul;
                    }
                    Kind::Shaker | Kind::Pandereta => {
                        let bp = (n - v.hp_mem) * 0.6 + v.bp_mem * 0.6;
                        v.hp_mem = n; v.bp_mem = bp;
                        let mut out = bp * v.noise_env;
                        if matches!(v.kind, Kind::Pandereta) {
                            let f = v.freq_base;
                            let ratios = [1.0f32, 1.342, 1.618, 2.33];
                            let mut m = 0.0f32;
                            let phases = [&mut v.phase, &mut v.phase2, &mut v.phase3, &mut v.phase4];
                            for (k, ph) in phases.into_iter().enumerate() { *ph += (f * ratios[k]) / sr; if *ph >= 1.0 { *ph -= (*ph).floor(); } m += if *ph < 0.5 { 1.0 } else { -1.0 }; }
                            out += (m / 4.0) * v.env * 0.35;
                        }
                        s = soft_tanh(out * (1.2 + v.punch * 0.5)) * v.env;
                        v.noise_env *= v.noise_mul; v.env *= v.env_mul;
                    }
                    Kind::Guiro => {
                        v.guiro_phase += (8.0 + 10.0 * v.tone) / sr;
                        if v.guiro_phase >= 1.0 { v.guiro_phase -= 1.0; }
                        let rasp = if v.guiro_phase < 0.2 { 1.0 } else { 0.15 };
                        let bp = (n - v.hp_mem) * 0.5 + v.bp_mem * 0.7;
                        v.hp_mem = n; v.bp_mem = bp;
                        s = soft_tanh(bp * rasp * (1.0 + v.punch * 0.5)) * v.env;
                        v.env *= v.env_mul;
                    }
                }
                if v.svf.on {
                    let (ol, orr) = v.svf.process(s, s);
                    s = (ol + orr) * 0.5; // mono synth source then panned by gl/gr
                }
                // env advance for kinds that didn't advance common env
                if !matches!(v.kind, Kind::Kick | Kind::Snare | Kind::HatClosed | Kind::HatOpen | Kind::Clap | Kind::Rim | Kind::Clave | Kind::Cowbell | Kind::TomHigh | Kind::TomMid | Kind::TomLow | Kind::CongaHigh | Kind::CongaLow | Kind::TimbalHigh | Kind::TimbalLow | Kind::Ride | Kind::Crash | Kind::Shaker | Kind::Pandereta | Kind::Guiro) {
                    v.env *= v.env_mul;
                }
                let out_l = denorm(s * v.gl);
                let out_r = denorm(s * v.gr);
                sl += out_l;
                sr_out += out_r;
                if v.env < 1.0e-5 && v.noise_env < 1.0e-5 && v.body_env < 1.0e-5 {
                    v.active = false;
                }
                v.t = v.t.wrapping_add(1);
            }
            l[i] += sl;
            r[i] += sr_out;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::caja_drums::engine::CajaEngine;
    use crate::caja_drums::store::CajaStore;
    use caja_core::kit::PadCfg as CorePadCfg;
    use caja_core::kit::NUM_PADS;
    use caja_core::pieces::{PAD_ORDER, PIECES};

    fn pads() -> [CorePadCfg; NUM_PADS] {
        std::array::from_fn(|i| CorePadCfg::default_for(i))
    }

    fn render_one(sr: f32, pad: usize, piece_id: &str, tone: f32, punch: f32, pitch: f32, decay: f32, filter: f32) -> Vec<f32> {
        let mut eng = CajaEngine::new(sr);
        let store = CajaStore::new();
        let mut pads = pads();
        // set tone/punch via engine mixer
        let mut tones = [0.5f32; NUM_PADS];
        let mut punches = [0.5f32; NUM_PADS];
        tones[pad] = tone; punches[pad] = punch;
        let mute = [false; NUM_PADS];
        let solo = [false; NUM_PADS];
        let pan = [0.0f32; NUM_PADS];
        let gain = [1.0f32; NUM_PADS];
        let rate = [0u8; NUM_PADS];
        eng.set_mixer(&mute, &solo, &pan, &gain, &rate, &tones, &punches);
        // force hit params via pads cfg: we want known pitch/decay/filter.
        pads[pad].cfg[1].base = (pitch.clamp(0.0,1.0) * 1000.0) as u16; pads[pad].cfg[1].range = 0; pads[pad].cfg[1].prob = 0;
        pads[pad].cfg[2].base = (decay.clamp(0.0,1.0) * 1000.0) as u16; pads[pad].cfg[2].range = 0; pads[pad].cfg[2].prob = 0;
        pads[pad].cfg[3].base = (filter.clamp(0.0,1.0) * 1000.0) as u16; pads[pad].cfg[3].range = 0; pads[pad].cfg[3].prob = 0;
        // configure live params to deterministic values
        eng.begin_block(&pads, &[(0u32, 0u8, 0u8); NUM_PADS]);
        // deterministic roll
        eng.reseed_roll(12345);
        eng.trigger(pad, 1.0, &pads, &store, 0.0);
        let frames = (sr as usize) * 2; // 2 seconds
        let mut l = vec![0.0f32; frames];
        let mut r = vec![0.0f32; frames];
        // render in blocks
        let mut off = 0;
        while off < frames {
            let n = (frames - off).min(256);
            eng.render(&mut l[off..off+n], &mut r[off..off+n]);
            off += n;
        }
        // mixdown mono
        l.iter().zip(r.iter()).map(|(a,b)| (*a + *b) * 0.5).collect()
    }

    fn peak(buf: &[f32]) -> f32 { buf.iter().fold(0.0f32, |m,&x| m.max(x.abs())) }
    fn has_bad(buf: &[f32]) -> bool { buf.iter().any(|x| !x.is_finite()) }
    fn rms(buf: &[f32]) -> f32 { (buf.iter().map(|x| x*x).sum::<f32>() / buf.len().max(1) as f32).sqrt() }
    fn tail_db(buf: &[f32], sr: f32, start_s: f32) -> f32 {
        let start = ((start_s * sr) as usize).min(buf.len());
        let r = rms(&buf[start..]);
        20.0 * (r.max(1.0e-9)).log10()
    }
    fn spectral_centroid(buf: &[f32], sr: f32) -> f32 {
        // simple DFT magnitude on a window for sanity (small N)
        let n = 1024usize.min(buf.len());
        let start = ((0.02 * sr) as usize).min(buf.len().saturating_sub(n));
        let mut num = 0.0f32;
        let mut den = 0.0f32;
        for k in 1..(n/2) {
            let mut re = 0.0f32; let mut im = 0.0f32;
            let w = 2.0 * std::f32::consts::PI * (k as f32) / (n as f32);
            for i in 0..n {
                let s = buf[start+i];
                let ph = w * (i as f32);
                re += s * ph.cos();
                im -= s * ph.sin();
            }
            let mag = (re*re + im*im).sqrt();
            let freq = (k as f32) * sr / (n as f32);
            num += freq * mag;
            den += mag;
        }
        if den <= 0.0 { 0.0 } else { num / den }
    }

    #[test]
    fn synth_all_pieces_make_sound_no_nan() {
        for &sr in &[44100.0f32, 48000.0f32] {
            for pad in 0..NUM_PADS {
                let piece_id = PIECES[PAD_ORDER[pad]].id;
                let (tone,punch) = default_tone_punch_for_piece_id(piece_id);
                let buf = render_one(sr, pad, piece_id, tone, punch, 0.5, 0.8, 1.0);
                assert!(!has_bad(&buf), "nan/inf pad={pad} piece={piece_id} sr={sr}");
                let p = peak(&buf);
                assert!(p > 0.01, "too quiet pad={pad} piece={piece_id} sr={sr} peak={p}");
                assert!(p <= 1.2, "too hot pad={pad} piece={piece_id} sr={sr} peak={p}");
            }
        }
    }

    #[test]
    fn synth_deterministic() {
        let sr = 44100.0;
        let pad = 0usize;
        let piece_id = PIECES[PAD_ORDER[pad]].id;
        let a = render_one(sr, pad, piece_id, 0.5, 0.5, 0.5, 0.8, 1.0);
        let b = render_one(sr, pad, piece_id, 0.5, 0.5, 0.5, 0.8, 1.0);
        assert_eq!(a.len(), b.len());
        // identical
        for (i,(x,y)) in a.iter().zip(b.iter()).enumerate() {
            assert!((x-y).abs() < 1.0e-6, "diff at {i}: {x} vs {y}");
        }
    }

    #[test]
    fn spectral_order_kick_snare_hat() {
        let sr = 48000.0;
        let kick = render_one(sr, 0, "kick", 0.55, 0.65, 0.5, 0.8, 1.0);
        let snare = render_one(sr, 1, "snare", 0.55, 0.60, 0.5, 0.8, 1.0);
        let hat = render_one(sr, 2, "ch", 0.60, 0.55, 0.5, 0.5, 1.0);
        let ck = spectral_centroid(&kick, sr);
        let cs = spectral_centroid(&snare, sr);
        let ch = spectral_centroid(&hat, sr);
        assert!(ck < cs, "kick {ck} should be < snare {cs}");
        assert!(cs < ch, "snare {cs} should be < hat {ch}");
    }

    #[test]
    fn decay_and_filter_affect_result() {
        let sr = 48000.0;
        let short = render_one(sr, 1, "snare", 0.5, 0.5, 0.5, 0.2, 1.0);
        let long = render_one(sr, 1, "snare", 0.5, 0.5, 0.5, 0.9, 1.0);
        let tail_short = rms(&short[((0.3*sr) as usize)..((0.6*sr) as usize)]);
        let tail_long = rms(&long[((0.3*sr) as usize)..((0.6*sr) as usize)]);
        assert!(tail_long > tail_short * 1.5, "long tail {tail_long} should exceed short {tail_short}");

        let dark = render_one(sr, 2, "ch", 0.5, 0.5, 0.5, 0.6, 0.1); // closed filter
        let bright = render_one(sr, 2, "ch", 0.5, 0.5, 0.5, 0.6, 1.0);
        // high freq energy proxy: second half of spectrum centroid
        let cd = spectral_centroid(&dark, sr);
        let cb = spectral_centroid(&bright, sr);
        assert!(cb > cd, "bright {cb} should be > dark {cd}");
    }

    #[test]
    fn poly_and_choke() {
        let sr = 48000.0f32;
        let mut eng = CajaEngine::new(sr);
        let store = CajaStore::new();
        let mut pads = pads();
        let mute = [false; NUM_PADS];
        let solo = [false; NUM_PADS];
        let pan = [0.0f32; NUM_PADS];
        let gain = [1.0f32; NUM_PADS];
        let rate = [0u8; NUM_PADS];
        let tones = [0.5f32; NUM_PADS];
        let punches = [0.5f32; NUM_PADS];
        eng.set_mixer(&mute, &solo, &pan, &gain, &rate, &tones, &punches);
        // make open hat long
        pads[3].cfg[2].base = 900; pads[3].cfg[2].range = 0; pads[3].cfg[2].prob = 0;
        pads[2].cfg[2].base = 300; pads[2].cfg[2].range = 0; pads[2].cfg[2].prob = 0;
        eng.begin_block(&pads, &[(0u32,0u8,0u8); NUM_PADS]);
        // trigger open hat (pad 3 in PAD_ORDER is OH) then closed hat (pad 2 is CH)
        eng.trigger(3, 1.0, &pads, &store, 0.0);
        let mut l = vec![0.0f32; 1024]; let mut r = vec![0.0f32; 1024];
        eng.render(&mut l, &mut r);
        eng.trigger(2, 1.0, &pads, &store, 0.0);
        let mut l2 = vec![0.0f32; 4096]; let mut r2 = vec![0.0f32; 4096];
        eng.render(&mut l2, &mut r2);
        // after choke+fade, energy should decay quickly (not blow up)
        let tail = rms(&l2[3000..]);
        let head = rms(&l2[0..256]).max(1.0e-6);
        assert!(tail < head, "choke should reduce tail: head={head} tail={tail}");
    }
}
