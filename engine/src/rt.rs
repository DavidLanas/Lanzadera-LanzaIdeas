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
    /// Máximo acumulado por el audio desde la última lectura de la GUI.
    peak_in: [AtomicU32; MAX_TRACKS + 1],
    groove_peak_in: AtomicU32,
    /// Raya de pico retenido y el tiempo que le queda quieta (pistas, master, Groove).
    peak_hold: [AtomicU32; MAX_TRACKS + 2],
    hold_left: [AtomicU32; MAX_TRACKS + 2],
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
    /// Analizador del inspector: canal observado y su señal post-EQ.
    eq_tap: AtomicU32,
    eq_write: AtomicU32,
    eq_ring: [AtomicU32; SPECTRUM_RING],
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
            peak_in: std::array::from_fn(|_| AtomicU32::new(0)),
            groove_peak_in: AtomicU32::new(0),
            peak_hold: std::array::from_fn(|_| AtomicU32::new(0)),
            hold_left: std::array::from_fn(|_| AtomicU32::new(0)),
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
            eq_tap: AtomicU32::new(u32::MAX),
            eq_write: AtomicU32::new(0),
            eq_ring: std::array::from_fn(|_| AtomicU32::new(0)),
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
    /// Audio: publica el pico de un bloque. Se acumula el máximo para que la
    /// GUI no pierda bloques entre dos fotogramas.
    pub fn set_peak(&self, t: usize, v: f32) {
        accumulate(&self.peak_in[t], v);
    }
    /// Nivel ya suavizado que se dibuja (se actualiza en `update_meters`).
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
    /// GUI, una vez por fotograma: aplica la balística a todos los medidores.
    /// Devuelve `true` mientras alguno siga en movimiento.
    pub fn update_meters(&self, dt: f32) -> bool {
        let dt = dt.clamp(0.0, 0.1);
        let mut moving = false;
        for i in 0..MAX_TRACKS + 2 {
            let (input, shown) = if i <= MAX_TRACKS {
                (&self.peak_in[i], &self.peak[i])
            } else {
                (&self.groove_peak_in, &self.groove_peak)
            };
            let new = f32::from_bits(input.swap(0, Ordering::Relaxed));
            let old = f32::from_bits(shown.load(Ordering::Relaxed));
            let level = meter_step(old, new, dt);
            shown.store(level.to_bits(), Ordering::Relaxed);

            let hold = f32::from_bits(self.peak_hold[i].load(Ordering::Relaxed));
            let left = f32::from_bits(self.hold_left[i].load(Ordering::Relaxed));
            let (hold, left) = if new >= hold && new > 0.0 {
                (new, HOLD_SECONDS)
            } else if left > 0.0 {
                (hold, left - dt)
            } else {
                (meter_step(hold, level, dt), 0.0)
            };
            self.peak_hold[i].store(hold.to_bits(), Ordering::Relaxed);
            self.hold_left[i].store(left.to_bits(), Ordering::Relaxed);
            moving |= level > 0.0 || hold > 0.0;
        }
        moving
    }
    /// Pico retenido de una pista o del master.
    pub fn peak_hold(&self, t: usize) -> f32 {
        f32::from_bits(self.peak_hold[t].load(Ordering::Relaxed))
    }

    pub fn set_groove_peak(&self, v: f32) {
        accumulate(&self.groove_peak_in, v);
    }
    pub fn groove_peak(&self) -> f32 {
        f32::from_bits(self.groove_peak.load(Ordering::Relaxed))
    }

    /// Elige el canal que alimenta el analizador del EQ (pista o bus Groove).
    pub fn set_eq_tap(&self, channel: usize) {
        if self.eq_tap.swap(channel as u32, Ordering::Relaxed) != channel as u32 {
            for s in &self.eq_ring {
                s.store(0, Ordering::Relaxed);
            }
        }
    }
    #[inline]
    pub fn eq_tap(&self) -> usize {
        self.eq_tap.load(Ordering::Relaxed) as usize
    }
    #[inline]
    pub fn push_eq_sample(&self, v: f32) {
        let i = (self.eq_write.load(Ordering::Relaxed) as usize) % SPECTRUM_RING;
        self.eq_ring[i].store(v.to_bits(), Ordering::Relaxed);
        self.eq_write
            .store(((i + 1) % SPECTRUM_RING) as u32, Ordering::Relaxed);
    }
    /// Copia las muestras más recientes y devuelve la frecuencia de muestreo.
    pub fn eq_snapshot(&self, out: &mut [f32]) -> u32 {
        let n = out.len().min(SPECTRUM_RING);
        let end = self.eq_write.load(Ordering::Relaxed) as usize % SPECTRUM_RING;
        for k in 0..n {
            let idx = (end + SPECTRUM_RING - n + k) % SPECTRUM_RING;
            out[k] = f32::from_bits(self.eq_ring[idx].load(Ordering::Relaxed));
        }
        self.spec_sample_rate.load(Ordering::Relaxed).max(1)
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

/// Velocidad de caída: constante en dB, para que el ojo la vea uniforme.
const RELEASE_DB_PER_S: f32 = 26.0;
const HOLD_SECONDS: f32 = 1.2;
/// Por debajo de -60 dB el medidor está en reposo.
const SILENCE: f32 = 0.001;

fn accumulate(slot: &AtomicU32, v: f32) {
    // Para f32 no negativos el orden de los bits coincide con el numérico.
    if v.is_finite() && v > 0.0 {
        slot.fetch_max(v.to_bits(), Ordering::Relaxed);
    }
}

fn meter_step(old: f32, input: f32, dt: f32) -> f32 {
    // Subida instantánea (no se subestima ningún pico); solo se suaviza la caída.
    let level = (old * 10f32.powf(-RELEASE_DB_PER_S * dt / 20.0)).max(input);
    if level < SILENCE {
        0.0
    } else {
        level
    }
}

#[cfg(test)]
mod meter_tests {
    use super::*;

    #[test]
    fn no_pierde_picos_entre_fotogramas() {
        let rt = RtStore::new();
        rt.set_peak(0, 0.9);
        rt.set_peak(0, 0.1);
        rt.update_meters(0.1);
        assert!(rt.peak(0) > 0.85);
    }

    /// Señal constante, bloques cada 21 ms y fotogramas cada 16 ms: sin parpadeo.
    #[test]
    fn senal_constante_no_parpadea() {
        let rt = RtStore::new();
        let (mut block_t, mut low, mut high) = (0.0f32, 1.0f32, 0.0f32);
        for frame in 0..600 {
            let now = frame as f32 * 0.016;
            while block_t <= now {
                rt.set_peak(0, 0.5);
                block_t += 0.021;
            }
            rt.update_meters(0.016);
            low = low.min(rt.peak(0));
            high = high.max(rt.peak(0));
        }
        let ripple = 20.0 * (high / low).log10();
        assert!(ripple < 0.5, "vaivén de {ripple} dB");
    }

    #[test]
    fn la_caida_es_uniforme_aunque_falten_bloques() {
        let rt = RtStore::new();
        rt.set_peak(0, 1.0);
        rt.update_meters(0.1);
        let start = rt.peak(0);
        for _ in 0..30 {
            rt.update_meters(1.0 / 60.0);
        }
        let fallen = 20.0 * (rt.peak(0) / start).log10();
        assert!((fallen + 13.0).abs() < 0.1, "cayó {fallen} dB");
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
