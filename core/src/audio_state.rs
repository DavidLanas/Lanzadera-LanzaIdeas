// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! SessionAudio — snapshot POD para el hilo de audio (idea de KitAudio de Caja).
//! Sin String, sin Vec: arrays fijos copiables por TripleBuffer.
//! Extensión de Fase 1: tabla ClipMeta (quantize/launch/follow/probability por
//! clip) para que el ClipEngine no necesite tocar SessionState ni hacer lock.
use crate::modulation::{compile_mod_snapshot, ModSnapshotRt};
use crate::{
    ClipState, FollowAction, LaunchMode, Quantize, SessionState, TrackKind, MAX_SCENES, MAX_TRACKS,
    TICKS_PER_BAR,
};

#[derive(Clone, Copy, Debug)]
pub struct ClipAudioRef {
    pub track_idx: u8,
    pub scene_idx: u8,
    pub state: ClipState,
    pub playhead: u32, // ticks (480 PPQ)
    pub loop_ticks: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct TrackAudio {
    /// Identidad estable (routing groups).
    pub id: u64,
    /// Tipo de pista.
    pub kind: TrackKind,
    /// Salida a bus `TrackKind::Group` (`Track.output`), None = master.
    pub output: Option<u64>,
    pub volume: f32,
    pub pan: f32,
    pub mute: bool,
    pub solo: bool,
    pub eq_low: f32,
    pub eq_mid: f32,
    pub eq_high: f32,
    pub eq_mid_f: f32,
    pub eq_mid_q: f32,
    pub eq_pro: crate::eq_pro::ProEq,
    pub hpf_on: bool,
    pub lpf_on: bool,
    pub hpf_hz: f32,
    pub lpf_hz: f32,
    pub sends: [f32; 4],
    pub mono: bool,
    pub input_ch: u8,
    pub arm: bool,
    /// 0=Launcher 1=Arranger. Quién manda en la pista.
    pub source_mode: u8,
    pub active_clip: Option<ClipAudioRef>,
    pub delay_on: bool,
    pub delay_mix: f32,
    pub delay_time_ms: f32,
    pub delay_feedback: f32,
    pub reverb_on: bool,
    pub reverb_mix: f32,
    pub reverb_size: f32,
    pub reverb_damp: f32,
    /// Reverb nativa (POD).
    pub reverb: crate::reverb::ReverbAudio,
    /// Delay nativo Echo (POD).
    pub echo_delay: crate::echo_delay::EchoDelayAudio,
    /// Snapshot POD del sampler nativo Rhodes de la pista.
    pub sampler: crate::sampler::SamplerAudio,
}

impl TrackAudio {
    pub const EMPTY: Self = TrackAudio {
        id: 0,
        kind: TrackKind::Instrument,
        output: None,
        volume: 0.0,
        pan: 0.0,
        mute: false,
        solo: false,
        eq_low: 0.0,
        eq_mid: 0.0,
        eq_high: 0.0,
        eq_mid_f: 1000.0,
        eq_mid_q: 0.7,
        eq_pro: crate::eq_pro::ProEq { phase: 0, on: false, output_db: 0.0, bands: [crate::eq_pro::Band::DEFAULT; crate::eq_pro::BANDS] },
        hpf_on: false,
        lpf_on: false,
        hpf_hz: 20.0,
        lpf_hz: 20000.0,
        sends: [0.0; 4],
        mono: false,
        input_ch: 0,
        arm: false,
        source_mode: 0,
        active_clip: None,
        delay_on: false,
        delay_mix: 0.25,
        delay_time_ms: 380.0,
        delay_feedback: 0.35,
        reverb_on: false,
        reverb_mix: 0.20,
        reverb_size: 0.70,
        reverb_damp: 0.35,
        reverb: crate::reverb::ReverbAudio::OFF,
        echo_delay: crate::echo_delay::EchoDelayAudio::OFF,
        sampler: crate::sampler::SamplerAudio::OFF,
    };
}
impl Default for TrackAudio {
    fn default() -> Self {
        Self::EMPTY
    }
}

/// Metadatos POD de un clip (lo que el motor necesita para decidir sin locks).
#[derive(Clone, Copy, Debug)]
pub struct ClipMeta {
    pub exists: bool,
    pub launch_mode: LaunchMode,
    pub quantize: Quantize,
    pub follow_action: FollowAction,
    pub follow_bars: u8,
    pub loop_bars: u8,
    pub loop_count: u8, // 0 = infinito
    /// LEGACY: clip-level probability; kept for snapshot compatibility, not used by engine.
    pub probability: f32,
    pub loop_start_sec: f32,
    /// Loop activo: false = suena el material completo (content_ticks).
    pub loop_enabled: bool,
    /// Compás donde empieza la barra de loop (ventana de reproducción MIDI).
    pub loop_start_bar: i32,
    /// Longitud total del material MIDI/audio configurado, en ticks.
    pub content_ticks: u32,
    pub muted: bool,
    pub seed: u64,
    /// Groove Machine per-slot metadata (POD; no schedule in the POD snapshot).
    pub groove: bool,
    pub groove_loop_ticks: u32,
    pub groove_content_offset_tick: u32,
    pub groove_pattern_id: u64,
    pub playback_rate: f32,
    pub preserve_pitch: bool,
    pub warp_count: u8,
    pub warp_markers: [crate::arrangement::WarpMarker; 8],
    /// Loop steps (patrón por pasadas). steps_len 1..=8, steps_mask bit i = suena.
    pub steps_len: u8,
    pub steps_mask: u8,
}

impl ClipMeta {
    pub const EMPTY: Self = ClipMeta {
        exists: false,
        launch_mode: LaunchMode::Trigger,
        quantize: Quantize::One,
        follow_action: FollowAction::None,
        follow_bars: 0,
        loop_bars: 1,
        loop_count: 0,
        probability: 1.0,
        loop_start_sec: 0.0,
        loop_enabled: true,
        loop_start_bar: 0,
        content_ticks: TICKS_PER_BAR as u32,
        muted: false,
        seed: 0,
        groove: false,
        groove_loop_ticks: 0,
        groove_content_offset_tick: 0,
        groove_pattern_id: 0,
        playback_rate: 1.0,
        preserve_pitch: true,
        warp_count: 0,
        warp_markers: [crate::arrangement::WarpMarker {
            source_tick: 0,
            local_tick: 0,
        }; 8],
        steps_len: 1,
        steps_mask: 0b1,
    };
}
impl ClipMeta {
    pub fn effective_loop_ticks(&self) -> u64 {
        if self.groove {
            self.groove_loop_ticks.max(1) as u64
        } else if !self.loop_enabled {
            self.content_ticks.max(TICKS_PER_BAR as u32) as u64
        } else {
            self.loop_bars.max(1) as u64 * TICKS_PER_BAR
        }
    }

    /// Tick absoluto donde empieza la ventana de reproducción. Puede ser
    /// negativo si la barra se extendió a la izquierda del compás 0: ese
    /// tramo es pre-roll en silencio (ninguna nota cae ahí).
    #[inline]
    pub fn loop_window_start(&self) -> i64 {
        if self.loop_enabled {
            self.loop_start_bar as i64 * TICKS_PER_BAR as i64
        } else {
            0
        }
    }

    /// ¿Suena esta pasada según el patrón de loop steps?
    #[inline]
    pub fn loop_step_plays(&self, pass: u32) -> bool {
        let len = self.steps_len.clamp(1, 8) as u32;
        let step = (pass % len) as u8;
        let mask = self.steps_mask & (if len == 8 { 0xFF } else { ((1u16 << len) - 1) as u8 });
        let mask = if mask == 0 { 0b1 } else { mask };
        (mask >> step) & 1 == 1
    }
}

impl Default for ClipMeta {
    fn default() -> Self {
        Self::EMPTY
    }
}

#[derive(Clone, Copy)]
pub struct SessionAudio {
    pub tracks: [TrackAudio; MAX_TRACKS],
    pub track_count: u8,
    pub any_solo: bool,
    pub tempo: f64,
    pub playing: bool,
    pub master_volume: f32,
    /// Master solo del Groove Machine.
    pub groove_master: f32,
    pub groove_mute: bool,
    pub groove_solo: bool,
    pub groove_eq: crate::session::GrooveEq,
    pub groove_eq_pro: crate::eq_pro::ProEq,
    /// FX globales del bus Groove (0.0..1.0).
    pub groove_fx_pitch: f32,
    pub groove_fx_filter: f32,
    pub groove_fx_perform: f32,
    /// Bus de retorno compartido por los sends del mixer.
    pub fx_return_mode: u8,
    pub fx_return_level: f32,
    pub fx_return_time: f32,
    pub fx_return_tone: f32,
    /// Contador de grabaciones iniciadas (ver SessionState::rec_seq).
    pub rec_seq: u32,
    pub quantize: Quantize, // global (stops del launcher)
    pub fill_mode: bool,    // hook Fase 4 (occurrence de Caja)
    pub metronome: bool,
    pub metronome_mode: u8,   // 0=Always, 1=RecordCountIn, 2=Off
    pub metronome_subdiv: u8, // 0=1/4,1=1/8,2=1/16,3=1/32
    pub recording: bool,
    pub rec_track: u8,
    pub rec_scene: u8,
    pub rec_loop_ticks: u32,
    /// Parches, valores base y mappings de macros compilados (POD, sin locks).
    pub mod_snapshot: ModSnapshotRt,
    /// Rejilla de la grabación en ticks (0 = Immediate).
    pub rec_q_ticks: u32,
    /// Overdub en grabación: true = loop fijo; false = grabación libre (el largo lo decide el músico).
    pub overdub: bool,
    /// La grabación va SOBRE un clip que ya tiene contenido (MIDI o audio): el clip sigue
    /// sonando, el largo del loop no cambia y lo nuevo se suma a lo existente (como Bitwig).
    pub rec_into_existing: bool,
    /// Longitud del loop de Groove Machine en ticks (0 = apagado / desconocido).
    /// El launcher alinea el quantize de lanzamiento a este ciclo para que
    /// clips y batería compartan el mismo downbeat de frase.
    pub groove_loop_ticks: u32,
    pub clips: [ClipMeta; MAX_TRACKS * MAX_SCENES], // ~12 KB: memcpy trivial por callback
}

impl Default for SessionAudio {
    fn default() -> Self {
        SessionAudio {
            tracks: [TrackAudio::EMPTY; MAX_TRACKS],
            track_count: 0,
            any_solo: false,
            tempo: 120.0,
            playing: false,
            master_volume: 0.8,
            groove_master: 1.0,
            groove_mute: false,
            groove_solo: false,
            groove_eq: Default::default(),
            groove_eq_pro: Default::default(),
            groove_fx_pitch: 0.5,
            groove_fx_filter: 0.5,
            groove_fx_perform: 0.0,
            fx_return_mode: crate::session::FX_RETURN_REVERB,
            fx_return_level: 0.6,
            fx_return_time: 0.5,
            fx_return_tone: 0.5,
            rec_seq: 0,
            mod_snapshot: ModSnapshotRt::default(),
            quantize: Quantize::One,
            fill_mode: false,
            metronome: false,
            metronome_mode: 0,
            metronome_subdiv: 1,
            recording: false,
            rec_track: 0,
            rec_scene: 0,
            rec_loop_ticks: 3840,
            rec_q_ticks: 0,
            overdub: false,
            rec_into_existing: false,
            groove_loop_ticks: 0,
            clips: [ClipMeta::EMPTY; MAX_TRACKS * MAX_SCENES],
        }
    }
}

impl SessionAudio {
    pub fn from_state(s: &SessionState) -> Self {
        let (rt, rs, rl) = s.record_target();
        let mut out = SessionAudio {
            track_count: s.tracks.len().min(MAX_TRACKS) as u8,
            recording: s.recording,
            rec_track: rt as u8,
            rec_scene: rs as u8,
            rec_loop_ticks: rl,
            rec_q_ticks: s.quantize.ticks() as u32,
            overdub: s.overdub,
            rec_into_existing: s.recording
                && s.tracks
                    .get(rt)
                    .and_then(|tr| tr.clips.get(rs))
                    .and_then(|c| c.as_ref())
                    .map(|c| c.state == ClipState::Overdubbing)
                    .unwrap_or(false),
            tempo: s.tempo,
            playing: s.playing,
            master_volume: s.master_volume,
            groove_master: s.groove_master,
            groove_mute: s.groove_mute,
            groove_solo: s.groove_solo,
            groove_eq: s.groove_eq,
            groove_eq_pro: s.groove_eq_pro,
            groove_fx_pitch: s.groove_fx_pitch,
            groove_fx_filter: s.groove_fx_filter,
            groove_fx_perform: s.groove_fx_perform,
            fx_return_mode: s.fx_return_mode,
            fx_return_level: s.fx_return_level,
            fx_return_time: s.fx_return_time,
            fx_return_tone: s.fx_return_tone,
            rec_seq: s.rec_seq,
            quantize: s.quantize,
            fill_mode: s.fill_mode,
            metronome: s.metronome,
            metronome_mode: s.metronome_mode,
            metronome_subdiv: s.metronome_subdiv,
            ..Default::default()
        };
        for (ti, tr) in s.tracks.iter().enumerate().take(MAX_TRACKS) {
            let mut active = None;
            for (si, slot) in tr.clips.iter().enumerate() {
                if let Some(c) = slot {
                    out.clips[ti * MAX_SCENES + si] = ClipMeta {
                        // Overdubbing = el clip sigue sonando mientras se graba encima.
                        exists: !matches!(c.state, ClipState::Recording | ClipState::RecQueued)
                            && !c.muted,
                        launch_mode: c.launch_mode,
                        quantize: c.quantize,
                        follow_action: c.follow_action,
                        follow_bars: c.follow_bars,
                        loop_bars: c.loop_bars.max(1),
                        loop_count: c.loop_count,
                        probability: c.probability,
                        loop_start_sec: if c.loop_enabled { c.loop_start_sec } else { 0.0 },
                        loop_enabled: c.loop_enabled,
                        loop_start_bar: c.loop_start_bar,
                        content_ticks: {
                            let notes_end = c
                                .midi_notes
                                .iter()
                                .map(|n| n.tick_start as u64 + n.tick_dur as u64)
                                .max()
                                .unwrap_or(0);
                            let loop_end = (c.loop_start_bar.max(0) as u64
                                + c.loop_bars.max(1) as u64)
                                * TICKS_PER_BAR;
                            notes_end
                                .max(loop_end)
                                .max(TICKS_PER_BAR)
                                .min(u32::MAX as u64) as u32
                        },
                        muted: c.muted,
                        seed: c.seed,
                        groove: c.groove_sequence.is_some() && crate::track::is_groove_track(tr),
                        groove_loop_ticks: c.groove_loop_ticks(),
                        groove_content_offset_tick: c
                            .groove_sequence
                            .as_ref()
                            .map(|g| g.content_offset_tick)
                            .unwrap_or(0)
                            .min(u32::MAX as u64)
                            as u32,
                        groove_pattern_id: c
                            .groove_sequence
                            .as_ref()
                            .and_then(|g| g.blocks.first())
                            .map(|b| b.pattern_id)
                            .unwrap_or(0),
                        playback_rate: c.playback_rate,
                        preserve_pitch: c.preserve_pitch,
                        warp_count: c.warp_markers.len().min(8) as u8,
                        warp_markers: {
                            let mut a = [crate::arrangement::WarpMarker {
                                source_tick: 0,
                                local_tick: 0,
                            }; 8];
                            for (i, m) in c.warp_markers.iter().take(8).enumerate() {
                                a[i] = *m;
                            }
                            a
                        },
                        steps_len: c.loop_steps.len.clamp(1, 8),
                        steps_mask: c.loop_steps.mask,
                    };
                    if active.is_none()
                        && matches!(
                            c.state,
                            ClipState::Playing
                                | ClipState::Triggered
                                | ClipState::Recording
                                | ClipState::Overdubbing
                        )
                    {
                        active = Some(ClipAudioRef {
                            track_idx: ti as u8,
                            scene_idx: si as u8,
                            state: c.state,
                            playhead: 0,
                            // Groove: la longitud real es la de la secuencia, no
                            // `loop_bars`. Si difieren, la fase publicada para el
                            // calendario por ranura envolvía con el loop equivocado.
                            loop_ticks: out.clips[ti * MAX_SCENES + si]
                                .effective_loop_ticks()
                                .min(u32::MAX as u64) as u32,
                        });
                    }
                }
            }
            out.tracks[ti] = TrackAudio {
                id: tr.id,
                kind: tr.kind,
                output: tr.output,
                volume: tr.volume,
                pan: tr.pan,
                mute: tr.mute,
                solo: tr.solo,
                eq_low: tr.eq_low,
                eq_mid: tr.eq_mid,
                eq_high: tr.eq_high,
                eq_mid_f: tr.eq_mid_f,
                eq_mid_q: tr.eq_mid_q,
                eq_pro: tr.eq_pro,
                hpf_on: tr.hpf_on,
                lpf_on: tr.lpf_on,
                hpf_hz: tr.hpf_hz,
                lpf_hz: tr.lpf_hz,
                sends: tr.sends,
                mono: tr.mono,
                input_ch: tr.input_channel,
                arm: tr.arm,
                source_mode: match tr.source_mode {
                    crate::arrangement::TrackSourceMode::Arranger => 1,
                    _ => 0,
                },
                active_clip: active,
                delay_on: tr.delay_on,
                delay_mix: tr.delay_mix,
                delay_time_ms: tr.delay_time_ms,
                delay_feedback: tr.delay_feedback,
                reverb_on: tr.reverb_on,
                reverb_mix: tr.reverb_mix,
                reverb_size: tr.reverb_size,
                reverb_damp: tr.reverb_damp,
                reverb: {
                    let mut r = tr.reverb.clone();
                    let def = crate::reverb::NativeReverbState::default();
                    if r == def && (tr.reverb_on || (tr.reverb_mix - 0.20).abs() > 0.001 || (tr.reverb_size - 0.70).abs() > 0.01 || (tr.reverb_damp - 0.35).abs() > 0.01) {
                        r = crate::reverb::NativeReverbState::from_legacy(tr.reverb_on, tr.reverb_mix, tr.reverb_size, tr.reverb_damp);
                    }
                    if tr.reverb_on && !r.on { r.on = true; }
                    crate::reverb::ReverbAudio::from_state(&r)
                },
                echo_delay: {
                    let mut e = tr.echo_delay.clone();
                    // Migración: proyectos antiguos sin echo_delay usan los campos simples.
                    let def = crate::echo_delay::EchoDelayState::default();
                    if e == def && (tr.delay_on || (tr.delay_mix - 0.25).abs() > 0.001 || (tr.delay_time_ms - 380.0).abs() > 0.01 || (tr.delay_feedback - 0.35).abs() > 0.01) {
                        e = crate::echo_delay::EchoDelayState::from_legacy(tr.delay_on, tr.delay_mix, tr.delay_time_ms, tr.delay_feedback);
                    }
                    // Mantener sincronía simple por si la UI vieja toca campos legacy.
                    if tr.delay_on && !e.on { e.on = true; }
                    crate::echo_delay::EchoDelayAudio::from_state(&e)
                },
                sampler: crate::sampler::SamplerAudio::from_state(
                    &tr.sampler,
                    crate::sampler::is_native_sampler_path(tr.plugin_path.as_deref()),
                ),
            };
            out.any_solo |= tr.solo;
        }
        // El solo del Groove también silencia las pistas sin solo.
        out.any_solo |= s.groove_solo;
        out.mod_snapshot = compile_mod_snapshot(&s.tracks);
        out
    }

    #[inline]
    pub fn clip_meta(&self, t: usize, s: usize) -> ClipMeta {
        self.clips[t * MAX_SCENES + s]
    }
}

#[cfg(test)]
mod rec_clip_no_launch_tests {
    use super::*;
    use crate::control::ControlCmd;

    #[test]
    fn un_clip_que_se_graba_no_es_lanzable_por_el_motor() {
        let mut st = SessionState::default();
        st.tracks[0].arm = true;
        st.quantize = crate::Quantize::One;
        st.apply_control(ControlCmd::Record);
        let (t, s, _) = st.record_target();
        let audio = SessionAudio::from_state(&st);
        assert!(audio.recording);
        assert!(
            !audio.clip_meta(t, s).exists,
            "RecQueued no debe lanzarse como reproduccion"
        );
        st.apply_control(ControlCmd::Record);
        let audio2 = SessionAudio::from_state(&st);
        assert!(
            audio2.clip_meta(t, s).exists,
            "al desarmar vuelve a ser lanzable"
        );
    }

    #[test]
    fn grabar_sobre_un_clip_con_notas_es_overdub_y_el_clip_sigue_sonando() {
        let mut st = SessionState::default();
        st.tracks[0].arm = true;
        st.quantize = crate::Quantize::One;
        // Clip existente con una nota, sonando.
        st.tracks[0].clips[0] = Some(crate::Clip {
            midi_notes: vec![crate::MidiNote {
                tick_start: 0,
                tick_dur: 120,
                note: 60,
                vel: 100,
                channel: 0,
                occurrence: 0,
                probability: 1.0,
                muted: false,
                release_vel: 64,
                gain: 1.0,
                pan: 0.0,
                pitch_cents: 0.0,
                timbre: 0.0,
                pressure: 0.0,
            }],
            state: ClipState::Playing,
            ..Default::default()
        });
        st.selected_clip = Some((0, 0));
        st.apply_control(ControlCmd::Record);
        let audio = SessionAudio::from_state(&st);
        assert!(audio.recording);
        assert!(audio.rec_into_existing, "grabar sobre contenido = overdub en sitio");
        assert!(
            audio.clip_meta(0, 0).exists,
            "el clip sigue siendo lanzable/audible durante el overdub"
        );
        assert_eq!(st.tracks[0].clips[0].as_ref().unwrap().state, ClipState::Overdubbing);
        // Al terminar sigue sonando.
        st.apply_control(ControlCmd::Record);
        assert_eq!(st.tracks[0].clips[0].as_ref().unwrap().state, ClipState::Playing);
    }

    #[test]
    fn lanzar_escena_con_pista_armada_deja_el_clip_en_espera() {
        let mut st = SessionState::default();
        st.tracks[1].arm = true;
        st.quantize = crate::Quantize::One;
        st.apply_control(ControlCmd::LaunchScene { scene: 0 });
        assert!(st.recording);
        let (t, s, _) = st.record_target();
        assert_eq!((t, s), (1, 0));
        let audio = SessionAudio::from_state(&st);
        assert!(!audio.clip_meta(t, s).exists);
    }
}

#[cfg(test)]
mod input_routing_tests {
    use super::*;

    #[test]
    fn el_canal_y_el_arm_llegan_al_audio() {
        let mut st = SessionState::default();
        st.tracks[1].input_channel = 2;
        st.tracks[1].arm = true;
        let a = SessionAudio::from_state(&st);
        assert_eq!(a.tracks[1].input_ch, 2);
        assert!(a.tracks[1].arm);
        assert_eq!(a.tracks[0].input_ch, 0);
        assert!(!a.tracks[0].arm);
    }
}
