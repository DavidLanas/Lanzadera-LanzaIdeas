// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Arranger / timeline data model.
//!
//! Pure serde data in `lanzadera-core`; no audio, no UI. Musical time is exact
//! integer ticks at `PPQ = 480`. Clip lengths are stored explicitly in ticks so
//! bar/beat display and snap can use a tempo/meter map without changing content.
//!
//! Design notes are clean-room: inspired by public concepts from Bitwig and
//! open-source DAWs (soundcraft, magda-core, vibez, Lemon-Studio, deadlina).
//! No GPL/AGPL code is copied.

use crate::clip::MidiNote;
use crate::remote::ParamTarget;
use crate::{PPQ, TICKS_PER_BAR};
use serde::{Deserialize, Serialize};

pub const ARRANGER_MAX_CLIPS: usize = 4096;
pub const ARRANGER_FORMAT_NOTE: &str = "ticks are integer PPQ=480";

fn default_track_height() -> f32 {
    64.0
}
fn default_dock_height() -> f32 {
    260.0
}
fn default_zoom_x() -> f32 {
    0.05
} // pixels per tick

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrackSourceMode {
    /// El launcher manda en esta pista.
    #[default]
    Launcher,
    /// El arranger manda en esta pista.
    Arranger,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TrackRecordSettings {
    /// Cuenta regresiva en barras para grabar en esta pista.
    #[serde(default)]
    pub count_in_bars: u32,
    #[serde(default)]
    pub pre_roll_bars: u32,
    #[serde(default)]
    pub punch_in_tick: Option<u64>,
    #[serde(default)]
    pub punch_out_tick: Option<u64>,
    #[serde(default)]
    pub loop_takes: bool,
    #[serde(default)]
    pub latency_offset_samples: i32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ArrangerTool {
    #[default]
    Pointer,
    Pencil,
    Blade,
    Eraser,
    Mute,
    /// Selección de rango de tiempo (arrastre horizontal).
    TimeSelect,
}

impl ArrangerTool {
    pub fn label(self) -> &'static str {
        match self {
            ArrangerTool::Pointer => "Puntero",
            ArrangerTool::Pencil => "Lápiz",
            ArrangerTool::Blade => "Cuchilla",
            ArrangerTool::Eraser => "Borrador",
            ArrangerTool::Mute => "Silenciar",
            ArrangerTool::TimeSelect => "Tiempo",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Snap {
    #[default]
    Bar,
    Beat,
    Half,
    Quarter,
    Eighth,
    Sixteenth,
    ThirtySecond,
    Triplet,
    Off,
}

impl Snap {
    /// Ticks de snap. `Triplet` usa 1/8 triplet sobre negra; `Off` = 0.
    pub fn ticks(self) -> u64 {
        match self {
            Snap::Bar => TICKS_PER_BAR,
            Snap::Beat => PPQ as u64,
            Snap::Half => (PPQ * 2) as u64,
            Snap::Quarter => PPQ as u64,
            Snap::Eighth => (PPQ / 2) as u64,
            Snap::Sixteenth => (PPQ / 4) as u64,
            Snap::ThirtySecond => (PPQ / 8) as u64,
            Snap::Triplet => (PPQ / 3).max(1) as u64,
            Snap::Off => 0,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Snap::Bar => "1/1",
            Snap::Beat => "1/4",
            Snap::Half => "1/2",
            Snap::Quarter => "1/4",
            Snap::Eighth => "1/8",
            Snap::Sixteenth => "1/16",
            Snap::ThirtySecond => "1/32",
            Snap::Triplet => "tresillo",
            Snap::Off => "off",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GridSettings {
    #[serde(default)]
    pub snap: Snap,
    #[serde(default)]
    pub triplet: bool,
    #[serde(default)]
    pub adaptive: bool,
    #[serde(default)]
    pub off: bool,
}

impl Default for GridSettings {
    fn default() -> Self {
        GridSettings {
            snap: Snap::Sixteenth,
            triplet: false,
            adaptive: false,
            off: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimeSignature {
    pub numerator: u8,
    pub denominator: u8,
}

impl Default for TimeSignature {
    fn default() -> Self {
        TimeSignature {
            numerator: 4,
            denominator: 4,
        }
    }
}

impl TimeSignature {
    pub fn ticks_per_bar(self) -> u64 {
        let denom = self.denominator.max(1) as u64;
        (PPQ as u64 * self.numerator.max(1) as u64 * 4) / denom
    }

    pub fn ticks_per_beat(self) -> u64 {
        let denom = self.denominator.max(1) as u64;
        (PPQ as u64 * 4) / denom
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MeterEvent {
    pub tick: u64,
    pub sig: TimeSignature,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct MeterMap {
    /// Eventos ordenados por `tick`; el primero suele estar en 0.
    pub events: Vec<MeterEvent>,
}

impl MeterMap {
    pub fn sig_at(&self, tick: u64) -> TimeSignature {
        self.events
            .iter()
            .rev()
            .find(|e| e.tick <= tick)
            .map(|e| e.sig)
            .unwrap_or_default()
    }

    pub fn bar_start_tick(&self, tick: u64) -> u64 {
        // Camina barras desde el principio hasta `tick`. Suficiente para display; no calienta audio.
        let mut t = 0u64;
        let mut sig = self.sig_at(0);
        loop {
            let bar_ticks = sig.ticks_per_bar().max(1);
            let next = t.saturating_add(bar_ticks);
            if next > tick {
                return t;
            }
            t = next;
            sig = self.sig_at(t);
        }
    }

    pub fn bar_beat_at(&self, tick: u64) -> (u64, u64, u64) {
        let bar_start = self.bar_start_tick(tick);
        let sig = self.sig_at(bar_start);
        let in_bar = tick.saturating_sub(bar_start);
        let beat_ticks = sig.ticks_per_beat().max(1);
        let beat = in_bar / beat_ticks;
        let sub = in_bar % beat_ticks;
        let bar = self.bar_number_at(bar_start);
        (bar, beat, sub)
    }

    pub fn bar_number_at(&self, bar_start: u64) -> u64 {
        // `bar_start_tick` devuelve inicio; contar barras acumuladas.
        let mut t = 0u64;
        let mut bar = 0u64;
        let mut sig = self.sig_at(0);
        loop {
            if t >= bar_start {
                return bar;
            }
            let bar_ticks = sig.ticks_per_bar().max(1);
            let next = t.saturating_add(bar_ticks);
            if next > bar_start {
                return bar;
            }
            t = next;
            bar = bar.saturating_add(1);
            sig = self.sig_at(t);
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TempoEvent {
    pub tick: u64,
    pub bpm: f64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TempoMap {
    pub events: Vec<TempoEvent>,
}

impl TempoMap {
    pub fn bpm_at(&self, tick: u64) -> f64 {
        self.events
            .iter()
            .rev()
            .find(|e| e.tick <= tick)
            .map(|e| e.bpm)
            .unwrap_or(120.0)
            .clamp(20.0, 999.0)
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct LoopRegion {
    pub start_tick: u64,
    pub end_tick: u64,
    pub enabled: bool,
}

impl LoopRegion {
    pub fn len(&self) -> u64 {
        self.end_tick.saturating_sub(self.start_tick)
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Marker {
    pub id: u64,
    pub tick: u64,
    pub name: String,
    pub color: [u8; 3],
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Fade {
    pub length_tick: u64,
    pub curve: Curve,
}

impl Default for Fade {
    fn default() -> Self {
        Fade {
            length_tick: 0,
            curve: Curve::Linear,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Curve {
    #[default]
    Linear,
    Hold,
    Exponential,
    SCurve,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AutomationMode {
    #[default]
    Read,
    Off,
    Touch,
    Latch,
    Write,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum AutomationTarget {
    Volume,
    Pan,
    Send(u8),
    Plugin(ParamTarget),
    Macro(u8),
    MasterVolume,
    GrooveMaster,
    /// Groove/Caja FX global, recorded separately from pattern variations.
    GrooveFxPitch,
    GrooveFxFilter,
    GrooveFxPerform,
    Tempo,
}

impl AutomationTarget {
    pub fn label(&self) -> String {
        match self {
            AutomationTarget::Volume => "Volumen".into(),
            AutomationTarget::Pan => "Pan".into(),
            AutomationTarget::Send(i) => format!("Send {}", i + 1),
            AutomationTarget::Plugin(p) => format!("Plugin {}", p.param_id),
            AutomationTarget::Macro(i) => format!("Macro {}", i + 1),
            AutomationTarget::MasterVolume => "Master".into(),
            AutomationTarget::GrooveMaster => "Groove master".into(),
            AutomationTarget::GrooveFxPitch => "Groove pitch".into(),
            AutomationTarget::GrooveFxFilter => "Groove filter".into(),
            AutomationTarget::GrooveFxPerform => "Groove perform".into(),
            AutomationTarget::Tempo => "Tempo".into(),
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct AutomationPoint {
    pub tick: u64,
    pub value: f32,
    pub curve: Curve,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AutomationLane {
    pub target: AutomationTarget,
    #[serde(default)]
    pub mode: AutomationMode,
    #[serde(default)]
    pub points: Vec<AutomationPoint>,
    #[serde(default = "default_true_arr")]
    pub visible: bool,
    #[serde(default)]
    pub height: f32,
    /// `AutomationMode::Touch`: el control está siendo movido ahora.
    #[serde(default)]
    pub touching: bool,
    /// `AutomationMode::Latch`: grabación latched activa tras tocar.
    #[serde(default)]
    pub latch_active: bool,
}

impl AutomationLane {
    pub fn new(target: AutomationTarget) -> Self {
        AutomationLane {
            target,
            mode: AutomationMode::Read,
            points: Vec::new(),
            visible: true,
            height: 40.0,
            touching: false,
            latch_active: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SourceSegment {
    pub source_id: u64,
    pub start_tick: u64,
    pub length_tick: u64,
    pub content_offset_tick: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum ClipSourceKind {
    Midi {
        notes: Vec<MidiNote>,
        length_tick: u64,
    },
    Audio {
        path: String,
        sample_rate: u32,
        channels: u8,
        frames: u64,
    },
    LauncherLink {
        track: u16,
        scene: u16,
        snapshot_hash: u64,
    },
    Composite {
        segments: Vec<SourceSegment>,
    },
    /// Groove Machine: mini-arrange `PatternSequenceClip` referencing `GroovePatternBank` by `PatternId`.
    /// No notes are copied; patterns are shared until `make_unique`.
    GroovePatternSequence {
        sequence: crate::groove::PatternSequenceClip,
        length_tick: u64,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ClipSource {
    pub id: u64,
    pub kind: ClipSourceKind,
    #[serde(default)]
    pub automation: Vec<AutomationLane>,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct WarpMarker {
    pub source_tick: u64,
    pub local_tick: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ArrangeClip {
    pub id: u64,
    pub track_id: u64,
    pub source_id: u64,
    pub start_tick: u64,
    pub length_tick: u64,
    #[serde(default)]
    pub content_offset_tick: u64,
    #[serde(default)]
    pub loop_start_tick: u64,
    #[serde(default = "default_loop_length")]
    pub loop_length_tick: u64,
    #[serde(default)]
    pub loop_count: u32, // 0 = no repetir
    pub name: String,
    pub color: [u8; 3],
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub gain_db: f32,
    #[serde(default)]
    pub fade_in: Fade,
    #[serde(default)]
    pub fade_out: Fade,
    #[serde(default)]
    pub reverse: bool,
    #[serde(default)]
    pub take: Option<u64>,
    #[serde(default)]
    pub linked: bool,
    /// Velocidad de reproducción de audio (1.0 = normal). Base warp/stretch.
    #[serde(default = "default_playback_rate")]
    pub playback_rate: f32,
    #[serde(default = "default_true")]
    pub preserve_pitch: bool,
    /// Warp markers básicos (source_tick, local_tick). Base para stretch no lineal.
    #[serde(default)]
    pub warp_markers: Vec<WarpMarker>,
}

fn default_loop_length() -> u64 {
    TICKS_PER_BAR
}
fn default_playback_rate() -> f32 {
    1.0
}
fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TrackGroup {
    pub id: u64,
    pub name: String,
    pub color: [u8; 3],
    #[serde(default)]
    pub folded: bool,
    #[serde(default)]
    pub track_ids: Vec<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DockTab {
    #[default]
    Editor,
    Mixer,
    Automation,
    Inspector,
}

impl DockTab {
    pub fn label(self) -> &'static str {
        match self {
            DockTab::Editor => "Editor",
            DockTab::Mixer => "Mixer",
            DockTab::Automation => "Automatización",
            DockTab::Inspector => "Inspector",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ArrangerViewState {
    #[serde(default = "default_zoom_x")]
    pub zoom_x: f32,
    #[serde(default)]
    pub scroll_tick: u64,
    #[serde(default = "default_track_height")]
    pub track_height: f32,
    #[serde(default = "default_true_arr")]
    pub dock_open: bool,
    #[serde(default = "default_dock_height")]
    pub dock_height: f32,
    #[serde(default)]
    pub dock_tab: DockTab,
    #[serde(default = "default_true_arr")]
    pub follow_playhead: bool,
    #[serde(default)]
    pub tool: ArrangerTool,
    #[serde(default)]
    pub grid: GridSettings,
    #[serde(default)]
    pub selected_track: Option<u64>,
    #[serde(default)]
    pub selected_clip: Option<u64>,
    #[serde(default)]
    pub cursor_tick: u64,
}

fn default_true_arr() -> bool {
    true
}

impl Default for ArrangerViewState {
    fn default() -> Self {
        ArrangerViewState {
            zoom_x: default_zoom_x(),
            scroll_tick: 0,
            track_height: default_track_height(),
            dock_open: true,
            dock_height: default_dock_height(),
            dock_tab: DockTab::Editor,
            follow_playhead: true,
            tool: ArrangerTool::Pointer,
            grid: GridSettings::default(),
            selected_track: None,
            selected_clip: None,
            cursor_tick: 0,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ArrangerRecordState {
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub start_tick: u64,
    #[serde(default)]
    pub punch_in_tick: Option<u64>,
    #[serde(default)]
    pub punch_out_tick: Option<u64>,
    #[serde(default)]
    pub next_take: u32,
    #[serde(default)]
    pub count_in_remaining_bars: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ArrangerRecordSettings {
    #[serde(default)]
    pub count_in_bars: u32,
    #[serde(default)]
    pub metronome: bool,
    #[serde(default)]
    pub punch_enabled: bool,
    #[serde(default)]
    pub pre_roll_bars: u32,
    #[serde(default)]
    pub loop_takes: bool,
}

impl Default for ArrangerRecordSettings {
    fn default() -> Self {
        ArrangerRecordSettings {
            count_in_bars: 1,
            metronome: true,
            punch_enabled: false,
            pre_roll_bars: 0,
            loop_takes: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Arrangement {
    #[serde(default)]
    pub clips: Vec<ArrangeClip>,
    #[serde(default)]
    pub sources: Vec<ClipSource>,
    #[serde(default)]
    pub markers: Vec<Marker>,
    #[serde(default)]
    pub groups: Vec<TrackGroup>,
    #[serde(default)]
    pub loop_region: LoopRegion,
    #[serde(default)]
    pub tempo_map: TempoMap,
    #[serde(default)]
    pub meter_map: MeterMap,
    #[serde(default)]
    pub record: ArrangerRecordSettings,
    #[serde(default)]
    pub record_state: ArrangerRecordState,
    #[serde(default)]
    pub view: ArrangerViewState,
    #[serde(default = "default_next_id")]
    pub next_id: u64,
}

fn default_next_id() -> u64 {
    1
}

impl Arrangement {
    pub fn new() -> Self {
        Arrangement::default()
    }

    pub fn alloc_id(&mut self) -> u64 {
        let id = self.next_id.max(1);
        self.next_id = id.saturating_add(1);
        id
    }

    pub fn clip(&self, id: u64) -> Option<&ArrangeClip> {
        self.clips.iter().find(|c| c.id == id)
    }
    pub fn clip_mut(&mut self, id: u64) -> Option<&mut ArrangeClip> {
        self.clips.iter_mut().find(|c| c.id == id)
    }
    pub fn source(&self, id: u64) -> Option<&ClipSource> {
        self.sources.iter().find(|s| s.id == id)
    }
    pub fn source_mut(&mut self, id: u64) -> Option<&mut ClipSource> {
        self.sources.iter_mut().find(|s| s.id == id)
    }

    pub fn track_clips(&self, track_id: u64) -> Vec<&ArrangeClip> {
        let mut v: Vec<&ArrangeClip> = self
            .clips
            .iter()
            .filter(|c| c.track_id == track_id)
            .collect();
        v.sort_by_key(|c| c.start_tick);
        v
    }

    pub fn normalize(&mut self) {
        // `self` no puede llamarse `normalize` en el mismo `Self`; ordena y clampa.
        self.clips.sort_by_key(|c| (c.track_id, c.start_tick, c.id));
        self.clips.truncate(ARRANGER_MAX_CLIPS);
        for c in &mut self.clips {
            if c.length_tick == 0 {
                c.length_tick = 1;
            }
            if c.loop_length_tick == 0 {
                c.loop_length_tick = c.length_tick.max(1);
            }
            c.fade_in.length_tick = c.fade_in.length_tick.min(c.length_tick);
            c.fade_out.length_tick = c.fade_out.length_tick.min(c.length_tick);
        }
        self.markers.sort_by_key(|m| (m.tick, m.id));
        if self.loop_region.end_tick < self.loop_region.start_tick {
            self.loop_region.end_tick = self.loop_region.start_tick;
        }
        if self.view.zoom_x <= 0.0 {
            self.view.zoom_x = 0.05;
        }
        if self.view.track_height < 1.0 {
            self.view.track_height = 64.0;
        }
    }

    pub fn add_clip(&mut self, clip: ArrangeClip) {
        if self.clips.len() >= ARRANGER_MAX_CLIPS {
            return;
        }
        self.clips.push(clip);
    }

    pub fn remove_clip(&mut self, id: u64) -> bool {
        let n = self.clips.len();
        self.clips.retain(|c| c.id != id);
        n != self.clips.len()
    }

    /// Mover un clip a una pista/instante. La pista destino debe ser compatible (comprobado por llamador).
    pub fn move_clip(&mut self, id: u64, track_id: u64, start_tick: u64) -> bool {
        let Some(c) = self.clip_mut(id) else {
            return false;
        };
        c.track_id = track_id;
        c.start_tick = start_tick;
        true
    }

    pub fn insert_time(&mut self, at_tick: u64, len_tick: u64) {
        for c in &mut self.clips {
            if c.start_tick >= at_tick {
                c.start_tick = c.start_tick.saturating_add(len_tick);
            } else if c.start_tick + c.length_tick > at_tick {
                // Clip que cruza el punto: extender su longitud.
                c.length_tick = c.length_tick.saturating_add(len_tick);
            }
        }
        for m in &mut self.markers {
            if m.tick >= at_tick {
                m.tick = m.tick.saturating_add(len_tick);
            }
        }
        if self.loop_region.end_tick > at_tick {
            self.loop_region.end_tick = self.loop_region.end_tick.saturating_add(len_tick);
        }
        if self.loop_region.start_tick >= at_tick {
            self.loop_region.start_tick = self.loop_region.start_tick.saturating_add(len_tick);
        }
    }

    pub fn delete_time(&mut self, at_tick: u64, len_tick: u64) {
        let end = at_tick.saturating_add(len_tick);
        self.clips
            .retain(|c| !(c.start_tick >= at_tick && c.start_tick < end));
        for c in &mut self.clips {
            if c.start_tick >= end {
                c.start_tick -= len_tick;
            } else if c.start_tick + c.length_tick > at_tick {
                let shrink = (c.start_tick + c.length_tick).min(end) - c.start_tick.max(at_tick);
                c.length_tick = c.length_tick.saturating_sub(shrink);
            }
        }
        self.markers
            .retain(|m| !(m.tick >= at_tick && m.tick < end));
        for m in &mut self.markers {
            if m.tick >= end {
                m.tick -= len_tick;
            }
        }
        // Loop simplificado.
        if self.loop_region.end_tick > at_tick {
            self.loop_region.end_tick = self
                .loop_region
                .end_tick
                .saturating_sub(len_tick.min(self.loop_region.end_tick - at_tick));
        }
        if self.loop_region.start_tick >= at_tick {
            self.loop_region.start_tick = self
                .loop_region
                .start_tick
                .saturating_sub(len_tick.min(self.loop_region.start_tick - at_tick));
        }
    }

    pub fn snap_tick(&self, tick: u64) -> u64 {
        if self.view.grid.off {
            return tick;
        }
        let step = if self.view.grid.snap == Snap::Off {
            0
        } else {
            self.view.grid.snap.ticks()
        };
        let step = if self.view.grid.triplet {
            (step * 2 / 3).max(1)
        } else {
            step
        };
        if step == 0 {
            return tick;
        }
        ((tick + step / 2) / step) * step
    }

    pub fn bar_beat(&self, tick: u64) -> (u64, u64, u64) {
        self.meter_map.bar_beat_at(tick)
    }
}

/// LCM entero para cuantización LCM (cap evita periodos enormes; `None` si desborda).
/// Redondea `tick` a la rejilla `grid` (ticks). `grid == 0` (Immediate) no cambia nada.
pub fn round_to_grid(tick: u64, grid: u64) -> u64 {
    if grid == 0 {
        return tick;
    }
    tick.saturating_add(grid / 2) / grid * grid
}

impl Arrangement {
    /// Cierra un clip capturado en vivo en `end_tick`: la longitud real pasa a ser
    /// `end_tick - start_tick`, se acotan loops y fades y (opcional) se sobrescribe
    /// lo que hubiera debajo en la misma pista, como al grabar en el arrange de Bitwig.
    /// Devuelve `false` si el clip no existe o `end_tick` no es posterior al inicio.
    pub fn finish_captured_clip(&mut self, id: u64, end_tick: u64, overwrite: bool) -> bool {
        let Some(c) = self.clip_mut(id) else {
            return false;
        };
        if end_tick <= c.start_tick {
            return false;
        }
        let len = end_tick - c.start_tick;
        c.length_tick = len;
        let covering = len
            .div_ceil(c.loop_length_tick.max(1))
            .saturating_sub(1)
            .min(u32::MAX as u64) as u32;
        c.loop_count = c.loop_count.min(covering);
        c.fade_in.length_tick = c.fade_in.length_tick.min(len);
        c.fade_out.length_tick = c.fade_out.length_tick.min(len);
        let (track_id, start) = (c.track_id, c.start_tick);
        if overwrite {
            self.overwrite_range(track_id, id, start, end_tick);
        }
        true
    }

    /// Libera `[start, end)` en una pista para el clip `keep_id`: borra los clips
    /// totalmente cubiertos, recorta por la derecha el que empieza antes y recorta por
    /// la izquierda (avanzando su `content_offset_tick`) el que termina después.
    /// Si un clip ajeno rodea el rango por ambos lados se conserva solo su parte
    /// izquierda (la cola se descarta).
    pub fn overwrite_range(&mut self, track_id: u64, keep_id: u64, start: u64, end: u64) {
        if end <= start {
            return;
        }
        let mut covered = Vec::new();
        for c in self
            .clips
            .iter_mut()
            .filter(|c| c.track_id == track_id && c.id != keep_id)
        {
            let c_end = c.start_tick.saturating_add(c.length_tick);
            if c_end <= start || c.start_tick >= end {
                continue;
            }
            if c.start_tick >= start && c_end <= end {
                covered.push(c.id);
            } else if c.start_tick < start {
                c.length_tick = start - c.start_tick;
                c.fade_in.length_tick = c.fade_in.length_tick.min(c.length_tick);
                c.fade_out.length_tick = c.fade_out.length_tick.min(c.length_tick);
            } else {
                let shift = end - c.start_tick;
                c.start_tick = end;
                c.length_tick = c_end - end;
                c.content_offset_tick = c.content_offset_tick.saturating_add(shift);
                c.fade_in.length_tick = c.fade_in.length_tick.min(c.length_tick);
                c.fade_out.length_tick = c.fade_out.length_tick.min(c.length_tick);
            }
        }
        self.clips.retain(|c| !covered.contains(&c.id));
    }
}

pub fn lcm_ticks(a: u64, b: u64) -> Option<u64> {
    if a == 0 || b == 0 {
        return None;
    }
    let g = gcd_ticks(a, b);
    a.checked_div(g).and_then(|x| x.checked_mul(b))
}

pub fn gcd_ticks(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let t = b;
        b = a % b;
        a = t;
    }
    a.max(1)
}

/// Alinear `tick` hacia arriba al siguiente múltiplo de `grid`, o al `period` LCM si se pide ciclo completo.
pub fn align_tick(tick: u64, grid: u64, full_cycle_period: Option<u64>, full_cycle: bool) -> u64 {
    let step = if full_cycle {
        full_cycle_period.unwrap_or(grid)
    } else {
        grid
    };
    if step == 0 {
        return tick;
    }
    tick.div_ceil(step).saturating_mul(step)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snap_ticks_ppq480() {
        assert_eq!(Snap::Bar.ticks(), TICKS_PER_BAR);
        assert_eq!(Snap::Sixteenth.ticks(), 120);
        assert_eq!(Snap::ThirtySecond.ticks(), 60);
        assert_eq!(Snap::Off.ticks(), 0);
    }

    #[test]
    fn snap_redondea_a_medio_grid() {
        let mut a = Arrangement::default();
        a.view.grid.snap = Snap::Quarter;
        assert_eq!(a.snap_tick(0), 0);
        assert_eq!(a.snap_tick(239), 0);
        assert_eq!(a.snap_tick(241), 480);
    }

    #[test]
    fn meter_4_4_bar_ticks() {
        let sig = TimeSignature {
            numerator: 4,
            denominator: 4,
        };
        assert_eq!(sig.ticks_per_bar(), TICKS_PER_BAR);
        let m = MeterMap { events: vec![] };
        assert_eq!(
            m.sig_at(0),
            TimeSignature {
                numerator: 4,
                denominator: 4
            }
        );
    }

    #[test]
    fn meter_cambio_3_4() {
        let m = MeterMap {
            events: vec![
                MeterEvent {
                    tick: 0,
                    sig: TimeSignature {
                        numerator: 4,
                        denominator: 4,
                    },
                },
                MeterEvent {
                    tick: TICKS_PER_BAR,
                    sig: TimeSignature {
                        numerator: 3,
                        denominator: 4,
                    },
                },
            ],
        };
        let sig = m.sig_at(TICKS_PER_BAR + 10);
        assert_eq!(sig.numerator, 3);
        assert_eq!(sig.ticks_per_bar(), 1440);
    }

    #[test]
    fn lcm_ticks_basico() {
        assert_eq!(lcm_ticks(1920, 7680), Some(7680));
        assert_eq!(lcm_ticks(3 * 480, 4 * 480), Some(12 * 480));
        assert_eq!(lcm_ticks(0, 480), None);
    }

    #[test]
    fn insert_delete_time_desplaza_clips_marcadores_automation() {
        let mut a = Arrangement::default();
        let src = 1u64;
        a.sources.push(ClipSource {
            id: src,
            kind: ClipSourceKind::Midi {
                notes: vec![],
                length_tick: 1920,
            },
            automation: vec![AutomationLane::new(AutomationTarget::Volume)],
        });
        a.clips.push(ArrangeClip {
            id: 10,
            track_id: 1,
            source_id: src,
            start_tick: 1920,
            length_tick: 480,
            content_offset_tick: 0,
            loop_start_tick: 0,
            loop_length_tick: 1920,
            loop_count: 0,
            name: "c".into(),
            color: [1, 2, 3],
            muted: false,
            gain_db: 0.0,
            fade_in: Fade::default(),
            fade_out: Fade::default(),
            reverse: false,
            take: None,
            linked: false,
            playback_rate: 1.0,
            preserve_pitch: true,
            warp_markers: Vec::new(),
        });
        a.markers.push(Marker {
            id: 1,
            tick: 1920,
            name: "v".into(),
            color: [0, 0, 0],
        });
        a.insert_time(1920, 480);
        assert_eq!(a.clips[0].start_tick, 2400);
        assert_eq!(a.markers[0].tick, 2400);
        a.delete_time(1920, 480);
        assert_eq!(a.clips[0].start_tick, 1920);
        assert_eq!(a.markers[0].tick, 1920);
    }

    #[test]
    fn arrange_clip_serde_roundtrip_defaults() {
        let c = ArrangeClip {
            id: 1,
            track_id: 1,
            source_id: 1,
            start_tick: 0,
            length_tick: 1920,
            content_offset_tick: 0,
            loop_start_tick: 0,
            loop_length_tick: 1920,
            loop_count: 0,
            name: "x".into(),
            color: [1, 2, 3],
            muted: false,
            gain_db: 0.0,
            fade_in: Fade::default(),
            fade_out: Fade::default(),
            reverse: false,
            take: None,
            linked: false,
            playback_rate: 1.0,
            preserve_pitch: true,
            warp_markers: Vec::new(),
        };
        let j = serde_json::to_string(&c).unwrap();
        let back: ArrangeClip = serde_json::from_str(&j).unwrap();
        assert_eq!(back.start_tick, 0);
        assert_eq!(back.loop_length_tick, 1920);
    }
}

/// Evaluar una `AutomationLane` en `tick`. `Off` → `None`; `Read/Touch/Latch/Write` leen.
pub fn automation_value(lane: &AutomationLane, tick: u64) -> Option<f32> {
    if lane.mode == AutomationMode::Off {
        return None;
    }
    if lane.points.is_empty() {
        return None;
    }
    // Sorted por tick; usar slice order (migración normaliza). Buscar segmento.
    let pts = &lane.points;
    if tick <= pts[0].tick {
        return Some(pts[0].value);
    }
    if tick >= pts[pts.len() - 1].tick {
        return Some(pts[pts.len() - 1].value);
    }
    let mut i = 0;
    while i + 1 < pts.len() && pts[i + 1].tick <= tick {
        i += 1;
    }
    let a = pts[i];
    let b = pts[i + 1];
    let span = (b.tick - a.tick).max(1) as f32;
    let t = ((tick - a.tick) as f32 / span).clamp(0.0, 1.0);
    let v = match a.curve {
        Curve::Hold => a.value,
        Curve::Linear => a.value + (b.value - a.value) * t,
        Curve::Exponential => a.value + (b.value - a.value) * (t * t),
        Curve::SCurve => {
            let s = t * t * (3.0 - 2.0 * t);
            a.value + (b.value - a.value) * s
        }
    };
    Some(v)
}

/// Puntos de una `Curve` en forma (no requiere UI).
pub fn curve_is_ramp(c: Curve) -> bool {
    !matches!(c, Curve::Hold)
}

#[cfg(test)]
mod capture_close_tests {
    use super::*;

    fn clip(id: u64, track: u64, start: u64, len: u64) -> ArrangeClip {
        ArrangeClip {
            id,
            track_id: track,
            source_id: id,
            start_tick: start,
            length_tick: len,
            content_offset_tick: 0,
            loop_start_tick: 0,
            loop_length_tick: TICKS_PER_BAR,
            loop_count: 99,
            name: format!("c{id}"),
            color: [1, 2, 3],
            muted: false,
            gain_db: 0.0,
            fade_in: Fade {
                length_tick: len,
                curve: Curve::Linear,
            },
            fade_out: Fade::default(),
            reverse: false,
            take: None,
            linked: false,
            playback_rate: 1.0,
            preserve_pitch: true,
            warp_markers: Vec::new(),
        }
    }

    #[test]
    fn round_to_grid_redondea_y_respeta_immediate() {
        assert_eq!(round_to_grid(1000, 0), 1000);
        assert_eq!(round_to_grid(1910, 1920), 1920);
        assert_eq!(round_to_grid(1000, 1920), 1920);
        assert_eq!(round_to_grid(900, 1920), 0);
    }

    #[test]
    fn finish_recorta_longitud_loops_y_fades() {
        let mut a = Arrangement::new();
        a.add_clip(clip(1, 7, 1920, 8 * TICKS_PER_BAR));
        assert!(a.finish_captured_clip(1, 1920 + 2 * TICKS_PER_BAR, false));
        let c = a.clip(1).unwrap();
        assert_eq!(c.length_tick, 2 * TICKS_PER_BAR);
        assert_eq!(c.loop_count, 1); // 2 compases = 2 pasadas = 1 repetición
        assert_eq!(c.fade_in.length_tick, 2 * TICKS_PER_BAR);
    }

    #[test]
    fn finish_ignora_fin_anterior_al_inicio() {
        let mut a = Arrangement::new();
        a.add_clip(clip(1, 7, 4000, 4000));
        assert!(!a.finish_captured_clip(1, 0, true));
        assert!(!a.finish_captured_clip(1, 4000, true));
        assert_eq!(a.clip(1).unwrap().length_tick, 4000);
        assert!(!a.finish_captured_clip(99, 9999, true));
    }

    #[test]
    fn overwrite_borra_recorta_y_solo_afecta_a_su_pista() {
        let mut a = Arrangement::new();
        a.add_clip(clip(10, 1, 0, 2000)); // recortado por la derecha
        a.add_clip(clip(11, 1, 2500, 500)); // cubierto del todo
        a.add_clip(clip(12, 1, 4000, 4000)); // recortado por la izquierda
        a.add_clip(clip(13, 2, 2000, 3000)); // otra pista: intacto
        a.add_clip(clip(1, 1, 1000, 5000)); // el capturado: [1000, 6000)
        assert!(a.finish_captured_clip(1, 6000, true));
        assert_eq!(a.clip(10).unwrap().length_tick, 1000);
        assert!(a.clip(11).is_none());
        let c12 = a.clip(12).unwrap();
        assert_eq!(
            (c12.start_tick, c12.length_tick, c12.content_offset_tick),
            (6000, 2000, 2000)
        );
        let c13 = a.clip(13).unwrap();
        assert_eq!((c13.start_tick, c13.length_tick), (2000, 3000));
        assert_eq!(a.clip(1).unwrap().length_tick, 5000);
    }
}
