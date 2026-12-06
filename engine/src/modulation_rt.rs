// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Evaluador de modulación en tiempo real.
//!
//! Lee solo el snapshot POD publicado por `SessionAudio`; no hace locks,
//! asignaciones ni E/S. Los valores base del modelo NEVER se modifican:
//! cada bloque se calcula `base + offset` y se entrega al destino.

use std::sync::atomic::{AtomicU16, AtomicU32, Ordering};

use lanzadera_core::audio_state::SessionAudio;
use lanzadera_core::modulation::{
    ModCurve, ModPatchRt, ModRoutingRt, ModSourceRt, MAX_MOD_SOURCES_PER_TRACK,
    MOD_GROOVE_FX_FILTER, MOD_GROOVE_FX_PERFORM, MOD_GROOVE_FX_PITCH, MOD_GROOVE_MASTER,
    MOD_MIXER_PAN, MOD_MIXER_SEND_BASE, MOD_MIXER_VOLUME, MOD_SOURCE_ADSR, MOD_SOURCE_MIDI,
    MOD_TARGET_GROOVE, MOD_TARGET_MIXER,
};
use lanzadera_core::{MAX_TRACKS, TICKS_PER_BAR};

const WAVE_TRIANGLE: u8 = 1;
const WAVE_SAW: u8 = 2;
const WAVE_SQUARE: u8 = 3;
const WAVE_RANDOM: u8 = 4;

const KIND_RANDOM_HOLD: u8 = 1;

/// Fases de una envolvente ADSR. `Idle` = sin nota; `Release` = cola.
const ENV_IDLE: u8 = 0;
const ENV_ATTACK: u8 = 1;
const ENV_DECAY: u8 = 2;
const ENV_SUSTAIN: u8 = 3;
const ENV_RELEASE: u8 = 4;

/// Banco de control-change entrante, escrito por el hilo MIDI y leído por el
/// hilo de audio sin locks. Cada celda guarda `valor + 1`: cero significa
/// "todavía no llegó nada" y se lee como centro (64), de modo que una fuente
/// MIDI sin evento previo no desplaza el destino.
pub struct MidiCcBank {
    cells: [AtomicU16; 16 * 128],
    /// Último CC recibido, para «Aprender» desde la UI. Guarda `empaquetado + 1`
    /// para distinguir canal 0 / CC 0 de "nada recibido".
    last: AtomicU32,
}

impl Default for MidiCcBank {
    fn default() -> Self {
        Self {
            cells: std::array::from_fn(|_| AtomicU16::new(0)),
            last: AtomicU32::new(0),
        }
    }
}

impl MidiCcBank {
    #[inline]
    pub fn set(&self, channel: u8, cc: u8, value: u8) {
        if channel >= 16 || cc >= 128 {
            return;
        }
        self.cells[channel as usize * 128 + cc as usize].store(value as u16 + 1, Ordering::Relaxed);
        self.last
            .store((((channel as u32) << 8) | cc as u32) + 1, Ordering::Relaxed);
    }

    /// Consume el último CC recibido (canal, número). Lo usa el botón Aprender.
    #[inline]
    pub fn take_last(&self) -> Option<(u8, u8)> {
        let raw = self.last.swap(0, Ordering::Relaxed);
        if raw == 0 {
            None
        } else {
            let packed = raw - 1;
            Some(((packed >> 8) as u8, (packed & 0xFF) as u8))
        }
    }

    /// Valor normalizado 0..1. Sin evento previo devuelve el centro (0.5).
    #[inline]
    pub fn get(&self, channel: u8, cc: u8) -> f32 {
        if channel >= 16 || cc >= 128 {
            return 0.5;
        }
        let raw = self.cells[channel as usize * 128 + cc as usize].load(Ordering::Relaxed);
        if raw == 0 {
            0.5
        } else {
            (raw - 1) as f32 / 127.0
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ModRuntime {
    /// Reloj libre en ticks cuando el transporte está parado (audición/MIDI in).
    free_ticks: f32,
    /// Fase libre (0..1) para fuentes no sincronizadas.
    phase: [[f32; MAX_MOD_SOURCES_PER_TRACK]; MAX_TRACKS],
    /// Paso y valor cacheado de Random/S&H (evita recalcular cada bloque).
    hold_step: [[u32; MAX_MOD_SOURCES_PER_TRACK]; MAX_TRACKS],
    hold_value: [[f32; MAX_MOD_SOURCES_PER_TRACK]; MAX_TRACKS],
    /// Valor de cada fuente ya formateado (bipolar/unipolar) para este bloque.
    values: [[f32; MAX_MOD_SOURCES_PER_TRACK]; MAX_TRACKS],

    /// Notas sostenidas por pista (bits 0..127). Un note-off solo libera la
    /// envolvente cuando se suelta la última nota.
    held: [u128; MAX_TRACKS],
    /// Velocidad de la última nota que disparó el ataque (0..1).
    note_vel: [f32; MAX_TRACKS],
    env_phase: [[u8; MAX_MOD_SOURCES_PER_TRACK]; MAX_TRACKS],
    env_level: [[f32; MAX_MOD_SOURCES_PER_TRACK]; MAX_TRACKS],
    /// Nivel en el momento del note-off: `release` es el tiempo desde ahí a 0.
    env_release_from: [[f32; MAX_MOD_SOURCES_PER_TRACK]; MAX_TRACKS],
}

/// Resultados agregados por bloque, listos para aplicar a mezcla/Groove.
#[derive(Clone, Copy, Debug, Default)]
pub struct ModMix {
    pub volume: [f32; MAX_TRACKS],
    pub pan: [f32; MAX_TRACKS],
    pub sends: [[f32; 4]; MAX_TRACKS],
    pub groove_master: f32,
    pub groove_fx_pitch: f32,
    pub groove_fx_filter: f32,
    pub groove_fx_perform: f32,
}

impl Default for ModRuntime {
    fn default() -> Self {
        Self {
            free_ticks: 0.0,
            phase: [[0.0; MAX_MOD_SOURCES_PER_TRACK]; MAX_TRACKS],
            hold_step: [[u32::MAX; MAX_MOD_SOURCES_PER_TRACK]; MAX_TRACKS],
            hold_value: [[0.0; MAX_MOD_SOURCES_PER_TRACK]; MAX_TRACKS],
            values: [[0.0; MAX_MOD_SOURCES_PER_TRACK]; MAX_TRACKS],
            held: [0; MAX_TRACKS],
            note_vel: [0.8; MAX_TRACKS],
            env_phase: [[ENV_IDLE; MAX_MOD_SOURCES_PER_TRACK]; MAX_TRACKS],
            env_level: [[0.0; MAX_MOD_SOURCES_PER_TRACK]; MAX_TRACKS],
            env_release_from: [[0.0; MAX_MOD_SOURCES_PER_TRACK]; MAX_TRACKS],
        }
    }
}

impl ModRuntime {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// El funnel de notas del motor llama a estos tres métodos. Todo POD y
    /// sin locks: los bits son 128 notas por pista y las fases son índices u8.

    #[inline]
    pub fn note_on(&mut self, track: usize, note: u8, vel: u8) {
        if track >= MAX_TRACKS || note > 127 {
            return;
        }
        let t = track;
        self.held[t] |= 1u128 << note;
        self.note_vel[t] = (vel as f32 / 127.0).clamp(0.0, 1.0);
        // Cada note-on reinicia el ataque (las fuentes no ADSR ignoran estos
        // arrays). Si veníamos de release, el ataque continúa desde el nivel
        // actual en vez de saltar a 0.
        for i in 0..MAX_MOD_SOURCES_PER_TRACK {
            self.env_phase[t][i] = ENV_ATTACK;
        }
    }

    #[inline]
    pub fn note_off(&mut self, track: usize, note: u8) {
        if track >= MAX_TRACKS || note > 127 {
            return;
        }
        let t = track;
        self.held[t] &= !(1u128 << note);
        if self.held[t] == 0 {
            for i in 0..MAX_MOD_SOURCES_PER_TRACK {
                if self.env_phase[t][i] != ENV_IDLE {
                    self.env_release_from[t][i] = self.env_level[t][i];
                    self.env_phase[t][i] = ENV_RELEASE;
                }
            }
        }
    }

    #[inline]
    pub fn all_off(&mut self, track: usize) {
        if track >= MAX_TRACKS {
            return;
        }
        self.held[track] = 0;
        for i in 0..MAX_MOD_SOURCES_PER_TRACK {
            if self.env_phase[track][i] != ENV_IDLE {
                self.env_release_from[track][i] = self.env_level[track][i];
                self.env_phase[track][i] = ENV_RELEASE;
            }
        }
    }

    /// Evalúa todas las fuentes del snapshot. `global_ticks` es el reloj del
    /// transporte (para LFO sync); si no suena, sigue avanzando para S&H sync.
    pub fn eval_block(
        &mut self,
        audio: &SessionAudio,
        frames: usize,
        sample_rate: f32,
        global_ticks: u32,
    ) {
        self.eval_block_with_cc(audio, frames, sample_rate, global_ticks, None);
    }

    /// Igual que `eval_block`, pero con el banco de CC entrante. `None` deja
    /// las fuentes MIDI en su valor neutro (centro).
    pub fn eval_block_with_cc(
        &mut self,
        audio: &SessionAudio,
        frames: usize,
        sample_rate: f32,
        global_ticks: u32,
        cc: Option<&MidiCcBank>,
    ) {
        let dt = frames as f32 / sample_rate.max(1.0);
        self.free_ticks += dt * audio.tempo.max(1.0) as f32 * TICKS_PER_BAR as f32 / 60.0;
        let transport_ticks = if audio.playing {
            global_ticks
        } else {
            self.free_ticks as u32
        };
        for t in 0..MAX_TRACKS {
            let patch = &audio.mod_snapshot.patches[t];
            for i in 0..patch.source_count as usize {
                let s = &patch.sources[i];
                let mut v = if s.enabled {
                    self.source_value(s, t, i, dt, transport_ticks, cc)
                } else {
                    0.0
                };
                v *= s.depth;
                if !s.bipolar {
                    v = v * 0.5 + 0.5;
                }
                self.values[t][i] = v.clamp(-1.0, 1.0);
            }
        }
    }

    #[inline]
    fn source_value(
        &mut self,
        s: &ModSourceRt,
        t: usize,
        i: usize,
        dt: f32,
        global_ticks: u32,
        cc: Option<&MidiCcBank>,
    ) -> f32 {
        if s.kind == MOD_SOURCE_MIDI {
            // El CC llega 0..1; lo centramos para reutilizar la conversión
            // bipolar/unipolar de `eval_block` (CC 64 = 0, CC 0 = -1).
            let unit = cc.map(|b| b.get(s.midi_channel, s.midi_cc)).unwrap_or(0.5);
            return unit * 2.0 - 1.0;
        }

        if !s.sync {
            self.phase[t][i] = (self.phase[t][i] + dt * s.rate.abs()) % 1.0;
        }
        let phase = if s.sync {
            let cycle_ticks = (s.bars.max(0.25) * TICKS_PER_BAR as f32).max(1.0);
            let raw = global_ticks as f32 / cycle_ticks;
            raw - raw.floor()
        } else {
            self.phase[t][i]
        };
        let shifted = (phase + s.phase) % 1.0;

        if s.kind == MOD_SOURCE_ADSR {
            return self.adsr_value(s, t, i, dt);
        }

        if s.kind == KIND_RANDOM_HOLD || s.wave == WAVE_RANDOM {
            let step = if s.sync {
                let cycle_ticks = (s.bars.max(0.25) * TICKS_PER_BAR as f32).max(1.0);
                (global_ticks as f32 / (cycle_ticks / 4.0)) as u32
            } else {
                (self.phase[t][i] * 4.0) as u32
            };
            if step != self.hold_step[t][i] {
                self.hold_step[t][i] = step;
                self.hold_value[t][i] = hash_bipolar(s.seed, step);
            }
            return self.hold_value[t][i];
        }

        match s.wave {
            WAVE_TRIANGLE => 1.0 - 4.0 * (shifted - 0.5).abs(),
            WAVE_SAW => 2.0 * shifted - 1.0,
            WAVE_SQUARE => {
                if shifted < 0.5 {
                    1.0
                } else {
                    -1.0
                }
            }
            _ => (shifted * std::f32::consts::TAU).sin(),
        }
    }

    /// ADSR por bloque: la envolvente avanza `dt` segundos para cada fuente.
    /// El pico escala con la velocidad de la nota (0.25..1) para que las notas
    /// suaves modulen menos; `depth` se aplica después en `eval_block`.
    #[inline]
    fn adsr_value(&mut self, s: &ModSourceRt, t: usize, i: usize, dt: f32) -> f32 {
        let peak = 0.25 + 0.75 * self.note_vel[t];
        let sus = s.sustain.clamp(0.0, 1.0) * peak;
        let mut level = self.env_level[t][i];
        match self.env_phase[t][i] {
            ENV_IDLE => level = 0.0,
            ENV_ATTACK => {
                level += dt / s.attack.max(0.001) * peak;
                if level >= peak {
                    level = peak;
                    self.env_phase[t][i] = ENV_DECAY;
                }
            }
            ENV_DECAY => {
                let span = (peak - sus).max(0.0001);
                level -= dt / s.decay.max(0.001) * span;
                if level <= sus {
                    level = sus;
                    self.env_phase[t][i] = ENV_SUSTAIN;
                }
            }
            ENV_SUSTAIN => level = sus,
            ENV_RELEASE => {
                let from = self.env_release_from[t][i];
                level -= dt / s.release.max(0.001) * from;
                if level <= 0.0 {
                    level = 0.0;
                    self.env_phase[t][i] = ENV_IDLE;
                }
            }
            _ => {
                level = 0.0;
                self.env_phase[t][i] = ENV_IDLE;
            }
        }
        self.env_level[t][i] = level;
        level
    }

    /// Valor ya formateado de una fuente por índice, para publicarlo a la GUI.
    #[inline]
    pub fn value(&self, t: usize, i: usize) -> f32 {
        if t >= MAX_TRACKS || i >= MAX_MOD_SOURCES_PER_TRACK {
            return 0.0;
        }
        self.values[t][i]
    }

    /// Valor de una fuente por ID estable dentro del parche de una pista.
    #[inline]
    pub fn source(&self, patch: &ModPatchRt, t: usize, source_id: u32) -> f32 {
        for i in 0..patch.source_count as usize {
            if patch.sources[i].id == source_id {
                return self.values[t][i];
            }
        }
        0.0
    }

    /// Offset normalizado de una ruta. El rango `min..max` acota el barrido.
    #[inline]
    pub fn routing_offset(&self, patch: &ModPatchRt, t: usize, r: &ModRoutingRt) -> f32 {
        if !r.enabled {
            return 0.0;
        }
        let src = self.source(patch, t, r.source_id);
        let shaped = ModCurve::from_u8(r.curve).apply(src) * r.amount;
        shaped * (r.max - r.min).abs()
    }

    /// Aplica los destinos de mezcla/Groove sobre los valores base del snapshot.
    pub fn mix(&self, audio: &SessionAudio) -> ModMix {
        let mut out = ModMix {
            volume: [0.0; MAX_TRACKS],
            pan: [0.0; MAX_TRACKS],
            sends: [[0.0; 4]; MAX_TRACKS],
            groove_master: audio.groove_master,
            groove_fx_pitch: audio.groove_fx_pitch,
            groove_fx_filter: audio.groove_fx_filter,
            groove_fx_perform: audio.groove_fx_perform,
        };
        for ti in 0..audio.track_count as usize {
            out.volume[ti] = audio.tracks[ti].volume;
            out.pan[ti] = audio.tracks[ti].pan;
            out.sends[ti] = audio.tracks[ti].sends;
        }
        for ti in 0..audio.track_count as usize {
            let patch = &audio.mod_snapshot.patches[ti];
            for ri in 0..patch.routing_count as usize {
                let r = &patch.routings[ri];
                let off = self.routing_offset(patch, ti, r);
                if off == 0.0 {
                    continue;
                }
                match r.target_kind {
                    MOD_TARGET_MIXER => {
                        let tt = r.target_track as usize;
                        if tt >= audio.track_count as usize {
                            continue;
                        }
                        match r.target_sub {
                            MOD_MIXER_VOLUME => {
                                out.volume[tt] = (out.volume[tt] + off).clamp(0.0, 1.0)
                            }
                            MOD_MIXER_PAN => out.pan[tt] = (out.pan[tt] + off).clamp(-1.0, 1.0),
                            s if s >= MOD_MIXER_SEND_BASE => {
                                let si = (s - MOD_MIXER_SEND_BASE) as usize;
                                if si < 4 {
                                    out.sends[tt][si] = (out.sends[tt][si] + off).clamp(0.0, 1.0);
                                }
                            }
                            _ => {}
                        }
                    }
                    MOD_TARGET_GROOVE => match r.target_sub {
                        MOD_GROOVE_MASTER => {
                            out.groove_master = (out.groove_master + off).clamp(0.0, 2.0)
                        }
                        MOD_GROOVE_FX_PITCH => {
                            out.groove_fx_pitch = (out.groove_fx_pitch + off).clamp(0.0, 1.0)
                        }
                        MOD_GROOVE_FX_FILTER => {
                            out.groove_fx_filter = (out.groove_fx_filter + off).clamp(0.0, 1.0)
                        }
                        MOD_GROOVE_FX_PERFORM => {
                            out.groove_fx_perform = (out.groove_fx_perform + off).clamp(0.0, 1.0)
                        }
                        _ => {}
                    },
                    _ => {}
                }
            }
        }
        out
    }

    /// Busca el valor base de un parámetro por identidad estable.
    #[inline]
    pub fn param_base(
        audio: &SessionAudio,
        track: usize,
        dev_kind: u8,
        slot_uid: u64,
        native_id: u32,
    ) -> Option<f32> {
        audio.mod_snapshot.param_bases[..audio.mod_snapshot.param_base_count]
            .iter()
            .find(|p| {
                p.track as usize == track
                    && p.dev_kind == dev_kind
                    && p.slot_uid == slot_uid
                    && p.native_id == native_id
            })
            .map(|p| p.base)
    }
}

/// Hash determinista para Random/S&H. Mezcla multiplicativa de xorshift;
/// produce f32 en [-1, 1] sin estado mutable ni asignaciones.
#[inline]
fn hash_bipolar(seed: u64, step: u32) -> f32 {
    let mut x = seed ^ (step as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    x ^= x >> 30;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    let unit = ((x >> 11) as f32) / ((1u64 << 53) as f32);
    unit * 2.0 - 1.0
}

/// Mappings de una macro concretos en el snapshot (iterador POD, sin alloc).
#[inline]
pub fn macro_mappings<'a>(
    audio: &'a SessionAudio,
    track: usize,
    dev_kind: u8,
    slot_uid: u64,
    page: u8,
    slot: u8,
) -> impl Iterator<Item = &'a lanzadera_core::ModMacroRt> + 'a {
    audio.mod_snapshot.macros[..audio.mod_snapshot.macro_count]
        .iter()
        .filter(move |m| {
            m.track as usize == track
                && m.dev_kind == dev_kind
                && m.slot_uid == slot_uid
                && m.page == page
                && m.slot == slot
                && m.enabled
        })
}

pub const MAX_MOD_PARAM_UPDATES: usize = 128;

#[derive(Clone, Copy, Debug, Default)]
pub struct ModParamOffset {
    pub track: usize,
    pub dev_kind: u8,
    pub slot: u8,
    pub slot_uid: u64,
    pub native_id: u32,
    pub offset: f32,
}

/// Acumulador fijo: varias rutas pueden apuntar al mismo parámetro; se suman
/// antes de escribirlo en el plugin para que la última no pise a la anterior.
#[derive(Clone, Debug)]
pub struct ModParamAccum {
    pub entries: [ModParamOffset; MAX_MOD_PARAM_UPDATES],
    pub count: usize,
}

impl Default for ModParamAccum {
    fn default() -> Self {
        Self {
            entries: [ModParamOffset::default(); MAX_MOD_PARAM_UPDATES],
            count: 0,
        }
    }
}

impl ModParamAccum {
    pub fn add(
        &mut self,
        track: usize,
        dev_kind: u8,
        slot: u8,
        slot_uid: u64,
        native_id: u32,
        offset: f32,
    ) {
        if native_id == 0 || offset == 0.0 {
            return;
        }
        if let Some(e) = self.entries[..self.count].iter_mut().find(|e| {
            e.track == track
                && e.dev_kind == dev_kind
                && e.slot_uid == slot_uid
                && e.native_id == native_id
        }) {
            e.offset += offset;
            return;
        }
        if self.count >= MAX_MOD_PARAM_UPDATES {
            return;
        }
        self.entries[self.count] = ModParamOffset {
            track,
            dev_kind,
            slot,
            slot_uid,
            native_id,
            offset,
        };
        self.count += 1;
    }
}

impl ModRuntime {
    /// Recorre todas las rutas y deja en `out` los offsets de parámetro ya
    /// acumulados y resueltos a IDs nativos (incluye las rutas a macros).
    pub fn collect_param_offsets(&self, audio: &SessionAudio, out: &mut ModParamAccum) {
        for t in 0..audio.track_count as usize {
            let patch = &audio.mod_snapshot.patches[t];
            for ri in 0..patch.routing_count as usize {
                let r = &patch.routings[ri];
                if !r.enabled {
                    continue;
                }
                let off = self.routing_offset(patch, t, r);
                match r.target_kind {
                    lanzadera_core::modulation::MOD_TARGET_PARAM => {
                        if r.native_id == 0 {
                            continue;
                        }
                        out.add(t, r.dev_kind, r.slot, r.slot_uid, r.native_id, off);
                    }
                    lanzadera_core::modulation::MOD_TARGET_MACRO => {
                        for m in
                            macro_mappings(audio, t, r.dev_kind, r.slot_uid, r.target_sub, r.slot)
                        {
                            out.add(
                                t,
                                m.dev_kind,
                                m.dev_slot,
                                m.slot_uid,
                                m.native_id,
                                (m.max - m.min) * off,
                            );
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lanzadera_core::modulation::{
        GrooveModTarget, ModPatch, ModRouting, ModSourceKind, ModTarget,
    };
    use lanzadera_core::SessionState;

    #[test]
    fn lfo_sincronizado_es_periodico() {
        let mut st = SessionState::default();
        st.playing = true;
        let id = st.tracks[0]
            .modulation
            .add_source(ModSourceKind::Lfo)
            .unwrap();
        st.tracks[0].modulation.routings.push(ModRouting::new(
            id,
            ModTarget::Groove(GrooveModTarget::FxPitch),
        ));
        let audio = SessionAudio::from_state(&st);
        let mut rt = ModRuntime::default();
        rt.eval_block(&audio, 128, 48000.0, 0);
        let a = rt.source(&audio.mod_snapshot.patches[0], 0, id);
        rt.eval_block(&audio, 128, 48000.0, TICKS_PER_BAR as u32);
        let b = rt.source(&audio.mod_snapshot.patches[0], 0, id);
        assert!((a - b).abs() < 1e-5, "{a} vs {b}");
    }

    #[test]
    fn modulo_no_escribe_valor_base() {
        let mut st = SessionState::default();
        st.groove_fx_pitch = 0.5;
        let id = st.tracks[0]
            .modulation
            .add_source(ModSourceKind::Lfo)
            .unwrap();
        st.tracks[0].modulation.routings.push(ModRouting::new(
            id,
            ModTarget::Groove(GrooveModTarget::FxPitch),
        ));
        let before = st.groove_fx_pitch;
        let audio = SessionAudio::from_state(&st);
        let mut rt = ModRuntime::default();
        rt.eval_block(&audio, 128, 48000.0, 120);
        let mix = rt.mix(&audio);
        assert!(mix.groove_fx_pitch <= 1.0);
        assert_eq!(st.groove_fx_pitch, before);
    }

    fn fuente_constante(st: &mut SessionState) -> u32 {
        use lanzadera_core::modulation::{ModSourceParams, ModWave};
        let id = st.tracks[0]
            .modulation
            .add_source(ModSourceKind::Lfo)
            .unwrap();
        let mut p = ModSourceParams::default();
        p.wave = ModWave::Square;
        p.phase = 0.0;
        p.depth = 1.0;
        p.bipolar = true;
        p.sync = true;
        st.apply_mod_cmd(lanzadera_core::ModCmd::SetSourceParams {
            track: 0,
            id,
            params: p,
        });
        id
    }

    #[test]
    fn ruta_a_parametro_de_device_usa_su_catalogo() {
        use lanzadera_core::modulation::{ModCurve, ModRouting};
        use lanzadera_core::remote::DeviceRef;

        let mut st = SessionState::default();
        let uid = 77;
        st.tracks[0]
            .remote_controls
            .ensure_container(DeviceRef::Fx { slot_uid: uid });
        let c = st.tracks[0]
            .remote_controls
            .container_mut(DeviceRef::Fx { slot_uid: uid })
            .unwrap();
        c.params.push(("123".into(), "Cutoff".into(), 0.2));
        let id = fuente_constante(&mut st);
        let mut r = ModRouting::new(
            id,
            ModTarget::Param(lanzadera_core::ParamTarget {
                device: DeviceRef::Fx { slot_uid: uid },
                param_id: "123".into(),
                slot: 0,
            }),
        );
        r.curve = ModCurve::Positive;
        r.max = 0.5;
        st.apply_mod_cmd(lanzadera_core::ModCmd::AddOrUpdateRouting {
            track: 0,
            routing: r,
        });

        let audio = SessionAudio::from_state(&st);
        let mut rt = ModRuntime::default();
        rt.eval_block(&audio, 128, 48000.0, 0);
        let mut acc = ModParamAccum::default();
        rt.collect_param_offsets(&audio, &mut acc);
        assert_eq!(acc.count, 1);
        assert_eq!(acc.entries[0].native_id, 123);
        assert!((acc.entries[0].offset - 0.5).abs() < 1e-5);
        assert_eq!(ModRuntime::param_base(&audio, 0, 2, uid, 123), Some(0.2));
    }

    #[test]
    fn ruta_a_macro_expande_sus_mappings() {
        use lanzadera_core::modulation::ModRouting;
        use lanzadera_core::remote::{DeviceRef, MacroMapping, MappingCurve, ParamTarget};

        let mut st = SessionState::default();
        st.tracks[0]
            .remote_controls
            .ensure_container(DeviceRef::Instrument);
        let c = st.tracks[0]
            .remote_controls
            .container_mut(DeviceRef::Instrument)
            .unwrap();
        c.params.push(("321".into(), "Resonance".into(), 0.2));
        c.pages[0].slots[0].add_or_update_mapping(MacroMapping {
            target: ParamTarget {
                device: DeviceRef::Instrument,
                param_id: "321".into(),
                slot: 0,
            },
            min: 0.2,
            max: 0.8,
            curve: MappingCurve::Linear,
            enabled: true,
        });
        let id = fuente_constante(&mut st);
        let mut r = ModRouting::new(
            id,
            ModTarget::Macro {
                track: 0,
                device: DeviceRef::Instrument,
                page: 0,
                slot: 0,
            },
        );
        r.max = 0.5;
        st.apply_mod_cmd(lanzadera_core::ModCmd::AddOrUpdateRouting {
            track: 0,
            routing: r,
        });

        let audio = SessionAudio::from_state(&st);
        let mut rt = ModRuntime::default();
        rt.eval_block(&audio, 128, 48000.0, 0);
        let mut acc = ModParamAccum::default();
        rt.collect_param_offsets(&audio, &mut acc);
        assert_eq!(acc.count, 1);
        assert_eq!(acc.entries[0].native_id, 321);
        assert!((acc.entries[0].offset - 0.3).abs() < 1e-5);
    }

    fn sesion_con_adsr() -> (SessionState, u32) {
        use lanzadera_core::modulation::{AdsrParams, ModSourceParams};
        use lanzadera_core::ModCmd;
        let mut st = SessionState::default();
        let id = st.tracks[0]
            .modulation
            .add_source(ModSourceKind::Adsr)
            .unwrap();
        let mut p = ModSourceParams::default();
        p.adsr = AdsrParams {
            attack: 0.1,
            decay: 0.1,
            sustain: 0.5,
            release: 0.1,
        };
        st.apply_mod_cmd(ModCmd::SetSourceParams {
            track: 0,
            id,
            params: p,
        });
        (st, id)
    }

    #[test]
    fn adsr_ataca_sostiene_y_suelta() {
        let (st, id) = sesion_con_adsr();
        let audio = SessionAudio::from_state(&st);
        let mut rt = ModRuntime::default();
        let value = |rt: &ModRuntime| rt.source(&audio.mod_snapshot.patches[0], 0, id);

        assert_eq!(value(&rt), 0.0);
        rt.note_on(0, 60, 127);
        rt.eval_block(&audio, 128, 48000.0, 0);
        let a = value(&rt);
        assert!(a > 0.0 && a < 1.0, "ataque={a}");

        for _ in 0..80 {
            rt.eval_block(&audio, 128, 48000.0, 0);
        }
        let s = value(&rt);
        assert!((s - 0.5).abs() < 1e-4, "sustain={s}");

        rt.note_off(0, 60);
        rt.eval_block(&audio, 128, 48000.0, 0);
        let r = value(&rt);
        assert!(r < 0.5 && r > 0.0, "release={r}");

        for _ in 0..60 {
            rt.eval_block(&audio, 128, 48000.0, 0);
        }
        assert_eq!(value(&rt), 0.0);
    }

    #[test]
    fn adsr_espera_al_ultimo_note_off() {
        let (st, id) = sesion_con_adsr();
        let audio = SessionAudio::from_state(&st);
        let mut rt = ModRuntime::default();
        let value = |rt: &ModRuntime| rt.source(&audio.mod_snapshot.patches[0], 0, id);

        rt.note_on(0, 60, 127);
        rt.note_on(0, 64, 127);
        for _ in 0..80 {
            rt.eval_block(&audio, 128, 48000.0, 0);
        }
        assert!((value(&rt) - 0.5).abs() < 1e-4);

        rt.note_off(0, 60);
        for _ in 0..10 {
            rt.eval_block(&audio, 128, 48000.0, 0);
        }
        assert!((value(&rt) - 0.5).abs() < 1e-4, "aún queda una nota");

        rt.note_off(0, 64);
        for _ in 0..60 {
            rt.eval_block(&audio, 128, 48000.0, 0);
        }
        assert_eq!(value(&rt), 0.0);
    }

    #[test]
    fn adsr_modula_sin_escribir_el_valor_base() {
        use lanzadera_core::modulation::{MixerModTarget, ModRouting};
        let (mut st, id) = sesion_con_adsr();
        st.tracks[0].modulation.routings.push(ModRouting::new(
            id,
            ModTarget::Mixer {
                track: 0,
                control: MixerModTarget::Volume,
            },
        ));
        let before = st.tracks[0].volume;
        let audio = SessionAudio::from_state(&st);
        let mut rt = ModRuntime::default();
        rt.note_on(0, 60, 100);
        for _ in 0..80 {
            rt.eval_block(&audio, 128, 48000.0, 0);
        }
        let mix = rt.mix(&audio);
        assert!(mix.volume[0] > before, "{} vs {}", mix.volume[0], before);
        assert_eq!(st.tracks[0].volume, before);
    }

    #[test]
    fn random_hold_arranca_con_valor_hash() {
        let mut st = SessionState::default();
        st.playing = true;
        let id = st.tracks[0]
            .modulation
            .add_source(ModSourceKind::RandomHold)
            .unwrap();
        let audio = SessionAudio::from_state(&st);
        let mut rt = ModRuntime::default();
        rt.eval_block(&audio, 128, 48000.0, 0);
        assert_ne!(rt.source(&audio.mod_snapshot.patches[0], 0, id), 0.0);
    }

    #[test]
    fn valor_publicado_para_gui_corresponde_a_la_fuente() {
        let mut st = SessionState::default();
        st.playing = true;
        let id = st.tracks[0]
            .modulation
            .add_source(ModSourceKind::RandomHold)
            .unwrap();
        let audio = SessionAudio::from_state(&st);
        let mut rt = ModRuntime::default();
        rt.eval_block(&audio, 128, 48000.0, 0);
        let esperado = rt.source(&audio.mod_snapshot.patches[0], 0, id);
        assert!((rt.value(0, 0) - esperado).abs() < 1e-6);
        assert_eq!(rt.value(0, 1), 0.0);
    }

    #[test]
    fn fuentes_random_cambian_por_paso() {
        let mut p = ModPatch::default();
        let id = p.add_source(ModSourceKind::RandomHold).unwrap();
        assert_ne!(hash_bipolar(42, 0), hash_bipolar(42, 1));
        assert_eq!(hash_bipolar(42, 0), hash_bipolar(42, 0));
        assert_ne!(id, 0);
    }

    fn sesion_con_midi(bipolar: bool) -> (SessionState, u32) {
        use lanzadera_core::modulation::ModSourceParams;
        let mut st = SessionState::default();
        let id = st.tracks[0]
            .modulation
            .add_source(ModSourceKind::Midi)
            .unwrap();
        let mut p = ModSourceParams::default();
        p.midi_cc = 74;
        p.midi_channel = 2;
        p.bipolar = bipolar;
        st.apply_mod_cmd(lanzadera_core::ModCmd::SetSourceParams {
            track: 0,
            id,
            params: p,
        });
        (st, id)
    }

    #[test]
    fn fuente_midi_sigue_su_cc_y_canal() {
        let (st, id) = sesion_con_midi(true);
        let audio = SessionAudio::from_state(&st);
        let bank = MidiCcBank::default();
        let mut rt = ModRuntime::default();
        let value = |rt: &ModRuntime| rt.source(&audio.mod_snapshot.patches[0], 0, id);

        rt.eval_block_with_cc(&audio, 128, 48000.0, 0, Some(&bank));
        assert!(
            value(&rt).abs() < 1e-5,
            "sin CC debe ser neutro: {}",
            value(&rt)
        );

        bank.set(2, 74, 127);
        rt.eval_block_with_cc(&audio, 128, 48000.0, 0, Some(&bank));
        assert!((value(&rt) - 1.0).abs() < 1e-5, "{}", value(&rt));

        bank.set(2, 74, 0);
        rt.eval_block_with_cc(&audio, 128, 48000.0, 0, Some(&bank));
        assert!((value(&rt) + 1.0).abs() < 1e-5, "{}", value(&rt));

        bank.set(0, 74, 127);
        bank.set(2, 1, 127);
        rt.eval_block_with_cc(&audio, 128, 48000.0, 0, Some(&bank));
        assert!((value(&rt) + 1.0).abs() < 1e-5, "ignora otro canal/CC");
    }

    #[test]
    fn banco_cc_recuerda_el_ultimo_para_aprender() {
        let bank = MidiCcBank::default();
        assert_eq!(bank.take_last(), None);
        bank.set(0, 0, 12);
        assert_eq!(bank.take_last(), Some((0, 0)));
        assert_eq!(bank.take_last(), None);
        bank.set(15, 127, 1);
        assert_eq!(bank.take_last(), Some((15, 127)));
    }

    #[test]
    fn fuente_midi_unipolar_respeta_el_rango() {
        let (st, id) = sesion_con_midi(false);
        let audio = SessionAudio::from_state(&st);
        let bank = MidiCcBank::default();
        let mut rt = ModRuntime::default();
        let value = |rt: &ModRuntime| rt.source(&audio.mod_snapshot.patches[0], 0, id);

        bank.set(2, 74, 0);
        rt.eval_block_with_cc(&audio, 128, 48000.0, 0, Some(&bank));
        assert!(value(&rt).abs() < 1e-5, "{}", value(&rt));

        bank.set(2, 74, 64);
        rt.eval_block_with_cc(&audio, 128, 48000.0, 0, Some(&bank));
        assert!((value(&rt) - 0.5).abs() < 0.01, "{}", value(&rt));

        bank.set(2, 74, 127);
        rt.eval_block_with_cc(&audio, 128, 48000.0, 0, Some(&bank));
        assert!((value(&rt) - 1.0).abs() < 1e-5, "{}", value(&rt));
    }
}
