// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Arranger / timeline screen (fase pro).
//!
//! Layout Bitwig-style: toolbar de transporte/arranger, ruler alineado al canvas
//! (comienza después de las cabeceras de pista), pistas a la izquierda, canvas con
//! clips, status bar y dock acoplado (editor/mixer/automatización/inspector).
//!
//! Scroll: fuente única (`SessionView.arr_h_scroll` / `arr_v_scroll`) compartida
//! entre ruler, cabeceras y canvas → ruler y pistas nunca se desalinean.

use std::sync::atomic::Ordering;

use egui::{pos2, vec2, Align2, Color32, FontId, Margin, Rect, RichText, Sense, Stroke};
use lanzadera_core::arrangement::TimeSignature;
use lanzadera_core::edit::{apply_arrange_edit, ArrangeEdit};
use lanzadera_core::{
    ArrangeClip, Arrangement, ArrangerTool, ClipSource, ClipSourceKind, DockTab, Fade, Marker,
    Snap, Track, TrackKind, TrackSourceMode, TICKS_PER_BAR,
};
use lanzadera_engine::shared::SessionShared;

use crate::theme::theme;
use crate::view::SessionView;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AppMode {
    #[default]
    Launcher,
    Arranger,
}

impl AppMode {
    pub fn label(self) -> &'static str {
        match self {
            AppMode::Launcher => "Launcher",
            AppMode::Arranger => "Arranger",
        }
    }
}

const RULER_H: f32 = 30.0;
const STATUS_H: f32 = 22.0;
const TRACK_W: f32 = 196.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArrangerDragKind {
    Move,
    ResizeLeft,
    ResizeRight,
    RubberBand,
    FadeIn,
    FadeOut,
    LoopHandle,
    SlipLeft,
    SlipRight,
    TrackBorder,
    TimeSelect,
}

#[derive(Clone, Debug)]
pub struct ArrangerDrag {
    pub kind: ArrangerDragKind,
    pub clip_id: u64,
    pub start_pos: egui::Pos2,
    pub start_tick: u64,
    pub start_track: usize,
    pub orig_start: u64,
    pub orig_len: u64,
    pub orig_track_id: u64,
    pub orig_content_offset: u64,
    pub orig_fade_in: u64,
    pub orig_fade_out: u64,
    pub orig_loop_count: u32,
    pub items: Vec<(u64, u64, u64)>, // (clip_id, orig_start, orig_track_id)
}

impl ArrangerDrag {
    fn new(
        clip_id: u64,
        start_track: usize,
        orig_start: u64,
        orig_len: u64,
        orig_track_id: u64,
        orig_content_offset: u64,
    ) -> Self {
        Self {
            kind: ArrangerDragKind::Move,
            clip_id,
            start_pos: egui::Pos2::ZERO,
            start_tick: orig_start,
            start_track,
            orig_start,
            orig_len,
            orig_track_id,
            orig_content_offset,
            orig_fade_in: 0,
            orig_fade_out: 0,
            orig_loop_count: 0,
            items: vec![(clip_id, orig_start, orig_track_id)],
        }
    }
}

#[derive(Clone, Debug)]
pub struct ArrangerAutoDrag {
    pub track_id: u64,
    pub lane_index: usize,
    pub orig_tick: u64,
}

struct ArrangerSnap {
    tracks: Vec<Track>,
    arrangement: Arrangement,
    tempo: f64,
    playing: bool,
}

fn set_view(shared: &SessionShared, f: impl FnOnce(&mut lanzadera_core::ArrangerViewState)) {
    shared.edit(|st| f(&mut st.arrangement.view));
}

#[derive(Clone, Debug)]
struct TrackLayout {
    tops: Vec<f32>,
    heights: Vec<f32>,
    total: f32,
}

const AUTO_LANE_H: f32 = 44.0;

fn auto_lane_count(track: &Track, auto_tracks: &std::collections::HashSet<u64>) -> usize {
    if !auto_tracks.contains(&track.id) {
        return 0;
    }
    track.automation.iter().filter(|l| l.visible).count()
}

fn layout_for(snap: &ArrangerSnap, auto_tracks: &std::collections::HashSet<u64>) -> TrackLayout {
    let base = snap.arrangement.view.track_height.max(24.0);
    let mut tops = Vec::with_capacity(snap.tracks.len());
    let mut heights = Vec::with_capacity(snap.tracks.len());
    let mut y = 0.0f32;
    for tr in &snap.tracks {
        let main = if tr.folded { 26.0 } else { base };
        let extra = if tr.folded {
            0.0
        } else {
            auto_lane_count(tr, auto_tracks) as f32 * AUTO_LANE_H
        };
        let h = main + extra;
        tops.push(y);
        heights.push(h);
        y += h;
    }
    TrackLayout {
        tops,
        heights,
        total: y,
    }
}

fn main_track_h(snap: &ArrangerSnap, track: &Track) -> f32 {
    let base = snap.arrangement.view.track_height.max(24.0);
    if track.folded {
        26.0
    } else {
        base
    }
}

fn row_index_for(layout: &TrackLayout, y: f32) -> Option<usize> {
    for (i, top) in layout.tops.iter().enumerate() {
        let h = layout.heights.get(i).copied().unwrap_or(60.0);
        if y >= *top && y < *top + h {
            return Some(i);
        }
    }
    None
}

fn content_end_tick(snap: &ArrangerSnap) -> u64 {
    let mut end = (32usize * 4) as u64 * lanzadera_core::TICKS_PER_BAR;
    for c in &snap.arrangement.clips {
        end = end.max(
            c.start_tick
                .saturating_add(c.length_tick)
                .saturating_add(lanzadera_core::TICKS_PER_BAR),
        );
    }
    for m in &snap.arrangement.markers {
        end = end.max(m.tick);
    }
    if snap.arrangement.loop_region.enabled {
        end = end.max(snap.arrangement.loop_region.end_tick);
    }
    end
}

fn apply_edit(shared: &SessionShared, cmd: ArrangeEdit) {
    shared
        .history_push_req
        .store(true, std::sync::atomic::Ordering::Relaxed);
    shared.edit(|st| apply_arrange_edit(st, cmd));
}
fn set_cursor(shared: &SessionShared, tick: u64) {
    shared.edit(|st| st.arrangement.view.cursor_tick = tick);
}
fn seek_only(shared: &SessionShared, tick: u64) {
    shared
        .seek_req
        .store(tick.saturating_add(1), Ordering::Relaxed);
}
fn locate(shared: &SessionShared, tick: u64) {
    seek_only(shared, tick);
    set_cursor(shared, tick);
}

fn selected_clips(snap: &ArrangerSnap, view: &SessionView) -> Vec<ArrangeClip> {
    let mut ids = view.arranger_selected.clone();
    if ids.is_empty() {
        if let Some(id) = snap.arrangement.view.selected_clip {
            ids.push(id);
        }
    }
    let mut out = Vec::new();
    for id in ids {
        if let Some(c) = snap.arrangement.clip(id) {
            out.push(c.clone());
        }
    }
    out
}

fn set_selection(shared: &SessionShared, view: &mut SessionView, ids: Vec<u64>) {
    view.arranger_selected = ids.clone();
    let first = ids.first().copied();
    shared.edit(|st| {
        st.arrangement.view.selected_clip = first;
        // Click directo en take: hacerlo activo dentro de su grupo.
        if ids.len() == 1 {
            if let Some(id) = first {
                if let Some(c) = st.arrangement.clips.iter().find(|c| c.id == id).cloned() {
                    if c.take.is_some() {
                        let tid = c.track_id;
                        let start = c.start_tick;
                        for x in st.arrangement.clips.iter_mut() {
                            if x.track_id == tid && x.start_tick == start && x.take.is_some() {
                                x.muted = x.id != id;
                            }
                        }
                    }
                }
            }
        }
    });
}

fn create_midi_clip(shared: &SessionShared, track_id: u64, at_tick: u64, length_tick: u64) -> u64 {
    shared.edit(|st| {
        let len = length_tick.max(1);
        let src_id = st.arrangement.alloc_id();
        let id = st.arrangement.alloc_id();
        st.arrangement.sources.push(ClipSource {
            id: src_id,
            kind: ClipSourceKind::Midi {
                notes: vec![],
                length_tick: len,
            },
            automation: vec![],
        });
        st.arrangement.add_clip(ArrangeClip {
            id,
            track_id,
            source_id: src_id,
            start_tick: at_tick,
            length_tick: len,
            content_offset_tick: 0,
            loop_start_tick: 0,
            loop_length_tick: len,
            loop_count: 0,
            name: "MIDI".into(),
            color: [120, 180, 240],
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
        id
    })
}

fn duplicate_at(
    st: &mut lanzadera_core::SessionState,
    c: &ArrangeClip,
    start_tick: u64,
    track_id: u64,
) -> Option<u64> {
    let new_src = st.arrangement.alloc_id();
    let mut src = st.arrangement.source(c.source_id)?.clone();
    src.id = new_src;
    st.arrangement.sources.push(src);
    let new_id = st.arrangement.alloc_id();
    let mut nc = c.clone();
    nc.id = new_id;
    nc.source_id = new_src;
    nc.start_tick = start_tick;
    nc.track_id = track_id;
    nc.linked = false;
    st.arrangement.add_clip(nc);
    Some(new_id)
}

fn add_marker(shared: &SessionShared, tick: u64) {
    shared.edit(|st| {
        let id = st.arrangement.alloc_id();
        let name = format!("M{}", st.arrangement.markers.len() + 1);
        st.arrangement.markers.push(Marker {
            id,
            tick,
            name,
            color: [200, 165, 80],
        });
    });
}

fn add_track_end(shared: &SessionShared) {
    shared.edit(|st| {
        let mut tr = Track::default();
        tr.name = format!("Pista {}", st.tracks.len() + 1);
        tr.kind = TrackKind::Audio;
        let _ = st.push_track(tr);
    });
}

fn tool_short_label(t: ArrangerTool) -> &'static str {
    match t {
        ArrangerTool::Pointer => "↖",
        ArrangerTool::Pencil => "✎",
        ArrangerTool::Blade => "✂",
        ArrangerTool::Eraser => "⌧",
        ArrangerTool::Mute => "⊘",
        ArrangerTool::TimeSelect => "↔",
    }
}

// ── render ──────────────────────────────────────────────────────────────────

pub fn render(ctx: &egui::Context, shared: &SessionShared, view: &mut SessionView, audio_on: bool) {
    let snap = {
        let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
        ArrangerSnap {
            tracks: st.tracks.clone(),
            arrangement: st.arrangement.clone(),
            tempo: st.tempo,
            playing: st.playing,
        }
    };
    let play_tick = shared.transport_ticks.load(Ordering::Relaxed);

    if !view.arr_scroll_init {
        let zoom = snap.arrangement.view.zoom_x.max(0.002);
        view.arr_h_scroll = snap.arrangement.view.scroll_tick as f32 * zoom;
        view.arr_v_scroll = 0.0;
        view.arr_scroll_init = true;
    }

    egui::TopBottomPanel::top("arranger_toolbar")
        .frame(
            egui::Frame::none()
                .fill(theme().transport_bg)
                .inner_margin(Margin::symmetric(6.0, 2.0)),
        )
        .show(ctx, |ui| render_toolbar(ui, shared, view, &snap));
    egui::TopBottomPanel::bottom(if snap.arrangement.view.dock_open {
        "arranger_dock"
    } else {
        "arranger_status"
    })
    .resizable(snap.arrangement.view.dock_open)
    .default_height(if snap.arrangement.view.dock_open {
        snap.arrangement.view.dock_height.max(120.0)
    } else {
        STATUS_H
    })
    .show(ctx, |ui| {
        if snap.arrangement.view.dock_open {
            render_dock(ctx, ui, shared, view, &snap, audio_on);
        } else {
            render_status(ui, shared, view, &snap, play_tick);
        }
    });

    render_tracks(ctx, shared, view, &snap);
    render_timeline(ctx, shared, view, &snap, play_tick);

}

// ── Toolbar ─────────────────────────────────────────────────────────────────

fn render_toolbar(
    ui: &mut egui::Ui,
    shared: &SessionShared,
    view: &mut SessionView,
    snap: &ArrangerSnap,
) {
    ui.horizontal(|ui| {
        for tool in [
            ArrangerTool::Pointer, ArrangerTool::Pencil, ArrangerTool::Blade, ArrangerTool::Eraser, ArrangerTool::Mute, ArrangerTool::TimeSelect,
        ] {
            let tip = match tool {
                ArrangerTool::Pointer => "Herramienta Puntero: seleccionar/mover/redimensionar clips (Tab cicla herramientas)",
                ArrangerTool::Pencil => "Herramienta Lápiz: crear clips MIDI",
                ArrangerTool::Blade => "Herramienta Cuchilla: cortar clip en el cursor (S)",
                ArrangerTool::Eraser => "Herramienta Borrador: eliminar clip",
                ArrangerTool::Mute => "Herramienta Mute: silenciar/activar clip",
                ArrangerTool::TimeSelect => "Herramienta Selección de tiempo: arrastrar para seleccionar rango/loop",
            };
            let icon = match tool {
                ArrangerTool::Pointer => crate::icons::Icon::Pointer,
                ArrangerTool::Pencil => crate::icons::Icon::Pencil,
                ArrangerTool::Blade => crate::icons::Icon::Scissors,
                ArrangerTool::Eraser => crate::icons::Icon::Eraser,
                ArrangerTool::Mute => crate::icons::Icon::Mute,
                ArrangerTool::TimeSelect => crate::icons::Icon::TimeSelect,
            };
            let selected = snap.arrangement.view.tool == tool;
            let r = crate::icons::icon_button(ui, icon, selected, tip);
            if r.clicked() { set_view(shared, move |v| v.tool = tool); }
            if r.hovered() { view.hover_hint = crate::view::HoverHint::simple(tip); }
        }
        ui.separator();
        let mut snap_sel = snap.arrangement.view.grid.snap;
        let snap_resp = egui::ComboBox::from_id_source("arranger_snap").selected_text(snap_sel.label()).width(70.0).show_ui(ui, |ui| {
            for s in [Snap::Bar, Snap::Beat, Snap::Half, Snap::Quarter, Snap::Eighth, Snap::Sixteenth, Snap::ThirtySecond, Snap::Triplet, Snap::Off] {
                if ui.selectable_value(&mut snap_sel, s, s.label()).clicked() { let s = snap_sel; set_view(shared, move |v| v.grid.snap = s); }
            }
        });
        if snap_resp.response.hovered() { view.hover_hint = crate::view::HoverHint::simple("Snap de la grilla (cuantización al mover/crear)"); }
        let mut triplet = snap.arrangement.view.grid.triplet;
        let trip = ui.checkbox(&mut triplet, "3");
        if trip.changed() { set_view(shared, move |v| v.grid.triplet = triplet); }
        if trip.hovered() { view.hover_hint = crate::view::HoverHint::simple("Snap en tresillo"); }
        let mut off = snap.arrangement.view.grid.off;
        let offc = ui.checkbox(&mut off, "off");
        if offc.changed() { set_view(shared, move |v| v.grid.off = off); }
        if offc.hovered() { view.hover_hint = crate::view::HoverHint::simple("Desactivar snap (movimiento libre)"); }
        ui.separator();
        let mut zoom = snap.arrangement.view.zoom_x;
        let zoomed = ui.add(egui::DragValue::new(&mut zoom).speed(0.001).range(0.002..=0.5).prefix("zoom "));
        if zoomed.changed() { apply_zoom(ui.ctx(), shared, view, zoom); }
        if zoomed.hovered() { view.hover_hint = crate::view::HoverHint::simple("Zoom horizontal (Ctrl+rueda / Ctrl+0 reset)"); }
        let zb = ui.button("-"); if zb.clicked() { apply_zoom_by(ui.ctx(), shared, view, 0.8, snap); } if zb.hovered() { view.hover_hint = crate::view::HoverHint::simple("Alejar zoom"); }
        let zbp = ui.button("+"); if zbp.clicked() { apply_zoom_by(ui.ctx(), shared, view, 1.25, snap); } if zbp.hovered() { view.hover_hint = crate::view::HoverHint::simple("Acercar zoom"); }
        ui.separator();
        let mut loop_en = snap.arrangement.loop_region.enabled;
        let lc = ui.checkbox(&mut loop_en, "loop"); if lc.changed() { shared.edit(|st| st.arrangement.loop_region.enabled = loop_en); } if lc.hovered() { view.hover_hint = crate::view::HoverHint::simple("Activar/desactivar región de loop"); }
        let mut ls = snap.arrangement.loop_region.start_tick;
        let mut le = snap.arrangement.loop_region.end_tick;
        let lsr = ui.add(egui::DragValue::new(&mut ls).speed(480.0).prefix("in ")); if lsr.changed() { shared.edit(move |st| st.arrangement.loop_region.start_tick = ls); } if lsr.hovered() { view.hover_hint = crate::view::HoverHint::simple("Inicio del loop (ticks)"); }
        let ler = ui.add(egui::DragValue::new(&mut le).speed(480.0).prefix("out ")); if ler.changed() { shared.edit(move |st| st.arrangement.loop_region.end_tick = le); } if ler.hovered() { view.hover_hint = crate::view::HoverHint::simple("Fin del loop (ticks)"); }
        let mut follow = snap.arrangement.view.follow_playhead;
        let fc = ui.checkbox(&mut follow, "seguir"); if fc.changed() { set_view(shared, move |v| v.follow_playhead = follow); } if fc.hovered() { view.hover_hint = crate::view::HoverHint::simple("Seguir playhead durante reproducción"); }
        ui.separator();
        if ui.small_button("+Marc").on_hover_text("Añadir marcador en cursor").clicked() { add_marker(shared, snap.arrangement.view.cursor_tick); }
        if ui.small_button("◀M").on_hover_text("Ir a marcador anterior").clicked() {
            let cur = snap.arrangement.view.cursor_tick;
            if let Some(m) = snap.arrangement.markers.iter().filter(|m| m.tick < cur).max_by_key(|m| m.tick) {
                let t = m.tick; shared.edit(move |st| st.arrangement.view.cursor_tick = t);
            }
        }
        if ui.small_button("M▶").on_hover_text("Ir a marcador siguiente").clicked() {
            let cur = snap.arrangement.view.cursor_tick;
            if let Some(m) = snap.arrangement.markers.iter().filter(|m| m.tick > cur).min_by_key(|m| m.tick) {
                let t = m.tick; shared.edit(move |st| st.arrangement.view.cursor_tick = t);
            }
        }
        if ui.small_button("-M").on_hover_text("Borrar marcador cercano al cursor").clicked() {
            let cur = snap.arrangement.view.cursor_tick;
            shared.history_push_req.store(true, std::sync::atomic::Ordering::Relaxed);
            shared.edit(move |st| {
                if let Some((i,_)) = st.arrangement.markers.iter().enumerate().min_by_key(|(_,m)| (m.tick as i64 - cur as i64).abs()) {
                    // solo si está razonablemente cerca (1 compás)
                    if (st.arrangement.markers[i].tick as i64 - cur as i64).abs() < lanzadera_core::TICKS_PER_BAR as i64 {
                        st.arrangement.markers.remove(i);
                    }
                }
            });
        }
        ui.label(RichText::new(format!("{} BPM", snap.tempo.round() as i64)).size(11.0).color(theme().text_dim));
        let sh = ui.button("Atajos"); if sh.clicked() { view.show_shortcuts = true; } if sh.hovered() { view.hover_hint = crate::view::HoverHint::simple("Mostrar atajos de teclado del arranger"); }
    });
    ui.add_space(2.0);
    render_version_strip(ui, shared, view);
}

// ── Versiones de arrange (Arrange 1, 2, 3… estilo FL Studio) ─────────────────

fn arrange_versions_info(shared: &SessionShared) -> (Vec<String>, usize) {
    let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
    (
        st.arrangements.iter().map(|v| v.name.clone()).collect(),
        st.active_arrangement,
    )
}

/// Tras cambiar de versión: selección/draggers/scroll son transitorios y los ids
/// de clip son por versión; el scroll se reinicia desde la vista de la versión.
fn reset_arranger_transient(view: &mut SessionView) {
    view.arranger_selected.clear();
    view.arranger_drag = None;
    view.arr_band = None;
    view.arr_auto_drag = None;
    view.arr_menu_clip = None;
    view.arr_scroll_init = false;
}

/// Antes de cambiar de versión: si la captura de launcher está armada, cierra los
/// clips abiertos en la versión actual (sus ids pertenecen a esa versión y el
/// `CAPTURE_STOP` posterior ya no sabría cerrarlos tras el cambio).
fn finish_capture_before_version_change(shared: &SessionShared) {
    if shared.arranger_capture.load(Ordering::Relaxed) {
        shared.finish_arranger_capture();
    }
}

fn switch_arrangement_ui(shared: &SessionShared, view: &mut SessionView, idx: usize) {
    finish_capture_before_version_change(shared);
    shared.history_push_req.store(true, Ordering::Relaxed);
    if shared.edit(|st| st.switch_arrangement(idx)) {
        reset_arranger_transient(view);
        view.arrange_rename = None;
        let name = shared
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .arrangement_name(idx)
            .to_string();
        view.msg = format!("Arrange: {}", name);
    }
}

fn add_arrangement_ui(shared: &SessionShared, view: &mut SessionView) {
    finish_capture_before_version_change(shared);
    shared.history_push_req.store(true, Ordering::Relaxed);
    if shared.edit(|st| st.add_arrangement()).is_some() {
        reset_arranger_transient(view);
        view.arrange_rename = None;
        view.msg = "Nueva versión de arrange".into();
    } else {
        view.msg = format!(
            "Máximo {} versiones de arrange",
            lanzadera_core::ARRANGE_VERSIONS_MAX
        );
    }
}

fn duplicate_arrangement_ui(shared: &SessionShared, view: &mut SessionView, idx: usize) {
    finish_capture_before_version_change(shared);
    shared.history_push_req.store(true, Ordering::Relaxed);
    let new_idx = shared.edit(|st| {
        let n = st.duplicate_arrangement(idx);
        if let Some(n) = n {
            st.switch_arrangement(n);
        }
        n
    });
    if new_idx.is_some() {
        reset_arranger_transient(view);
        view.arrange_rename = None;
        view.msg = "Arrange duplicada (editando la copia)".into();
    }
}

fn remove_arrangement_ui(shared: &SessionShared, view: &mut SessionView, idx: usize) {
    finish_capture_before_version_change(shared);
    shared.history_push_req.store(true, Ordering::Relaxed);
    if shared.edit(|st| st.remove_arrangement(idx)) {
        reset_arranger_transient(view);
        view.arrange_rename = None;
        view.msg = "Versión de arrange eliminada".into();
    }
}

/// Tira de versiones bajo la toolbar: pestañas con nombre, +, duplicar, borrar,
/// flechas anterior/siguiente. Doble clic renombra; clic derecho da el menú.
fn render_version_strip(ui: &mut egui::Ui, shared: &SessionShared, view: &mut SessionView) {
    let (names, active) = arrange_versions_info(shared);
    ui.horizontal(|ui| {
        ui.label(RichText::new("Arrange:").size(11.0).color(theme().text_dim));
        let prev = crate::icons::small_icon_button(
            ui,
            crate::icons::Icon::ChevronLeft,
            "Versión de arrange anterior (Ctrl/Cmd+Alt+←)",
        );
        if prev.clicked() && active > 0 {
            switch_arrangement_ui(shared, view, active - 1);
        }
        let next = crate::icons::small_icon_button(
            ui,
            crate::icons::Icon::ChevronRight,
            "Versión de arrange siguiente (Ctrl/Cmd+Alt+→)",
        );
        if next.clicked() && active + 1 < names.len() {
            switch_arrangement_ui(shared, view, active + 1);
        }
        ui.separator();
        let mut rename_commit: Option<(usize, String)> = None;
        let mut rename_cancel = false;
        for (i, name) in names.iter().enumerate() {
            if view.arrange_rename == Some(i) {
                let r = ui.add(
                    egui::TextEdit::singleline(&mut view.arrange_rename_buf)
                        .desired_width(96.0)
                        .font(egui::FontId::proportional(11.5)),
                );
                if !r.has_focus() && !r.lost_focus() {
                    r.request_focus();
                }
                let enter = ui.input(|inp| inp.key_pressed(egui::Key::Enter));
                let esc = ui.input(|inp| inp.key_pressed(egui::Key::Escape));
                if esc {
                    rename_cancel = true;
                } else if enter || r.lost_focus() {
                    rename_commit = Some((i, view.arrange_rename_buf.clone()));
                }
                continue;
            }
            let selected = i == active;
            let label = RichText::new(format!("{}·{}", i + 1, name))
                .size(11.5)
                .color(if selected { theme().text_bright } else { theme().text_secondary });
            let fill = if selected {
                theme().accent.gamma_multiply(0.35)
            } else {
                theme().panel_raised
            };
            let r = ui.add(
                egui::Button::new(label)
                    .fill(fill)
                    .stroke(Stroke::new(1.0, theme().border)),
            );
            if r.clicked() && !selected {
                switch_arrangement_ui(shared, view, i);
            }
            if r.double_clicked() {
                view.arrange_rename = Some(i);
                view.arrange_rename_buf = name.clone();
            }
            r.context_menu(|ui| {
                if ui.button("Renombrar…").clicked() {
                    view.arrange_rename = Some(i);
                    view.arrange_rename_buf = name.clone();
                    ui.close_menu();
                }
                if ui.button("Duplicar").clicked() {
                    duplicate_arrangement_ui(shared, view, i);
                    ui.close_menu();
                }
                if ui
                    .add_enabled(names.len() > 1, egui::Button::new("Eliminar"))
                    .clicked()
                {
                    remove_arrangement_ui(shared, view, i);
                    ui.close_menu();
                }
            });
            if r.hovered() {
                view.hover_hint = crate::view::HoverHint::simple(
                    "Versión de arrange: clic cambia · doble clic renombra · clic derecho: más opciones",
                );
            }
        }
        if rename_cancel {
            view.arrange_rename = None;
        }
        if let Some((i, text)) = rename_commit {
            view.arrange_rename = None;
            shared.history_push_req.store(true, Ordering::Relaxed);
            shared.edit(|st| st.rename_arrangement(i, &text));
        }
        ui.separator();
        if ui
            .small_button("+")
            .on_hover_text("Nueva versión de arrange vacía (Ctrl/Cmd+Alt+N)")
            .clicked()
        {
            add_arrangement_ui(shared, view);
        }
        let dup = crate::icons::small_icon_button(
            ui,
            crate::icons::Icon::Duplicate,
            "Duplicar la versión activa y editar la copia (Ctrl/Cmd+Alt+D)",
        );
        if dup.clicked() {
            duplicate_arrangement_ui(shared, view, active);
        }
        let del = crate::icons::icon_button_ex(
            ui,
            crate::icons::Icon::Close,
            false,
            names.len() > 1,
            "Eliminar la versión de arrange activa",
        );
        if del.clicked() {
            remove_arrangement_ui(shared, view, active);
        }
        ui.label(
            RichText::new(format!("{}/{}", active + 1, names.len()))
                .size(11.0)
                .color(theme().text_dim),
        );
    });
}

fn apply_zoom(ctx: &egui::Context, shared: &SessionShared, view: &mut SessionView, zoom: f32) {
    let zoom = zoom.clamp(0.002, 0.5);
    let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
    let old = st.arrangement.view.zoom_x.max(0.002);
    drop(st);
    let vw = (ctx.screen_rect().width() - TRACK_W - 8.0).max(200.0);
    let anchor = (view.arr_h_scroll + vw * 0.5) / old;
    view.arr_h_scroll = (anchor * zoom - vw * 0.5).max(0.0);
    shared.edit(move |st| st.arrangement.view.zoom_x = zoom);
}

fn apply_zoom_by(
    ctx: &egui::Context,
    shared: &SessionShared,
    view: &mut SessionView,
    factor: f32,
    snap: &ArrangerSnap,
) {
    let old = snap.arrangement.view.zoom_x.max(0.002);
    let zoom = (old * factor).clamp(0.002, 0.5);
    let vw = (ctx.screen_rect().width() - TRACK_W - 8.0).max(200.0);
    let anchor = (view.arr_h_scroll + vw * 0.5) / old;
    view.arr_h_scroll = (anchor * zoom - vw * 0.5).max(0.0);
    shared.edit(move |st| st.arrangement.view.zoom_x = zoom);
}

fn render_status(
    ui: &mut egui::Ui,
    _shared: &SessionShared,
    view: &mut SessionView,
    snap: &ArrangerSnap,
    play_tick: u64,
) {
    ui.horizontal(|ui| {
        let bar_ticks = TimeSignature::default().ticks_per_bar();
        let bar = play_tick / bar_ticks + 1;
        let in_bar = play_tick % bar_ticks;
        let beat = in_bar / lanzadera_core::PPQ as u64 + 1;
        ui.label(format!("{}.{}", bar, beat));
        ui.separator();
        ui.label(format!("{} BPM", snap.tempo.round() as i64));
        ui.separator();
        ui.label(if snap.playing { "PLAY" } else { "STOP" });
        ui.separator();
        ui.label(format!("snap {}", snap.arrangement.view.grid.snap.label()));
        ui.separator();
        ui.label(format!(
            "pistas {} · clips {}",
            snap.tracks.len(),
            snap.arrangement.clips.len()
        ));
        let clip_sel = format!("clip {}", view.arranger_selected.len());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |_ui| {
            _ui.label(RichText::new(&clip_sel).size(10.0).color(theme().text_dim));
        });
    });
}

// ── dock (editor / mixer / automatización) ──────────────────────────────────

fn publish_hint(
    ui: &egui::Ui,
    view: &mut SessionView,
    resp: &egui::Response,
    text: &str,
    value: Option<String>,
) {
    let id = resp.id.with("qt400");
    let now = ui.input(|i| i.time);
    if resp.hovered() || resp.dragged() || resp.has_focus() {
        let hint = crate::view::HoverHint {
            text: text.to_string(),
            value: value.clone(),
            active: resp.dragged(),
        };
        view.hover_hint = hint.clone();
        crate::view::set_hover_hint(ui.ctx(), hint);
        let start = ui.ctx().data(|d| d.get_temp::<f64>(id));
        let start = start.unwrap_or_else(|| {
            ui.ctx().data_mut(|d| d.insert_temp(id, now));
            now
        });
        if now - start >= 0.4 {
            egui::show_tooltip_at_pointer(
                ui.ctx(),
                ui.layer_id(),
                egui::Id::new("lynx_qt"),
                |ui| {
                    ui.label(egui::RichText::new(text).strong());
                    if let Some(v) = &value {
                        ui.label(egui::RichText::new(v).small());
                    }
                },
            );
        }
    } else {
        ui.ctx().data_mut(|d| d.remove::<f64>(id));
    }
}

/// Caja de ayuda de altura fija. El texto puede envolver y recortarse, pero el
/// layout no cambia de tamaño al pasar el ratón por los controles: así el dock
/// deja de redimensionarse solo mientras se exploran los parámetros.
fn hint_box(ui: &mut egui::Ui, height: f32, hint: &crate::view::HoverHint) {
    let w = ui.available_width().max(80.0);
    let (rect, _) = ui.allocate_exact_size(vec2(w, height), Sense::hover());
    let clip = rect.intersect(ui.clip_rect());
    let mut cui = ui.child_ui(rect, egui::Layout::top_down(egui::Align::Min), None);
    cui.set_clip_rect(clip);
    cui.spacing_mut().item_spacing.y = 1.0;
    cui.add(
        egui::Label::new(
            egui::RichText::new(&hint.text)
                .size(10.0)
                .color(if hint.active {
                    Color32::from_rgb(235, 210, 140)
                } else {
                    Color32::from_rgb(190, 195, 205)
                }),
        )
        .wrap(),
    );
    if let Some(v) = &hint.value {
        cui.add(
            egui::Label::new(
                egui::RichText::new(format!("Valor: {v}"))
                    .size(10.0)
                    .color(Color32::from_rgb(140, 210, 255)),
            )
            .wrap(),
        );
    }
}

/// Celda de parámetro: knob analógico compacto + lectura numérica debajo.
/// Ancho fijo para que las columnas nunca se solapen.
#[allow(clippy::too_many_arguments)]
fn knob_cell(
    ui: &mut egui::Ui,
    view: &mut SessionView,
    label: &str,
    help: &str,
    value: &mut f32,
    min: f32,
    max: f32,
    default: f32,
    unit: &str,
    decimals: usize,
) -> bool {
    let w = 50.0;
    let inner = ui.allocate_ui_with_layout(
        vec2(w, 50.0),
        egui::Layout::top_down(egui::Align::Center),
        |ui| {
            ui.set_width(w);
            ui.spacing_mut().item_spacing.y = 0.0;
            let changed = crate::widgets::knob_compact(ui, value, min, max, default, label);
            let txt = format!("{:.*}{}", decimals, *value, unit);
            ui.label(
                egui::RichText::new(txt.clone())
                    .size(8.5)
                    .monospace()
                    .color(theme().text_dim),
            );
            (changed, txt)
        },
    );
    if inner.response.hovered() {
        view.hover_hint =
            crate::view::HoverHint::with_value(help.to_string(), inner.inner.1, false);
    }
    inner.inner.0
}

fn render_dock(
    _ctx: &egui::Context,
    ui: &mut egui::Ui,
    shared: &SessionShared,
    view: &mut SessionView,
    snap: &ArrangerSnap,
    audio_on: bool,
) -> () {
    let open = snap.arrangement.view.dock_open;
    ui.horizontal(|ui| {
                let arrow = if open { "▾" } else { "▸" };
                let b = ui.button(format!("{} Editor / Mixer", arrow)); if b.hovered() { view.hover_hint = crate::view::HoverHint::simple("Mostrar/ocultar dock inferior"); } if b.clicked() { set_view(shared, |v| v.dock_open = !v.dock_open); }
                ui.separator();
                let mut repeats = view.arranger_pass_repeats;
                let mut length = view.arranger_pass_length_ticks;
                let r = ui.add(egui::DragValue::new(&mut repeats).speed(1.0).range(1..=64).prefix("rep ")); if r.hovered() { view.hover_hint = crate::view::HoverHint::simple("Repeticiones al pasar escena al arranger"); } if r.changed() { view.arranger_pass_repeats = repeats; }
                let r = ui.add(egui::DragValue::new(&mut length).speed(480.0).range(0..=1_000_000).prefix("len ")); if r.hovered() { view.hover_hint = crate::view::HoverHint::simple("Longitud forzada (ticks, 0=auto) al pasar escena"); } if r.changed() { view.arranger_pass_length_ticks = length; }
                let b = ui.button("Pasar escena →").on_hover_text("Crea clips en el arranger desde la escena seleccionada"); if b.hovered() { view.hover_hint = crate::view::HoverHint::simple("Pasar escena seleccionada al arranger"); } if b.clicked() {
                    let (scene, at) = { let st = shared.state.lock().unwrap_or_else(|e| e.into_inner()); (st.selected_scene, snap.arrangement.view.cursor_tick) };
                    let length_ticks = if length == 0 { None } else { Some(length) };
                    let _ = pass_scene_to_arranger(shared, scene, at, repeats, length_ticks);
                }
                let capturing = shared.arranger_capture.load(Ordering::Relaxed);
                let cap = ui.selectable_label(capturing, "Capturar launcher").on_hover_text("Graba lanzamientos/cambios de escena en arranger"); if cap.hovered() { view.hover_hint = crate::view::HoverHint::simple("Armar/desarmar captura de lanzamientos del Clip Launch al Arranger"); } if cap.clicked() { if capturing { shared.finish_arranger_capture(); } shared.arranger_capture.store(!capturing, Ordering::Relaxed); }
                let write_clip = shared.write_clip_automation.load(std::sync::atomic::Ordering::Relaxed);
                let wbtn = ui.selectable_label(
                    write_clip,
                    if write_clip { "Escribir auto. en clip" } else { "Escribir auto. en pista" },
                ).on_hover_text("Destino al grabar automatización en vivo: Clip (source, viaja con el clip) o Pista (timeline del arranger)");
                if wbtn.hovered() { view.hover_hint = crate::view::HoverHint::simple("Destino de automatización al grabar: clip (source) o pista (timeline)"); }
                if wbtn.clicked() { shared.write_clip_automation.store(!write_clip, std::sync::atomic::Ordering::Relaxed); }
                if open {
                    for tab in [DockTab::Editor, DockTab::Mixer, DockTab::Automation, DockTab::Inspector] {
                        let active = snap.arrangement.view.dock_tab == tab;
                        if ui.selectable_label(active, tab.label()).clicked() { set_view(shared, move |v| v.dock_tab = tab); }
                    }
                }
            });
    if open {
        ui.separator();
        // El contenido del dock se dibuja dentro de un área exacta del tamaño
        // disponible y con scroll propio. Así el alto del panel depende solo
        // del arrastre del usuario y no de cuántas líneas ocupe la ayuda o un
        // control: se acabó el "respirar" del dock al pasar el ratón.
        let avail = ui.available_size();
        let (content_rect, _) = ui.allocate_exact_size(avail, egui::Sense::hover());
        let mut content_ui =
            ui.child_ui(content_rect, egui::Layout::top_down(egui::Align::Min), None);
        content_ui.set_clip_rect(content_rect.intersect(ui.clip_rect()));
        content_ui.set_width(content_rect.width());
        let ui = &mut content_ui;
        egui::ScrollArea::vertical()
            .id_source("arranger_dock_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
        match snap.arrangement.view.dock_tab {
            DockTab::Editor => {
                let sel_id = snap.arrangement.view.selected_clip;
                let clip = sel_id.and_then(|id| snap.arrangement.clip(id));
                if let Some(clip) = clip {
                    let source = snap.arrangement.source(clip.source_id);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&clip.name).strong());
                        ui.label(format!(
                            "ticks {}..{}",
                            clip.start_tick,
                            clip.start_tick + clip.length_tick
                        ));
                        if let Some(lanzadera_core::ClipSourceKind::Midi { notes, length_tick }) =
                            source.map(|s| &s.kind)
                        {
                            ui.label(format!("notas {} · len {}", notes.len(), length_tick));
                        }
                    });
                    ui.horizontal(|ui| {
                        if ui.button("Cuantizar").clicked() {
                            let id = clip.id;
                            shared.edit(|st| {
                                apply_arrange_edit(
                                    st,
                                    ArrangeEdit::QuantizeClip {
                                        id,
                                        grid: snap.arrangement.view.grid.snap.ticks().max(1),
                                        amount: 1.0,
                                    },
                                )
                            });
                        }
                        if ui.button("+1").clicked() {
                            let id = clip.id;
                            shared.edit(|st| {
                                apply_arrange_edit(
                                    st,
                                    ArrangeEdit::TransposeClip { id, semitones: 1 },
                                )
                            });
                        }
                        if ui.button("-1").clicked() {
                            let id = clip.id;
                            shared.edit(|st| {
                                apply_arrange_edit(
                                    st,
                                    ArrangeEdit::TransposeClip { id, semitones: -1 },
                                )
                            });
                        }
                        if ui.button("Legato").clicked() {
                            let id = clip.id;
                            shared
                                .edit(|st| apply_arrange_edit(st, ArrangeEdit::LegatoClip { id }));
                        }
                        if ui.button("Split").clicked() {
                            let id = clip.id;
                            let at = snap
                                .arrangement
                                .view
                                .cursor_tick
                                .clamp(clip.start_tick, clip.start_tick + clip.length_tick);
                            shared.edit(|st| {
                                apply_arrange_edit(st, ArrangeEdit::SplitClip { id, at_tick: at })
                            });
                        }
                    });
                    ui.label(egui::RichText::new("Con el clip seleccionado en la línea de tiempo: Ctrl+Q cuantiza, Ctrl+↑/↓ transpone, Ctrl+L legato (actúan sobre el clip). Las notas se editan en el piano roll: atajos en el panel Info.").size(10.0).color(theme().text_dim));
                    let is_midi = source
                        .map(|s| matches!(s.kind, lanzadera_core::ClipSourceKind::Midi { .. }))
                        .unwrap_or(false);
                    if is_midi {
                        ui.separator();
                        let mut roll_hint: Option<crate::view::HoverHint> = None;
                        view.roll.show_info_strip = false;
                        let n_notes = source
                            .map(|s| match &s.kind {
                                lanzadera_core::ClipSourceKind::Midi { notes, .. } => notes.len(),
                                _ => 0,
                            })
                            .unwrap_or(0);
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            // Columna 1: Info / ayuda del piano roll (ficha, ayuda del control bajo el ratón, atajos reales)
                            let (tool, grid, scale) = view.roll.status_labels();
                            crate::roll_ui::info_panel(
                                ui,
                                &crate::roll_ui::RollInfo {
                                    name: &clip.name,
                                    notes: n_notes,
                                    selected: view.roll.selected_count(),
                                    bars: clip.length_tick as f32 / lanzadera_core::TICKS_PER_BAR as f32,
                                    tool,
                                    grid,
                                    scale: &scale,
                                },
                                &view.hover_hint,
                            );
                            // Columna 2: piano roll
                            crate::sample_side::panel_frame().show(ui, |ui| {
                                ui.vertical(|ui| {
                                    view.roll.show_embedded(ui, shared, clip.source_id);
                                    if let Some((text, value)) = view.roll.take_hover_hint() {
                                        roll_hint = Some(crate::view::HoverHint { text, value, active: false });
                                    }
                                });
                            });
                        });
                        // El inspector solo conserva el hint si el piano roll lo publicó en este frame.
                        {
                            let owner_id = egui::Id::new("roll_hint_owner");
                            let last = ui.ctx().data(|d| d.get_temp::<crate::view::HoverHint>(owner_id));
                            match roll_hint {
                                Some(h) => {
                                    view.hover_hint = h.clone();
                                    ui.ctx().data_mut(|d| d.insert_temp(owner_id, h));
                                }
                                None => {
                                    if let Some(prev) = last {
                                        if view.hover_hint == prev { view.hover_hint.clear(); }
                                        ui.ctx().data_mut(|d| d.remove::<crate::view::HoverHint>(owner_id));
                                    }
                                }
                            }
                        }
                    }
                    let is_groove = source
                        .map(|s| {
                            matches!(
                                s.kind,
                                lanzadera_core::ClipSourceKind::GroovePatternSequence { .. }
                            )
                        })
                        .unwrap_or(false);
                    if is_groove {
                        ui.separator();
                        view.roll.show_info_strip = true;
                        view.roll
                            .show_groove_source_embedded(ui, shared, clip.source_id);
                    }
                    let is_audio = source
                        .map(|s| matches!(s.kind, ClipSourceKind::Audio { .. }))
                        .unwrap_or(false);
                    if is_audio {
                        ui.separator();
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Editor de audio").strong());
                            if let Some(src) = source {
                                if let lanzadera_core::ClipSourceKind::Audio { path, .. } =
                                    &src.kind
                                {
                                    let r = ui.small_button("↗ Ventana");
                                    publish_hint(
                                        ui,
                                        view,
                                        &r,
                                        "Abrir editor de muestra en ventana flotante",
                                        Some("atajo visual: misma onda/zoom".into()),
                                    );
                                    if r.clicked() {
                                        view.sample_editor.open_for_path(path);
                                    }
                                }
                            }
                        });
                        if let Some(src) = source {
                            if let lanzadera_core::ClipSourceKind::Audio {
                                path,
                                sample_rate,
                                channels,
                                frames,
                                ..
                            } = &src.kind
                            {
                                view.sample_editor.sync_path(path);
                                let sr = (*sample_rate).max(1) as f64;
                                let bpm = snap.tempo.max(1.0) as f64;
                                let frames_per_tick =
                                    sr / ((bpm / 60.0) * lanzadera_core::PPQ as f64);
                                let rate = (clip.playback_rate as f64).max(0.0001);
                                let secf = |frames: f64| (frames / sr) as f32;
                                let tick_to_src_frames = |t: u64| (t as f64) * frames_per_tick;
                                view.sample_editor.overlay =
                                    Some(crate::sample_editor::SampleOverlay {
                                        content_offset_sec: secf(tick_to_src_frames(
                                            clip.content_offset_tick,
                                        )),
                                        clip_len_sec: secf(
                                            tick_to_src_frames(clip.length_tick) * rate,
                                        ),
                                        loop_start_sec: secf(tick_to_src_frames(
                                            clip.loop_start_tick,
                                        )),
                                        loop_len_sec: secf(
                                            tick_to_src_frames(clip.loop_length_tick) * rate,
                                        ),
                                        loop_enabled: clip.loop_count > 0
                                            || clip.loop_length_tick < clip.length_tick,
                                        fade_in_sec: secf(
                                            tick_to_src_frames(clip.fade_in.length_tick) * rate,
                                        ),
                                        fade_out_sec: secf(
                                            tick_to_src_frames(clip.fade_out.length_tick) * rate,
                                        ),
                                        gain_db: clip.gain_db,
                                    });
                                let mut side_hint: Option<crate::view::HoverHint> = None;
                                ui.horizontal_top(|ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    // Columna 1: Info / ayuda (inspector de información)
                                    crate::sample_side::info_panel(
                                        ui,
                                        &crate::sample_side::InfoIn {
                                            name: &clip.name,
                                            secs: (*frames as f64 / sr).max(0.0),
                                            channels: *channels as u32,
                                            sample_rate: *sample_rate as u32,
                                            bpm,
                                            length_bars: clip.length_tick as f64 / lanzadera_core::TICKS_PER_BAR as f64,
                                            rate_pct: clip.playback_rate * 100.0,
                                        },
                                        &view.hover_hint,
                                    );

                                    // Columna 2: Parámetros (knobs agrupados por secciones)
                                    crate::sample_side::column(ui, Some(crate::sample_side::PARAMS_W), |ui| {
                                        crate::sample_side::column_header(ui, "PARÁMETROS", None);
                                        ui.add_space(4.0);
                                        egui::ScrollArea::vertical().id_source("sample_params_scroll").auto_shrink([false, false]).show(ui, |ui| {
                                            let tpb = lanzadera_core::TICKS_PER_BAR as f64;
                                            let ppq = lanzadera_core::PPQ as f64;
                                            let ticks_to_bars = |t: u64| (t as f64 / tpb) as f32;
                                            let bars_to_ticks = |b: f32| ((b as f64) * tpb).round().max(0.0) as u64;
                                            let ticks_to_ms = |t: u64| ((t as f64 / ppq) * (60.0 / bpm) * 1000.0) as f32;
                                            let ms_to_ticks = |ms: f32| ((ms as f64 / 1000.0) * (bpm / 60.0) * ppq).round().max(0.0) as u64;
                                            let pin = crate::sample_side::ParamsIn {
                                                length_bars: ticks_to_bars(clip.length_tick),
                                                offset_bars: ticks_to_bars(clip.content_offset_tick),
                                                loop_start_bars: ticks_to_bars(clip.loop_start_tick),
                                                loop_len_bars: ticks_to_bars(clip.loop_length_tick).max(0.01),
                                                loop_count: clip.loop_count as u32,
                                                rate_pct: clip.playback_rate * 100.0,
                                                gain_db: clip.gain_db,
                                                fade_in_ms: ticks_to_ms(clip.fade_in.length_tick),
                                                fade_out_ms: ticks_to_ms(clip.fade_out.length_tick),
                                                preserve_pitch: clip.preserve_pitch,
                                                reverse: clip.reverse,
                                            };
                                            let pe = crate::sample_side::params_panel(ui, &pin, &mut side_hint);
                                            let cid = clip.id;
                                            if let Some(b) = pe.length_bars {
                                                let length = bars_to_ticks(b).max(1);
                                                let start = clip.start_tick;
                                                shared.edit(move |st| { apply_arrange_edit(st, ArrangeEdit::ResizeClip { id: cid, start_tick: start, length_tick: length }); });
                                            }
                                            if let Some(b) = pe.offset_bars {
                                                let off = bars_to_ticks(b);
                                                shared.edit(move |st| { apply_arrange_edit(st, ArrangeEdit::SetClipContentOffset { id: cid, content_offset_tick: off }); });
                                            }
                                            if pe.loop_start_bars.is_some() || pe.loop_len_bars.is_some() || pe.loop_count.is_some() {
                                                let ls = bars_to_ticks(pe.loop_start_bars.unwrap_or(pin.loop_start_bars));
                                                let ll = bars_to_ticks(pe.loop_len_bars.unwrap_or(pin.loop_len_bars).max(0.01)).max(1);
                                                let lc = pe.loop_count.unwrap_or(pin.loop_count);
                                                shared.edit(move |st| { apply_arrange_edit(st, ArrangeEdit::SetClipLoop { id: cid, loop_start_tick: ls, loop_length_tick: ll, loop_count: lc as _ }); });
                                            }
                                            if let Some(pct) = pe.rate_pct {
                                                let new_rate = (pct / 100.0).clamp(0.25, 4.0);
                                                shared.history_push_req.store(true, std::sync::atomic::Ordering::Relaxed);
                                                shared.edit(move |st| { if let Some(c) = st.arrangement.clips.iter_mut().find(|c| c.id == cid) { c.playback_rate = new_rate; } });
                                            }
                                            if let Some(pp) = pe.preserve_pitch {
                                                shared.history_push_req.store(true, std::sync::atomic::Ordering::Relaxed);
                                                shared.edit(move |st| { if let Some(c) = st.arrangement.clips.iter_mut().find(|c| c.id == cid) { c.preserve_pitch = pp; } });
                                            }
                                            if let Some(rv) = pe.reverse {
                                                shared.edit(move |st| { apply_arrange_edit(st, ArrangeEdit::SetClipReverse { id: cid, reverse: rv }); });
                                            }
                                            if let Some(g) = pe.gain_db {
                                                shared.edit(move |st| { apply_arrange_edit(st, ArrangeEdit::SetClipGain { id: cid, gain_db: g }); });
                                            }
                                            if let Some(ms) = pe.fade_in_ms {
                                                let t = ms_to_ticks(ms);
                                                shared.edit(move |st| { apply_arrange_edit(st, ArrangeEdit::SetClipFadeIn { id: cid, length_tick: t }); });
                                            }
                                            if let Some(ms) = pe.fade_out_ms {
                                                let t = ms_to_ticks(ms);
                                                shared.edit(move |st| { apply_arrange_edit(st, ArrangeEdit::SetClipFadeOut { id: cid, length_tick: t }); });
                                            }
                                            ui.add_space(6.0);
                                            egui::CollapsingHeader::new(egui::RichText::new("EDICIÓN AVANZADA / WARP").size(10.0).strong().color(theme().text_secondary)).default_open(false).show(ui, |ui| {
                                                ui.vertical(|ui| {
                                                    let r = ui.small_button("Normalizar ganancia");
                                                    publish_hint(ui, view, &r, "Normalizar ganancia (no destructivo)", Some("pico objetivo ~ -1 dBFS".into()));
                                                    if r.clicked() {
                                                        if let Some(src) = snap.arrangement.source(clip.source_id) {
                                                            if let lanzadera_core::arrangement::ClipSourceKind::Audio { path, .. } = &src.kind {
                                                                if let Ok(mut r) = hound::WavReader::open(path) {
                                                                    let mut peak = 0.0f32;
                                                                    match r.spec().sample_format {
                                                                        hound::SampleFormat::Float => { for s in r.samples::<f32>().flatten() { peak = peak.max(s.abs()); } }
                                                                        hound::SampleFormat::Int => {
                                                                            let bits = r.spec().bits_per_sample.max(1) as f32;
                                                                            let denom = (2.0f32.powf(bits-1.0)-1.0).max(1.0);
                                                                            for s in r.samples::<i32>().flatten() { peak = peak.max((s as f32 / denom).abs()); }
                                                                        }
                                                                    }
                                                                    if peak > 0.00001 {
                                                                        let target = 0.8912509f32;
                                                                        let new_gain = (20.0 * (target/peak).log10()).clamp(-60.0, 24.0);
                                                                        let id = clip.id;
                                                                        shared.history_push_req.store(true, std::sync::atomic::Ordering::Relaxed);
                                                                        shared.edit(move |st| { if let Some(c)=st.arrangement.clips.iter_mut().find(|c| c.id==id){ c.gain_db = new_gain; } });
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                    let r = ui.small_button("Consolidar");
                                                    publish_hint(ui, view, &r, "Consolidar a WAV nuevo (gain/fades/reverse/rate)", Some("no aplica warp/loop/preserve pitch".into()));
                                                    if r.clicked() {
                                                        if let Some(src) = snap.arrangement.source(clip.source_id).cloned() {
                                                            if let lanzadera_core::arrangement::ClipSourceKind::Audio { path, sample_rate, channels, .. } = src.kind {
                                                                if let Ok(mut r) = hound::WavReader::open(&path) {
                                                                    let ch = (channels).max(1) as usize;
                                                                    let samples: Vec<f32> = match r.spec().sample_format {
                                                                        hound::SampleFormat::Float => r.samples::<f32>().flatten().collect(),
                                                                        hound::SampleFormat::Int => {
                                                                            let bits = r.spec().bits_per_sample.max(1) as f32;
                                                                            let denom = (2.0f32.powf(bits-1.0)-1.0).max(1.0);
                                                                            r.samples::<i32>().flatten().map(|s| s as f32 / denom).collect()
                                                                        }
                                                                    };
                                                                    let sr = (sample_rate).max(1) as f64;
                                                                    let bpm = snap.tempo;
                                                                    let frames_per_tick = sr / ((bpm/60.0) * lanzadera_core::PPQ as f64);
                                                                    let start_f = ((clip.content_offset_tick as f64) * frames_per_tick) as usize;
                                                                    let len_f = ((clip.length_tick as f64) * frames_per_tick).max(1.0) as usize;
                                                                    let mut out: Vec<f32> = Vec::with_capacity(len_f*ch);
                                                                    let gain = 10f32.powf(clip.gain_db/20.0);
                                                                    for i in 0..len_f {
                                                                        let mut src_i = start_f + ((i as f64) * clip.playback_rate as f64) as usize;
                                                                        if clip.reverse { let end = start_f + ((len_f as f64 * clip.playback_rate as f64) as usize); src_i = end.saturating_sub(1+((i as f64)*clip.playback_rate as f64) as usize); }
                                                                        let mut fade = 1.0f32;
                                                                        let local = i as f64;
                                                                        let fin = (clip.fade_in.length_tick as f64)*frames_per_tick;
                                                                        let fout = (clip.fade_out.length_tick as f64)*frames_per_tick;
                                                                        let rem = (len_f.saturating_sub(i)) as f64;
                                                                        if fin>0.0 && local<fin { fade *= (local/fin) as f32; }
                                                                        if fout>0.0 && rem<fout { fade *= (rem/fout) as f32; }
                                                                        for cch in 0..ch {
                                                                            let idx = src_i*ch + cch;
                                                                            let v = samples.get(idx).copied().unwrap_or(0.0) * gain * fade;
                                                                            out.push(v.clamp(-1.0,1.0));
                                                                        }
                                                                    }
                                                                    let src_path = std::path::Path::new(&path);
                                                                    let out_dir = src_path.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| std::env::temp_dir().join("lanzadera_consolidated"));
                                                                    let _ = std::fs::create_dir_all(&out_dir);
                                                                    let out_path = out_dir.join(format!("clip_{}_{}.wav", clip.id, std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)));
                                                                    let spec = hound::WavSpec { channels: ch as u16, sample_rate, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
                                                                    if let Ok(mut w) = hound::WavWriter::create(&out_path, spec) {
                                                                        for s in &out { let _ = w.write_sample(*s); }
                                                                        let _ = w.finalize();
                                                                        let new_path = out_path.to_string_lossy().to_string();
                                                                        let frames_out = (out.len()/ch) as u64;
                                                                        let id = clip.id;
                                                                        shared.history_push_req.store(true, std::sync::atomic::Ordering::Relaxed);
                                                                        shared.edit(move |st| {
                                                                            let src_id = st.arrangement.alloc_id();
                                                                            st.arrangement.sources.push(lanzadera_core::arrangement::ClipSource {
                                                                                id: src_id,
                                                                                kind: lanzadera_core::arrangement::ClipSourceKind::Audio { path: new_path, sample_rate, channels, frames: frames_out },
                                                                                automation: vec![],
                                                                            });
                                                                            if let Some(c) = st.arrangement.clips.iter_mut().find(|c| c.id==id) {
                                                                                c.source_id = src_id; c.content_offset_tick = 0; c.gain_db = 0.0; c.reverse = false;
                                                                                c.fade_in.length_tick = 0; c.fade_out.length_tick = 0; c.playback_rate = 1.0;
                                                                                c.name = format!("Cons {}", c.name);
                                                                            }
                                                                        });
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                    let r = ui.small_button("Crossfade");
                                                    publish_hint(ui, view, &r, "Crossfade entre clips seleccionados/adyacentes", Some("ajusta fade out/in".into()));
                                                    if r.clicked() {
                                                        let sel_ids = view.arranger_selected.clone();
                                                        shared.history_push_req.store(true, std::sync::atomic::Ordering::Relaxed);
                                                        shared.edit(move |st| {
                                                            let mut clips: Vec<lanzadera_core::ArrangeClip> = if sel_ids.len() >= 2 {
                                                                sel_ids.iter().filter_map(|id| st.arrangement.clips.iter().find(|c| c.id==*id).cloned()).collect()
                                                            } else if let Some(id) = sel_ids.first() {
                                                                let Some(c) = st.arrangement.clips.iter().find(|c| c.id==*id).cloned() else { return; };
                                                                let mut same: Vec<_> = st.arrangement.clips.iter().filter(|x| x.track_id==c.track_id).cloned().collect();
                                                                same.sort_by_key(|x| x.start_tick);
                                                                if let Some(pos) = same.iter().position(|x| x.id==c.id) {
                                                                    let mut v = vec![same[pos].clone()];
                                                                    if let Some(n) = same.get(pos+1) { v.push(n.clone()); }
                                                                    v
                                                                } else { vec![c] }
                                                            } else { return; };
                                                            clips.sort_by_key(|c| (c.track_id, c.start_tick));
                                                            for w in clips.windows(2) {
                                                                let a = w[0].clone(); let b = w[1].clone();
                                                                if a.track_id != b.track_id { continue; }
                                                                let a_end = a.start_tick + a.length_tick;
                                                                if b.start_tick <= a_end {
                                                                    let overlap = a_end.saturating_sub(b.start_tick).max(lanzadera_core::PPQ as u64 / 8);
                                                                    let overlap = overlap.min(a.length_tick/2).min(b.length_tick/2).max(1);
                                                                    if let Some(ca) = st.arrangement.clips.iter_mut().find(|c| c.id==a.id) { ca.fade_out.length_tick = overlap; }
                                                                    if let Some(cb) = st.arrangement.clips.iter_mut().find(|c| c.id==b.id) { cb.fade_in.length_tick = overlap; }
                                                                } else {
                                                                    // adyacentes: crossfade corto
                                                                    let gap = b.start_tick - a_end;
                                                                    let cf = ((lanzadera_core::PPQ as u64 / 8).saturating_sub(gap)).max(lanzadera_core::PPQ as u64 / 16);
                                                                    let cf = cf.min(a.length_tick/2).min(b.length_tick/2).max(1);
                                                                    if let Some(ca) = st.arrangement.clips.iter_mut().find(|c| c.id==a.id) { ca.fade_out.length_tick = cf; }
                                                                    if let Some(cb) = st.arrangement.clips.iter_mut().find(|c| c.id==b.id) { cb.fade_in.length_tick = cf; }
                                                                }
                                                            }
                                                        });
                                                    }
                                                    let r = ui.small_button("Cortar transitorios");
                                                    publish_hint(ui, view, &r, "Detecta transitorios y divide el clip de audio", Some("atajo: sin atajo (botón)".into()));
                                                    if r.clicked() {
                                                        if let Some(src) = snap.arrangement.source(clip.source_id).cloned() {
                                                            if let lanzadera_core::arrangement::ClipSourceKind::Audio { path, sample_rate, channels, .. } = src.kind {
                                                                if let Ok(mut r) = hound::WavReader::open(&path) {
                                                                    let ch = (channels).max(1) as usize;
                                                                    let samples: Vec<f32> = match r.spec().sample_format {
                                                                        hound::SampleFormat::Float => r.samples::<f32>().flatten().collect(),
                                                                        hound::SampleFormat::Int => {
                                                                            let bits = r.spec().bits_per_sample.max(1) as f32;
                                                                            let denom = (2.0f32.powf(bits-1.0)-1.0).max(1.0);
                                                                            r.samples::<i32>().flatten().map(|s| s as f32 / denom).collect()
                                                                        }
                                                                    };
                                                                    let sr = (sample_rate).max(1) as f64;
                                                                    let bpm = snap.tempo;
                                                                    let frames_per_tick = sr / ((bpm/60.0) * lanzadera_core::PPQ as f64);
                                                                    let start_f = ((clip.content_offset_tick as f64) * frames_per_tick) as usize;
                                                                    let len_f = ((clip.length_tick as f64) * frames_per_tick).max(1.0) as usize;
                                                                    let win = ((sr * 0.01) as usize).max(64);
                                                                    let mut prev = 0.0f32;
                                                                    let mut cuts: Vec<u64> = Vec::new();
                                                                    let mut i = 0usize;
                                                                    while i + win < len_f {
                                                                        let mut e = 0.0f32;
                                                                        for j in 0..win { let idx=(start_f+i+j)*ch; let v=samples.get(idx).copied().unwrap_or(0.0); e += v*v; }
                                                                        e /= win as f32;
                                                                        let flux = (e - prev).max(0.0);
                                                                        if flux > 0.01 && e > 0.0005 {
                                                                            let tick = ((i as f64) / frames_per_tick) as u64;
                                                                            if cuts.last().copied().unwrap_or(0) + (lanzadera_core::PPQ as u64 / 4) < tick { cuts.push(tick); }
                                                                        }
                                                                        prev = e; i += win;
                                                                    }
                                                                    if !cuts.is_empty() {
                                                                        let id = clip.id;
                                                                        shared.history_push_req.store(true, std::sync::atomic::Ordering::Relaxed);
                                                                        shared.edit(move |st| {
                                                                            let Some(orig) = st.arrangement.clips.iter().find(|c| c.id==id).cloned() else { return; };
                                                                            st.arrangement.clips.retain(|c| c.id!=id);
                                                                            let mut points = vec![0u64]; points.extend(cuts.into_iter().filter(|t| *t>0 && *t < orig.length_tick)); points.push(orig.length_tick); points.sort(); points.dedup();
                                                                            for w in points.windows(2) {
                                                                                let s0=w[0]; let e0=w[1]; if e0<=s0 { continue; }
                                                                                let mut seg = orig.clone(); seg.id = st.arrangement.alloc_id();
                                                                                seg.start_tick = orig.start_tick + s0; seg.length_tick = e0-s0;
                                                                                seg.content_offset_tick = orig.content_offset_tick + s0;
                                                                                st.arrangement.add_clip(seg);
                                                                            }
                                                                        });
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                });
                                                ui.horizontal(|ui| {
                                                    ui.label(format!("Warp {}", clip.warp_markers.len()));
                                                    let r = ui.small_button("+M");
                                                    publish_hint(ui, view, &r, "Añadir warp marker", Some("local/source = cursor dentro del clip".into()));
                                                    if r.clicked()
                                                    {
                                                        let id = clip.id;
                                                        let lt = {
                                                            let st = shared.state.lock().unwrap();
                                                            st.arrangement
                                                                .view
                                                                .cursor_tick
                                                                .saturating_sub(clip.start_tick)
                                                        };
                                                        shared
                                                            .history_push_req
                                                            .store(true, std::sync::atomic::Ordering::Relaxed);
                                                        shared.edit(move |st| {
                                                            if let Some(c) =
                                                                st.arrangement.clips.iter_mut().find(|c| c.id == id)
                                                            {
                                                                c.warp_markers.push(
                                                                    lanzadera_core::arrangement::WarpMarker {
                                                                        source_tick: lt,
                                                                        local_tick: lt,
                                                                    },
                                                                );
                                                                c.warp_markers.sort_by_key(|m| m.local_tick);
                                                            }
                                                        });
                                                    }
                                                    let r = ui.small_button("-M");
                                                    publish_hint(ui, view, &r, "Quitar último warp marker", None);
                                                    if r.clicked()
                                                    {
                                                        let id = clip.id;
                                                        shared
                                                            .history_push_req
                                                            .store(true, std::sync::atomic::Ordering::Relaxed);
                                                        shared.edit(move |st| {
                                                            if let Some(c) =
                                                                st.arrangement.clips.iter_mut().find(|c| c.id == id)
                                                            {
                                                                c.warp_markers.pop();
                                                            }
                                                        });
                                                    }
                                                });
                                                ui.label(egui::RichText::new("Timeline: doble clic añade · drag local (arriba) / source (abajo) · Shift=source · Alt=ambos · Supr borra").size(9.0).color(theme().text_dim));
                                                let sel_key = egui::Id::new(("warp_sel", clip.id));
                                                let mut sel_warp: Option<usize> = ui.ctx().data(|d| d.get_temp(sel_key));
                                                for (i, wm) in clip.warp_markers.iter().cloned().enumerate() {
                                                    let mut lt = wm.local_tick as i64;
                                                    let mut stt = wm.source_tick as i64;
                                                    let selected = sel_warp == Some(i);
                                                    ui.horizontal_wrapped(|ui| {
                                                        let lab = ui.selectable_label(selected, format!("#{}", i + 1));
                                                        if lab.clicked() {
                                                            sel_warp = Some(i);
                                                            ui.ctx().data_mut(|d| d.insert_temp(sel_key, i));
                                                        }
                                                        let r1 = ui.add(
                                                            egui::DragValue::new(&mut lt)
                                                                .speed(10)
                                                                .prefix("loc ")
                                                                .suffix("t"),
                                                        );
                                                        publish_hint(ui, view, &r1, "Warp marker: posición local en clip", Some(format!("{} t", lt)));
                                                        let r2 = ui.add(
                                                            egui::DragValue::new(&mut stt)
                                                                .speed(10)
                                                                .prefix("src ")
                                                                .suffix("t"),
                                                        );
                                                        publish_hint(ui, view, &r2, "Warp marker: posición en audio fuente", Some(format!("{} t", stt)));
                                                        if r1.changed() || r2.changed() {
                                                            let id = clip.id;
                                                            shared
                                                                .history_push_req
                                                                .store(true, std::sync::atomic::Ordering::Relaxed);
                                                            shared.edit(move |st| {
                                                                if let Some(c) =
                                                                    st.arrangement.clips.iter_mut().find(|c| c.id == id)
                                                                {
                                                                    if let Some(m) = c.warp_markers.get_mut(i) {
                                                                        m.local_tick = lt.max(0) as u64;
                                                                        m.source_tick = stt.max(0) as u64;
                                                                    }
                                                                    c.warp_markers.sort_by_key(|m| m.local_tick);
                                                                }
                                                            });
                                                        }
                                                    });
                                                }
                                                ui.horizontal_wrapped(|ui| {
                                                    let take_txt = clip
                                                        .take
                                                        .map(|t| format!("T{}", t))
                                                        .unwrap_or_else(|| "-".into());
                                                    ui.label(format!("Take: {}", take_txt));
                                                    let r_take_prev = crate::icons::small_icon_button(ui, crate::icons::Icon::ChevronLeft, "Take anterior (misma posición/pista)");
                                                    publish_hint(ui, view, &r_take_prev, "Take anterior (misma posición/pista)", None);
                                                    if r_take_prev.clicked()
                                                    {
                                                        let id = clip.id;
                                                        let tid = clip.track_id;
                                                        let start = clip.start_tick;
                                                        shared
                                                            .history_push_req
                                                            .store(true, std::sync::atomic::Ordering::Relaxed);
                                                        shared.edit(move |st| {
                                                            let mut group: Vec<(u64, u64)> = st
                                                                .arrangement
                                                                .clips
                                                                .iter()
                                                                .filter(|c| {
                                                                    c.track_id == tid
                                                                        && c.start_tick == start
                                                                        && c.take.is_some()
                                                                })
                                                                .map(|c| (c.take.unwrap_or(0), c.id))
                                                                .collect();
                                                            group.sort_by_key(|x| x.0);
                                                            if let Some(pos) = group.iter().position(|(_, cid)| *cid == id)
                                                            {
                                                                let new = if pos == 0 { group.len() - 1 } else { pos - 1 };
                                                                let new_id = group[new].1;
                                                                for c in st.arrangement.clips.iter_mut() {
                                                                    if c.track_id == tid
                                                                        && c.start_tick == start
                                                                        && c.take.is_some()
                                                                    {
                                                                        c.muted = c.id != new_id;
                                                                    }
                                                                }
                                                                st.arrangement.view.selected_clip = Some(new_id);
                                                            }
                                                        });
                                                    }
                                                    let r_take_next = crate::icons::small_icon_button(ui, crate::icons::Icon::ChevronRight, "Take siguiente (misma posición/pista)");
                                                    publish_hint(ui, view, &r_take_next, "Take siguiente (misma posición/pista)", None);
                                                    if r_take_next.clicked()
                                                    {
                                                        let id = clip.id;
                                                        let tid = clip.track_id;
                                                        let start = clip.start_tick;
                                                        shared
                                                            .history_push_req
                                                            .store(true, std::sync::atomic::Ordering::Relaxed);
                                                        shared.edit(move |st| {
                                                            let mut group: Vec<(u64, u64)> = st
                                                                .arrangement
                                                                .clips
                                                                .iter()
                                                                .filter(|c| {
                                                                    c.track_id == tid
                                                                        && c.start_tick == start
                                                                        && c.take.is_some()
                                                                })
                                                                .map(|c| (c.take.unwrap_or(0), c.id))
                                                                .collect();
                                                            group.sort_by_key(|x| x.0);
                                                            if let Some(pos) = group.iter().position(|(_, cid)| *cid == id)
                                                            {
                                                                let new = (pos + 1) % group.len();
                                                                let new_id = group[new].1;
                                                                for c in st.arrangement.clips.iter_mut() {
                                                                    if c.track_id == tid
                                                                        && c.start_tick == start
                                                                        && c.take.is_some()
                                                                    {
                                                                        c.muted = c.id != new_id;
                                                                    }
                                                                }
                                                                st.arrangement.view.selected_clip = Some(new_id);
                                                            }
                                                        });
                                                    }
                                                    let r = ui.small_button("Comp región");
                                                    publish_hint(ui, view, &r, "Comp región: usar este take en la región", Some("loop/punch/selección; corta y activa solo este take".into()));
                                                    if r.clicked() {
                                                        let id = clip.id; let tid = clip.track_id; let start = clip.start_tick;
                                                        let sel_ids = view.arranger_selected.clone();
                                                        shared.history_push_req.store(true, std::sync::atomic::Ordering::Relaxed);
                                                        shared.edit(move |st| {
                                                            let sel_take = st.arrangement.clips.iter().find(|c| c.id==id).and_then(|c| c.take);
                                                            let Some(sel_take) = sel_take else { return; };
                                                            let (ls, le) = {
                                                                let lr = st.arrangement.loop_region;
                                                                let punch = (st.arrangement.record.punch_enabled, st.arrangement.record_state.punch_in_tick, st.arrangement.record_state.punch_out_tick);
                                                                // 1) rango dibujado/selección: si hay varios clips seleccionados o selección distinta, usar su span
                                                                let mut sel_span: Option<(u64,u64)> = None;
                                                                let mut min_s = u64::MAX; let mut max_e = 0u64;
                                                                for sid in &sel_ids {
                                                                    if let Some(c) = st.arrangement.clips.iter().find(|c| c.id==*sid) {
                                                                        min_s = min_s.min(c.start_tick);
                                                                        max_e = max_e.max(c.start_tick + c.length_tick);
                                                                    }
                                                                }
                                                                if max_e > min_s && (sel_ids.len() > 1 || min_s != start) { sel_span = Some((min_s, max_e)); }
                                                                if let Some(sp) = sel_span { sp }
                                                                else if lr.enabled && lr.end_tick > lr.start_tick { (lr.start_tick, lr.end_tick) }
                                                                else if punch.0 { (punch.1.unwrap_or(start), punch.2.unwrap_or(st.arrangement.clips.iter().find(|c| c.id==id).map(|c| c.start_tick+c.length_tick).unwrap_or(start))) }
                                                                else {
                                                                    let c = st.arrangement.clips.iter().find(|c| c.id==id);
                                                                    (start, c.map(|c| c.start_tick + c.length_tick).unwrap_or(start))
                                                                }
                                                            };
                                                            if le <= ls { return; }
                                                            // split clips del grupo de takes en los bordes de la región
                                                            let ids: Vec<u64> = st.arrangement.clips.iter()
                                                                .filter(|c| c.track_id==tid && c.start_tick==start && c.take.is_some())
                                                                .map(|c| c.id).collect();
                                                            for cid in ids {
                                                                let Some(orig) = st.arrangement.clips.iter().find(|c| c.id==cid).cloned() else { continue; };
                                                                let c_start = orig.start_tick;
                                                                let c_end = orig.start_tick + orig.length_tick;
                                                                let rs = ls.max(c_start);
                                                                let re = le.min(c_end);
                                                                if rs>=re || (rs<=c_start && re>=c_end) { continue; } // no cruza o cubre todo
                                                                st.arrangement.clips.retain(|c| c.id!=cid);
                                                                let push_seg = |s:u64,e:u64, base:&lanzadera_core::ArrangeClip, st: &mut lanzadera_core::session::SessionState| {
                                                                    if e<=s { return; }
                                                                    let mut seg = base.clone();
                                                                    seg.id = st.arrangement.alloc_id();
                                                                    seg.start_tick = s;
                                                                    seg.length_tick = e-s;
                                                                    seg.content_offset_tick = base.content_offset_tick + (s - c_start);
                                                                    st.arrangement.clips.push(seg);
                                                                };
                                                                if c_start < rs { push_seg(c_start, rs, &orig, st); }
                                                                push_seg(rs, re, &orig, st);
                                                                if re < c_end { push_seg(re, c_end, &orig, st); }
                                                            }
                                                            // en la región, solo el take seleccionado suena
                                                            for c in st.arrangement.clips.iter_mut() {
                                                                if c.track_id==tid && c.take.is_some() {
                                                                    let c_end = c.start_tick + c.length_tick;
                                                                    let overlaps = c.start_tick < le && c_end > ls;
                                                                    if overlaps { c.muted = c.take != Some(sel_take); }
                                                                }
                                                            }
                                                            // seleccionar el segmento del take elegido dentro de la región
                                                            let new_sel = st.arrangement.clips.iter().find(|c| {
                                                                c.track_id==tid && c.take==Some(sel_take) && c.start_tick < le && (c.start_tick + c.length_tick) > ls
                                                            }).map(|c| c.id);
                                                            if let Some(ns) = new_sel { st.arrangement.view.selected_clip = Some(ns); }
                                                        });
                                                    }
                                                });
                                            }); // CollapsingHeader
                                        }); // scroll
                                    }); // column

                                    // Columna 3: Onda/editor grande
                                    ui.vertical(|ui| {
                                        // Línea de tiempo del editor: los clips de esta pista que usan la misma
                                        // muestra (los trozos tras cortar). Puntero / Selección / Cuchillo.
                                        {
                                            use crate::sample_timeline::{TlAction, TlClip, TlCtx};
                                            let tl_clips: Vec<TlClip> = snap
                                                .arrangement
                                                .clips
                                                .iter()
                                                .filter(|c| {
                                                    c.track_id == clip.track_id
                                                        && snap
                                                            .arrangement
                                                            .source(c.source_id)
                                                            .map(|s| {
                                                                matches!(
                                                                    &s.kind,
                                                                    lanzadera_core::ClipSourceKind::Audio { path: p, .. }
                                                                        if p == path
                                                                )
                                                            })
                                                            .unwrap_or(false)
                                                })
                                                .map(|c| TlClip {
                                                    id: c.id,
                                                    track_id: c.track_id,
                                                    name: c.name.clone(),
                                                    start_tick: c.start_tick,
                                                    length_tick: c.length_tick,
                                                    content_offset_tick: c.content_offset_tick,
                                                    rate: c.playback_rate,
                                                    muted: c.muted,
                                                })
                                                .collect();
                                            let tl_data = view.sample_editor.path_data.clone();
                                            let snap_fn = |t: u64| snap.arrangement.snap_tick(t);
                                            let actions = {
                                                let cx = TlCtx {
                                                    title: format!("{} · Línea de tiempo", clip.name),
                                                    clips: &tl_clips,
                                                    selected: Some(clip.id),
                                                    data: tl_data.as_deref(),
                                                    frames_per_tick,
                                                    snap: &snap_fn,
                                                    fit_key: clip.source_id,
                                                };
                                                view.sample_timeline.show(ui, &cx)
                                            };
                                            for a in actions {
                                                match a {
                                                    TlAction::Select(id) => set_selection(shared, view, vec![id]),
                                                    TlAction::Split { id, at_tick } => {
                                                        apply_edit(shared, ArrangeEdit::SplitClip { id, at_tick })
                                                    }
                                                    TlAction::Resize { id, start_tick, length_tick, content_offset_tick } => {
                                                        apply_edit(shared, ArrangeEdit::ResizeClip { id, start_tick, length_tick });
                                                        apply_edit(shared, ArrangeEdit::SetClipContentOffset { id, content_offset_tick });
                                                    }
                                                    TlAction::Move { id, track_id, start_tick } => {
                                                        apply_edit(shared, ArrangeEdit::MoveClip { id, track_id, start_tick })
                                                    }
                                                    TlAction::Remove(id) => apply_edit(shared, ArrangeEdit::RemoveClip { id }),
                                                }
                                            }
                                            ui.add_space(6.0);
                                        }
                                        crate::sample_side::column(ui, None, |ui| {
                                            ui.set_min_width(280.0);
                                            view.sample_editor.show_embedded(ui, shared);
                                            if let Some((text, value)) = view.sample_editor.take_hover_hint() {
                                                side_hint = Some(crate::view::HoverHint { text, value, active: false });
                                            }
                                        });
                                        if let Some(edit) = view.sample_editor.take_overlay_edit() {
                                            let src_frames_to_tick = |frames: f64| (frames / frames_per_tick).round().max(0.0) as u64;
                                            let sec_to_tick = |sec: f32| src_frames_to_tick((sec as f64) * sr);
                                            let sec_to_tick_rate = |sec: f32| src_frames_to_tick(((sec as f64) * sr) / rate);
                                            let cid = clip.id;
                                            if let Some(v) = edit.content_offset_sec { let off = sec_to_tick(v); shared.edit(move |st| { apply_arrange_edit(st, ArrangeEdit::SetClipContentOffset { id: cid, content_offset_tick: off }); }); }
                                            if edit.loop_start_sec.is_some() || edit.loop_len_sec.is_some() || edit.loop_enabled.is_some() {
                                                let ls = edit.loop_start_sec.map(sec_to_tick).unwrap_or(clip.loop_start_tick);
                                                let ll = edit.loop_len_sec.map(|v| sec_to_tick_rate(v).max(1)).unwrap_or(clip.loop_length_tick.max(1));
                                                let lc = match edit.loop_enabled { Some(true) => clip.loop_count.max(1), Some(false) => 0, None => clip.loop_count };
                                                shared.edit(move |st| { apply_arrange_edit(st, ArrangeEdit::SetClipLoop { id: cid, loop_start_tick: ls, loop_length_tick: ll, loop_count: lc }); });
                                            }
                                            if let Some(v) = edit.fade_in_sec { let t = sec_to_tick_rate(v).min(clip.length_tick); shared.edit(move |st| { apply_arrange_edit(st, ArrangeEdit::SetClipFadeIn { id: cid, length_tick: t }); }); }
                                            if let Some(v) = edit.fade_out_sec { let t = sec_to_tick_rate(v).min(clip.length_tick); shared.edit(move |st| { apply_arrange_edit(st, ArrangeEdit::SetClipFadeOut { id: cid, length_tick: t }); }); }
                                        }
                                    });
                                });
                                // El inspector solo conserva el hint si esta fila lo publicó este frame; si el ratón se va,
                                // se limpia (antes el último texto se quedaba fijo para siempre).
                                {
                                    let owner_id = egui::Id::new("sample_side_hint_owner");
                                    let last = ui.ctx().data(|d| d.get_temp::<crate::view::HoverHint>(owner_id));
                                    match side_hint {
                                        Some(h) => {
                                            view.hover_hint = h.clone();
                                            ui.ctx().data_mut(|d| d.insert_temp(owner_id, h));
                                        }
                                        None => {
                                            if let Some(prev) = last {
                                                if view.hover_hint == prev { view.hover_hint.clear(); }
                                                ui.ctx().data_mut(|d| d.remove::<crate::view::HoverHint>(owner_id));
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    // --- Automatización del clip (ClipSource) ---
                    ui.separator();
                    ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new("Automatización del clip (source)").strong().color(theme().accent_gold));
                                ui.label(egui::RichText::new("Vive dentro del clip (se mueve/loopea con él). Para automatizar la pista en el timeline usa la pestaña Automatización.").size(9.0).color(theme().text_dim));
                                let add_lane = |label: &str, target: lanzadera_core::AutomationTarget, ui: &mut egui::Ui| {
                                    if ui.small_button(label).clicked() {
                                        let sid = clip.source_id;
                                        let target = target.clone();
                                        shared.edit(move |st| {
                                            if let Some(src) = st.arrangement.source_mut(sid) {
                                                if !src.automation.iter().any(|l| l.target == target) {
                                                    let mut lane = lanzadera_core::AutomationLane::new(target);
                                                    lane.mode = lanzadera_core::AutomationMode::Read;
                                                    src.automation.push(lane);
                                                }
                                            }
                                        });
                                    }
                                };
                                add_lane("Vol", lanzadera_core::AutomationTarget::Volume, ui);
                                add_lane("Pan", lanzadera_core::AutomationTarget::Pan, ui);
                                add_lane("Send1", lanzadera_core::AutomationTarget::Send(0), ui);
                                add_lane("Send2", lanzadera_core::AutomationTarget::Send(1), ui);
                                add_lane("Send3", lanzadera_core::AutomationTarget::Send(2), ui);
                                add_lane("Send4", lanzadera_core::AutomationTarget::Send(3), ui);
                                add_lane("Master", lanzadera_core::AutomationTarget::MasterVolume, ui);
                                add_lane("Tempo", lanzadera_core::AutomationTarget::Tempo, ui);
                            });
                    // Targets avanzados: Macro / Plugin
                    ui.horizontal(|ui| {
                        let macro_id = ui.ctx().data(|d| {
                            d.get_temp::<u8>(egui::Id::new(("arr_clip_macro_id", clip.source_id)))
                                .unwrap_or(0)
                        });
                        let mut macro_id = macro_id;
                        ui.label(egui::RichText::new("Macro").size(9.0).color(theme().text_dim));
                        if ui
                            .add(egui::DragValue::new(&mut macro_id).speed(0.1).range(0..=31))
                            .changed()
                        {
                            ui.ctx().data_mut(|d| {
                                d.insert_temp(
                                    egui::Id::new(("arr_clip_macro_id", clip.source_id)),
                                    macro_id,
                                )
                            });
                        }
                        if ui.small_button("+Macro").clicked() {
                            let sid = clip.source_id;
                            let target = lanzadera_core::AutomationTarget::Macro(macro_id);
                            shared.edit(move |st| {
                                if let Some(src) = st.arrangement.source_mut(sid) {
                                    if !src.automation.iter().any(|l| l.target == target) {
                                        let mut lane = lanzadera_core::AutomationLane::new(target);
                                        lane.mode = lanzadera_core::AutomationMode::Read;
                                        src.automation.push(lane);
                                    }
                                }
                            });
                        }
                        ui.separator();
                        // Selector real de parámetro plugin por nombre/lista (Instrument / FX / NoteFX)
                        let (devices, device_params_map) = {
                            let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                            let mut devices: Vec<(lanzadera_core::remote::DeviceRef, String)> =
                                Vec::new();
                            let mut params_map: Vec<(
                                lanzadera_core::remote::DeviceRef,
                                Vec<(String, String, f32)>,
                            )> = Vec::new();
                            if let Some(tr) = st.tracks.iter().find(|t| t.id == clip.track_id) {
                                // Instrumento
                                let inst_dev = lanzadera_core::remote::DeviceRef::Instrument;
                                devices.push((inst_dev, "Instrumento".into()));
                                let inst = if !tr.plugin_params.is_empty() {
                                    tr.plugin_params.clone()
                                } else {
                                    tr.remote_controls
                                        .container_ref(inst_dev)
                                        .map(|c| c.params.clone())
                                        .unwrap_or_default()
                                };
                                params_map.push((inst_dev, inst));
                                // Note FX
                                for (i, sl) in tr.note_fx_chain.iter().enumerate() {
                                    let dev = lanzadera_core::remote::DeviceRef::NoteFx {
                                        slot_uid: sl.slot_uid,
                                    };
                                    let name = sl
                                        .id
                                        .clone()
                                        .or_else(|| {
                                            sl.path.split('/').last().map(|s| s.to_string())
                                        })
                                        .unwrap_or_else(|| format!("NoteFX {}", i + 1));
                                    devices.push((dev, name.clone()));
                                    let ps = tr
                                        .remote_controls
                                        .container_ref(dev)
                                        .map(|c| c.params.clone())
                                        .unwrap_or_default();
                                    params_map.push((dev, ps));
                                }
                                // FX
                                for (i, sl) in tr.fx_chain.iter().enumerate() {
                                    let dev = lanzadera_core::remote::DeviceRef::Fx {
                                        slot_uid: sl.slot_uid,
                                    };
                                    let name = sl
                                        .id
                                        .clone()
                                        .or_else(|| {
                                            sl.path.split('/').last().map(|s| s.to_string())
                                        })
                                        .unwrap_or_else(|| format!("FX {}", i + 1));
                                    devices.push((dev, name.clone()));
                                    let ps = tr
                                        .remote_controls
                                        .container_ref(dev)
                                        .map(|c| c.params.clone())
                                        .unwrap_or_default();
                                    params_map.push((dev, ps));
                                }
                            }
                            (devices, params_map)
                        };
                        let dev_key = egui::Id::new(("arr_clip_plug_dev", clip.source_id));
                        let param_key = egui::Id::new(("arr_clip_plug_param_id", clip.source_id));
                        let mut dev_sel = ui
                            .ctx()
                            .data(|d| d.get_temp::<usize>(dev_key))
                            .unwrap_or(0usize);
                        if dev_sel >= devices.len() {
                            dev_sel = 0;
                        }
                        let mut param_sel = ui
                            .ctx()
                            .data(|d| d.get_temp::<String>(param_key))
                            .unwrap_or_default();

                        ui.label(egui::RichText::new("Plugin").size(9.0).color(theme().text_dim));
                        egui::ComboBox::from_id_source(("arr_clip_plug_dev_cb", clip.source_id))
                            .width(120.0)
                            .selected_text(
                                devices
                                    .get(dev_sel)
                                    .map(|(_, n)| n.clone())
                                    .unwrap_or_else(|| "sin dispositivo".into()),
                            )
                            .show_ui(ui, |ui| {
                                for (i, (_, name)) in devices.iter().enumerate() {
                                    if ui.selectable_value(&mut dev_sel, i, name).clicked() {
                                        ui.ctx().data_mut(|d| d.insert_temp(dev_key, i));
                                        ui.ctx()
                                            .data_mut(|d| d.insert_temp(param_key, String::new()));
                                    }
                                }
                            });

                        let current_params: Vec<(String, String, f32)> = devices
                            .get(dev_sel)
                            .and_then(|(dev, _)| {
                                device_params_map
                                    .iter()
                                    .find(|(d, _)| d == dev)
                                    .map(|(_, p)| p.clone())
                            })
                            .unwrap_or_default();
                        let selected_name = current_params
                            .iter()
                            .find(|(id, _, _)| id == &param_sel)
                            .map(|(_, n, _)| n.clone())
                            .unwrap_or_else(|| {
                                if param_sel.is_empty() {
                                    "param...".into()
                                } else {
                                    param_sel.clone()
                                }
                            });
                        egui::ComboBox::from_id_source(("arr_clip_plug_param_cb", clip.source_id))
                            .width(160.0)
                            .selected_text(selected_name)
                            .show_ui(ui, |ui| {
                                for (id, name, _v) in &current_params {
                                    if ui.selectable_label(param_sel == *id, name).clicked() {
                                        param_sel = id.clone();
                                        ui.ctx().data_mut(|d| {
                                            d.insert_temp(param_key, param_sel.clone())
                                        });
                                    }
                                }
                                if current_params.is_empty() {
                                    ui.label(
                                        egui::RichText::new("(sin lista de params; usa ID manual)")
                                            .size(9.0)
                                            .color(theme().text_dim),
                                    );
                                }
                            });
                        // fallback manual id
                        let mut manual = ui
                            .ctx()
                            .data(|d| {
                                d.get_temp::<String>(egui::Id::new((
                                    "arr_clip_plug_param_manual",
                                    clip.source_id,
                                )))
                            })
                            .unwrap_or_default();
                        let mr = ui.add(
                            egui::TextEdit::singleline(&mut manual)
                                .desired_width(60.0)
                                .hint_text("id"),
                        );
                        if mr.changed() {
                            ui.ctx().data_mut(|d| {
                                d.insert_temp(
                                    egui::Id::new(("arr_clip_plug_param_manual", clip.source_id)),
                                    manual.clone(),
                                )
                            });
                        }
                        if ui.small_button("+Plugin").clicked() {
                            let chosen = if !param_sel.is_empty() {
                                param_sel.clone()
                            } else {
                                manual.clone()
                            };
                            if !chosen.is_empty() {
                                if let Some((dev, _)) = devices.get(dev_sel).cloned() {
                                    let sid = clip.source_id;
                                    let target = lanzadera_core::AutomationTarget::Plugin(
                                        lanzadera_core::remote::ParamTarget {
                                            device: dev,
                                            param_id: chosen,
                                            slot: 0,
                                        },
                                    );
                                    shared.edit(move |st| {
                                        if let Some(src) = st.arrangement.source_mut(sid) {
                                            if !src.automation.iter().any(|l| l.target == target) {
                                                let mut lane =
                                                    lanzadera_core::AutomationLane::new(target);
                                                lane.mode = lanzadera_core::AutomationMode::Read;
                                                src.automation.push(lane);
                                            }
                                        }
                                    });
                                }
                            }
                        }
                    });
                    let src_automation = source.map(|s| s.automation.clone()).unwrap_or_default();
                    if src_automation.is_empty() {
                        ui.label(egui::RichText::new("Sin lanes. Créala con los botones (+Vol/+Pan/...) o activa \"Escribir auto. en clip\" y mueve un control al reproducir.").size(9.0).color(theme().text_dim));
                    } else {
                        let clip_len = clip.length_tick.max(1) as f32;
                        egui::ScrollArea::vertical().id_source(("clip_src_auto", clip.source_id)).max_height(220.0).show(ui, |ui| {
                                    for (li, lane) in src_automation.iter().enumerate() {
                                        let curve_id = egui::Id::new(("arr_clip_curve", clip.source_id, li));
                                        let mut curve = ui.ctx().data(|d| d.get_temp::<lanzadera_core::arrangement::Curve>(curve_id)).unwrap_or(lanzadera_core::arrangement::Curve::Linear);
                                        ui.horizontal(|ui| {
                                            ui.label(egui::RichText::new(lane.target.label()).size(9.0).color(theme().text_bright));
                                            let mut mode = lane.mode;
                                            egui::ComboBox::from_id_source(("arr_clip_auto_mode", clip.source_id, li)).width(72.0).selected_text(format!("{:?}", mode)).show_ui(ui, |ui| {
                                                for (m, tip) in [
                                                    (lanzadera_core::AutomationMode::Read, "Read: reproduce"),
                                                    (lanzadera_core::AutomationMode::Off, "Off: ignora"),
                                                    (lanzadera_core::AutomationMode::Touch, "Touch: graba al tocar; suelta y vuelve"),
                                                    (lanzadera_core::AutomationMode::Latch, "Latch: graba hasta parar"),
                                                    (lanzadera_core::AutomationMode::Write, "Write: sobrescribe al reproducir"),
                                                ] {
                                                    let r = ui.selectable_value(&mut mode, m, format!("{:?}", m));
                                                    if r.on_hover_text(tip).clicked() {
                                                        let sid = clip.source_id; let m2 = m;
                                                        shared.edit(move |st| { if let Some(l) = st.arrangement.source_mut(sid).and_then(|s| s.automation.get_mut(li)) { l.mode = m2; } });
                                                    }
                                                }
                                            });
                                            egui::ComboBox::from_id_source(("arr_clip_curve_cb", clip.source_id, li)).width(64.0).selected_text(format!("{:?}", curve)).show_ui(ui, |ui| {
                                                for c in [lanzadera_core::arrangement::Curve::Linear, lanzadera_core::arrangement::Curve::SCurve, lanzadera_core::arrangement::Curve::Hold, lanzadera_core::arrangement::Curve::Exponential] {
                                                    if ui.selectable_value(&mut curve, c, format!("{:?}", c)).clicked() {
                                                        ui.ctx().data_mut(|d| d.insert_temp(curve_id, c));
                                                    }
                                                }
                                            });
                                            if ui.small_button("Limpiar").clicked() {
                                                let sid = clip.source_id;
                                                shared.edit(move |st| { if let Some(l) = st.arrangement.source_mut(sid).and_then(|s| s.automation.get_mut(li)) { l.points.clear(); } });
                                            }
                                            if crate::icons::small_icon_button(ui, crate::icons::Icon::Close, "Quitar").clicked() {
                                                let sid = clip.source_id;
                                                shared.edit(move |st| { if let Some(src) = st.arrangement.source_mut(sid) { if li < src.automation.len() { src.automation.remove(li); } } });
                                            }
                                            ui.label(egui::RichText::new(format!("{} pts", lane.points.len())).size(9.0).color(theme().text_dim));
                                        });

                                        // mini-lane editable (ticks locales al clip)
                                        let lane_h = 42.0f32;
                                        let avail_w = ui.available_width().max(120.0);
                                        let (rect, resp) = ui.allocate_exact_size(egui::vec2(avail_w, lane_h), egui::Sense::click_and_drag());
                                        let p = ui.painter_at(rect);
                                        p.rect_filled(rect, 2.0, theme().panel);
                                        p.rect_stroke(rect, 2.0, egui::Stroke::new(1.0, theme().strip_border));
                                        // grid bars
                                        let bar = lanzadera_core::TICKS_PER_BAR as f32;
                                        let mut gx = 0.0f32;
                                        while gx <= clip_len {
                                            let x = rect.left() + (gx / clip_len) * rect.width();
                                            p.line_segment([egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())], egui::Stroke::new(1.0, theme().strip_border.gamma_multiply(0.45)));
                                            gx += bar;
                                        }
                                        // line/points
                                        let mut pts = lane.points.clone();
                                        pts.sort_by_key(|pt| pt.tick);
                                        if pts.len() >= 2 {
                                            for w in pts.windows(2) {
                                                let a = &w[0]; let b = &w[1];
                                                let x0 = rect.left() + (a.tick as f32 / clip_len) * rect.width();
                                                let x1 = rect.left() + (b.tick as f32 / clip_len) * rect.width();
                                                let y0 = rect.bottom() - a.value.clamp(0.0,1.0) * rect.height();
                                                let y1 = rect.bottom() - b.value.clamp(0.0,1.0) * rect.height();
                                                p.line_segment([egui::pos2(x0,y0), egui::pos2(x1,y1)], egui::Stroke::new(1.5, theme().accent_gold));
                                            }
                                        }
                                        for pt in &pts {
                                            let x = rect.left() + (pt.tick as f32 / clip_len) * rect.width();
                                            let y = rect.bottom() - pt.value.clamp(0.0,1.0) * rect.height();
                                            p.circle_filled(egui::pos2(x,y), 3.0, theme().accent_gold);
                                        }

                                        let drag_id = egui::Id::new(("arr_clip_drag_pt", clip.source_id, li));
                                        let to_tick_val = |pos: egui::Pos2| -> (u64, f32) {
                                            let tick = (((pos.x - rect.left()) / rect.width()) * clip_len).max(0.0) as u64;
                                            let tick = tick.min(clip.length_tick);
                                            let value = (1.0 - ((pos.y - rect.top()) / rect.height()).clamp(0.0,1.0)).clamp(0.0,1.0);
                                            (tick, value)
                                        };
                                        let near_point = |pos: egui::Pos2, pts: &[lanzadera_core::arrangement::AutomationPoint]| -> Option<u64> {
                                            pts.iter().filter_map(|p| {
                                                let x = rect.left() + (p.tick as f32 / clip_len) * rect.width();
                                                let y = rect.bottom() - p.value.clamp(0.0, 1.0) * rect.height();
                                                let d = ((pos.x - x).powi(2) + (pos.y - y).powi(2)).sqrt();
                                                (d <= 8.0).then_some((d, p.tick))
                                            }).min_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal)).map(|(_, t)| t)
                                        };
                                        // drag start: seleccionar punto cercano (guardar tick origen, no índice)
                                        if resp.drag_started() {
                                            if let Some(pos) = resp.interact_pointer_pos() {
                                                if let Some(anchor_tick) = near_point(pos, &pts) {
                                                    ui.ctx().data_mut(|d| d.insert_temp(drag_id, anchor_tick as i64));
                                                } else {
                                                    ui.ctx().data_mut(|d| d.insert_temp::<i64>(drag_id, -1));
                                                }
                                            }
                                        }
                                        // drag: mover punto (localizar por tick guardado; reordenar seguro)
                                        if resp.dragged() {
                                            let dragging_tick = ui.ctx().data(|d| d.get_temp::<i64>(drag_id)).unwrap_or(-1);
                                            if dragging_tick >= 0 {
                                                if let Some(pos) = resp.interact_pointer_pos() {
                                                    let (new_tick, value) = to_tick_val(pos);
                                                    let sid = clip.source_id;
                                                    let anchor = dragging_tick as u64;
                                                    let curve_keep = pts.iter().min_by_key(|p| (p.tick as i64 - anchor as i64).abs()).map(|p| p.curve).unwrap_or(curve);
                                                    shared.edit(move |st| {
                                                        if let Some(l) = st.arrangement.source_mut(sid).and_then(|s| s.automation.get_mut(li)) {
                                                            if let Some((idx,_)) = l.points.iter().enumerate().min_by_key(|(_,p)| (p.tick as i64 - anchor as i64).abs()) {
                                                                l.points[idx].tick = new_tick;
                                                                l.points[idx].value = value;
                                                                l.points[idx].curve = curve_keep;
                                                                l.points.sort_by_key(|p| p.tick);
                                                            }
                                                        }
                                                    });
                                                    ui.ctx().data_mut(|d| d.insert_temp(drag_id, new_tick as i64));
                                                }
                                            }
                                        }
                                        if resp.drag_stopped() {
                                            ui.ctx().data_mut(|d| d.remove::<i64>(drag_id));
                                        }
                                        // click add (solo si no fue drag de punto)
                                        if resp.clicked() {
                                            if let Some(pos) = resp.interact_pointer_pos() {
                                                let near = near_point(pos, &pts);
                                                if near.is_none() {
                                                    let (tick, value) = to_tick_val(pos);
                                                    let sid = clip.source_id;
                                                    let c = curve;
                                                    shared.edit(move |st| {
                                                        if let Some(l) = st.arrangement.source_mut(sid).and_then(|s| s.automation.get_mut(li)) {
                                                            l.points.retain(|p| p.tick != tick);
                                                            l.points.push(lanzadera_core::arrangement::AutomationPoint { tick, value, curve: c });
                                                            l.points.sort_by_key(|p| p.tick);
                                                        }
                                                    });
                                                }
                                            }
                                        }
                                        if resp.secondary_clicked() {
                                            if let Some(pos) = resp.interact_pointer_pos() {
                                                if let Some(anchor_tick) = near_point(pos, &pts) {
                                                    let sid = clip.source_id;
                                                    shared.edit(move |st| {
                                                        if let Some(l) = st.arrangement.source_mut(sid).and_then(|s| s.automation.get_mut(li)) {
                                                            l.points.retain(|p| p.tick != anchor_tick);
                                                        }
                                                    });
                                                }
                                            }
                                        }
                                        if resp.hovered() {
                                            ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("hover_hint"), crate::view::HoverHint::simple("Automatización clip: clic añade punto, arrastrar mueve punto, clic derecho borra, curva seleccionable".to_string())));
                                        }
                                    }
                                });
                    }
                } else {
                    ui.label("Selecciona un clip. Editor acoplado.");
                }
            }
            DockTab::Mixer => {
                view.mixer(ui, shared, audio_on);
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    let bpm = snap.tempo.max(1.0);
                    let sr = 48_000.0f64;
                    let frames_per_tick = sr / ((bpm / 60.0) * lanzadera_core::PPQ as f64);
                    let (range_start_tick, range_end_tick) = if snap.arrangement.loop_region.enabled
                        && snap.arrangement.loop_region.end_tick
                            > snap.arrangement.loop_region.start_tick
                    {
                        (
                            snap.arrangement.loop_region.start_tick,
                            snap.arrangement.loop_region.end_tick,
                        )
                    } else {
                        let end = snap
                            .arrangement
                            .clips
                            .iter()
                            .map(|c| c.start_tick + c.length_tick)
                            .max()
                            .unwrap_or(lanzadera_core::TICKS_PER_BAR);
                        (0u64, end)
                    };
                    let start_frame = (range_start_tick as f64 * frames_per_tick).max(0.0) as usize;
                    let frames = ((range_end_tick.saturating_sub(range_start_tick)) as f64
                        * frames_per_tick)
                        .max(1.0) as usize;
                    if ui
                        .button("Export master (rango)")
                        .on_hover_text(
                            "Render master WAV del rango (loop si activo, si no toda la canción)",
                        )
                        .clicked()
                    {
                        let out = format!(
                            "/tmp/lanzadera_master_{}.wav",
                            std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map(|d| d.as_secs())
                                .unwrap_or(0)
                        );
                        match lanzadera_engine::offline::export_master_range(
                            shared,
                            &out,
                            start_frame,
                            frames,
                        ) {
                            Ok(()) => view.msg = format!("Master → {}", out),
                            Err(e) => view.msg = e.to_string(),
                        }
                    }
                    if ui
                        .button("Export stems (rango)")
                        .on_hover_text("Una WAV por pista para el rango seleccionado/loop")
                        .clicked()
                    {
                        let dir = format!(
                            "/tmp/lanzadera_stems_{}",
                            std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map(|d| d.as_secs())
                                .unwrap_or(0)
                        );
                        match lanzadera_engine::offline::export_stems_range(
                            shared,
                            &dir,
                            start_frame,
                            frames,
                        ) {
                            Ok(paths) => view.msg = format!("Stems ({}) → {}", paths.len(), dir),
                            Err(e) => view.msg = e.to_string(),
                        }
                    }
                    if ui
                        .button("Bounce in place")
                        .on_hover_text("Renderiza pista seleccionada en rango y crea clip de audio")
                        .clicked()
                    {
                        let tid = snap.arrangement.view.selected_track.or_else(|| {
                            snap.arrangement
                                .view
                                .selected_clip
                                .and_then(|cid| snap.arrangement.clip(cid).map(|c| c.track_id))
                        });
                        if let Some(tid) = tid {
                            if let Some(ti) = snap.tracks.iter().position(|t| t.id == tid) {
                                let out = format!(
                                    "/tmp/lanzadera_bounce_{}.wav",
                                    std::time::SystemTime::now()
                                        .duration_since(std::time::UNIX_EPOCH)
                                        .map(|d| d.as_millis())
                                        .unwrap_or(0)
                                );
                                match lanzadera_engine::offline::bounce_selection_to_clip(
                                    shared,
                                    ti,
                                    range_start_tick,
                                    range_end_tick.saturating_sub(range_start_tick).max(1),
                                    &out,
                                ) {
                                    Ok(_) => view.msg = format!("Bounce in place → {}", out),
                                    Err(e) => view.msg = e.to_string(),
                                }
                            } else {
                                view.msg = "Pista no encontrada".into();
                            }
                        } else {
                            view.msg = "Selecciona una pista para bounce in place".into();
                        }
                    }
                    if ui
                        .button("Freeze")
                        .on_hover_text(
                            "Bounce de pista en rango y mutea clips originales solapados",
                        )
                        .clicked()
                    {
                        let tid = snap.arrangement.view.selected_track.or_else(|| {
                            snap.arrangement
                                .view
                                .selected_clip
                                .and_then(|cid| snap.arrangement.clip(cid).map(|c| c.track_id))
                        });
                        if let Some(tid) = tid {
                            if let Some(ti) = snap.tracks.iter().position(|t| t.id == tid) {
                                let out = format!(
                                    "/tmp/lanzadera_freeze_{}.wav",
                                    std::time::SystemTime::now()
                                        .duration_since(std::time::UNIX_EPOCH)
                                        .map(|d| d.as_millis())
                                        .unwrap_or(0)
                                );
                                match lanzadera_engine::offline::freeze_track_range(
                                    shared,
                                    ti,
                                    range_start_tick,
                                    range_end_tick.saturating_sub(range_start_tick).max(1),
                                    &out,
                                ) {
                                    Ok(_) => view.msg = format!("Freeze → {}", out),
                                    Err(e) => view.msg = e.to_string(),
                                }
                            } else {
                                view.msg = "Pista no encontrada".into();
                            }
                        } else {
                            view.msg = "Selecciona una pista para freeze".into();
                        }
                    }
                });
            }
            DockTab::Automation => {
                let track_id = snap.arrangement.view.selected_track;
                let track = track_id
                    .and_then(|id| snap.tracks.iter().find(|t| t.id == id))
                    .or_else(|| snap.tracks.first());
                if let Some(track) = track {
                    let track_id = track.id;
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!(
                                "Automatización · Pista (timeline): {}",
                                track.name
                            ))
                            .strong(),
                        );
                        for (label, target) in [
                            ("Vol", lanzadera_core::AutomationTarget::Volume),
                            ("Pan", lanzadera_core::AutomationTarget::Pan),
                            ("S1", lanzadera_core::AutomationTarget::Send(0)),
                            ("S2", lanzadera_core::AutomationTarget::Send(1)),
                            ("Master", lanzadera_core::AutomationTarget::MasterVolume),
                            ("Tempo", lanzadera_core::AutomationTarget::Tempo),
                        ] {
                            let b = ui.button(label);
                            if b.hovered() {
                                view.hover_hint = crate::view::HoverHint::simple(format!(
                                    "Añadir lane de automatización de pista: {}",
                                    label
                                ));
                            }
                            if b.clicked() {
                                let target = target.clone();
                                shared.edit(|st| {
                                    apply_arrange_edit(
                                        st,
                                        ArrangeEdit::AddAutomationLane {
                                            track_id,
                                            target,
                                            track_lane: true,
                                            clip_id: None,
                                        },
                                    )
                                });
                            }
                        }
                    });
                    ui.label(
                                egui::RichText::new(
                                    "Pista (timeline): mueve controles de la pista a lo largo de la canción. Clip (source): automatización dentro del clip, viaja con él.",
                                )
                                .size(9.0)
                                .color(theme().text_dim),
                            );
                    ui.label(
                                egui::RichText::new(
                                    "Edición en timeline (modo A activo): clic añade punto, arrastrar mueve punto, clic derecho borra punto.",
                                )
                                .size(9.0)
                                .color(theme().text_dim),
                            );
                    ui.label(
                                egui::RichText::new(
                                    "Modos: Read = reproduce; Off = ignora; Touch = graba al tocar y al soltar vuelve; Latch = graba desde que tocas hasta parar; Write = sobrescribe mientras reproduce.",
                                )
                                .size(9.0)
                                .color(theme().text_dim),
                            );
                    egui::ScrollArea::vertical()
                        .max_height(120.0)
                        .show(ui, |ui| {
                            for (li, lane) in track.automation.iter().enumerate() {
                                ui.horizontal(|ui| {
                                    ui.label(lane.target.label());
                                    let mut mode = lane.mode;
                                    let combo =
                                        egui::ComboBox::from_id_source(("auto_mode", track_id, li))
                                            .selected_text(format!("{:?}", mode))
                                            .width(76.0);
                                    combo.show_ui(ui, |ui| {
                                        for (m, tip) in [
                                            (
                                                lanzadera_core::AutomationMode::Read,
                                                "Read: reproduce la automatización",
                                            ),
                                            (
                                                lanzadera_core::AutomationMode::Off,
                                                "Off: no aplica esta lane",
                                            ),
                                            (
                                                lanzadera_core::AutomationMode::Touch,
                                                "Touch: graba mientras tocas; al soltar vuelve",
                                            ),
                                            (
                                                lanzadera_core::AutomationMode::Latch,
                                                "Latch: graba desde que tocas hasta parar",
                                            ),
                                            (
                                                lanzadera_core::AutomationMode::Write,
                                                "Write: sobrescribe mientras reproduce",
                                            ),
                                        ] {
                                            let r = ui.selectable_value(
                                                &mut mode,
                                                m,
                                                format!("{:?}", m),
                                            );
                                            if r.on_hover_text(tip).clicked() {
                                                let mode = m;
                                                shared.edit(|st| {
                                                    apply_arrange_edit(
                                                        st,
                                                        ArrangeEdit::SetAutomationMode {
                                                            track_id,
                                                            lane_index: li,
                                                            mode,
                                                            track_lane: true,
                                                            clip_id: None,
                                                        },
                                                    )
                                                });
                                            }
                                        }
                                    });
                                    let b = ui.small_button("+pt");
                                    if b.on_hover_text("Agregar punto en el cursor").clicked() {
                                        let tick = snap.arrangement.view.cursor_tick;
                                        shared.edit(|st| {
                                            apply_arrange_edit(
                                                st,
                                                ArrangeEdit::AddAutomationPoint {
                                                    track_id,
                                                    lane_index: li,
                                                    tick,
                                                    value: 0.5,
                                                    curve:
                                                        lanzadera_core::arrangement::Curve::Linear,
                                                    track_lane: true,
                                                    clip_id: None,
                                                },
                                            )
                                        });
                                    }
                                    let b = ui.small_button("clr");
                                    if b.on_hover_text("Borrar puntos de la lane").clicked() {
                                        shared.edit(|st| {
                                            apply_arrange_edit(
                                                st,
                                                ArrangeEdit::ClearAutomationPoints {
                                                    track_id,
                                                    lane_index: li,
                                                    track_lane: true,
                                                    clip_id: None,
                                                },
                                            )
                                        });
                                    }
                                    let b = ui.small_button("×");
                                    if b.on_hover_text("Quitar lane").clicked() {
                                        shared.edit(|st| {
                                            apply_arrange_edit(
                                                st,
                                                ArrangeEdit::RemoveAutomationLane {
                                                    track_id,
                                                    lane_index: li,
                                                    track_lane: true,
                                                    clip_id: None,
                                                },
                                            )
                                        });
                                    }
                                    ui.label(format!("{} pts", lane.points.len()));
                                });
                            }
                        });
                    ui.label(
                        egui::RichText::new(
                            "Plugin (CLAP/VST3)/macros: targets persistidos; aplicación RT aparte.",
                        )
                        .size(9.0)
                        .color(theme().text_dim),
                    );

                    ui.separator();
                    // Automatización del clip seleccionado (ClipSource)
                    let sel_id = snap.arrangement.view.selected_clip;
                    if let Some(clip) = sel_id.and_then(|id| snap.arrangement.clip(id)) {
                        let source = snap.arrangement.source(clip.source_id);
                        ui.label(
                            RichText::new(format!("Automatización · Clip (source): {}", clip.name))
                                .strong()
                                .color(theme().accent_gold),
                        );
                        ui.label(egui::RichText::new("Vive dentro del clip: se mueve/copia con el clip y se repite si el clip loopea.").size(9.0).color(theme().text_dim));
                        if let Some(src) = source {
                            if src.automation.is_empty() {
                                ui.label(egui::RichText::new("Sin lanes. Agrégalas en Editor → Automatización de clip, o activa \"Escribir auto. en clip\" y mueve un control.").size(9.0).color(theme().text_dim));
                            }
                            for (li, lane) in src.automation.iter().enumerate() {
                                ui.horizontal(|ui| {
                                    ui.label(egui::RichText::new(lane.target.label()).size(9.0));
                                    let mut mode = lane.mode;
                                    egui::ComboBox::from_id_source((
                                        "arr_dock_clip_auto_mode",
                                        clip.source_id,
                                        li,
                                    ))
                                    .width(76.0)
                                    .selected_text(format!("{:?}", mode))
                                    .show_ui(ui, |ui| {
                                        for (m, tip) in [
                                            (
                                                lanzadera_core::AutomationMode::Read,
                                                "Read: reproduce la automatización",
                                            ),
                                            (
                                                lanzadera_core::AutomationMode::Off,
                                                "Off: no aplica esta lane",
                                            ),
                                            (
                                                lanzadera_core::AutomationMode::Touch,
                                                "Touch: graba mientras tocas; al soltar vuelve",
                                            ),
                                            (
                                                lanzadera_core::AutomationMode::Latch,
                                                "Latch: graba desde que tocas hasta parar",
                                            ),
                                            (
                                                lanzadera_core::AutomationMode::Write,
                                                "Write: sobrescribe mientras reproduce",
                                            ),
                                        ] {
                                            let r = ui.selectable_value(
                                                &mut mode,
                                                m,
                                                format!("{:?}", m),
                                            );
                                            if r.on_hover_text(tip).clicked() {
                                                let sid = clip.source_id;
                                                let m2 = m;
                                                shared.edit(move |st| {
                                                    if let Some(l) = st
                                                        .arrangement
                                                        .source_mut(sid)
                                                        .and_then(|s| s.automation.get_mut(li))
                                                    {
                                                        l.mode = m2;
                                                    }
                                                });
                                            }
                                        }
                                    });
                                    ui.label(
                                        egui::RichText::new(format!("{} pts", lane.points.len()))
                                            .size(9.0)
                                            .color(theme().text_dim),
                                    );
                                    let b = ui.small_button("Limpiar");
                                    if b.on_hover_text("Borrar puntos de la lane").clicked() {
                                        let sid = clip.source_id;
                                        shared.edit(move |st| {
                                            if let Some(l) = st
                                                .arrangement
                                                .source_mut(sid)
                                                .and_then(|s| s.automation.get_mut(li))
                                            {
                                                l.points.clear();
                                            }
                                        });
                                    }
                                });
                            }
                        }
                    } else {
                        ui.label(
                            egui::RichText::new("Selecciona un clip para ver su automatización.")
                                .size(9.0)
                                .color(theme().text_dim),
                        );
                    }
                }
            }
            DockTab::Inspector => {
                let sel_id = snap.arrangement.view.selected_clip;
                let clip = sel_id.and_then(|id| snap.arrangement.clip(id));
                if let Some(clip) = clip {
                    let source = snap.arrangement.source(clip.source_id);
                    ui.label(RichText::new(format!("Clip: {}", clip.name)).strong());
                    ui.label(format!(
                        "Track {} · inicio {} · len {} · offset {}",
                        clip.track_id, clip.start_tick, clip.length_tick, clip.content_offset_tick
                    ));
                    ui.label(format!(
                        "Loop: start {} len {} count {}",
                        clip.loop_start_tick, clip.loop_length_tick, clip.loop_count
                    ));
                    if let Some(src) = source {
                        ui.label(format!(
                            "Source #{} · automation lanes: {}",
                            src.id,
                            src.automation.len()
                        ));
                        for lane in &src.automation {
                            ui.label(
                                egui::RichText::new(format!(
                                    "  • {} [{:?}] ({} pts)",
                                    lane.target.label(),
                                    lane.mode,
                                    lane.points.len()
                                ))
                                .size(9.0)
                                .color(theme().text_dim),
                            );
                        }
                        ui.add_space(4.0);
                        ui.label(
                            egui::RichText::new("Tip: edita puntos en pestaña Editor (mini-lane).")
                                .size(9.0)
                                .color(theme().text_dim),
                        );
                    }
                } else {
                    ui.label("Inspector de pista/clip: selecciona un clip.");
                }
            }
        }
            });
    }
}

// ── cabeceras de pista ──────────────────────────────────────────────────────

fn render_tracks(
    ctx: &egui::Context,
    shared: &SessionShared,
    view: &mut SessionView,
    snap: &ArrangerSnap,
) {
    egui::SidePanel::left("arranger_tracks")
        .exact_width(TRACK_W)
        .frame(egui::Frame::none().fill(theme().panel))
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let (corner, _) = ui.allocate_exact_size(vec2(TRACK_W - 8.0, RULER_H), Sense::hover());
            let p = ui.painter();
            p.rect_filled(corner, 0.0, theme().transport_bg);
            p.text(corner.left_top() + egui::vec2(8.0, 7.0), Align2::LEFT_TOP, "PISTAS", FontId::proportional(11.0), theme().text_bright);
            let mut h = snap.arrangement.view.track_height;
            let hrect = egui::Rect::from_min_max(corner.left_top() + egui::vec2(58.0, 5.0), corner.left_top() + egui::vec2(120.0, 25.0));
            let resp_h = ui.put(hrect, egui::DragValue::new(&mut h).speed(1.0).range(24.0..=200.0).prefix("h "));
            if resp_h.changed() { set_view(shared, move |v| v.track_height = h); }
            if resp_h.hovered() { view.hover_hint = crate::view::HoverHint::simple("Altura de pistas en el arranger"); }
            let addr = egui::Rect::from_min_max(corner.right_top() + egui::vec2(-24.0, 4.0), corner.right_bottom() + egui::vec2(-4.0, -4.0));
            let add_resp = ui.put(addr, egui::Button::new(egui::RichText::new("+").size(11.0)).min_size(addr.size()));
            if add_resp.clicked() { add_track_end(shared); }
            if add_resp.hovered() { view.hover_hint = crate::view::HoverHint::simple("Añadir pista al final"); }
            // Importante: sin widgets extra aquí; el scroll debe arrancar alineado con el canvas.
            egui::ScrollArea::vertical().id_source("arranger_headers_scroll").scroll_offset(egui::Vec2::new(0.0, view.arr_v_scroll)).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let layout = layout_for(snap, &view.arr_auto_tracks);
                let total_h = layout.total.max(ui.available_height());
                let (block_rect, _) = ui.allocate_exact_size(vec2(TRACK_W - 10.0, total_h), Sense::hover());
                for idx in 0..snap.tracks.len() {
                    let ht = layout.heights.get(idx).copied().unwrap_or(60.0);
                    let top = block_rect.top() + layout.tops.get(idx).copied().unwrap_or(0.0);
                    let rect = egui::Rect::from_min_size(egui::pos2(block_rect.left(), top), egui::vec2(block_rect.width(), ht));
                    let resp = ui.interact(rect, ui.id().with(("arr_track_hdr", idx)), Sense::click());
                    let p = ui.painter();
                    let track_col = egui::Color32::from_rgb(snap.tracks[idx].color[0], snap.tracks[idx].color[1], snap.tracks[idx].color[2]);
                    // Pista pintada con color asignado (diferenciación visual vs clip launch)
                    let bg = track_col.gamma_multiply(0.22);
                    p.rect_filled(rect, egui::Rounding::same(2.0), bg);
                    p.rect_stroke(rect, egui::Rounding::same(2.0), Stroke::new(1.0, track_col.gamma_multiply(0.35)));
                    p.rect_filled(egui::Rect::from_min_max(rect.left_top(), egui::pos2(rect.left() + 4.0, rect.bottom())), egui::Rounding { nw:2.0, sw:2.0, ne:0.0, se:0.0 }, track_col.gamma_multiply(0.85));
                    // Nombre de pista
                    let name_rect = egui::Rect::from_min_max(rect.left_top() + egui::vec2(8.0, 4.0), rect.right_top() + egui::vec2(-8.0, 20.0));
                    p.text(name_rect.left_top(), Align2::LEFT_TOP, snap.tracks[idx].name.clone(), FontId::proportional(11.0), theme().text_bright);

                    if resp.clicked() {
                        let id = snap.tracks[idx].id;
                        set_view(shared, move |v| v.selected_track = Some(id));
                        shared.edit(move |st| st.selected_track = idx);
                    }

                    // Botones: V(visible/enabled) P(arm/play-rec) B ?  -- usamos M S R y A(automation)
                    let tr = snap.tracks[idx].clone();
                    let btn_w = 18.0; let btn_h = 16.0; let gap = 3.0;
                    let y = rect.bottom() - btn_h - 5.0;
                    let mut x = rect.left() + 8.0;
                    let mut btn = |label: &str, on: bool, tip: &str, ui: &mut egui::Ui| -> (bool, bool) {
                        let r = egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(btn_w, btn_h));
                        x += btn_w + gap;
                        let resp = ui.put(r, egui::Button::new(egui::RichText::new(label).size(9.0).color(if on { Color32::WHITE } else { theme().text_dim }))
                            .fill(if on { track_col.gamma_multiply(0.55) } else { theme().panel_raised.gamma_multiply(0.85) })
                            .min_size(r.size()));
                        let hovered = resp.hovered();
                        if hovered { /* hint set by caller */ let _ = tip; }
                        (resp.clicked(), hovered)
                    };

                    let (m_clk, m_hov) = btn("M", tr.mute, "Mute: silencia la pista", ui);
                    if m_hov { view.hover_hint = crate::view::HoverHint::simple("M (Mute): silencia la pista"); }
                    if m_clk { let tid = tr.id; shared.edit(move |st| { if let Some(t) = st.tracks.iter_mut().find(|t| t.id == tid) { t.mute = !t.mute; } }); }

                    let (s_clk, s_hov) = btn("S", tr.solo, "Solo: escucha solo esta pista", ui);
                    if s_hov { view.hover_hint = crate::view::HoverHint::simple("S (Solo): escucha solo esta pista"); }
                    if s_clk { let tid = tr.id; shared.edit(move |st| { if let Some(t) = st.tracks.iter_mut().find(|t| t.id == tid) { t.solo = !t.solo; } }); }

                    let (r_clk, r_hov) = btn("R", tr.arm, "Armar pista para grabación", ui);
                    if r_hov { view.hover_hint = crate::view::HoverHint::simple("R (Arm): arma la pista para grabar"); }
                    if r_clk { let tid = tr.id; shared.edit(move |st| { if let Some(t) = st.tracks.iter_mut().find(|t| t.id == tid) { t.arm = !t.arm; } }); }

                    // Botón de modo fuente (Launcher/Arranger) — separado para no solapar R
                    let (l_clk, l_hov) = btn("L", tr.source_mode == TrackSourceMode::Launcher, "Fuente Launcher", ui);
                    if l_hov { view.hover_hint = crate::view::HoverHint::simple("L (Launcher): la pista lee clips desde Clip Launch en vez del arranger"); }
                    if l_clk { let tid = tr.id; shared.edit(move |st| { if let Some(t) = st.tracks.iter_mut().find(|t| t.id == tid) { t.source_mode = if t.source_mode == TrackSourceMode::Launcher { TrackSourceMode::Arranger } else { TrackSourceMode::Launcher }; } }); }

                    // Botón Automatización (estructura lista para fase siguiente)
                    let auto_open = view.arr_auto_tracks.contains(&tr.id);
                    let (a_clk, a_hov) = btn("A", auto_open, "Automatización", ui);
                    if a_hov { view.hover_hint = crate::view::HoverHint::simple("A (Automatización): activar edición de automatización en la pista (clic añade punto, arrastrar mueve, clic derecho borra)"); }
                    if a_clk {
                        if auto_open { view.arr_auto_tracks.remove(&tr.id); }
                        else {
                            view.arr_auto_tracks.insert(tr.id);
                            let tid = tr.id;
                            shared.edit(move |st| {
                                if let Some(track) = st.tracks.iter_mut().find(|t| t.id == tid) {
                                    if !track.automation.iter().any(|l| l.target == lanzadera_core::AutomationTarget::Volume) {
                                        let mut lane = lanzadera_core::AutomationLane::new(lanzadera_core::AutomationTarget::Volume);
                                        lane.mode = lanzadera_core::AutomationMode::Read;
                                        lane.visible = true;
                                        track.automation.push(lane);
                                    } else if let Some(l) = track.automation.iter_mut().find(|l| l.target == lanzadera_core::AutomationTarget::Volume) {
                                        l.visible = true;
                                        if l.mode == lanzadera_core::AutomationMode::Off { l.mode = lanzadera_core::AutomationMode::Read; }
                                    }
                                }
                            });
                            set_view(shared, move |v| { v.selected_track = Some(tid); v.dock_open = true; v.dock_tab = DockTab::Automation; });
                        }
                    }

                    // Icono pequeño de pista (audio/midi)
                    let icon = match tr.kind { TrackKind::Audio => "♪a", TrackKind::Instrument => "♪i", TrackKind::Group => "grp", TrackKind::Return => "ret", TrackKind::Master => "mst" };
                    ui.painter().text(rect.right_top() + egui::vec2(-28.0, 4.0), Align2::RIGHT_TOP, icon, FontId::proportional(9.0), theme().text_dim);
                }
            });
        });
}

// ── timeline: canvas + ruler ───────────────────────────────────────────────

fn render_timeline(
    ctx: &egui::Context,
    shared: &SessionShared,
    view: &mut SessionView,
    snap: &ArrangerSnap,
    play_tick: u64,
) {
    egui::CentralPanel::default()
        .frame(egui::Frame::none().fill(theme().bg))
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let zoom = snap.arrangement.view.zoom_x.max(0.002);
            let layout = layout_for(snap, &view.arr_auto_tracks);
            let total_h = layout.total.max(ui.available_height());
            let total_ticks = content_end_tick(snap);
            let min_end = (total_ticks as f64
                + ((view.arr_h_scroll as f64) / zoom as f64
                    + ui.available_width() as f64 / zoom as f64
                    + 4.0 * zoom as f64)
                    .max(32.0 * lanzadera_core::TICKS_PER_BAR as f64))
            .max(32.0 * lanzadera_core::TICKS_PER_BAR as f64);
            let end_tick = min_end;
            let content_w = (end_tick * zoom as f64) as f32;
            let (ruler_rect, ruler_resp) = ui
                .allocate_exact_size(vec2(ui.available_width(), RULER_H), Sense::click_and_drag());
            let scroll_offset = egui::Vec2::new(view.arr_h_scroll, view.arr_v_scroll);
            let scroll_out = egui::ScrollArea::both()
                .id_source("arranger_canvas_scroll")
                .scroll_offset(scroll_offset)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let (rect, resp) = ui.allocate_exact_size(
                        vec2(
                            content_w.max(ui.available_width()),
                            total_h.max(ui.available_height()),
                        ),
                        Sense::click_and_drag(),
                    );
                    let painter = ui.painter();
                    paint_track_bg(&painter, snap, &layout, rect, zoom);
                    paint_clips(&painter, shared, snap, &layout, rect, zoom);
                    paint_automation(&painter, snap, &layout, rect, zoom, &view.arr_auto_tracks);
                    paint_loop_region(&painter, snap, rect, play_tick, zoom);
                    paint_playhead(&painter, snap, rect, play_tick, zoom);
                    paint_cursor(&painter, snap, rect, zoom);
                    paint_drag_preview(ui, &painter, snap, &layout, rect, view, zoom);
                    paint_band(&painter, view);
                    interact_warp_markers(ui, shared, &snap, &layout, rect, zoom);
                    interact_canvas(ui, shared, view, &snap, &layout, rect, &resp, zoom);
                    // Vista previa de herramienta (cuchilla/selección de tiempo)
                    match snap.arrangement.view.tool {
                        ArrangerTool::Blade => {
                            if let Some(pos) = ui.ctx().pointer_hover_pos() {
                                if rect.contains(pos) {
                                    let tick = snap
                                        .arrangement
                                        .snap_tick(((pos.x - rect.left()) / zoom).max(0.0) as u64);
                                    let x = rect.left() + tick as f32 * zoom;
                                    ui.painter().line_segment(
                                        [pos2(x, rect.top()), pos2(x, rect.bottom())],
                                        Stroke::new(
                                            1.0,
                                            Color32::from_rgba_unmultiplied(
                                                theme().state_rec.r(),
                                                80,
                                                80,
                                                180,
                                            ),
                                        ),
                                    );
                                    ui.painter().text(
                                        pos2(x + 4.0, rect.top() + 4.0),
                                        Align2::LEFT_TOP,
                                        "corte",
                                        FontId::proportional(9.0),
                                        Color32::from_rgba_unmultiplied(
                                            theme().state_rec.r(),
                                            80,
                                            80,
                                            180,
                                        ),
                                    );
                                }
                            }
                        }
                        ArrangerTool::TimeSelect => {
                            // banda ya visible via paint_band/arr_band
                        }
                        _ => {}
                    }
                });
            view.arr_h_scroll = scroll_out.state.offset.x;
            view.arr_v_scroll = scroll_out.state.offset.y;
            interact_ruler(ui, shared, view, &snap, &ruler_resp, ruler_rect, zoom);
            let mut st = RulerPaintState {
                snap,
                play_tick,
                cursor_tick: view
                    .arr_cursor_preview
                    .unwrap_or(snap.arrangement.view.cursor_tick),
                zoom,
                scroll_px: view.arr_h_scroll,
                loop_drag: view.arr_loop_drag,
                rect: ruler_rect,
            };
            paint_ruler(ui, &mut st);
        });
}

struct RulerPaintState<'a> {
    snap: &'a ArrangerSnap,
    play_tick: u64,
    cursor_tick: u64,
    zoom: f32,
    scroll_px: f32,
    loop_drag: Option<(u64, u64)>,
    rect: Rect,
}

fn paint_ruler(ui: &mut egui::Ui, st: &mut RulerPaintState) {
    let ruler = st.rect;
    let painter = ui.painter();
    painter.rect_filled(ruler, 0.0, theme().bg);
    let zoom = st.zoom;
    let scroll_px = st.scroll_px;
    let left = ruler.left();
    let width = ruler.width().max(10.0);
    let bar_ticks = TimeSignature::default().ticks_per_bar();
    let visible = (width / zoom).max(1.0) as u64;
    let first = ((st.scroll_px / zoom).floor() as u64).max(0);
    let mut tt = first;
    let end = tt.saturating_add(visible);
    while tt <= end {
        let x = left - scroll_px + (tt as f32) * zoom;
        if x >= ruler.left() && x <= ruler.right() {
            painter.line_segment(
                [pos2(x, ruler.top()), pos2(x, ruler.bottom())],
                Stroke::new(1.0, theme().strip_border),
            );
            painter.text(
                pos2(x + 2.0, ruler.top() + 2.0),
                Align2::LEFT_TOP,
                format!("{}", tt / bar_ticks + 1),
                FontId::proportional(10.0),
                theme().text_dim,
            );
        }
        tt = tt.saturating_add(bar_ticks);
    }
    for m in &st.snap.arrangement.markers {
        let x = left - scroll_px + (m.tick as f32) * zoom;
        if x < ruler.left() - 24.0 || x > ruler.right() + 24.0 {
            continue;
        }
        let c = egui::Color32::from_rgb(m.color[0], m.color[1], m.color[2]);
        painter.line_segment(
            [pos2(x, ruler.top()), pos2(x, ruler.bottom())],
            Stroke::new(1.5, c),
        );
        painter.text(
            pos2(x + 3.0, ruler.top() + 2.0),
            egui::Align2::LEFT_TOP,
            &m.name,
            egui::FontId::proportional(9.0),
            c,
        );
        painter.text(
            pos2(x + 3.0, ruler.bottom() - 14.0),
            Align2::LEFT_TOP,
            m.name.clone(),
            FontId::proportional(9.0),
            c,
        );
    }
    let lr = st.snap.arrangement.loop_region;
    let (l0, l1) = match st.loop_drag {
        Some((s, e)) => (s, e),
        None => {
            if lr.enabled && !lr.is_empty() {
                (lr.start_tick, lr.end_tick)
            } else {
                (0u64, 0u64)
            }
        }
    };
    if st.loop_drag.is_some() || lr.enabled {
        if l1 > l0 {
            let x0 = left - scroll_px + (l0 as f32) * zoom;
            let x1 = left - scroll_px + (l1 as f32) * zoom;
            painter.rect_filled(
                egui::Rect::from_min_max(pos2(x0, ruler.top()), pos2(x1, ruler.bottom())),
                0.0,
                Color32::from_rgba_unmultiplied(
                    theme().selection.r(),
                    theme().selection.g(),
                    theme().selection.b(),
                    24,
                ),
            );
            painter.line_segment(
                [pos2(x0, ruler.top()), pos2(x0, ruler.bottom())],
                Stroke::new(1.0, theme().selection),
            );
            painter.line_segment(
                [pos2(x1, ruler.top()), pos2(x1, ruler.bottom())],
                Stroke::new(1.0, theme().selection),
            );
        }
    }
    let px = left - scroll_px + (st.play_tick as f32) * zoom;
    painter.line_segment(
        [pos2(px, ruler.top()), pos2(px, ruler.bottom())],
        Stroke::new(1.5, theme().clip_playing),
    );
    painter.add(egui::Shape::circle_filled(
        pos2(px, ruler.top() + 5.0),
        3.5,
        theme().clip_playing,
    ));
    // cursor de edición (línea del cursor)
    let cx = left - scroll_px + (st.cursor_tick as f32) * zoom;
    painter.line_segment(
        [pos2(cx, ruler.top()), pos2(cx, ruler.bottom())],
        Stroke::new(2.0, theme().accent),
    );
}

// ── pinturas del canvas ─────────────────────────────────────────────────────

fn paint_track_bg(
    painter: &egui::Painter,
    snap: &ArrangerSnap,
    layout: &TrackLayout,
    rect: Rect,
    _zoom: f32,
) {
    for i in 0..snap.tracks.len() {
        let top = rect.top() + layout.tops.get(i).copied().unwrap_or(0.0);
        let h = layout.heights.get(i).copied().unwrap_or(60.0);
        let row = egui::Rect::from_min_max(pos2(rect.left(), top), pos2(rect.right(), top + h));
        let track_col = Color32::from_rgb(
            snap.tracks[i].color[0],
            snap.tracks[i].color[1],
            snap.tracks[i].color[2],
        );
        // Pista tintada por color asignado (diferenciación clara vs clip launch)
        let base = if i % 2 == 0 { theme().surface_0 } else { theme().bg };
        painter.rect_filled(row, 0.0, base);
        painter.rect_filled(row, 0.0, track_col.gamma_multiply(0.10));
        painter.rect_filled(
            egui::Rect::from_min_max(row.left_top(), egui::pos2(row.left() + 3.0, row.bottom())),
            0.0,
            track_col.gamma_multiply(0.75),
        );
        painter.line_segment(
            [
                pos2(row.left(), row.bottom()),
                pos2(row.right(), row.bottom()),
            ],
            Stroke::new(1.0, track_col.gamma_multiply(0.18)),
        );
    }
}

fn interact_warp_markers(
    ui: &mut egui::Ui,
    shared: &SessionShared,
    snap: &ArrangerSnap,
    layout: &TrackLayout,
    rect: Rect,
    zoom: f32,
) {
    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("arr_warp_delete_armed"), false));
    let Some(sel_id) = snap.arrangement.view.selected_clip else {
        return;
    };
    let Some(c) = snap.arrangement.clip(sel_id).cloned() else {
        return;
    };
    let Some(track_idx) = snap.tracks.iter().position(|tr| tr.id == c.track_id) else {
        return;
    };
    let top = rect.top() + layout.tops.get(track_idx).copied().unwrap_or(0.0);
    let h = main_track_h(snap, &snap.tracks[track_idx]);
    let x0 = rect.left() + (c.start_tick as f32) * zoom;
    let w = (c.length_tick as f32 * zoom).max(2.0);
    let r = egui::Rect::from_min_max(pos2(x0, top + 3.0), pos2(x0 + w, top + h - 3.0));
    let pointer = ui
        .ctx()
        .pointer_interact_pos()
        .or_else(|| ui.ctx().pointer_hover_pos());
    let down = ui.input(|i| i.pointer.primary_down());
    let pressed = ui.input(|i| i.pointer.primary_pressed());
    let released = ui.input(|i| i.pointer.primary_released());
    let dbl = ui.input(|i| {
        i.pointer
            .button_double_clicked(egui::PointerButton::Primary)
    });
    let alt = ui.input(|i| i.modifiers.alt);
    let shift = ui.input(|i| i.modifiers.shift);
    let drag_id = egui::Id::new(("warp_drag", sel_id));
    let sel_id_key = egui::Id::new(("warp_sel", sel_id));
    let mode_id = egui::Id::new(("warp_drag_mode", sel_id));
    let mut active: Option<usize> = ui.ctx().data(|d| d.get_temp(drag_id));
    let mut selected: Option<usize> = ui.ctx().data(|d| d.get_temp(sel_id_key));
    let mut drag_mode: String = ui
        .ctx()
        .data(|d| d.get_temp::<String>(mode_id))
        .unwrap_or_else(|| "local".into());

    // Double-click en clip vacío: añadir marker (snap de ticks por grid del view)
    if dbl {
        if let Some(pos) = pointer {
            if r.contains(pos) {
                let near = c
                    .warp_markers
                    .iter()
                    .enumerate()
                    .find(|(_, wm)| {
                        let x = r.left() + (wm.local_tick as f32 * zoom);
                        (pos.x - x).abs() <= 6.0
                    })
                    .map(|(i, _)| i);
                if near.is_none() {
                    let lt = (((pos.x - r.left()) / zoom).max(0.0) as u64).min(c.length_tick);
                    let lt = snap.arrangement.snap_tick(lt);
                    let id = c.id;
                    shared
                        .history_push_req
                        .store(true, std::sync::atomic::Ordering::Relaxed);
                    shared.edit(move |st| {
                        if let Some(cc) = st.arrangement.clips.iter_mut().find(|x| x.id == id) {
                            cc.warp_markers
                                .push(lanzadera_core::arrangement::WarpMarker {
                                    source_tick: lt,
                                    local_tick: lt,
                                });
                            cc.warp_markers.sort_by_key(|m| m.local_tick);
                        }
                    });
                }
            }
        }
    }

    if pressed {
        if let Some(pos) = pointer {
            let mut hit: Option<(usize, String)> = None;
            for (i, wm) in c.warp_markers.iter().enumerate() {
                let xl = r.left() + (wm.local_tick as f32 * zoom);
                let xs = r.left() + (wm.source_tick as f32 * zoom);
                let hit_src =
                    (pos.x - xs).abs() <= 6.0 && pos.y >= r.center().y && pos.y <= r.bottom();
                let hit_loc =
                    (pos.x - xl).abs() <= 6.0 && pos.y >= r.top() && pos.y <= r.center().y;
                if hit_src {
                    hit = Some((i, "source".into()));
                    break;
                }
                if hit_loc || ((pos.x - xl).abs() <= 6.0 && pos.y >= r.top() && pos.y <= r.bottom())
                {
                    hit = Some((i, "local".into()));
                    break;
                }
            }
            if let Some((i, mode)) = hit {
                active = Some(i);
                selected = Some(i);
                drag_mode = mode.clone();
                ui.ctx().data_mut(|d| {
                    d.insert_temp(drag_id, i);
                    d.insert_temp(sel_id_key, i);
                    d.insert_temp(mode_id, mode);
                });
                shared
                    .history_push_req
                    .store(true, std::sync::atomic::Ordering::Relaxed);
            } else if r.contains(pos) {
                ui.ctx().data_mut(|d| {
                    d.remove::<usize>(sel_id_key);
                    d.remove::<String>(mode_id);
                });
                selected = None;
            }
        }
    }

    // Delete selected marker
    if let Some(i) = selected {
        ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("arr_warp_delete_armed"), true));
        let del = ui.input(|inp| {
            inp.key_pressed(egui::Key::Delete) || inp.key_pressed(egui::Key::Backspace)
        });
        if del {
            let id = c.id;
            shared
                .history_push_req
                .store(true, std::sync::atomic::Ordering::Relaxed);
            shared.edit(move |st| {
                if let Some(cc) = st.arrangement.clips.iter_mut().find(|x| x.id == id) {
                    if i < cc.warp_markers.len() {
                        cc.warp_markers.remove(i);
                    }
                }
            });
            ui.ctx().data_mut(|d| d.remove::<usize>(sel_id_key));
            return;
        }
    }

    if let Some(i) = active {
        if down {
            if let Some(pos) = pointer {
                let mut t = (((pos.x - r.left()) / zoom).max(0.0) as u64).min(c.length_tick);
                if !alt {
                    t = snap.arrangement.snap_tick(t);
                }
                let id = c.id;
                let mode = drag_mode.clone();
                shared.edit(move |st| {
                    if let Some(cc) = st.arrangement.clips.iter_mut().find(|x| x.id == id) {
                        if let Some(m) = cc.warp_markers.get_mut(i) {
                            if mode == "source" || shift {
                                m.source_tick = t;
                            } else if alt {
                                let delta = t as i64 - m.local_tick as i64;
                                m.local_tick = t;
                                m.source_tick = (m.source_tick as i64 + delta).max(0) as u64;
                            } else {
                                m.local_tick = t;
                            }
                        }
                        cc.warp_markers.sort_by_key(|m| m.local_tick);
                    }
                });
            }
        }
        if released {
            ui.ctx().data_mut(|d| {
                d.remove::<usize>(drag_id);
                d.remove::<String>(mode_id);
            });
        }
    }
}

fn paint_clips(
    painter: &egui::Painter,
    shared: &SessionShared,
    snap: &ArrangerSnap,
    layout: &TrackLayout,
    rect: Rect,
    zoom: f32,
) {
    for c in &snap.arrangement.clips {
        if let Some(i) = snap.tracks.iter().position(|tr| tr.id == c.track_id) {
            let top = rect.top() + layout.tops.get(i).copied().unwrap_or(0.0);
            let h = main_track_h(snap, &snap.tracks[i]);
            let x0 = rect.left() + (c.start_tick as f32) * zoom;
            let w = (c.length_tick as f32 * zoom).max(2.0);
            // Take lanes (stack visual)
            let mut take_y = top + 3.0;
            let mut take_h = h - 6.0;
            if c.take.is_some() {
                let mut group: Vec<u64> = snap
                    .arrangement
                    .clips
                    .iter()
                    .filter(|x| {
                        x.track_id == c.track_id && x.start_tick == c.start_tick && x.take.is_some()
                    })
                    .map(|x| x.id)
                    .collect();
                group.sort();
                if group.len() > 1 {
                    let lane_h = ((h - 6.0) / group.len() as f32).max(10.0);
                    if let Some(pos) = group.iter().position(|id| *id == c.id) {
                        take_y = top + 3.0 + pos as f32 * lane_h;
                        take_h = lane_h - 2.0;
                    }
                }
            }
            let r = egui::Rect::from_min_max(pos2(x0, take_y), pos2(x0 + w, take_y + take_h));
            // Color de pista (coherencia visual con cabecera)
            let track_col = Color32::from_rgb(
                snap.tracks[i].color[0],
                snap.tracks[i].color[1],
                snap.tracks[i].color[2],
            );
            let col = if c.color == [70, 70, 70] {
                track_col
            } else {
                Color32::from_rgb(c.color[0], c.color[1], c.color[2])
            };
            painter.rect_filled(
                r,
                2.0,
                col.gamma_multiply(if c.muted { 0.18 } else { 0.35 }),
            );
            painter.rect_stroke(
                r,
                2.0,
                Stroke::new(1.0, col.gamma_multiply(if c.muted { 0.35 } else { 0.85 })),
            );

            // Take lane header/color
            if let Some(tn) = c.take {
                let hue = ((tn as u32 * 37) % 120) as i16 - 60;
                let tc = Color32::from_rgb(
                    (col.r() as i16 + hue).clamp(40, 255) as u8,
                    (col.g() as i16 - hue / 2).clamp(40, 255) as u8,
                    col.b(),
                );
                painter.rect_filled(r, 2.0, tc.gamma_multiply(if c.muted { 0.12 } else { 0.28 }));
                let label = format!("T{}", tn);
                painter.text(
                    pos2(r.left() + 4.0, r.top() + 2.0),
                    egui::Align2::LEFT_TOP,
                    label,
                    egui::FontId::proportional(9.0),
                    if c.muted {
                        Color32::from_rgba_unmultiplied(
                            theme().text_primary.r(),
                            theme().text_primary.g(),
                            theme().text_primary.b(),
                            120,
                        )
                    } else {
                        theme().text_primary
                    },
                );
            }

            // Fades (asas en esquinas superiores)
            if c.fade_in.length_tick > 0 {
                let fx = r.left() + (c.fade_in.length_tick as f32 * zoom).min(r.width());
                painter.line_segment(
                    [
                        pos2(r.left(), r.top() + 1.0),
                        pos2(fx.min(r.right()), r.bottom() - 1.0),
                    ],
                    Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 120)),
                );
                painter.circle_filled(
                    pos2(r.left() + 4.0, r.top() + 4.0),
                    3.0,
                    Color32::from_rgba_unmultiplied(255, 255, 255, 160),
                );
            }
            if c.fade_out.length_tick > 0 {
                let fx = r.right() - (c.fade_out.length_tick as f32 * zoom).min(r.width());
                painter.line_segment(
                    [
                        pos2(fx.max(r.left()), r.bottom() - 1.0),
                        pos2(r.right(), r.top() + 1.0),
                    ],
                    Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 120)),
                );
                painter.circle_filled(
                    pos2(r.right() - 4.0, r.top() + 4.0),
                    3.0,
                    Color32::from_rgba_unmultiplied(255, 255, 255, 160),
                );
            }
            // Warp markers (visuales): local (amarillo) + source (cian)
            if !c.warp_markers.is_empty() {
                let sel_warp: Option<usize> = painter
                    .ctx()
                    .data(|d| d.get_temp(egui::Id::new(("warp_sel", c.id))));
                let mode: Option<String> = painter
                    .ctx()
                    .data(|d| d.get_temp(egui::Id::new(("warp_drag_mode", c.id))));
                for (i, wm) in c.warp_markers.iter().enumerate() {
                    let xl = r.left() + (wm.local_tick as f32 * zoom);
                    let xs = r.left() + (wm.source_tick as f32 * zoom);
                    let selected = sel_warp == Some(i);
                    let col_l = if selected {
                        Color32::from_rgb(255, 245, 140)
                    } else {
                        Color32::from_rgba_unmultiplied(255, 210, 90, 180)
                    };
                    let col_s = if selected {
                        Color32::from_rgb(120, 235, 255)
                    } else {
                        Color32::from_rgba_unmultiplied(90, 200, 230, 170)
                    };
                    if xs >= r.left() - 200.0
                        && xs <= r.right() + 200.0
                        && xl >= r.left()
                        && xl <= r.right()
                    {
                        painter.line_segment(
                            [
                                pos2(xs.clamp(r.left(), r.right()), r.bottom() - 5.0),
                                pos2(xl, r.top() + 5.0),
                            ],
                            Stroke::new(0.8, Color32::from_rgba_unmultiplied(180, 220, 255, 70)),
                        );
                    }
                    if xs >= r.left() && xs <= r.right() {
                        painter.line_segment(
                            [pos2(xs, r.top() + 10.0), pos2(xs, r.bottom() - 1.0)],
                            Stroke::new(
                                if selected && mode.as_deref() == Some("source") {
                                    2.0
                                } else {
                                    1.0
                                },
                                col_s,
                            ),
                        );
                        let d = if selected { 4.0 } else { 3.0 };
                        let y = r.bottom() - 5.0;
                        painter.add(egui::Shape::convex_polygon(
                            vec![
                                pos2(xs, y - d),
                                pos2(xs + d, y),
                                pos2(xs, y + d),
                                pos2(xs - d, y),
                            ],
                            col_s,
                            Stroke::NONE,
                        ));
                    }
                    if xl >= r.left() && xl <= r.right() {
                        painter.line_segment(
                            [pos2(xl, r.top() + 1.0), pos2(xl, r.bottom() - 10.0)],
                            Stroke::new(
                                if selected && mode.as_deref() != Some("source") {
                                    2.0
                                } else {
                                    1.0
                                },
                                col_l,
                            ),
                        );
                        let d = if selected { 4.0 } else { 3.0 };
                        let y = r.top() + 5.0;
                        painter.add(egui::Shape::convex_polygon(
                            vec![
                                pos2(xl, y - d),
                                pos2(xl + d, y),
                                pos2(xl, y + d),
                                pos2(xl - d, y),
                            ],
                            col_l,
                            Stroke::NONE,
                        ));
                        painter.text(
                            pos2(xl + 4.0, r.top() + 2.0),
                            egui::Align2::LEFT_TOP,
                            format!("{}", i + 1),
                            egui::FontId::proportional(9.0),
                            col_l,
                        );
                        if selected {
                            painter.text(
                                pos2(xl + 4.0, r.top() + 12.0),
                                egui::Align2::LEFT_TOP,
                                format!("L{} S{}", wm.local_tick, wm.source_tick),
                                egui::FontId::proportional(8.0),
                                Color32::from_rgba_unmultiplied(220, 235, 255, 210),
                            );
                        }
                    }
                }
            }
            // Repeticiones de loop (línea punteada) / loop_count
            let loop_len = c.loop_length_tick.max(c.length_tick).max(1);
            if c.loop_count > 0 {
                let mut rep = 1u32;
                while rep <= c.loop_count {
                    let x = r.left() + (loop_len as f32 * rep as f32 * zoom);
                    if x >= r.right() {
                        break;
                    }
                    let mut y = r.top();
                    while y < r.bottom() {
                        let y2 = (y + 3.0).min(r.bottom());
                        painter.line_segment(
                            [pos2(x, y), pos2(x, y2)],
                            Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 90)),
                        );
                        y += 6.0;
                    }
                    rep += 1;
                }
            } else if c.loop_length_tick > 0 && c.loop_length_tick < c.length_tick {
                let mut x = r.left() + (c.loop_length_tick as f32 * zoom);
                while x < r.right() - 2.0 {
                    let mut y = r.top();
                    while y < r.bottom() {
                        let y2 = (y + 3.0).min(r.bottom());
                        painter.line_segment(
                            [pos2(x, y), pos2(x, y2)],
                            Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 70)),
                        );
                        y += 6.0;
                    }
                    x += c.loop_length_tick as f32 * zoom;
                }
            }
            // Loop handle visual
            painter.rect_filled(
                egui::Rect::from_min_size(
                    pos2(r.right() - 7.0, r.top() + 1.0),
                    egui::vec2(6.0, 6.0),
                ),
                1.0,
                Color32::from_rgba_unmultiplied(255, 255, 255, 70),
            );

            // Contenido: notas MIDI o forma de onda real para audio.
            let inner = r.shrink2(egui::vec2(2.0, 12.0));
            let src = snap.arrangement.source(c.source_id);
            match src.map(|s| &s.kind) {
                Some(lanzadera_core::ClipSourceKind::Midi { notes, .. }) => {
                    // Envolvente tipo clip launch + notas
                    let lt = c.length_tick.max(1) as u32;
                    let pk = crate::waveform::overview_from_notes(
                        notes,
                        lt,
                        inner.width().max(32.0) as usize,
                    );
                    let style = crate::waveform::WaveStyle {
                        bg: Color32::TRANSPARENT,
                        wave: col.gamma_multiply(if c.muted { 0.35 } else { 0.9 }),
                        center: col.gamma_multiply(0.25),
                        head: Color32::WHITE,
                    };
                    crate::waveform::paint(painter, inner, &pk, None, &style);
                    let nmin = notes.iter().map(|n| n.note as i32).min().unwrap_or(60);
                    let nmax = notes
                        .iter()
                        .map(|n| n.note as i32)
                        .max()
                        .unwrap_or(72)
                        .max(nmin + 1);
                    for n in notes {
                        let nx = r.left()
                            + (((n.tick_start as u64).saturating_sub(c.content_offset_tick))
                                as f32
                                * zoom);
                        let nw = (n.tick_dur as f32 * zoom).max(1.0);
                        let ny = egui::remap_clamp(
                            n.note as f32,
                            nmax as f32..=nmin as f32,
                            inner.top()..=inner.bottom() - 2.0,
                        );
                        let nr = egui::Rect::from_min_size(
                            pos2(nx.max(r.left() + 1.0), ny),
                            egui::vec2(nw.min(r.right() - nx - 1.0), 2.5),
                        );
                        if nr.right() > r.left() && nr.left() < r.right() {
                            painter.rect_filled(
                                nr,
                                0.5,
                                col.gamma_multiply(if c.muted { 0.35 } else { 0.95 }),
                            );
                        }
                    }
                }
                Some(lanzadera_core::ClipSourceKind::Audio { .. }) => {
                    if let Some(sd) = shared.arrange_samples.load(c.source_id) {
                        let peaks = if sd.peaks.is_empty() {
                            crate::waveform::overview_from_samples(
                                &sd.data,
                                sd.channels.max(1) as usize,
                                512,
                            )
                        } else {
                            sd.peaks.clone()
                        };
                        let style = crate::waveform::WaveStyle {
                            bg: Color32::TRANSPARENT,
                            wave: col.gamma_multiply(if c.muted { 0.35 } else { 0.9 }),
                            center: col.gamma_multiply(0.25),
                            head: Color32::WHITE,
                        };
                        crate::waveform::paint(painter, inner, &peaks, None, &style);
                    } else {
                        // Sin datos aún: silueta neutra
                        let mid = inner.center().y;
                        painter.line_segment(
                            [pos2(inner.left(), mid), pos2(inner.right(), mid)],
                            Stroke::new(1.0, col.gamma_multiply(0.35)),
                        );
                    }
                }
                _ => {}
            }

            // Nombre
            let name = if c.name.is_empty() {
                "(clip)".to_string()
            } else {
                c.name.clone()
            };
            painter.text(
                r.left_top() + egui::vec2(4.0, 2.0),
                Align2::LEFT_TOP,
                name,
                FontId::proportional(10.0),
                if c.muted { theme().text_dim } else { theme().text_bright },
            );

            if c.loop_start_tick > 0 || c.loop_count > 0 {
                let lx = rect.left() + (c.loop_start_tick as f32) * zoom;
                let lw = (c.loop_length_tick as f32 * zoom).max(2.0);
                painter.line_segment(
                    [pos2(lx, r.top() + 3.0), pos2(lx + lw, r.top() + 3.0)],
                    Stroke::new(2.0, theme().state_trigger),
                );
            }
        }
    }
}

fn paint_automation(
    painter: &egui::Painter,
    snap: &ArrangerSnap,
    layout: &TrackLayout,
    rect: Rect,
    zoom: f32,
    auto_tracks: &std::collections::HashSet<u64>,
) {
    let lane_color = |i: usize| -> egui::Color32 {
        match i % 4 {
            0 => theme().accent_gold,
            1 => theme().accent,
            2 => theme().clip_playing,
            _ => theme().text_dim,
        }
    };
    // Track automation sub-lanes (debajo de la fila principal)
    for (ti, tr) in snap.tracks.iter().enumerate() {
        if !auto_tracks.contains(&tr.id) || tr.folded {
            continue;
        }
        let top = rect.top() + layout.tops.get(ti).copied().unwrap_or(0.0);
        let main_h = main_track_h(snap, tr);
        let mut y = top + main_h;
        let mut lane_i = 0usize;
        for lane in tr.automation.iter() {
            if !lane.visible {
                continue;
            }
            let row = egui::Rect::from_min_max(
                egui::pos2(rect.left(), y),
                egui::pos2(rect.right(), y + AUTO_LANE_H),
            );
            let color = lane_color(lane_i).gamma_multiply(0.9);
            painter.rect_filled(
                row,
                0.0,
                Color32::from_rgba_unmultiplied(
                    theme().surface_0.r(),
                    theme().surface_0.g(),
                    theme().surface_0.b(),
                    235,
                ),
            );
            painter.line_segment(
                [row.left_top(), row.right_top()],
                Stroke::new(1.0, theme().strip_border.gamma_multiply(0.6)),
            );
            painter.text(
                pos2(row.left() + 4.0, row.top() + 2.0),
                Align2::LEFT_TOP,
                lane.target.label(),
                FontId::proportional(9.0),
                color,
            );
            painter.text(
                pos2(row.left() + 64.0, row.top() + 2.0),
                Align2::LEFT_TOP,
                format!("{:?}", lane.mode),
                FontId::proportional(8.0),
                theme().text_dim,
            );
            let mid_y = row.center().y;
            painter.line_segment(
                [pos2(row.left(), mid_y), pos2(row.right(), mid_y)],
                Stroke::new(1.0, theme().strip_border.gamma_multiply(0.25)),
            );
            let mut pts = lane.points.clone();
            pts.sort_by_key(|p| p.tick);
            let plot = |p: &lanzadera_core::arrangement::AutomationPoint| -> egui::Pos2 {
                let x = rect.left() + p.tick as f32 * zoom;
                let yy = row.bottom() - 4.0 - p.value.clamp(0.0, 1.0) * (AUTO_LANE_H - 10.0);
                egui::pos2(x, yy)
            };
            if pts.len() >= 2 {
                for w in pts.windows(2) {
                    painter.line_segment([plot(&w[0]), plot(&w[1])], Stroke::new(1.5, color));
                }
            }
            for pt in &pts {
                painter.circle_filled(plot(pt), 3.0, color);
            }
            y += AUTO_LANE_H;
            lane_i += 1;
        }
        painter.line_segment(
            [pos2(rect.left(), y), pos2(rect.right(), y)],
            Stroke::new(1.0, theme().strip_border.gamma_multiply(0.6)),
        );
    }

    // Clip automation (local al clip, dibujada dentro del clip en la fila principal)
    for c in &snap.arrangement.clips {
        let Some((ti, _)) = snap
            .tracks
            .iter()
            .enumerate()
            .find(|(_, t)| t.id == c.track_id)
        else {
            continue;
        };
        let top = rect.top() + layout.tops.get(ti).copied().unwrap_or(0.0);
        let h = main_track_h(snap, &snap.tracks[ti]);
        let row = egui::Rect::from_min_max(
            egui::pos2(rect.left(), top + 2.0),
            egui::pos2(rect.right(), top + h - 2.0),
        );
        let Some(src) = snap.arrangement.source(c.source_id) else {
            continue;
        };
        let lanes: Vec<_> = src
            .automation
            .iter()
            .filter(|l| l.mode != lanzadera_core::AutomationMode::Off && !l.points.is_empty())
            .collect();
        for (li, lane) in lanes.iter().enumerate() {
            let color = lane_color(li + 2);
            let mut pts = lane.points.clone();
            pts.sort_by_key(|p| p.tick);
            let to_global = |local: u64| -> f32 {
                let g = (local as i64 - c.content_offset_tick as i64 + c.start_tick as i64).max(0)
                    as f32;
                rect.left() + g * zoom
            };
            let x_start = rect.left() + c.start_tick as f32 * zoom;
            let x_end = rect.left() + (c.start_tick + c.length_tick) as f32 * zoom;
            let plot = |p: &lanzadera_core::arrangement::AutomationPoint| -> Option<egui::Pos2> {
                let x = to_global(p.tick);
                if x < x_start || x > x_end {
                    return None;
                }
                let yy = row.bottom() - p.value.clamp(0.0, 1.0) * row.height();
                Some(egui::pos2(x, yy))
            };
            if pts.len() >= 2 {
                for w in pts.windows(2) {
                    let a = &w[0];
                    let b = &w[1];
                    let x0 = to_global(a.tick).clamp(x_start, x_end);
                    let x1 = to_global(b.tick).clamp(x_start, x_end);
                    let y0 = row.bottom() - a.value.clamp(0.0, 1.0) * row.height();
                    let y1 = row.bottom() - b.value.clamp(0.0, 1.0) * row.height();
                    painter.line_segment(
                        [egui::pos2(x0, y0), egui::pos2(x1, y1)],
                        Stroke::new(1.2, color),
                    );
                }
            }
            for pt in &pts {
                if let Some(p) = plot(pt) {
                    painter.circle_filled(p, 2.0, color);
                }
            }
        }
    }
}

fn paint_loop_region(
    painter: &egui::Painter,
    snap: &ArrangerSnap,
    rect: Rect,
    play_tick: u64,
    zoom: f32,
) {
    let _ = play_tick;
    let lr = snap.arrangement.loop_region;
    if lr.enabled && !lr.is_empty() {
        let x0 = rect.left() + (lr.start_tick as f32) * zoom;
        let x1 = rect.left() + (lr.end_tick as f32) * zoom;
        painter.rect_filled(
            egui::Rect::from_min_max(pos2(x0, rect.top()), pos2(x1, rect.bottom())),
            0.0,
            Color32::from_rgba_unmultiplied(theme().selection.r(), theme().selection.g(), theme().selection.b(), 20),
        );
        painter.line_segment(
            [pos2(x0, rect.top()), pos2(x0, rect.bottom())],
            Stroke::new(1.0, theme().selection),
        );
        painter.line_segment(
            [pos2(x1, rect.top()), pos2(x1, rect.bottom())],
            Stroke::new(1.0, theme().selection),
        );
    }
}

fn paint_playhead(
    painter: &egui::Painter,
    snap: &ArrangerSnap,
    rect: Rect,
    play_tick: u64,
    zoom: f32,
) {
    let _ = snap;
    let px = rect.left() + (play_tick as f32) * zoom;
    painter.line_segment(
        [pos2(px, rect.top()), pos2(px, rect.bottom())],
        Stroke::new(1.5, theme().clip_playing),
    );
    painter.add(egui::Shape::circle_filled(
        pos2(px, rect.top() + 5.0),
        3.5,
        theme().clip_playing,
    ));
}

fn paint_cursor(painter: &egui::Painter, snap: &ArrangerSnap, rect: Rect, zoom: f32) {
    let ct = snap.arrangement.view.cursor_tick;
    let x = rect.left() + (ct as f32) * zoom;
    painter.line_segment(
        [pos2(x, rect.top()), pos2(x, rect.bottom())],
        Stroke::new(2.0, theme().accent),
    );
}

fn paint_drag_preview(
    ui: &egui::Ui,
    painter: &egui::Painter,
    snap: &ArrangerSnap,
    layout: &TrackLayout,
    rect: Rect,
    view: &mut SessionView,
    zoom: f32,
) {
    let Some(d) = view.arranger_drag.as_ref() else {
        return;
    };
    if d.kind != ArrangerDragKind::Move {
        return;
    }
    let Some(drop) = ui.ctx().pointer_interact_pos() else {
        return;
    };
    let (delta, track_delta, _new_start) = drag_info(snap, layout, d, drop, zoom, rect.top());
    for (cid, orig_start, orig_track_id) in d.items.clone() {
        let Some(c) = snap.arrangement.clip(cid).cloned() else {
            continue;
        };
        let idx = snap
            .tracks
            .iter()
            .position(|t| t.id == orig_track_id)
            .unwrap_or(d.start_track);
        let nidx = (idx as i64 + track_delta).max(0) as usize;
        let nstart = (orig_start as i64 + delta).max(0) as u64;
        let top = rect.top() + layout.tops.get(nidx).copied().unwrap_or(0.0);
        let h = layout.heights.get(nidx).copied().unwrap_or(60.0);
        let x0 = rect.left() + (nstart as f32) * zoom;
        let w = (c.length_tick as f32 * zoom).max(2.0);
        let r = egui::Rect::from_min_max(pos2(x0, top + 3.0), pos2(x0 + w, top + h - 3.0));
        painter.rect_filled(r, 2.0, theme().accent.gamma_multiply(0.45));
        painter.rect_stroke(r, 2.0, Stroke::new(1.5, theme().accent));
    }
}

fn paint_band(painter: &egui::Painter, view: &SessionView) {
    if let Some((b0, b1)) = view.arr_band {
        let (r0, r1) = band_min_max(b0, b1);
        let r = egui::Rect::from_min_max(pos2(r0.x, r0.y), pos2(r1.x, r1.y));
        painter.rect_filled(
            r,
            0.0,
            Color32::from_rgba_unmultiplied(theme().selection.r(), theme().selection.g(), theme().selection.b(), 18),
        );
        painter.rect_stroke(r, 1.0, Stroke::new(1.0, theme().selection));
    }
}

fn band_min_max(a: egui::Pos2, b: egui::Pos2) -> (egui::Pos2, egui::Pos2) {
    (a.min(b), a.max(b))
}

fn drag_info(
    snap: &ArrangerSnap,
    layout: &TrackLayout,
    d: &ArrangerDrag,
    drop: egui::Pos2,
    zoom: f32,
    content_top: f32,
) -> (i64, i64, u64) {
    let raw_dx = ((drop.x - d.start_pos.x) / zoom) as i64;
    let new_start = snap
        .arrangement
        .snap_tick((d.orig_start as i64 + raw_dx).max(0) as u64);
    let delta = new_start as i64 - d.orig_start as i64;
    let idx = row_index_for(layout, drop.y - content_top).unwrap_or(d.start_track);
    let track_delta = (idx as i64) - (d.start_track as i64);
    (delta, track_delta, new_start)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipZone {
    Body,
    EdgeLeft,
    EdgeRight,
    LoopHandle,
    FadeIn,
    FadeOut,
}

fn hit_test_clip(
    snap: &ArrangerSnap,
    layout: &TrackLayout,
    rect: Rect,
    track_index: usize,
    pos: egui::Pos2,
    zoom: f32,
) -> Option<(u64, ClipZone)> {
    const EDGE: f32 = 6.0;
    const HANDLE: f32 = 8.0;
    let mut best: Option<(u64, ClipZone)> = None;
    for c in &snap.arrangement.clips {
        if c.track_id != snap.tracks.get(track_index).map(|t| t.id).unwrap_or(0) {
            continue;
        }
        let top = rect.top() + layout.tops.get(track_index).copied().unwrap_or(0.0);
        let main_h = snap
            .tracks
            .get(track_index)
            .map(|t| main_track_h(snap, t))
            .unwrap_or(60.0);
        let x0 = rect.left() + (c.start_tick as f32) * zoom;
        let x1 = x0 + (c.length_tick as f32 * zoom).max(2.0);
        let mut take_y = top + 3.0;
        let mut take_h = main_h - 6.0;
        if c.take.is_some() {
            let mut group: Vec<u64> = snap
                .arrangement
                .clips
                .iter()
                .filter(|x| {
                    x.track_id == c.track_id && x.start_tick == c.start_tick && x.take.is_some()
                })
                .map(|x| x.id)
                .collect();
            group.sort();
            if group.len() > 1 {
                let lane_h = ((main_h - 6.0) / group.len() as f32).max(10.0);
                if let Some(posi) = group.iter().position(|id| *id == c.id) {
                    take_y = top + 3.0 + posi as f32 * lane_h;
                    take_h = lane_h - 2.0;
                }
            }
        }
        let r = egui::Rect::from_min_max(pos2(x0, take_y), pos2(x1, take_y + take_h));
        if !r.expand(2.0).contains(pos) {
            continue;
        }
        // Loop handle: esquina superior derecha
        let loop_r =
            egui::Rect::from_center_size(pos2(x1 - 4.0, r.top() + 4.0), egui::vec2(HANDLE, HANDLE));
        if loop_r.contains(pos) {
            best = Some((c.id, ClipZone::LoopHandle));
            continue;
        }
        // Fade handles: esquinas superiores
        let fade_in_r = egui::Rect::from_center_size(
            pos2(r.left() + 5.0, r.top() + 5.0),
            egui::vec2(HANDLE, HANDLE),
        );
        let fade_out_r = egui::Rect::from_center_size(
            pos2(r.right() - 5.0, r.top() + 5.0),
            egui::vec2(HANDLE, HANDLE),
        );
        if fade_in_r.contains(pos) && c.fade_in.length_tick > 0
            || (fade_in_r.contains(pos) && pos.y <= r.top() + 10.0 && pos.x <= r.left() + 14.0)
        {
            best = Some((c.id, ClipZone::FadeIn));
            continue;
        }
        if fade_out_r.contains(pos) && c.fade_out.length_tick > 0
            || (fade_out_r.contains(pos) && pos.y <= r.top() + 10.0 && pos.x >= r.right() - 14.0)
        {
            best = Some((c.id, ClipZone::FadeOut));
            continue;
        }
        if !r.contains(pos) {
            continue;
        }
        let zone = if pos.x <= r.left() + EDGE {
            ClipZone::EdgeLeft
        } else if pos.x >= r.right() - EDGE {
            ClipZone::EdgeRight
        } else {
            ClipZone::Body
        };
        best = Some((c.id, zone));
    }
    best
}

fn hit_track_border(
    snap: &ArrangerSnap,
    layout: &TrackLayout,
    rect: Rect,
    pos: egui::Pos2,
) -> Option<usize> {
    for (i, top) in layout.tops.iter().enumerate() {
        let h = layout.heights.get(i).copied().unwrap_or(60.0);
        let y = rect.top() + *top + h;
        if (pos.y - y).abs() <= 3.0 && pos.x >= rect.left() && pos.x <= rect.right() {
            // no ofrecer resize para pistas plegadas con sublanes no visibles? permitir
            let _ = snap;
            return Some(i);
        }
    }
    None
}

fn track_auto_lane_index(track: &Track) -> Option<usize> {
    if let Some(i) = track.automation.iter().position(|l| {
        l.visible
            && l.mode != lanzadera_core::AutomationMode::Off
            && l.target == lanzadera_core::AutomationTarget::Volume
    }) {
        return Some(i);
    }
    track
        .automation
        .iter()
        .position(|l| l.visible && l.mode != lanzadera_core::AutomationMode::Off)
}

fn track_auto_lane_at_y(
    snap: &ArrangerSnap,
    layout: &TrackLayout,
    rect: Rect,
    track_index: usize,
    pos: egui::Pos2,
    auto_tracks: &std::collections::HashSet<u64>,
) -> Option<usize> {
    let tr = snap.tracks.get(track_index)?;
    if !auto_tracks.contains(&tr.id) || tr.folded {
        return None;
    }
    let top = rect.top() + layout.tops.get(track_index).copied().unwrap_or(0.0);
    let main_h = main_track_h(snap, tr);
    let mut y = top + main_h;
    for (li, lane) in tr.automation.iter().enumerate() {
        if !lane.visible {
            continue;
        }
        let row = egui::Rect::from_min_max(
            egui::pos2(rect.left(), y),
            egui::pos2(rect.right(), y + AUTO_LANE_H),
        );
        if pos.y >= row.top() && pos.y < row.bottom() {
            return Some(li);
        }
        y += AUTO_LANE_H;
    }
    None
}

fn track_auto_lane_rect(
    snap: &ArrangerSnap,
    layout: &TrackLayout,
    rect: Rect,
    track_index: usize,
    lane_index: usize,
    auto_tracks: &std::collections::HashSet<u64>,
) -> Option<egui::Rect> {
    let tr = snap.tracks.get(track_index)?;
    if !auto_tracks.contains(&tr.id) || tr.folded {
        return None;
    }
    let top = rect.top() + layout.tops.get(track_index).copied().unwrap_or(0.0);
    let main_h = main_track_h(snap, tr);
    let mut y = top + main_h;
    for (li, lane) in tr.automation.iter().enumerate() {
        if !lane.visible {
            continue;
        }
        let row = egui::Rect::from_min_max(
            egui::pos2(rect.left(), y),
            egui::pos2(rect.right(), y + AUTO_LANE_H),
        );
        if li == lane_index {
            return Some(row);
        }
        y += AUTO_LANE_H;
    }
    None
}

fn hit_track_auto_point(
    snap: &ArrangerSnap,
    layout: &TrackLayout,
    rect: Rect,
    track_index: usize,
    pos: egui::Pos2,
    zoom: f32,
    auto_tracks: &std::collections::HashSet<u64>,
) -> Option<(usize, u64)> {
    let tr = snap.tracks.get(track_index)?;
    let lane_idx = track_auto_lane_at_y(snap, layout, rect, track_index, pos, auto_tracks)?;
    let lane = tr.automation.get(lane_idx)?;
    let row = track_auto_lane_rect(snap, layout, rect, track_index, lane_idx, auto_tracks)?;
    let mut best: Option<(usize, u64, f32)> = None;
    for p in &lane.points {
        let x = rect.left() + p.tick as f32 * zoom;
        let y = row.bottom() - 4.0 - p.value.clamp(0.0, 1.0) * (AUTO_LANE_H - 10.0);
        let dx = (pos.x - x).abs();
        let dy = (pos.y - y).abs();
        if dx <= 7.0 && dy <= 7.0 {
            let d = dx * dx + dy * dy;
            if best.map(|b| d < b.2).unwrap_or(true) {
                best = Some((lane_idx, p.tick, d));
            }
        }
    }
    best.map(|(li, t, _)| (li, t))
}

fn track_auto_value_at(
    snap: &ArrangerSnap,
    layout: &TrackLayout,
    rect: Rect,
    track_index: usize,
    lane_index: usize,
    pos: egui::Pos2,
    auto_tracks: &std::collections::HashSet<u64>,
) -> f32 {
    if let Some(row) =
        track_auto_lane_rect(snap, layout, rect, track_index, lane_index, auto_tracks)
    {
        let h = (AUTO_LANE_H - 10.0).max(1.0);
        let y = pos.y.clamp(row.top() + 4.0, row.bottom() - 4.0);
        return (1.0 - ((y - (row.top() + 4.0)) / h)).clamp(0.0, 1.0);
    }
    0.5
}

fn interact_canvas(
    ui: &mut egui::Ui,
    shared: &SessionShared,
    view: &mut SessionView,
    snap: &ArrangerSnap,
    layout: &TrackLayout,
    rect: Rect,
    resp: &egui::Response,
    zoom: f32,
) {
    let tool = snap.arrangement.view.tool;
    let pointer_pos = ui.ctx().pointer_interact_pos();
    let pointer = pointer_pos.unwrap_or(rect.center());
    let content_top = rect.top();
    let idx_at = |y: f32| row_index_for(layout, y - content_top).unwrap_or(0);

    // ── arrastre sobre clip: mover / resize / rubber-band ──
    if resp.drag_started() {
        let press = ui
            .ctx()
            .input(|i| i.pointer.press_origin())
            .unwrap_or(pointer);
        let idx0 = row_index_for(layout, press.y - content_top).unwrap_or(0);
        let hit = hit_test_clip(snap, layout, rect, idx0, press, zoom);
        let tool_ptr = tool == ArrangerTool::Pointer;
        let pencil = tool == ArrangerTool::Pencil;
        let auto_mode = snap
            .tracks
            .get(idx0)
            .map(|t| view.arr_auto_tracks.contains(&t.id))
            .unwrap_or(false);
        let auto_hit = if tool_ptr && hit.is_none() && auto_mode {
            hit_track_auto_point(snap, layout, rect, idx0, press, zoom, &view.arr_auto_tracks)
        } else {
            None
        };
        let border = hit_track_border(snap, layout, rect, press);

        if tool_ptr {
            if let Some(border_idx) = border {
                let mut d = ArrangerDrag::new(
                    0,
                    border_idx,
                    0,
                    0,
                    snap.tracks.get(border_idx).map(|t| t.id).unwrap_or(0),
                    0,
                );
                d.kind = ArrangerDragKind::TrackBorder;
                d.start_pos = press;
                view.arranger_drag = Some(d);
            } else if let Some((cid, zone)) = hit {
                let Some(c) = snap.arrangement.clip(cid).cloned() else {
                    return;
                };
                let start_track = row_index_for(layout, press.y - content_top).unwrap_or(0);
                let mut drag = ArrangerDrag::new(
                    cid,
                    start_track,
                    c.start_tick,
                    c.length_tick,
                    c.track_id,
                    c.content_offset_tick,
                );
                drag.start_pos = press;
                drag.orig_fade_in = c.fade_in.length_tick;
                drag.orig_fade_out = c.fade_out.length_tick;
                drag.orig_loop_count = c.loop_count;
                let alt = ui.input(|i| i.modifiers.alt);
                drag.kind = match zone {
                    ClipZone::Body => ArrangerDragKind::Move,
                    ClipZone::EdgeLeft => {
                        if alt {
                            ArrangerDragKind::SlipLeft
                        } else {
                            ArrangerDragKind::ResizeLeft
                        }
                    }
                    ClipZone::EdgeRight => {
                        if alt {
                            ArrangerDragKind::SlipRight
                        } else {
                            ArrangerDragKind::ResizeRight
                        }
                    }
                    ClipZone::FadeIn => ArrangerDragKind::FadeIn,
                    ClipZone::FadeOut => ArrangerDragKind::FadeOut,
                    ClipZone::LoopHandle => ArrangerDragKind::LoopHandle,
                };
                if drag.kind == ArrangerDragKind::Move
                    && view.arranger_selected.len() > 1
                    && view.arranger_selected.contains(&cid)
                {
                    let mut items = Vec::new();
                    for sel in &view.arranger_selected {
                        if let Some(cc) = snap.arrangement.clip(*sel) {
                            items.push((*sel, cc.start_tick, cc.track_id));
                        }
                    }
                    drag.items = items;
                }
                view.arranger_drag = Some(drag);
            } else if let Some((lane_index, orig_tick)) = auto_hit {
                if let Some(tr) = snap.tracks.get(idx0) {
                    view.arr_auto_drag = Some(ArrangerAutoDrag {
                        track_id: tr.id,
                        lane_index,
                        orig_tick,
                    });
                }
            } else {
                view.arr_band = Some((press, press));
                let mut d = ArrangerDrag::new(0, 0, 0, 0, 0, 0);
                d.kind = ArrangerDragKind::RubberBand;
                d.start_pos = press;
                view.arranger_drag = Some(d);
            }
        } else if tool == ArrangerTool::TimeSelect {
            view.arr_band = Some((press, press));
            let mut d = ArrangerDrag::new(0, 0, 0, 0, 0, 0);
            d.kind = ArrangerDragKind::TimeSelect;
            d.start_pos = press;
            view.arranger_drag = Some(d);
        } else if pencil {
            let tick = ((press.x - rect.left()) / zoom).max(0.0) as u64;
            let tid = snap.tracks.get(idx0).map(|t| t.id).unwrap_or(0);
            let id = create_midi_clip(shared, tid, tick, TICKS_PER_BAR);
            let Some(c) = snap.arrangement.clip(id).cloned() else {
                return;
            };
            let start_track = idx0;
            let mut drag = ArrangerDrag::new(
                id,
                start_track,
                c.start_tick,
                c.length_tick,
                c.track_id,
                c.content_offset_tick,
            );
            drag.kind = ArrangerDragKind::ResizeRight;
            drag.start_pos = press;
            view.arranger_drag = Some(drag);
        } else if tool == ArrangerTool::Eraser {
            // inicio de arrastre multi-borrado
            let mut d = ArrangerDrag::new(0, idx0, 0, 0, 0, 0);
            d.kind = ArrangerDragKind::Move; // marcador: usamos band para borrar? mejor usar kind dedicado? no existe
            d.start_pos = press;
            // usaremos arr_band como estado de borrado? no. manejamos en drag/click.
            view.arr_auto_drag = None;
            // borrar inmediatamente si cae sobre clip
            if let Some((cid, _)) = hit {
                apply_edit(shared, ArrangeEdit::RemoveClip { id: cid });
            }
            view.arranger_drag = None;
        }
    }

    if resp.dragged() {
        if let Some(ad) = view.arr_auto_drag.clone() {
            let ti = idx_at(pointer.y);
            let _ = ti;
            let tick = snap
                .arrangement
                .snap_tick(((pointer.x - rect.left()) / zoom).max(0.0) as u64);
            // usa la fila de la pista del lane (no la del puntero) para que el valor sea estable
            let track_index = snap
                .tracks
                .iter()
                .position(|t| t.id == ad.track_id)
                .unwrap_or(idx_at(pointer.y));
            let value = track_auto_value_at(
                snap,
                layout,
                rect,
                track_index,
                ad.lane_index,
                pointer,
                &view.arr_auto_tracks,
            );
            let tid = ad.track_id;
            let li = ad.lane_index;
            let anchor = ad.orig_tick;
            shared.edit(move |st| {
                if let Some(track) = st.tracks.iter_mut().find(|t| t.id == tid) {
                    if let Some(lane) = track.automation.get_mut(li) {
                        if let Some((idx, _)) = lane
                            .points
                            .iter()
                            .enumerate()
                            .min_by_key(|(_, p)| (p.tick as i64 - anchor as i64).abs())
                        {
                            lane.points[idx].tick = tick;
                            lane.points[idx].value = value;
                            lane.points.sort_by_key(|p| p.tick);
                        }
                    }
                }
            });
            if let Some(ad) = view.arr_auto_drag.as_mut() {
                ad.orig_tick = tick;
            }
        } else if tool == ArrangerTool::Eraser {
            let ti = idx_at(pointer.y);
            if let Some((cid, _)) = hit_test_clip(snap, layout, rect, ti, pointer, zoom) {
                apply_edit(shared, ArrangeEdit::RemoveClip { id: cid });
            }
        } else if let Some(dk) = view.arranger_drag.as_ref().map(|d| d.kind) {
            if dk == ArrangerDragKind::RubberBand || dk == ArrangerDragKind::TimeSelect {
                if let Some(mut band) = view.arr_band {
                    band.1 = pointer;
                    view.arr_band = Some(band);
                }
            }
        }
    }

    if resp.drag_stopped() {
        if view.arr_auto_drag.take().is_some() {
            view.arr_cursor_preview = None;
        } else if let Some(d) = view.arranger_drag.take() {
            let drop = pointer;
            let raw_dx = ((drop.x - d.start_pos.x) / zoom) as i64;
            match d.kind {
                ArrangerDragKind::RubberBand => {
                    if let Some((b0, b1)) = view.arr_band.take() {
                        let (r0, r1) = band_min_max(b0, b1);
                        let y0 = r0.y;
                        let y1 = r1.y;
                        let idx = row_index_for(layout, y0).unwrap_or(0);
                        let tid = snap.tracks.get(idx).map(|t| t.id).unwrap_or(0);
                        let x0 = rect.left() + ((r0.x - rect.left()) / zoom).max(0.0) as f32;
                        let x1 = rect.left() + ((r1.x - rect.left()) / zoom).max(0.0) as f32;
                        let mut new_sel = Vec::new();
                        for c in &snap.arrangement.clips {
                            if c.track_id != tid {
                                continue;
                            }
                            let top = rect.top() + layout.tops.get(idx).copied().unwrap_or(0.0);
                            let h = main_track_h(snap, &snap.tracks[idx]);
                            let cx0 = rect.left() + (c.start_tick as f32) * zoom;
                            let cx1 = cx0 + (c.length_tick as f32 * zoom).max(2.0);
                            if cx1 >= x0 && cx0 <= x1 && top + h >= y0 && top <= y1 {
                                new_sel.push(c.id);
                            }
                        }
                        set_selection(shared, view, new_sel);
                    }
                }
                ArrangerDragKind::TimeSelect => {
                    if let Some((b0, b1)) = view.arr_band.take() {
                        let t0 = snap
                            .arrangement
                            .snap_tick((((b0.x.min(b1.x)) - rect.left()) / zoom).max(0.0) as u64);
                        let t1 = snap
                            .arrangement
                            .snap_tick((((b0.x.max(b1.x)) - rect.left()) / zoom).max(0.0) as u64);
                        if t1 > t0 {
                            shared.edit(|st| {
                                st.arrangement.loop_region.start_tick = t0;
                                st.arrangement.loop_region.end_tick = t1;
                                st.arrangement.loop_region.enabled = true;
                            });
                        }
                    }
                }
                ArrangerDragKind::Move => {
                    let (delta, track_delta, _nstart) =
                        drag_info(snap, layout, &d, drop, zoom, rect.top());
                    let do_copy = ui.ctx().input(|i| i.modifiers.command);
                    let mut created: Vec<u64> = Vec::new();
                    shared.edit(|st| {
                        for (cid, orig_start, orig_track_id) in d.items.clone() {
                            let nidx = st
                                .tracks
                                .iter()
                                .position(|t| t.id == orig_track_id)
                                .unwrap_or(d.start_track);
                            let nidx = (nidx as i64 + track_delta).max(0) as usize;
                            let ntrack_id =
                                st.tracks.get(nidx).map(|t| t.id).unwrap_or(orig_track_id);
                            let nstart = (orig_start as i64 + delta).max(0) as u64;
                            if let Some(c) = st.arrangement.clip(cid).cloned() {
                                if do_copy {
                                    if let Some(nid) = duplicate_at(st, &c, nstart, ntrack_id) {
                                        created.push(nid);
                                    }
                                } else {
                                    st.arrangement.move_clip(cid, ntrack_id, nstart);
                                }
                            }
                        }
                    });
                    if !created.is_empty() {
                        view.arranger_selected = created;
                    }
                }
                ArrangerDragKind::ResizeRight => {
                    let new_len = snap
                        .arrangement
                        .snap_tick((d.orig_len as i64 + raw_dx).max(1) as u64);
                    apply_edit(
                        shared,
                        ArrangeEdit::ResizeClip {
                            id: d.clip_id,
                            start_tick: d.orig_start,
                            length_tick: new_len,
                        },
                    );
                }
                ArrangerDragKind::ResizeLeft => {
                    let new_start = snap
                        .arrangement
                        .snap_tick(((d.orig_start as i64 + raw_dx).max(0)) as u64);
                    let new_len = d
                        .orig_start
                        .saturating_add(d.orig_len)
                        .saturating_sub(new_start)
                        .max(1);
                    apply_edit(
                        shared,
                        ArrangeEdit::ResizeClip {
                            id: d.clip_id,
                            start_tick: new_start,
                            length_tick: new_len,
                        },
                    );
                    apply_edit(
                        shared,
                        ArrangeEdit::SetClipContentOffset {
                            id: d.clip_id,
                            content_offset_tick: (d.orig_content_offset as i64
                                + (new_start as i64 - d.orig_start as i64))
                                .max(0) as u64,
                        },
                    );
                }
                ArrangerDragKind::SlipLeft | ArrangerDragKind::SlipRight => {
                    // Alt+edge = slip: mueve contenido sin cambiar inicio/longitud
                    let delta = ((drop.x - d.start_pos.x) / zoom) as i64;
                    let new_off = (d.orig_content_offset as i64 + delta).max(0) as u64;
                    apply_edit(
                        shared,
                        ArrangeEdit::SetClipContentOffset {
                            id: d.clip_id,
                            content_offset_tick: new_off,
                        },
                    );
                }
                ArrangerDragKind::FadeIn => {
                    let new_fade =
                        (d.orig_fade_in as i64 + raw_dx).clamp(0, d.orig_len as i64) as u64;
                    apply_edit(
                        shared,
                        ArrangeEdit::SetClipFadeIn {
                            id: d.clip_id,
                            length_tick: new_fade,
                        },
                    );
                }
                ArrangerDragKind::FadeOut => {
                    let new_fade =
                        (d.orig_fade_out as i64 - raw_dx).clamp(0, d.orig_len as i64) as u64;
                    apply_edit(
                        shared,
                        ArrangeEdit::SetClipFadeOut {
                            id: d.clip_id,
                            length_tick: new_fade,
                        },
                    );
                }
                ArrangerDragKind::LoopHandle => {
                    // Extender/repetir: ajusta loop_count según delta horizontal
                    let loop_len = d.orig_len.max(1) as i64;
                    let extra = ((drop.x - d.start_pos.x) / zoom) as i64;
                    let total = (loop_len + extra).max(loop_len);
                    let count = ((total as f64 / loop_len as f64).round() as i64 - 1).max(0) as u32;
                    let cid = d.clip_id;
                    shared.edit(move |st| {
                        if let Some(c) = st.arrangement.clip_mut(cid) {
                            c.loop_count = count;
                        }
                    });
                }
                ArrangerDragKind::TrackBorder => {
                    let dy = drop.y - d.start_pos.y;
                    let _idx = d.start_track;
                    let base = snap.arrangement.view.track_height.max(24.0);
                    let new_h = (base + dy).clamp(24.0, 220.0);
                    set_view(shared, move |v| v.track_height = new_h);
                }
            }
            view.arr_cursor_preview = None;
        }
    }

    if resp.clicked() {
        let t = ((pointer.x - rect.left()) / zoom).max(0.0) as u64;
        let tick = snap.arrangement.snap_tick(t);
        let ti = idx_at(pointer.y);
        let tid = snap.tracks.get(ti).map(|tr| tr.id).unwrap_or(0);
        let hit = hit_test_clip(snap, layout, rect, ti, pointer, zoom);
        match tool {
            ArrangerTool::Pointer => {
                if let Some((cid, _edge)) = hit {
                    set_selection(shared, view, vec![cid]);
                } else {
                    set_selection(shared, view, vec![]);
                    // Modo A activo en pista: clic en vacío añade punto de automatización.
                    if let Some(tr) = snap.tracks.get(ti) {
                        if view.arr_auto_tracks.contains(&tr.id) {
                            let near = hit_track_auto_point(
                                snap,
                                layout,
                                rect,
                                ti,
                                pointer,
                                zoom,
                                &view.arr_auto_tracks,
                            );
                            if near.is_none() {
                                let lane_idx_hit = track_auto_lane_at_y(
                                    snap,
                                    layout,
                                    rect,
                                    ti,
                                    pointer,
                                    &view.arr_auto_tracks,
                                );
                                let tid = tr.id;
                                let tick_pt = snap
                                    .arrangement
                                    .snap_tick(((pointer.x - rect.left()) / zoom).max(0.0) as u64);
                                shared.edit(move |st| {
                                    if let Some(track) = st.tracks.iter_mut().find(|t| t.id == tid)
                                    {
                                        let lane_idx = if let Some(i) = lane_idx_hit {
                                            i
                                        } else if let Some(i) =
                                            track.automation.iter().position(|l| {
                                                l.visible
                                                    && l.mode != lanzadera_core::AutomationMode::Off
                                                    && l.target
                                                        == lanzadera_core::AutomationTarget::Volume
                                            })
                                        {
                                            i
                                        } else if let Some(i) =
                                            track.automation.iter().position(|l| {
                                                l.visible
                                                    && l.mode != lanzadera_core::AutomationMode::Off
                                            })
                                        {
                                            i
                                        } else if let Some(i) =
                                            track.automation.iter().position(|l| {
                                                l.target == lanzadera_core::AutomationTarget::Volume
                                            })
                                        {
                                            track.automation[i].visible = true;
                                            if track.automation[i].mode
                                                == lanzadera_core::AutomationMode::Off
                                            {
                                                track.automation[i].mode =
                                                    lanzadera_core::AutomationMode::Read;
                                            }
                                            i
                                        } else {
                                            let mut lane = lanzadera_core::AutomationLane::new(
                                                lanzadera_core::AutomationTarget::Volume,
                                            );
                                            lane.mode = lanzadera_core::AutomationMode::Read;
                                            track.automation.push(lane);
                                            track.automation.len() - 1
                                        };
                                        let value = if let Some(li) = lane_idx_hit {
                                            // valor según sub-lane
                                            // se recalcula fuera: aquí usamos 0.5 por defecto si no hay rect; lo ajustamos abajo
                                            let _ = li;
                                            0.5
                                        } else {
                                            0.5
                                        };
                                        if let Some(lane) = track.automation.get_mut(lane_idx) {
                                            lane.visible = true;
                                            lane.points.retain(|p| p.tick != tick_pt);
                                            lane.points.push(
                                                lanzadera_core::arrangement::AutomationPoint {
                                                    tick: tick_pt,
                                                    value,
                                                    curve:
                                                        lanzadera_core::arrangement::Curve::Linear,
                                                },
                                            );
                                            lane.points.sort_by_key(|p| p.tick);
                                        }
                                    }
                                });
                                // Ajustar valor Y con coordenada real de la sub-lane (segunda pasada simple)
                                if let Some(li) = lane_idx_hit {
                                    let value = track_auto_value_at(
                                        snap,
                                        layout,
                                        rect,
                                        ti,
                                        li,
                                        pointer,
                                        &view.arr_auto_tracks,
                                    );
                                    shared.edit(move |st| {
                                        if let Some(track) =
                                            st.tracks.iter_mut().find(|t| t.id == tid)
                                        {
                                            if let Some(lane) = track.automation.get_mut(li) {
                                                if let Some(p) = lane
                                                    .points
                                                    .iter_mut()
                                                    .find(|p| p.tick == tick_pt)
                                                {
                                                    p.value = value;
                                                }
                                            }
                                        }
                                    });
                                } else {
                                    // click en fila principal (no sub-lane): mapear contra fila principal
                                    let top =
                                        rect.top() + layout.tops.get(ti).copied().unwrap_or(0.0);
                                    let h = main_track_h(snap, &snap.tracks[ti]).max(1.0);
                                    let value = (1.0 - ((pointer.y.clamp(top, top + h) - top) / h))
                                        .clamp(0.0, 1.0);
                                    shared.edit(move |st| {
                                        if let Some(track) =
                                            st.tracks.iter_mut().find(|t| t.id == tid)
                                        {
                                            let lane_idx =
                                                track_auto_lane_index(track).unwrap_or(0);
                                            if let Some(lane) = track.automation.get_mut(lane_idx) {
                                                if let Some(p) = lane
                                                    .points
                                                    .iter_mut()
                                                    .find(|p| p.tick == tick_pt)
                                                {
                                                    p.value = value;
                                                }
                                            }
                                        }
                                    });
                                }
                            }
                        }
                    }
                }
            }
            ArrangerTool::Pencil => {
                if hit.is_none() {
                    let id = create_midi_clip(shared, tid, tick, TICKS_PER_BAR);
                    view.arranger_selected = vec![id];
                }
            }
            ArrangerTool::Blade => {
                if let Some((cid, _edge)) = hit {
                    apply_edit(
                        shared,
                        ArrangeEdit::SplitClip {
                            id: cid,
                            at_tick: tick,
                        },
                    );
                }
            }
            ArrangerTool::Eraser => {
                if let Some((cid, _edge)) = hit {
                    apply_edit(shared, ArrangeEdit::RemoveClip { id: cid });
                }
            }
            ArrangerTool::Mute => {
                if let Some((cid, _edge)) = hit {
                    if let Some(c) = snap.arrangement.clip(cid) {
                        apply_edit(
                            shared,
                            ArrangeEdit::SetClipMuted {
                                id: cid,
                                muted: !c.muted,
                            },
                        );
                    }
                }
            }
            ArrangerTool::TimeSelect => { /* selección por arrastre; click solo mueve cursor */ }
        }
        set_cursor(shared, tick);
    }

    if resp.double_clicked() {
        let ti = idx_at(pointer.y);
        if let Some((cid, _edge)) = hit_test_clip(snap, layout, rect, ti, pointer, zoom) {
            set_selection(shared, view, vec![cid]);
            shared.edit(|st| {
                st.arrangement.view.dock_open = true;
                st.arrangement.view.dock_tab = DockTab::Editor;
            });
        } else if let Some(tr) = snap.tracks.get(ti) {
            // Doble clic en área vacía (modo A / automatización): crear punto de volumen.
            if view.arr_auto_tracks.contains(&tr.id) {
                let top = rect.top() + layout.tops.get(ti).copied().unwrap_or(0.0);
                let h = layout.heights.get(ti).copied().unwrap_or(60.0);
                let y = pointer.y.clamp(top, top + h);
                let value = (1.0 - ((y - top) / h.max(1.0))).clamp(0.0, 1.0);
                let tick = snap
                    .arrangement
                    .snap_tick(((pointer.x - rect.left()) / zoom).max(0.0) as u64);
                let tid = tr.id;
                shared.edit(move |st| {
                    if let Some(track) = st.tracks.iter_mut().find(|t| t.id == tid) {
                        if !track
                            .automation
                            .iter()
                            .any(|l| l.target == lanzadera_core::AutomationTarget::Volume)
                        {
                            let mut lane = lanzadera_core::AutomationLane::new(
                                lanzadera_core::AutomationTarget::Volume,
                            );
                            lane.mode = lanzadera_core::AutomationMode::Read;
                            track.automation.push(lane);
                        }
                        if let Some(lane) = track
                            .automation
                            .iter_mut()
                            .find(|l| l.target == lanzadera_core::AutomationTarget::Volume)
                        {
                            lane.visible = true;
                            lane.points.retain(|p| p.tick != tick);
                            lane.points
                                .push(lanzadera_core::arrangement::AutomationPoint {
                                    tick,
                                    value,
                                    curve: lanzadera_core::arrangement::Curve::Linear,
                                });
                            lane.points.sort_by_key(|p| p.tick);
                        }
                    }
                });
            }
        }
    }

    // Cursores por herramienta/zona (Lote 4)
    if resp.hovered() || resp.dragged() {
        let hover = ui.ctx().pointer_hover_pos().unwrap_or(pointer);
        let ti = idx_at(hover.y);
        let border = hit_track_border(snap, layout, rect, hover);
        let hit = hit_test_clip(snap, layout, rect, ti, hover, zoom);
        let dragging = view.arranger_drag.as_ref().map(|d| d.kind);
        let cursor = if dragging == Some(ArrangerDragKind::Move) {
            egui::CursorIcon::Grabbing
        } else if matches!(
            dragging,
            Some(
                ArrangerDragKind::ResizeLeft
                    | ArrangerDragKind::ResizeRight
                    | ArrangerDragKind::SlipLeft
                    | ArrangerDragKind::SlipRight
            )
        ) {
            egui::CursorIcon::ResizeHorizontal
        } else if matches!(dragging, Some(ArrangerDragKind::TrackBorder)) {
            egui::CursorIcon::ResizeVertical
        } else {
            match tool {
                ArrangerTool::Eraser => egui::CursorIcon::NotAllowed,
                ArrangerTool::Pencil => egui::CursorIcon::Crosshair,
                ArrangerTool::Blade => egui::CursorIcon::Crosshair,
                ArrangerTool::Mute => egui::CursorIcon::PointingHand,
                ArrangerTool::TimeSelect => egui::CursorIcon::Text,
                ArrangerTool::Pointer => {
                    if border.is_some() {
                        egui::CursorIcon::ResizeVertical
                    } else {
                        match hit.map(|(_, z)| z) {
                            Some(ClipZone::EdgeLeft) | Some(ClipZone::EdgeRight) => {
                                egui::CursorIcon::ResizeHorizontal
                            }
                            Some(ClipZone::FadeIn) | Some(ClipZone::FadeOut) => {
                                egui::CursorIcon::ResizeColumn
                            }
                            Some(ClipZone::LoopHandle) => egui::CursorIcon::Alias,
                            Some(ClipZone::Body) => egui::CursorIcon::Grab,
                            None => egui::CursorIcon::Default,
                        }
                    }
                }
            }
        };
        ui.ctx().set_cursor_icon(cursor);
    }

    // Capturar objetivo del menú en el click secundario (no re-hit-testear cada frame:
    // al mover el mouse dentro del menú el puntero ya no cae sobre el clip y el menú se colapsaba).
    if resp.secondary_clicked() {
        let hit = hit_test_clip(snap, layout, rect, idx_at(pointer.y), pointer, zoom);
        let ti = idx_at(pointer.y);
        let auto_mode = snap
            .tracks
            .get(ti)
            .map(|t| view.arr_auto_tracks.contains(&t.id))
            .unwrap_or(false);
        let auto_pt = if hit.is_none() && auto_mode {
            hit_track_auto_point(snap, layout, rect, ti, pointer, zoom, &view.arr_auto_tracks)
        } else {
            None
        };
        if let Some((lane_idx, pt_tick)) = auto_pt {
            if let Some(tr) = snap.tracks.get(ti) {
                let tid = tr.id;
                shared.edit(move |st| {
                    if let Some(track) = st.tracks.iter_mut().find(|t| t.id == tid) {
                        if let Some(lane) = track.automation.get_mut(lane_idx) {
                            lane.points.retain(|p| p.tick != pt_tick);
                        }
                    }
                });
            }
            // No abrir menú de clip cuando se borró un punto de automatización.
            view.arr_menu_clip = None;
            view.arr_menu_tick = snap
                .arrangement
                .snap_tick(((pointer.x - rect.left()) / zoom).max(0.0) as u64);
        } else {
            view.arr_menu_clip = hit.map(|(cid, _)| cid);
            view.arr_menu_tick = snap
                .arrangement
                .snap_tick(((pointer.x - rect.left()) / zoom).max(0.0) as u64);
            if let Some(cid) = view.arr_menu_clip {
                if !view.arranger_selected.contains(&cid) {
                    set_selection(shared, view, vec![cid]);
                }
            }
        }
    }
    let menu_cid = view.arr_menu_clip;
    let menu_tick = view.arr_menu_tick;
    let _ = resp.context_menu(|ui| {
        ui.set_min_width(220.0);
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        let Some(cid) = menu_cid else {
            return ();
        };
        let Some(c0) = snap.arrangement.clip(cid).cloned() else {
            return ();
        };

        let b = ui.button("Duplicar");
        if b.hovered() {
            ui.ctx().data_mut(|d| {
                d.insert_temp(
                    egui::Id::new("hover_hint"),
                    crate::view::HoverHint::simple("Duplicar clip".to_string()),
                )
            });
        }
        if b.clicked() {
            let mut created = Vec::new();
            shared.edit(|st| {
                if let Some(nid) =
                    duplicate_at(st, &c0, c0.start_tick + c0.length_tick.max(1), c0.track_id)
                {
                    created.push(nid);
                }
            });
            view.arranger_selected = created;
            ui.close_menu();
        }
        if ui.button("Dividir en cursor").clicked() {
            let at = snap
                .arrangement
                .view
                .cursor_tick
                .clamp(c0.start_tick, c0.start_tick + c0.length_tick);
            apply_edit(
                shared,
                ArrangeEdit::SplitClip {
                    id: cid,
                    at_tick: at,
                },
            );
            ui.close_menu();
        }
        if ui.button("Dividir aquí").clicked() {
            let at = menu_tick.clamp(
                c0.start_tick + 1,
                c0.start_tick + c0.length_tick.saturating_sub(1),
            );
            apply_edit(
                shared,
                ArrangeEdit::SplitClip {
                    id: cid,
                    at_tick: at,
                },
            );
            ui.close_menu();
        }
        let mute_label = if c0.muted { "Desmutear" } else { "Silenciar" };
        if ui.button(mute_label).clicked() {
            apply_edit(
                shared,
                ArrangeEdit::SetClipMuted {
                    id: cid,
                    muted: !c0.muted,
                },
            );
            ui.close_menu();
        }
        ui.separator();
        if ui.button("Copiar").clicked() {
            view.arranger_clipboard.clear();
            if let Some(src) = snap.arrangement.source(c0.source_id).cloned() {
                view.arranger_clipboard.push((c0.clone(), src));
            }
            ui.close_menu();
        }
        if ui.button("Pegar en cursor").clicked() {
            paste_clipboard(shared, view, snap.arrangement.view.cursor_tick);
            ui.close_menu();
        }
        ui.separator();
        let loop_on = c0.loop_count != 1;
        let loop_label = if loop_on {
            "Desactivar loop"
        } else {
            "Activar loop"
        };
        if ui.button(loop_label).clicked() {
            let new_count = if loop_on { 1 } else { 0 };
            shared.edit(|st| {
                if let Some(c) = st.arrangement.clip_mut(cid) {
                    c.loop_count = new_count;
                }
            });
            ui.close_menu();
        }
        if ui.button("Renombrar...").clicked() {
            // edición rápida: abrir inspector/editor
            set_selection(shared, view, vec![cid]);
            shared.edit(|st| {
                st.arrangement.view.dock_open = true;
                st.arrangement.view.dock_tab = DockTab::Inspector;
            });
            ui.close_menu();
        }
        ui.separator();
        if ui.button("Abrir editor (piano roll)").clicked() {
            set_selection(shared, view, vec![cid]);
            shared.edit(|st| {
                st.arrangement.view.dock_open = true;
                st.arrangement.view.dock_tab = DockTab::Editor;
            });
            ui.close_menu();
        }
        let del = ui.button(egui::RichText::new("Eliminar").color(theme().clip_rec));
        if del.clicked() {
            apply_edit(shared, ArrangeEdit::RemoveClip { id: cid });
            ui.close_menu();
        }
        ()
    });
}

fn interact_ruler(
    ui: &mut egui::Ui,
    shared: &SessionShared,
    view: &mut SessionView,
    snap: &ArrangerSnap,
    resp: &egui::Response,
    rect: Rect,
    zoom: f32,
) {
    let pointer = ui.ctx().pointer_interact_pos().unwrap_or(rect.center());
    let left = rect.left();
    let scroll_px = view.arr_h_scroll;
    let alt = ui.ctx().input(|i| i.modifiers.alt);
    if resp.drag_started() {
        let press = ui
            .ctx()
            .input(|i| i.pointer.press_origin())
            .unwrap_or(pointer);
        let t = ((press.x - left - scroll_px) / zoom).max(0.0) as u64;
        view.arr_loop_drag = Some((t, t));
    }
    if resp.dragged() {
        if let Some((mut s, _e)) = view.arr_loop_drag {
            let t = ((pointer.x - left - scroll_px) / zoom).max(0.0) as u64;
            s = s.min(t);
            let e = s.max(t);
            view.arr_loop_drag = Some((s, e));
        }
    }
    if resp.drag_stopped() {
        if let Some((s, e)) = view.arr_loop_drag.take() {
            if alt {
                shared.edit(|st| {
                    let lr = &mut st.arrangement.loop_region;
                    lr.enabled = true;
                    lr.start_tick = s;
                    lr.end_tick = e;
                });
            } else {
                locate(shared, s);
            }
        }
    }
    if resp.clicked() {
        let t = ((pointer.x - left - scroll_px) / zoom).max(0.0) as u64;
        locate(shared, snap.arrangement.snap_tick(t));
        if let Some(m) = snap
            .arrangement
            .markers
            .iter()
            .find(|m| ((m.tick as f32) - (scroll_px + (pointer.x - left)) / zoom).abs() < 6.0)
        {
            locate(shared, m.tick);
        }
    }
}

// ── shortcuts ───────────────────────────────────────────────────────────────


/// Ejecuta una acción de atajo de Arranger (llamado por el dispatch unificado).
pub(crate) fn run_shortcut(
    shared: &SessionShared,
    view: &mut crate::view::SessionView,
    ctx: &egui::Context,
    action: crate::view::keymap::Action,
) {
    use crate::view::keymap::Action;
    let snap = {
        let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
        ArrangerSnap { tracks: st.tracks.clone(), arrangement: st.arrangement.clone(), tempo: st.tempo, playing: st.playing }
    };
    match action {
        Action::ToolSelect => { shared.edit(|st| st.arrangement.view.tool = ArrangerTool::Pointer); view.msg = "Herramienta: Seleccionar".into(); }
        Action::ToolPencil => { shared.edit(|st| st.arrangement.view.tool = ArrangerTool::Pencil); view.msg = "Herramienta: Lápiz".into(); }
        Action::ToolBlade => { shared.edit(|st| st.arrangement.view.tool = ArrangerTool::Blade); view.msg = "Herramienta: Cuchilla".into(); }
        Action::ToolEraser => { shared.edit(|st| st.arrangement.view.tool = ArrangerTool::Eraser); view.msg = "Herramienta: Borrador".into(); }
        Action::ToolMute => { shared.edit(|st| st.arrangement.view.tool = ArrangerTool::Mute); view.msg = "Herramienta: Silencio".into(); }
        Action::ArrCopy => {
            let sel = selected_clips(&snap, view);
            view.arranger_clipboard.clear();
            for c in &sel {
                if let Some(src) = snap.arrangement.source(c.source_id).cloned() {
                    view.arranger_clipboard.push((c.clone(), src));
                }
            }
            if !sel.is_empty() { view.msg = "Clip(s) copiado(s)".into(); }
        }
        Action::ArrCut => {
            let sel = selected_clips(&snap, view);
            view.arranger_clipboard.clear();
            for c in &sel {
                if let Some(src) = snap.arrangement.source(c.source_id).cloned() {
                    view.arranger_clipboard.push((c.clone(), src));
                }
                apply_edit(shared, ArrangeEdit::RemoveClip { id: c.id });
            }
            if !sel.is_empty() { view.msg = "Clip(s) cortado(s)".into(); }
        }
        Action::ArrPaste => {
            if view.arranger_clipboard.is_empty() { return; }
            paste_clipboard(shared, view, snap.arrangement.view.cursor_tick);
            view.msg = "Clip(s) pegado(s)".into();
        }
        Action::ArrDuplicate => {
            duplicate_selection(shared, view, &snap);
        }
        Action::ArrDelete => {
            let sel = selected_clips(&snap, view);
            if !sel.is_empty() {
                for c in &sel { apply_edit(shared, ArrangeEdit::RemoveClip { id: c.id }); }
                set_selection(shared, view, vec![]);
                view.msg = "Clip(s) borrado(s)".into();
            }
        }
        Action::Nudge(delta) => {
            let mods = ctx.input(|i| i.modifiers);
            let step: i64 = if mods.shift || mods.ctrl || mods.command { TICKS_PER_BAR as i64 } else {
                let grid = snap.arrangement.view.grid.snap.ticks();
                if grid > 0 { grid as i64 } else { 1 }
            };
            let dt = delta as i64 * step;
            let sel = selected_clips(&snap, view);
            if !sel.is_empty() {
                for c in &sel {
                    let new_start = (c.start_tick as i64 + dt).max(0) as u64;
                    apply_edit(shared, ArrangeEdit::MoveClip { id: c.id, start_tick: new_start, track_id: c.track_id });
                }
            }
        }
        Action::LoopNudge(delta) => {
            let dt = delta as i64 * TICKS_PER_BAR as i64;
            shared.edit(|st| {
                let stt = (st.arrangement.loop_region.start_tick as i64 + dt).max(0) as u64;
                let end = (st.arrangement.loop_region.end_tick as i64 + dt).max(stt as i64 + 1) as u64;
                st.arrangement.loop_region.start_tick = stt;
                st.arrangement.loop_region.end_tick = end;
            });
        }
        Action::ArrangeVersionDelta(d) => {
            let (active, count) = {
                let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                (st.active_arrangement, st.arrangements.len().max(1))
            };
            let target = (active as i64 + d as i64).clamp(0, count as i64 - 1) as usize;
            switch_arrangement_ui(shared, view, target);
        }
        Action::ArrangeVersionSelect(n) => { switch_arrangement_ui(shared, view, n as usize); }
        Action::ArrangeVersionNew => { add_arrangement_ui(shared, view); }
        Action::ArrangeVersionDuplicate => {
            let active = shared.state.lock().unwrap_or_else(|e| e.into_inner()).active_arrangement;
            duplicate_arrangement_ui(shared, view, active);
        }
        _ => {}
    }
}
fn prev_marker(snap: &ArrangerSnap, before: u64) -> Option<&Marker> {
    snap.arrangement
        .markers
        .iter()
        .rev()
        .find(|m| m.tick <= before)
}
fn next_marker(snap: &ArrangerSnap, after: u64) -> Option<&Marker> {
    snap.arrangement.markers.iter().find(|m| m.tick >= after)
}

fn paste_clipboard(shared: &SessionShared, view: &mut SessionView, at_tick: u64) {
    if view.arranger_clipboard.is_empty() {
        return;
    }
    let min_start = view
        .arranger_clipboard
        .iter()
        .map(|(c, _)| c.start_tick)
        .min()
        .unwrap_or(0);
    let mut created = Vec::new();
    let items = view.arranger_clipboard.clone();
    shared.edit(|st| {
        for (clip, src) in items {
            let new_src_id = st.arrangement.alloc_id();
            let mut src = src;
            src.id = new_src_id;
            st.arrangement.sources.push(src);
            let new_id = st.arrangement.alloc_id();
            let mut c = clip;
            c.id = new_id;
            c.source_id = new_src_id;
            c.start_tick = at_tick + c.start_tick.saturating_sub(min_start);
            st.arrangement.add_clip(c);
            created.push(new_id);
        }
    });
    view.arranger_selected = created;
}

fn duplicate_selection(shared: &SessionShared, view: &mut SessionView, snap: &ArrangerSnap) {
    let sel = selected_clips(snap, view);
    if sel.is_empty() {
        return;
    }
    let min_start = sel.iter().map(|c| c.start_tick).min().unwrap_or(0);
    let max_end = sel
        .iter()
        .map(|c| c.start_tick.saturating_add(c.length_tick))
        .max()
        .unwrap_or(min_start);
    let shift = (max_end - min_start).max(1);
    let mut created = Vec::new();
    shared.edit(|st| {
        for c in sel {
            if let Some(nid) = duplicate_at(st, &c, c.start_tick + shift, c.track_id) {
                created.push(nid);
            }
        }
    });
    view.arranger_selected = created;
}

fn cycle_clip(shared: &SessionShared, view: &mut SessionView, snap: &ArrangerSnap) {
    let sel = selected_clips(snap, view);
    if sel.is_empty() {
        return;
    }
    let ids: Vec<u64> = snap.arrangement.clips.iter().map(|c| c.id).collect();
    let cur = view.arranger_selected.clone();
    let idx = ids
        .iter()
        .position(|id| cur.contains(id))
        .unwrap_or_else(|| {
            ids.iter()
                .position(|id| sel.iter().any(|c| c.id == *id))
                .unwrap_or(0)
        });
    let next = ids.get((idx + 1) % ids.len()).copied().unwrap_or(ids[0]);
    set_selection(shared, view, vec![next]);
}

fn apply_fit(
    ctx: &egui::Context,
    shared: &SessionShared,
    view: &mut SessionView,
    snap: &ArrangerSnap,
) {
    let total = content_end_tick(snap).max(1);
    let vw = (ctx.screen_rect().width() - TRACK_W - 8.0).max(200.0);
    let zoom = (vw / total as f32).clamp(0.002, 0.5);
    let old_zoom = snap.arrangement.view.zoom_x.max(0.002);
    let anchor = (view.arr_h_scroll + vw * 0.5) / old_zoom;
    let new_scroll = (anchor * zoom - vw * 0.5).max(0.0);
    view.arr_h_scroll = new_scroll;
    shared.edit(move |st| {
        st.arrangement.view.zoom_x = zoom;
        st.arrangement.view.scroll_tick = (new_scroll / zoom) as u64;
    });
}

// ── API pública usada desde otras vistas ─────────────────────────────────────

pub fn clip_source_kind<'a>(
    clip: &ArrangeClip,
    arrangement: &'a Arrangement,
) -> Option<&'a ClipSourceKind> {
    arrangement.source(clip.source_id).map(|s| &s.kind)
}

pub fn pass_scene_to_arranger(
    shared: &SessionShared,
    scene: usize,
    at_tick: u64,
    repeats: u32,
    length_ticks: Option<u64>,
) -> Vec<u64> {
    shared.pass_scene(scene, at_tick, repeats, length_ticks)
}

pub fn create_audio_clip(
    shared: &SessionShared,
    track_id: u64,
    at_tick: u64,
    path: String,
    length_tick: u64,
) {
    let source_id = shared.edit(|st| {
        let len = length_tick.max(1);
        let source_id = st.arrangement.alloc_id();
        st.arrangement.sources.push(ClipSource {
            id: source_id,
            kind: ClipSourceKind::Audio {
                path: path.clone(),
                sample_rate: 48000,
                channels: 2,
                frames: 0,
            },
            automation: vec![],
        });
        let id = st.arrangement.alloc_id();
        st.arrangement.add_clip(ArrangeClip {
            id,
            track_id,
            source_id,
            start_tick: at_tick,
            length_tick: len,
            content_offset_tick: 0,
            loop_start_tick: 0,
            loop_length_tick: len,
            loop_count: 0,
            name: std::path::Path::new(&path)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Audio")
                .to_string(),
            color: [180, 120, 200],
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
        source_id
    });
    shared.request_arrange_load(source_id, path);
}
