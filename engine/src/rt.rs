// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! RtStore — feedback del hilo de audio hacia la GUI y los LEDs, solo atomics
//! (mismo patrón que store.rs de Caja: AtomicU32 con bits de f32 para picos).
//! El audio ESCRIBE, la GUI/LEDs LEEN. Nunca hay locks aquí.
use lanzadera_core::modulation::MAX_MOD_SOURCES_PER_TRACK;
use lanzadera_core::{ClipState, MAX_SCENES, MAX_TRACKS};
use std::sync::atomic::{AtomicU32, AtomicU8, Ordering};

pub fn encode_state(s: ClipState) -> u8 {
    match s {
        ClipState::Empty => 0,
        ClipState::Triggered => 1,
        ClipState::Playing => 2,
        ClipState::Stopping => 3,
        ClipState::Recording => 4,
        ClipState::Overdubbing => 5,
        ClipState::RecQueued => 6,
    }
}
pub fn decode_state(v: u8) -> ClipState {
    match v {
        1 => ClipState::Triggered,
        2 => ClipState::Playing,
        3 => ClipState::Stopping,
        4 => ClipState::Recording,
        5 => ClipState::Overdubbing,
        6 => ClipState::RecQueued,
        _ => ClipState::Empty,
    }
}

pub const SPECTRUM_RING: usize = 2048;

pub struct RtStore {
    clip_state: [AtomicU8; MAX_TRACKS * MAX_SCENES],
    playhead: [AtomicU32; MAX_TRACKS],    // ticks del clip activo
    loop_pass: [AtomicU32; MAX_TRACKS],   // pasada de loop actual (0 = primera)
    active_scene: [AtomicU8; MAX_TRACKS], // 0xFF = sin clip activo
    peak: [AtomicU32; MAX_TRACKS + 1],    // f32 bits; último = master
    /// Valores *efectivos* (base + modulación) publicados por el audio para la GUI.
    mod_volume: [AtomicU32; MAX_TRACKS], // f32 bits
    mod_pan: [AtomicU32; MAX_TRACKS],     // f32 bits
    mod_send1: [AtomicU32; MAX_TRACKS],   // f32 bits
    mod_groove_master: AtomicU32,         // f32 bits; groove_master + modulación
    /// Valor actual de cada fuente de modulación, para la vista Fuentes.
    mod_source: [AtomicU32; MAX_TRACKS * MAX_MOD_SOURCES_PER_TRACK], // f32 bits
    groove_step: AtomicU8,                // step actual del motor de Caja (0..15, 255=parado)
    groove_peak: AtomicU32,               // f32 bits; pico del Groove
    /// Tap de espectro master (mono) para el analizador UI. Audio escribe, UI lee.
    spec_ring: [AtomicU32; SPECTRUM_RING],
    spec_write: AtomicU32,
    spec_sample_rate: AtomicU32,
}

impl RtStore {
    pub fn new() -> Self {
        RtStore {
            clip_state: std::array::from_fn(|_| AtomicU8::new(0)),
            playhead: std::array::from_fn(|_| AtomicU32::new(0)),
            loop_pass: std::array::from_fn(|_| AtomicU32::new(0)),
            active_scene: std::array::from_fn(|_| AtomicU8::new(0xFF)),
            peak: std::array::from_fn(|_| AtomicU32::new(0)),
            // NaN = «el audio aún no ha publicado este valor». Así la GUI no
            // dibuja una marca de modulación antes del primer bloque.
            mod_volume: std::array::from_fn(|_| AtomicU32::new(f32::NAN.to_bits())),
            mod_pan: std::array::from_fn(|_| AtomicU32::new(f32::NAN.to_bits())),
            mod_send1: std::array::from_fn(|_| AtomicU32::new(f32::NAN.to_bits())),
            mod_groove_master: AtomicU32::new(f32::NAN.to_bits()),
            mod_source: std::array::from_fn(|_| AtomicU32::new(f32::NAN.to_bits())),
            groove_step: AtomicU8::new(255),
            groove_peak: AtomicU32::new(0),
            spec_ring: std::array::from_fn(|_| AtomicU32::new(0)),
            spec_write: AtomicU32::new(0),
            spec_sample_rate: AtomicU32::new(48000),
        }
    }
    pub fn set_clip_state(&self, t: usize, s: usize, st: ClipState) {
        self.clip_state[t * MAX_SCENES + s].store(encode_state(st), Ordering::Relaxed);
    }
    pub fn clip_state(&self, t: usize, s: usize) -> ClipState {
        decode_state(self.clip_state[t * MAX_SCENES + s].load(Ordering::Relaxed))
    }
    pub fn set_playhead(&self, t: usize, ticks: u32) {
        self.playhead[t].store(ticks, Ordering::Relaxed);
    }
    pub fn playhead(&self, t: usize) -> u32 {
        self.playhead[t].load(Ordering::Relaxed)
    }
    pub fn set_loop_pass(&self, t: usize, pass: u32) {
        if let Some(a) = self.loop_pass.get(t) { a.store(pass, Ordering::Relaxed); }
    }
    pub fn loop_pass(&self, t: usize) -> u32 {
        self.loop_pass.get(t).map(|a| a.load(Ordering::Relaxed)).unwrap_or(0)
    }
    pub fn set_active_scene(&self, t: usize, s: u8) {
        self.active_scene[t].store(s, Ordering::Relaxed);
    }
    pub fn active_scene(&self, t: usize) -> Option<u8> {
        let v = self.active_scene[t].load(Ordering::Relaxed);
        if v == 0xFF {
            None
        } else {
            Some(v)
        }
    }
    pub fn set_peak(&self, t: usize, v: f32) {
        self.peak[t].store(v.to_bits(), Ordering::Relaxed);
    }
    pub fn peak(&self, t: usize) -> f32 {
        f32::from_bits(self.peak[t].load(Ordering::Relaxed))
    }
    pub fn set_mod_mix(&self, t: usize, volume: f32, pan: f32, send1: f32) {
        self.mod_volume[t].store(volume.to_bits(), Ordering::Relaxed);
        self.mod_pan[t].store(pan.to_bits(), Ordering::Relaxed);
        self.mod_send1[t].store(send1.to_bits(), Ordering::Relaxed);
    }
    pub fn mod_volume(&self, t: usize) -> f32 {
        f32::from_bits(self.mod_volume[t].load(Ordering::Relaxed))
    }
    pub fn mod_pan(&self, t: usize) -> f32 {
        f32::from_bits(self.mod_pan[t].load(Ordering::Relaxed))
    }
    pub fn mod_send1(&self, t: usize) -> f32 {
        f32::from_bits(self.mod_send1[t].load(Ordering::Relaxed))
    }
    pub fn set_mod_groove_master(&self, v: f32) {
        self.mod_groove_master.store(v.to_bits(), Ordering::Relaxed);
    }
    pub fn mod_groove_master(&self) -> f32 {
        f32::from_bits(self.mod_groove_master.load(Ordering::Relaxed))
    }
    pub fn set_mod_source(&self, t: usize, i: usize, v: f32) {
        if t >= MAX_TRACKS || i >= MAX_MOD_SOURCES_PER_TRACK {
            return;
        }
        self.mod_source[t * MAX_MOD_SOURCES_PER_TRACK + i].store(v.to_bits(), Ordering::Relaxed);
    }
    pub fn mod_source(&self, t: usize, i: usize) -> f32 {
        if t >= MAX_TRACKS || i >= MAX_MOD_SOURCES_PER_TRACK {
            return 0.0;
        }
        f32::from_bits(self.mod_source[t * MAX_MOD_SOURCES_PER_TRACK + i].load(Ordering::Relaxed))
    }
    pub fn set_groove_step(&self, step: u8) {
        self.groove_step.store(step, Ordering::Relaxed);
    }
    pub fn groove_step(&self) -> u8 {
        self.groove_step.load(Ordering::Relaxed)
    }
    pub fn set_groove_peak(&self, v: f32) {
        self.groove_peak.store(v.to_bits(), Ordering::Relaxed);
    }
    pub fn groove_peak(&self) -> f32 {
        f32::from_bits(self.groove_peak.load(Ordering::Relaxed))
    }

    #[inline]
    pub fn push_spectrum_sample(&self, v: f32) {
        let i = (self.spec_write.load(Ordering::Relaxed) as usize) % SPECTRUM_RING;
        self.spec_ring[i].store(v.to_bits(), Ordering::Relaxed);
        self.spec_write.store(((i + 1) % SPECTRUM_RING) as u32, Ordering::Relaxed);
    }
    pub fn set_spectrum_sample_rate(&self, sr: u32) {
        self.spec_sample_rate.store(sr, Ordering::Relaxed);
    }
    pub fn spectrum_snapshot(&self, out: &mut [f32]) -> u32 {
        let n = out.len().min(SPECTRUM_RING);
        let end = self.spec_write.load(Ordering::Relaxed) as usize % SPECTRUM_RING;
        for k in 0..n {
            let idx = (end + SPECTRUM_RING - n + k) % SPECTRUM_RING;
            out[k] = f32::from_bits(self.spec_ring[idx].load(Ordering::Relaxed));
        }
        self.spec_sample_rate.load(Ordering::Relaxed).max(1)
    }
}

#[cfg(test)]
mod rec_queued_rt_tests {
    use super::*;

    #[test]
    fn mod_mix_efectivo_viaja_audio_a_gui() {
        let rt = RtStore::new();
        rt.set_mod_mix(3, 0.82, -0.35, 0.6);
        assert!((rt.mod_volume(3) - 0.82).abs() < 1e-6);
        assert!((rt.mod_pan(3) + 0.35).abs() < 1e-6);
        assert!((rt.mod_send1(3) - 0.6).abs() < 1e-6);
        assert!(
            rt.mod_volume(2).is_nan(),
            "sin publicar debe ser «sin dato»"
        );
        rt.set_mod_groove_master(0.67);
        assert!((rt.mod_groove_master() - 0.67).abs() < 1e-6);
    }

    #[test]
    fn valores_de_fuentes_viajan_audio_a_gui() {
        let rt = RtStore::new();
        rt.set_mod_source(0, 0, -0.42);
        rt.set_mod_source(1, 3, 0.87);
        assert!((rt.mod_source(0, 0) + 0.42).abs() < 1e-6);
        assert!((rt.mod_source(1, 3) - 0.87).abs() < 1e-6);
        assert!(
            rt.mod_source(0, 1).is_nan(),
            "sin publicar debe ser «sin dato»"
        );
    }

    #[test]
    fn roundtrip_de_todos_los_estados() {
        for s in [
            ClipState::Empty,
            ClipState::Triggered,
            ClipState::Playing,
            ClipState::Stopping,
            ClipState::Recording,
            ClipState::Overdubbing,
            ClipState::RecQueued,
        ] {
            assert_eq!(decode_state(encode_state(s)), s);
        }
    }
}
