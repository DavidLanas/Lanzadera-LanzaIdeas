// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Arranger scheduling real-time, sin locks/alloc/I/O en callback.
//!
//! M3 vertical slice: MIDI scheduling + Audio sources. Launcher remains separate;
//! per-track `source_mode` decides which source plays. `ClipSourceKind::LauncherLink`
//! is preserved for linked copies/pass-scene; MIDI links are expanded to `RtSource::Midi`.

use crate::clip_engine::ClipEvent;
use arc_swap::ArcSwapOption;
use lanzadera_core::audio_state::SessionAudio;
use lanzadera_core::AutomationLane;
use lanzadera_core::{
    ClipSourceKind, MidiNote, SessionState, TrackSourceMode, MAX_TRACKS, TICKS_PER_BAR,
};
use std::sync::Arc;

pub type ArrangementRtShared = ArcSwapOption<ArrangementRt>;

#[derive(Clone)]
pub enum RtSource {
    Midi(Arc<Vec<MidiNote>>),
    Audio {
        source_id: u64,
        sample_rate: u32,
        channels: u8,
        frames: u64,
    },
    LauncherLink {
        track: u16,
        scene: u16,
    },
    Empty,
}

#[derive(Clone)]
pub struct RtClip {
    pub id: u64,
    pub automation: Vec<AutomationLane>,
    pub track_index: u8,
    pub source: RtSource,
    pub start_tick: u64,
    pub length_tick: u64,
    pub content_offset_tick: u64,
    pub loop_start_tick: u64,
    pub loop_length_tick: u64,
    pub loop_count: u32,
    pub muted: bool,
    pub gain_db: f32,
    pub reverse: bool,
    pub fade_in_tick: u64,
    pub fade_out_tick: u64,
    pub playback_rate: f32,
    pub preserve_pitch: bool,
    pub warp_markers: Vec<lanzadera_core::arrangement::WarpMarker>,
}

impl RtClip {
    pub fn end_tick(&self) -> u64 {
        self.start_tick.saturating_add(self.length_tick)
    }
    pub fn loop_len(&self) -> u64 {
        self.loop_length_tick.max(1)
    }
    pub fn repeats(&self) -> u32 {
        if self.loop_count == 0 {
            1
        } else {
            self.loop_count + 1
        }
    }
}

#[derive(Clone, Default)]
pub struct ArrangementRt {
    pub rev: u64,
    /// Automatización de timeline por pista (`Track.automation`).
    pub track_automation: Vec<Vec<AutomationLane>>,
    /// Clips ordenados por (track_index, start_tick, id).
    pub clips: Vec<RtClip>,
    pub loop_region: Option<(u64, u64)>,
    pub markers: Vec<u64>,
}

impl ArrangementRt {
    pub fn from_state(st: &SessionState, rev: u64) -> Self {
        let mut clips: Vec<RtClip> = Vec::new();
        for c in &st.arrangement.clips {
            if c.muted { /* siguen en snapshot; engine filtra */ }
            let Some(track_index) = st.tracks.iter().position(|t| t.id == c.track_id) else {
                continue;
            };
            let source = match st.arrangement.source(c.source_id).map(|s| &s.kind) {
                Some(ClipSourceKind::Midi { notes, .. }) => {
                    let mut notes = notes.clone();
                    notes.sort_by_key(|n| (n.tick_start, n.note, n.channel));
                    RtSource::Midi(Arc::new(notes))
                }
                Some(ClipSourceKind::Audio {
                    sample_rate,
                    channels,
                    frames,
                    ..
                }) => RtSource::Audio {
                    source_id: c.source_id,
                    sample_rate: *sample_rate,
                    channels: *channels,
                    frames: *frames,
                },
                Some(ClipSourceKind::LauncherLink { track, scene, .. }) => RtSource::LauncherLink {
                    track: *track,
                    scene: *scene,
                },
                Some(ClipSourceKind::Composite { segments }) => {
                    // M3 no expande fully; usar primer segmento MIDI si existe, si no Empty.
                    let _ = segments;
                    RtSource::Empty
                }
                Some(ClipSourceKind::GroovePatternSequence { sequence, .. })
                    if st
                        .tracks
                        .get(track_index)
                        .map(lanzadera_core::track::is_groove_track)
                        .unwrap_or(false) =>
                {
                    let notes = sequence.to_midi_notes(&st.groove_pattern_bank, 36);
                    RtSource::Midi(Arc::new(notes))
                }
                Some(ClipSourceKind::GroovePatternSequence { .. }) => RtSource::Empty,
                None => RtSource::Empty,
            };
            let mut automation = st
                .arrangement
                .source(c.source_id)
                .map(|s| s.automation.clone())
                .unwrap_or_default();
            // GM5: `ClipSource.automation`, `PatternSequenceClip.automation`, `GroovePattern.automation`.
            if let Some(lanzadera_core::ClipSourceKind::GroovePatternSequence {
                sequence, ..
            }) = st.arrangement.source(c.source_id).map(|s| &s.kind)
            {
                automation.extend(crate::groove_compile::compile_groove_automation(
                    sequence,
                    &st.groove_pattern_bank,
                ));
            }

            clips.push(RtClip {
                id: c.id,
                automation,
                track_index: track_index.min(MAX_TRACKS - 1) as u8,
                source,
                start_tick: c.start_tick,
                length_tick: c.length_tick.max(1),
                content_offset_tick: c.content_offset_tick,
                loop_start_tick: c.loop_start_tick,
                loop_length_tick: c.loop_length_tick.max(1),
                loop_count: c.loop_count,
                muted: c.muted,
                gain_db: c.gain_db,
                reverse: c.reverse,
                fade_in_tick: c.fade_in.length_tick,
                fade_out_tick: c.fade_out.length_tick,
                playback_rate: c.playback_rate,
                preserve_pitch: c.preserve_pitch,
                warp_markers: c.warp_markers.clone(),
            });
        }
        clips.sort_by_key(|c| (c.track_index, c.start_tick, c.id));
        let lr = st.arrangement.loop_region;
        let track_automation: Vec<Vec<AutomationLane>> =
            st.tracks.iter().map(|t| t.automation.clone()).collect();
        ArrangementRt {
            rev,
            track_automation,
            clips,
            loop_region: if lr.enabled && lr.end_tick > lr.start_tick {
                Some((lr.start_tick, lr.end_tick))
            } else {
                None
            },
            markers: st.arrangement.markers.iter().map(|m| m.tick).collect(),
        }
    }
}

pub struct ArrangeEngine {
    pub rev_seen: u64,
}

#[derive(Clone, Copy, Debug)]
pub struct ArrangeAudioInfo {
    pub source_id: u64,
    pub fade: f32,
    pub phase_frames: f64,
    pub loop_frames: f64,
    pub start_frame: usize,
    pub gain: f32,
    pub reverse: bool,
    pub preserve_pitch: bool,
    pub playback_rate: f32,
    pub sample_rate: u32,
    pub channels: u8,
    pub total_frames: u64,
}

impl ArrangeEngine {
    pub fn new() -> Self {
        ArrangeEngine { rev_seen: 0 }
    }

    /// Clip de audio activo en `track` en `tick` (M3 básico). No bloquea ni reserva.
    pub fn active_audio(
        rt: &ArrangementRt,
        track: usize,
        tick: f64,
        samples_per_tick: f64,
        stream_sample_rate: f64,
    ) -> Option<ArrangeAudioInfo> {
        let spt = samples_per_tick.max(1.0);
        let stream_sr = stream_sample_rate.max(1.0);
        for c in &rt.clips {
            if c.muted {
                continue;
            }
            if c.track_index as usize != track {
                continue;
            }
            let RtSource::Audio {
                source_id,
                sample_rate,
                channels,
                frames,
            } = c.source
            else {
                continue;
            };
            let start = c.start_tick as f64;
            let end = c.end_tick() as f64;
            if tick < start || tick >= end {
                continue;
            }
            let total_frames = frames;
            // Sample-accurate source→output mapping. La duración del clip NO re-escala el audio (sin pitch/rate change).
            // source_sample_rate == stream rate tras loader; `source_frames_per_tick` usa `samples_per_tick` + ratio.
            let source_sr = sample_rate.max(1) as f64;
            let rate = (c.playback_rate as f64).clamp(0.25, 4.0);
            let frames_per_tick = spt * source_sr / stream_sr * rate;
            let loop_ticks = c.loop_len() as f64;
            let local = tick - start;
            let looped = if loop_ticks > 0.0 {
                local % loop_ticks
            } else {
                local
            };
            // Warp markers (piecewise linear): mapea local_tick -> source_tick.
            let src_local = if !c.warp_markers.is_empty() {
                let ms = &c.warp_markers;
                let x = looped;
                let rate = (c.playback_rate as f64).clamp(0.25, 4.0);
                let (x0, y0) = (ms[0].local_tick as f64, ms[0].source_tick as f64);
                let (xn, yn) = (
                    ms[ms.len() - 1].local_tick as f64,
                    ms[ms.len() - 1].source_tick as f64,
                );
                if x <= x0 {
                    y0 + (x - x0) * rate
                } else if x >= xn {
                    yn + (x - xn) * rate
                } else {
                    let mut y = x * rate;
                    let mut i = 0usize;
                    while i + 1 < ms.len() {
                        let (lx, ly) = (ms[i].local_tick as f64, ms[i].source_tick as f64);
                        let (rx, ry) = (ms[i + 1].local_tick as f64, ms[i + 1].source_tick as f64);
                        if x >= lx && x <= rx && (rx - lx).abs() > 0.0001 {
                            let t = (x - lx) / (rx - lx);
                            y = ly + (ry - ly) * t;
                            break;
                        }
                        i += 1;
                    }
                    y
                }
            } else {
                looped * (c.playback_rate as f64).clamp(0.25, 4.0)
            };
            let phase = (src_local + c.content_offset_tick as f64) * (spt * source_sr / stream_sr);
            let loop_frames = if loop_ticks > 0.0 {
                (loop_ticks * frames_per_tick).max(1.0)
            } else {
                f64::MAX
            };
            let loop_start_frame = (c.loop_start_tick as f64 * frames_per_tick)
                .min(total_frames.saturating_sub(1) as f64);
            let phase_in_loop = phase % loop_frames;
            let reverse_phase = if c.reverse {
                (loop_frames - phase_in_loop) % loop_frames
            } else {
                phase_in_loop
            };
            let start_frame = loop_start_frame.round().max(0.0) as usize;
            // Fades no-destructivos (ticks); gain del clip.
            let local_ticks = local;
            let fade_in = c.fade_in_tick as f64;
            let fade_out = c.fade_out_tick as f64;
            let mut fade = 1.0f32;
            if fade_in > 0.0 && local_ticks < fade_in {
                fade *= (local_ticks / fade_in) as f32;
            }
            let remaining = (end - tick).max(0.0);
            if fade_out > 0.0 && remaining < fade_out {
                fade *= (remaining / fade_out) as f32;
            }
            return Some(ArrangeAudioInfo {
                source_id,
                fade,
                phase_frames: reverse_phase,
                loop_frames,
                start_frame,
                gain: 10f32.powf(c.gain_db / 20.0),
                reverse: c.reverse,
                preserve_pitch: c.preserve_pitch,
                playback_rate: c.playback_rate,
                sample_rate: sample_rate.max(1),
                channels: channels.max(1),
                total_frames,
            });
        }
        let _ = spt;
        None
    }

    /// Block-level scheduling; called once per callback before per-frame ClipEngine.
    pub fn process_block(
        &mut self,
        audio: &SessionAudio,
        rt: &ArrangementRt,
        block_start_tick: f64,
        frame_count: u32,
        samples_per_tick: f64,
        out: &mut Vec<ClipEvent>,
    ) {
        if !audio.playing {
            return;
        }
        let spt = samples_per_tick.max(1.0);
        let block_len_ticks = frame_count as f64 / spt;
        let block_end_tick = block_start_tick + block_len_ticks;
        let bs = block_start_tick.floor() as u64;
        let be = block_end_tick.ceil() as u64;
        for clip in &rt.clips {
            if clip.muted {
                continue;
            }
            let t = clip.track_index as usize;
            if t >= audio.track_count as usize {
                continue;
            }
            // Solo si la pista está en modo arranger. 0=launcher 1=arranger.
            if audio.tracks[t].source_mode != 1 {
                continue;
            }
            match &clip.source {
                RtSource::Midi(notes) => {
                    schedule_midi(clip, notes, bs, be, block_start_tick, spt, out);
                }
                RtSource::LauncherLink { .. } => {
                    // Los links de launcher ya se expandieron a Midi en `ArrangementRt::from_state`.
                }
                RtSource::Audio { .. } | RtSource::Empty => {}
            }
        }
    }
}

fn schedule_midi(
    clip: &RtClip,
    notes: &[MidiNote],
    block_start: u64,
    block_end: u64,
    block_start_tick: f64,
    spt: f64,
    out: &mut Vec<ClipEvent>,
) {
    let clip_start = clip.start_tick;
    let clip_end = clip.end_tick();
    let loop_len = clip.loop_len();
    let repeats = clip.repeats();
    let content_off = clip.content_offset_tick;

    for n in notes {
        if n.muted {
            continue;
        }
        if n.probability <= 0.0 {
            continue;
        } // M3 no re-randomiza; prob<1 no silencia aquí si no hay seed.
        let n_start = n.tick_start;
        let n_dur = n.tick_dur.max(1);
        // Nota dentro del source, tras offset de contenido.
        let n_start64 = n_start as u64;
        let n_dur64 = n_dur as u64;
        if n_start64.saturating_add(n_dur64) <= content_off {
            continue;
        }
        for k in 0..repeats {
            let k_u64 = k as u64;
            // on = clip_start + k*loop + (n_start - content_off)
            let on = clip_start
                .saturating_add(k_u64.saturating_mul(loop_len))
                .saturating_add(n_start64.saturating_sub(content_off));
            let off = on.saturating_add(n_dur64);
            let on_off = off.min(clip_end);
            let note_on_inside = on < clip_end && on >= clip_start && on_off > on;
            // Nota on dentro del clip y bloque.
            if note_on_inside && on >= block_start && on < block_end {
                let offset = frame_offset(on, block_start_tick, spt);
                out.push(ClipEvent::NoteOn {
                    track: clip.track_index,
                    note: n.note,
                    vel: n.vel.max(1).min(127),
                    channel: n.channel.min(15),
                    offset,
                    gain: n.gain * gain_linear(clip.gain_db),
                    pan: n.pan,
                    pitch_cents: n.pitch_cents,
                    timbre: n.timbre,
                    pressure: n.pressure,
                });
            }
            // NOTE-OFF independiente y en `block_start`/`block_end`/`clip_end`: nunca notas pegadas.
            // `on_off == block_start` se emite offset 0; `on_off == block_end` se emite offset final.
            if on_off > on && on_off >= block_start && on_off <= block_end {
                let offset = frame_offset(on_off, block_start_tick, spt);
                out.push(ClipEvent::NoteOff {
                    track: clip.track_index,
                    note: n.note,
                    channel: n.channel.min(15),
                    offset,
                    release_vel: n.release_vel,
                });
            }
        }
    }
}

fn gain_linear(db: f32) -> f32 {
    10f32.powf(db / 20.0).clamp(0.0, 4.0)
}

fn frame_offset(tick: u64, block_start_tick: f64, spt: f64) -> u32 {
    let d = tick as f64 - block_start_tick;
    if d <= 0.0 {
        0
    } else {
        d.mul_add(spt, 0.0).round().clamp(0.0, 1e6) as u32
    }
}

/// `Pass scene to arranger` (core-level, no audio): crea clips MIDI en `at_tick`.
/// `repeats` = veces; `length_ticks` = longitud por repetición si `Some`.
pub fn pass_scene(
    st: &mut SessionState,
    scene: usize,
    at_tick: u64,
    repeats: u32,
    length_ticks: Option<u64>,
) -> Vec<u64> {
    let mut created = Vec::new();
    let repeats = repeats.clamp(1, 64);
    let scene_len = scene_length_ticks(st, scene);
    let len = length_ticks.unwrap_or(scene_len).max(1);
    let tracks: Vec<(usize, lanzadera_core::Clip)> = st
        .tracks
        .iter()
        .enumerate()
        .filter_map(|(t, tr)| tr.clips.get(scene).and_then(|c| c.clone().map(|c| (t, c))))
        .collect();
    for (track, clip) in tracks {
        let Some(track_id) = st.tracks.get(track).map(|tr| tr.id) else {
            continue;
        };
        // Una fuente independiente por pista/escena: MIDI o Audio.
        let src_id = st.arrangement.alloc_id();
        let mut notes = clip.midi_notes.clone();
        notes.sort_by_key(|n| (n.tick_start, n.note));
        let src_len = clip.effective_loop_ticks();
        let loop_start_tick = ((clip.loop_start_sec.max(0.0) as f64 * st.tempo.max(1.0) / 60.0
            * lanzadera_core::PPQ as f64)
            .round() as u64)
            .max(0);
        let is_groove = st
            .tracks
            .get(track)
            .map(lanzadera_core::track::is_groove_track)
            .unwrap_or(false);
        let kind = if let Some(mut sequence) = clip.groove_sequence.clone().filter(|_| is_groove) {
            // GM4 ClipLaunch → Arranger: no copiar notas; `PatternId` sigue shared.
            sequence.origin = lanzadera_core::groove::PatternOrigin::FromScene;
            sequence.length_ticks = src_len.max(1);
            ClipSourceKind::GroovePatternSequence {
                sequence,
                length_tick: src_len.max(1),
            }
        } else if let Some(path) = clip.audio_path.clone() {
            ClipSourceKind::Audio {
                path,
                sample_rate: 48_000,
                channels: 2,
                frames: 0,
            }
        } else {
            ClipSourceKind::Midi {
                notes,
                length_tick: src_len,
            }
        };
        st.arrangement.sources.push(lanzadera_core::ClipSource {
            id: src_id,
            kind,
            automation: clip.automation.clone(),
        });
        for k in 0..repeats {
            let id = st.arrangement.alloc_id();
            let source = src_id; // linked repeats share source
            st.arrangement.add_clip(lanzadera_core::ArrangeClip {
                id,
                track_id,
                source_id: source,
                start_tick: at_tick.saturating_add(len.saturating_mul(k as u64)),
                length_tick: len,
                content_offset_tick: loop_start_tick,
                loop_start_tick,
                loop_length_tick: src_len,
                loop_count: (clip.loop_count as u32).max(loop_count_covering(len, src_len)),
                name: clip.name.clone(),
                color: clip.color,
                muted: false,
                gain_db: 0.0,
                fade_in: lanzadera_core::Fade::default(),
                fade_out: lanzadera_core::Fade::default(),
                reverse: false,
                take: None,
                linked: k > 0,
                playback_rate: 1.0,
                preserve_pitch: true,
                warp_markers: Vec::new(),
            });
            created.push(id);
        }
        // pass scene → arranger ownership para esta pista
        if let Some(tr) = st.tracks.get_mut(track) {
            tr.source_mode = TrackSourceMode::Arranger;
        }
    }
    created
}

fn scene_length_ticks(st: &SessionState, scene: usize) -> u64 {
    // Escena completa = LCM de la duración total de cada clip, no `max` ni primera escena.
    let mut scene_len = TICKS_PER_BAR;
    let mut any = false;
    for tr in &st.tracks {
        if let Some(Some(c)) = tr.clips.get(scene) {
            any = true;
            let src_len = c.effective_loop_ticks();
            let repeats = if c.loop_count == 0 {
                1
            } else {
                c.loop_count as u64 + 1
            };
            let clip_total = src_len.saturating_mul(repeats).max(1);
            scene_len = if scene_len == TICKS_PER_BAR && !any {
                clip_total
            } else {
                lanzadera_core::arrangement::lcm_ticks(scene_len, clip_total)
                    .unwrap_or(scene_len.max(clip_total))
            };
        }
    }
    if any {
        scene_len.max(1)
    } else {
        TICKS_PER_BAR
    }
}

fn loop_count_covering(length_tick: u64, loop_length_tick: u64) -> u32 {
    let loop_len = loop_length_tick.max(1);
    let covering = length_tick.max(1).div_ceil(loop_len).saturating_sub(1);
    covering.min(u32::MAX as u64) as u32
}

/// M5: aplicar automatización `Read` sobre snapshot `SessionAudio` (sin locks en RT).
pub fn apply_arranger_automation(
    audio: lanzadera_core::audio_state::SessionAudio,
    rt: &ArrangementRt,
    tick: f64,
) -> lanzadera_core::audio_state::SessionAudio {
    apply_arranger_automation_with_params(audio, rt, tick, None)
}

/// M5 + `ParamQueue` RT sin locks para `AutomationTarget::Plugin/Macro`.
pub fn apply_arranger_automation_with_params(
    mut audio: lanzadera_core::audio_state::SessionAudio,
    rt: &ArrangementRt,
    tick: f64,
    params: Option<&crate::param_queue::ParamQueue>,
) -> lanzadera_core::audio_state::SessionAudio {
    let tick_u = tick.floor().max(0.0) as u64;
    let n = audio.track_count as usize;
    // Timeline automation por pista.
    for t in 0..n.min(rt.track_automation.len()) {
        for lane in &rt.track_automation[t] {
            if lane.mode == lanzadera_core::AutomationMode::Off {
                continue;
            }
            if let Some(v) = lanzadera_core::arrangement::automation_value(lane, tick_u) {
                apply_target(&mut audio, t, &lane.target, v, params);
            }
        }
    }
    // Clip automation (`ClipSource.automation`) local; gana sobre timeline.
    for c in &rt.clips {
        if c.muted {
            continue;
        }
        let t = c.track_index as usize;
        if t >= n {
            continue;
        }
        let start = c.start_tick as f64;
        let end = c.end_tick() as f64;
        if tick < start || tick >= end {
            continue;
        }
        let rel = (tick - start) as u64;
        // Un clip que se repite (loop_count > 0, p. ej. venido del launcher) repite también su
        // automatización en cada pasada del loop, como la automatización de clip de Bitwig.
        let local = if c.loop_count > 0 {
            let ll = c.loop_len().max(1);
            (rel % ll + c.content_offset_tick) % ll
        } else {
            rel + c.content_offset_tick
        };
        for lane in &c.automation {
            if lane.mode == lanzadera_core::AutomationMode::Off {
                continue;
            }
            if let Some(v) = lanzadera_core::arrangement::automation_value(lane, local) {
                apply_target(&mut audio, t, &lane.target, v, params);
            }
        }
    }
    audio
}

fn apply_target(
    audio: &mut lanzadera_core::audio_state::SessionAudio,
    t: usize,
    target: &lanzadera_core::AutomationTarget,
    value: f32,
    params: Option<&crate::param_queue::ParamQueue>,
) {
    use lanzadera_core::AutomationTarget::*;
    match target {
        Volume => {
            if let Some(tr) = audio.tracks.get_mut(t) {
                tr.volume = value.clamp(0.0, 1.0);
            }
        }
        Pan => {
            if let Some(tr) = audio.tracks.get_mut(t) {
                tr.pan = value.clamp(-1.0, 1.0);
            }
        }
        Send(i) => {
            if let Some(tr) = audio.tracks.get_mut(t) {
                if let Some(s) = tr.sends.get_mut(*i as usize) {
                    *s = value.clamp(0.0, 1.0);
                }
            }
        }
        MasterVolume => audio.master_volume = value.clamp(0.0, 1.0),
        GrooveMaster => audio.groove_master = value.clamp(0.0, 1.0),
        GrooveFxPitch => audio.groove_fx_pitch = value.clamp(0.0, 1.0),
        GrooveFxFilter => audio.groove_fx_filter = value.clamp(0.0, 1.0),
        GrooveFxPerform => audio.groove_fx_perform = value.clamp(0.0, 1.0),
        Tempo => audio.tempo = (value as f64).clamp(20.0, 999.0),
        Plugin(pt) => {
            if let Some(q) = params {
                push_plugin_param(q, t, pt, value.clamp(0.0, 1.0));
            }
        }
        Macro(slot) => {
            if let Some(q) = params {
                push_macro_params(audio, q, t, *slot, value.clamp(0.0, 1.0));
            }
        }
    }
}

fn push_plugin_param(
    q: &crate::param_queue::ParamQueue,
    t: usize,
    pt: &lanzadera_core::ParamTarget,
    value: f32,
) {
    use crate::param_queue::{ParamDevKind, ParamMsg};
    use lanzadera_core::remote::DeviceRef;
    let Ok(param_id) = pt.param_id.parse::<u32>() else {
        return;
    };
    let slot = pt.slot;
    let (dev_kind, slot_uid) = match pt.device {
        DeviceRef::Instrument => (ParamDevKind::Instrument as u8, 0),
        DeviceRef::NoteFx { slot_uid } => (ParamDevKind::NoteFx as u8, slot_uid),
        DeviceRef::Fx { slot_uid } => (ParamDevKind::Fx as u8, slot_uid),
    };
    let _ = q.push(ParamMsg {
        track: t.min(255) as u8,
        dev_kind,
        slot,
        _pad: 0,
        slot_uid,
        param_id,
        value_bits: value.to_bits(),
    });
}

fn push_macro_params(
    audio: &lanzadera_core::audio_state::SessionAudio,
    q: &crate::param_queue::ParamQueue,
    t: usize,
    slot: u8,
    value: f32,
) {
    use crate::param_queue::ParamMsg;
    let snap = &audio.mod_snapshot;
    for m in snap.macros[..snap.macro_count].iter() {
        if m.track as usize != t || m.slot != slot || !m.enabled {
            continue;
        }
        if m.native_id == 0 {
            continue;
        }
        let v = (m.min + (m.max - m.min) * value).clamp(0.0, 1.0);
        let _ = q.push(ParamMsg {
            track: m.track,
            dev_kind: m.dev_kind,
            slot: m.dev_slot,
            _pad: 0,
            slot_uid: m.slot_uid,
            param_id: m.native_id,
            value_bits: v.to_bits(),
        });
    }
}

#[cfg(test)]
mod automation_tests {
    use super::*;
    use lanzadera_core::remote::DeviceRef;
    use lanzadera_core::{
        AutomationLane, AutomationMode, AutomationTarget, ParamTarget, SessionState,
    };

    fn rt_with_lane(lane: AutomationLane) -> ArrangementRt {
        ArrangementRt {
            rev: 1,
            track_automation: vec![vec![lane]],
            clips: vec![],
            loop_region: None,
            markers: vec![],
        }
    }

    #[test]
    fn plugin_automation_pushes_param_msg_sin_locks() {
        let target = AutomationTarget::Plugin(ParamTarget {
            device: DeviceRef::Instrument,
            param_id: "321".into(),
            slot: 0,
        });
        let mut lane = AutomationLane::new(target);
        lane.mode = AutomationMode::Read;
        lane.points = vec![lanzadera_core::arrangement::AutomationPoint {
            tick: 0,
            value: 0.75,
            curve: lanzadera_core::arrangement::Curve::Hold,
        }];
        let rt = rt_with_lane(lane);
        let audio = lanzadera_core::audio_state::SessionAudio::from_state(&SessionState::default());
        let q = crate::param_queue::ParamQueue::default();
        let _ = apply_arranger_automation_with_params(audio, &rt, 0.0, Some(&q));
        let msg = q.pop().expect("param msg");
        assert_eq!(msg.param_id, 321);
        assert_eq!(f32::from_bits(msg.value_bits), 0.75);
    }

    #[test]
    fn macro_automation_aplica_mappings_a_param_queue() {
        let mut lane = AutomationLane::new(AutomationTarget::Macro(0));
        lane.mode = AutomationMode::Read;
        lane.points = vec![lanzadera_core::arrangement::AutomationPoint {
            tick: 0,
            value: 1.0,
            curve: lanzadera_core::arrangement::Curve::Hold,
        }];
        let rt = rt_with_lane(lane);
        let mut audio =
            lanzadera_core::audio_state::SessionAudio::from_state(&SessionState::default());
        audio.mod_snapshot.macro_count = 1;
        audio.mod_snapshot.macros[0] = lanzadera_core::ModMacroRt {
            track: 0,
            slot: 0,
            native_id: 55,
            enabled: true,
            min: 0.0,
            max: 0.5,
            ..Default::default()
        };
        let q = crate::param_queue::ParamQueue::default();
        let _ = apply_arranger_automation_with_params(audio, &rt, 0.0, Some(&q));
        let msg = q.pop().expect("macro mapping");
        assert_eq!(msg.param_id, 55);
        assert_eq!(f32::from_bits(msg.value_bits), 0.5);
    }

    fn rt_clip_with_lane(loop_count: u32, lane: AutomationLane) -> ArrangementRt {
        ArrangementRt {
            rev: 1,
            track_automation: vec![],
            clips: vec![RtClip {
                id: 1,
                automation: vec![lane],
                track_index: 0,
                source: RtSource::Empty,
                start_tick: 0,
                length_tick: 7680,
                content_offset_tick: 0,
                loop_start_tick: 0,
                loop_length_tick: 1920,
                loop_count,
                muted: false,
                gain_db: 0.0,
                reverse: false,
                fade_in_tick: 0,
                fade_out_tick: 0,
                playback_rate: 1.0,
                preserve_pitch: true,
                warp_markers: Vec::new(),
            }],
            loop_region: None,
            markers: vec![],
        }
    }

    fn volume_lane() -> AutomationLane {
        let mut lane = AutomationLane::new(AutomationTarget::Volume);
        lane.points = vec![
            lanzadera_core::arrangement::AutomationPoint {
                tick: 0,
                value: 0.0,
                curve: lanzadera_core::arrangement::Curve::Linear,
            },
            lanzadera_core::arrangement::AutomationPoint {
                tick: 960,
                value: 1.0,
                curve: lanzadera_core::arrangement::Curve::Linear,
            },
        ];
        lane
    }

    #[test]
    fn automatizacion_de_clip_se_repite_con_el_loop() {
        let audio = lanzadera_core::audio_state::SessionAudio::from_state(&SessionState::default());
        let looped = rt_clip_with_lane(3, volume_lane());
        let first = apply_arranger_automation_with_params(audio, &looped, 480.0, None);
        let again = apply_arranger_automation_with_params(audio, &looped, 1920.0 + 480.0, None);
        assert_eq!(first.tracks[0].volume, again.tracks[0].volume);
        // Sin repeticiones (loop_count 0) se conserva el comportamiento anterior: no se repite.
        let single = rt_clip_with_lane(0, volume_lane());
        let past = apply_arranger_automation_with_params(audio, &single, 1920.0 + 480.0, None);
        assert_ne!(first.tracks[0].volume, past.tracks[0].volume);
    }
}

#[cfg(test)]
mod scene_pass_tests {
    use super::*;

    #[test]
    fn pass_scene_cierra_todos_los_clips_en_lcm_sin_perder_loop() {
        let mut st = SessionState::default();
        // Escena 0; pista 0 MIDI 8 compases; pista 1 audio 12 compases.
        let mut midi = lanzadera_core::Clip::default();
        midi.loop_bars = 8;
        midi.name = "midi8".into();
        let mut audio = lanzadera_core::Clip::default();
        audio.loop_bars = 12;
        audio.name = "bass12".into();
        audio.audio_path = Some("/tmp/bass.wav".into());
        st.tracks[0].clips[0] = Some(midi);
        st.tracks[1].clips[0] = Some(audio);
        let created = pass_scene(&mut st, 0, 0, 1, None);
        assert_eq!(created.len(), 2);
        let scene_len = 24 * TICKS_PER_BAR; // LCM(8,12)
        for c in &st.arrangement.clips {
            assert_eq!(c.length_tick, scene_len, "todas las pistas cierran juntas");
            assert!(!c.loop_length_tick.min(1).eq(&0));
        }
        let m8 = st
            .arrangement
            .clips
            .iter()
            .find(|c| c.name == "midi8")
            .unwrap();
        let b12 = st
            .arrangement
            .clips
            .iter()
            .find(|c| c.name == "bass12")
            .unwrap();
        assert_eq!(m8.loop_length_tick, 8 * TICKS_PER_BAR);
        assert_eq!(
            m8.loop_count, 2,
            "8 compases se loopea 3 veces dentro de 24"
        );
        assert_eq!(b12.loop_length_tick, 12 * TICKS_PER_BAR);
        assert_eq!(
            b12.loop_count, 1,
            "12 compases se loopea 2 veces dentro de 24"
        );
    }
}

#[cfg(test)]
mod gm4_groove_scene_tests {
    use super::*;
    use lanzadera_core::groove::{GrooveCell, PatternBlock, PatternOrigin, PatternSequenceClip};

    #[test]
    fn pass_scene_conserva_pattern_sequence_y_longitud_groove() {
        let mut st = SessionState::default();
        st.tracks[0].name = "Groove".into();
        let pattern_id = st.groove_pattern_bank.alloc_pattern("Kick");
        st.groove_pattern_bank.patterns[0].set_cell(
            0,
            0,
            GrooveCell {
                vel: 100,
                ghost: false,
            },
        );
        let mut clip = lanzadera_core::Clip::default();
        clip.loop_bars = 1;
        clip.groove_sequence = Some(PatternSequenceClip {
            length_ticks: 2 * TICKS_PER_BAR,
            blocks: vec![PatternBlock {
                pattern_id,
                start_tick: 0,
                length_ticks: TICKS_PER_BAR,
                repeats: 2,
                transpose: 0,
                muted: false,
                content_offset_tick: 0,
            }],
            ..Default::default()
        });
        st.tracks[0].clips[0] = Some(clip);
        let created = pass_scene(&mut st, 0, 0, 1, None);
        assert_eq!(created.len(), 1);
        let c = st.arrangement.clip(created[0]).unwrap();
        assert_eq!(c.length_tick, 2 * TICKS_PER_BAR);
        assert_eq!(c.loop_length_tick, 2 * TICKS_PER_BAR);
        let src = st.arrangement.source(c.source_id).unwrap();
        match &src.kind {
            ClipSourceKind::GroovePatternSequence {
                sequence,
                length_tick,
            } => {
                assert_eq!(*length_tick, 2 * TICKS_PER_BAR);
                assert_eq!(sequence.blocks[0].pattern_id, pattern_id);
                assert_eq!(sequence.origin, PatternOrigin::FromScene);
                assert_eq!(sequence.blocks[0].repeats, 2);
            }
            other => panic!("Groove no debe applanarse: {other:?}"),
        }
    }

    #[test]
    fn warp_markers_unsorted_edge_cases_no_panic() {
        let mut rt = ArrangementRt::default();
        rt.clips.push(RtClip {
            id: 1,
            automation: vec![],
            track_index: 0,
            source: RtSource::Audio {
                source_id: 99,
                sample_rate: 48000,
                channels: 2,
                frames: 48000,
            },
            start_tick: 0,
            length_tick: TICKS_PER_BAR,
            content_offset_tick: 0,
            loop_start_tick: 0,
            loop_length_tick: TICKS_PER_BAR,
            loop_count: 0,
            muted: false,
            gain_db: 0.0,
            reverse: false,
            fade_in_tick: 0,
            fade_out_tick: 0,
            playback_rate: 1.0,
            preserve_pitch: true,
            warp_markers: vec![
                lanzadera_core::arrangement::WarpMarker {
                    local_tick: 480,
                    source_tick: 240,
                },
                lanzadera_core::arrangement::WarpMarker {
                    local_tick: 0,
                    source_tick: 0,
                },
                lanzadera_core::arrangement::WarpMarker {
                    local_tick: 960,
                    source_tick: 1200,
                },
            ],
        });
        let a = ArrangeEngine::active_audio(&rt, 0, 0.0, 120.0, 48000.0).expect("audio");
        let b = ArrangeEngine::active_audio(&rt, 0, 600.0, 120.0, 48000.0).expect("audio");
        let c = ArrangeEngine::active_audio(&rt, 0, 1919.0, 120.0, 48000.0).expect("audio");
        assert!(a.phase_frames.is_finite());
        assert!(b.phase_frames.is_finite());
        assert!(c.phase_frames.is_finite());
        assert!(b.loop_frames > 0.0);
    }

    #[test]
    fn playback_rate_changes_audio_phase_mapping_ab() {
        let mut rt_a = ArrangementRt::default();
        let mut rt_b = ArrangementRt::default();
        let base = |rate: f32| RtClip {
            id: 1,
            automation: vec![],
            track_index: 0,
            source: RtSource::Audio {
                source_id: 1,
                sample_rate: 48000,
                channels: 1,
                frames: 480000,
            },
            start_tick: 0,
            length_tick: TICKS_PER_BAR * 4,
            content_offset_tick: 0,
            loop_start_tick: 0,
            loop_length_tick: TICKS_PER_BAR * 4,
            loop_count: 0,
            muted: false,
            gain_db: 0.0,
            reverse: false,
            fade_in_tick: 0,
            fade_out_tick: 0,
            playback_rate: rate,
            preserve_pitch: true,
            warp_markers: vec![],
        };
        rt_a.clips.push(base(1.0));
        rt_b.clips.push(base(2.0));
        let a = ArrangeEngine::active_audio(&rt_a, 0, 480.0, 120.0, 48000.0).expect("a");
        let b = ArrangeEngine::active_audio(&rt_b, 0, 480.0, 120.0, 48000.0).expect("b");
        assert!(
            (a.phase_frames - b.phase_frames).abs() > 1.0,
            "rate 2x debe mapear distinto a 1x"
        );
    }
}
