// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Arranger / timeline screen (M0 + M1).
//!
//! Layout Bitwig-style, no literal cloning: transport (top bar), ruler, tracks,
//! canvas, foldable bottom dock (editor/mixer/automation/inspector), status bar.
//! Musical time is integer ticks PPQ=480. Controller support is additive (M8).

use egui::{Color32, RichText, Sense, Stroke, Vec2};
use lanzadera_core::arrangement::TimeSignature;
use lanzadera_core::{
    ArrangeClip, Arrangement, ArrangerTool, ClipSource, ClipSourceKind, DockTab, Fade, Snap, Track,
    TrackKind, TrackSourceMode, TICKS_PER_BAR,
};
use lanzadera_core::edit::{apply_arrange_edit, ArrangeEdit};
use lanzadera_engine::shared::SessionShared;

use crate::theme::T;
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

const RULER_H: f32 = 28.0;
const STATUS_H: f32 = 22.0;
const TRACK_W: f32 = 196.0;
const HEADER_H: f32 = 18.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArrangerDragKind { Move, ResizeLeft, ResizeRight, RubberBand }

#[derive(Clone, Copy, Debug)]
pub struct ArrangerDrag {
    pub kind: ArrangerDragKind,
    pub clip_id: u64,
    pub start_pos: egui::Pos2,
    pub start_tick: u64,
    pub start_track: usize,
    pub orig_start: u64,
    pub orig_len: u64,
    pub orig_track_id: u64,
}

/// Render del modo Arranger. `view` es la sesión egui; el modelo vive en `SessionState.arrangement`.
pub fn render(ctx: &egui::Context, shared: &SessionShared, view: &mut SessionView, audio_on: bool) {
    // Snapshot suficiente para pintar sin mantener el lock durante el painting.
    let snap = {
        let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
        ArrangerSnap {
            tracks: st.tracks.clone(),
            arrangement: st.arrangement.clone(),
            tempo: st.tempo,
            playing: st.playing,
        }
    };

    let play_tick = shared
        .transport_ticks
        .load(std::sync::atomic::Ordering::Relaxed);

    render_ruler(ctx, shared, view, &snap, play_tick);
    render_dock(ctx, shared, view, &snap, audio_on);
    render_status(ctx, shared, view, &snap, play_tick);
    render_tracks(ctx, shared, view, &snap);
    render_canvas(ctx, shared, view, &snap, play_tick);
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

fn render_ruler(
    ctx: &egui::Context,
    shared: &SessionShared,
    view: &mut SessionView,
    snap: &ArrangerSnap,
    play_tick: u64,
) {
    egui::TopBottomPanel::top("arranger_ruler")
        .exact_height(RULER_H + HEADER_H + 4.0)
        .frame(
            egui::Frame::none()
                .fill(T.panel_raised)
                .inner_margin(egui::Margin::symmetric(6.0, 3.0)),
        )
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                // Herramientas
                for tool in [
                    ArrangerTool::Pointer,
                    ArrangerTool::Pencil,
                    ArrangerTool::Blade,
                    ArrangerTool::Eraser,
                    ArrangerTool::Mute,
                ] {
                    let active = snap.arrangement.view.tool == tool;
                    if ui.selectable_label(active, tool.label()).clicked() {
                        let t = tool;
                        set_view(shared, move |v| v.tool = t);
                    }
                }
                ui.separator();
                // Snap
                let mut snap_sel = snap.arrangement.view.grid.snap;
                egui::ComboBox::from_id_source("arranger_snap")
                    .selected_text(snap_sel.label())
                    .width(76.0)
                    .show_ui(ui, |ui| {
                        for s in [
                            Snap::Bar,
                            Snap::Beat,
                            Snap::Half,
                            Snap::Quarter,
                            Snap::Eighth,
                            Snap::Sixteenth,
                            Snap::ThirtySecond,
                            Snap::Triplet,
                            Snap::Off,
                        ] {
                            if ui.selectable_value(&mut snap_sel, s, s.label()).clicked() {
                                let s = snap_sel;
                                set_view(shared, move |v| v.grid.snap = s);
                            }
                        }
                    });
                let mut triplet = snap.arrangement.view.grid.triplet;
                if ui.checkbox(&mut triplet, "tresillo").changed() {
                    set_view(shared, move |v| v.grid.triplet = triplet);
                }
                let mut off = snap.arrangement.view.grid.off;
                if ui.checkbox(&mut off, "snap off").changed() {
                    set_view(shared, move |v| v.grid.off = off);
                }
                ui.separator();
                // Zoom
                let mut zoom = snap.arrangement.view.zoom_x;
                if ui
                    .add(
                        egui::DragValue::new(&mut zoom)
                            .speed(0.001)
                            .range(0.002..=0.5)
                            .prefix("zoom "),
                    )
                    .changed()
                {
                    set_view(shared, move |v| v.zoom_x = zoom);
                }
                if ui.button("−").clicked() {
                    let z = (snap.arrangement.view.zoom_x * 0.8).max(0.002);
                    set_view(shared, move |v| v.zoom_x = z);
                }
                if ui.button("+").clicked() {
                    let z = (snap.arrangement.view.zoom_x * 1.25).min(0.5);
                    set_view(shared, move |v| v.zoom_x = z);
                }
                ui.separator();
                // Loop región
                let mut loop_enabled = snap.arrangement.loop_region.enabled;
                if ui.checkbox(&mut loop_enabled, "loop").changed() {
                    shared.edit(|st| st.arrangement.loop_region.enabled = loop_enabled);
                }
                let mut ls = snap.arrangement.loop_region.start_tick;
                let mut le = snap.arrangement.loop_region.end_tick;
                if ui
                    .add(egui::DragValue::new(&mut ls).speed(480.0).prefix("in "))
                    .changed()
                {
                    shared.edit(move |st| st.arrangement.loop_region.start_tick = ls);
                }
                if ui
                    .add(egui::DragValue::new(&mut le).speed(480.0).prefix("out "))
                    .changed()
                {
                    shared.edit(move |st| st.arrangement.loop_region.end_tick = le);
                }
                // Follow playhead
                let mut follow = snap.arrangement.view.follow_playhead;
                if ui.checkbox(&mut follow, "seguir").changed() {
                    set_view(shared, move |v| v.follow_playhead = follow);
                }
                // tempo visible (control real en top bar)
                ui.label(
                    RichText::new(format!("{} BPM", snap.tempo.round() as i64))
                        .size(11.0)
                        .color(T.text_dim),
                );
            });
            ui.separator();
            // Ruler simple de compases; pintura completa en canvas. Scroll horizontal compartido.
            let ruler_h = RULER_H;
            let (rect, _resp) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), ruler_h), Sense::hover());
            let painter = ui.painter();
            painter.rect_filled(rect, 0.0, T.bg);
            let zoom = snap.arrangement.view.zoom_x.max(0.002);
            let scroll = snap.arrangement.view.scroll_tick;
            let visible_ticks = (rect.width() / zoom).max(1.0) as u64;
            let bar_ticks = TimeSignature::default().ticks_per_bar();
            // Rejilla de barras visibles
            let mut t = (scroll / bar_ticks) * bar_ticks;
            while t <= scroll.saturating_add(visible_ticks) {
                let x = rect.left() + ((t as f32 - scroll as f32) * zoom);
                if x >= rect.left() && x <= rect.right() {
                    painter.line_segment(
                        [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
                        Stroke::new(1.0, T.strip_border),
                    );
                    painter.text(
                        egui::pos2(x + 2.0, rect.top() + 2.0),
                        egui::Align2::LEFT_TOP,
                        format!("{}", t / bar_ticks + 1),
                        egui::FontId::proportional(10.0),
                        T.text_dim,
                    );
                }
                t = t.saturating_add(bar_ticks);
            }
            // Marcadores
            for m in &snap.arrangement.markers {
                let x = rect.left() + ((m.tick as f32 - scroll as f32) * zoom);
                if x >= rect.left() && x <= rect.right() {
                    let c = Color32::from_rgb(m.color[0], m.color[1], m.color[2]);
                    painter.line_segment(
                        [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
                        Stroke::new(1.5, c),
                    );
                    painter.text(
                        egui::pos2(x + 2.0, rect.bottom() - 12.0),
                        egui::Align2::LEFT_TOP,
                        m.name.clone(),
                        egui::FontId::proportional(9.0),
                        c,
                    );
                }
            }
            // Loop bracket
            let lr = snap.arrangement.loop_region;
            if lr.enabled && !lr.is_empty() {
                let x0 = rect.left() + ((lr.start_tick as f32 - scroll as f32) * zoom);
                let x1 = rect.left() + ((lr.end_tick as f32 - scroll as f32) * zoom);
                painter.rect_filled(
                    egui::Rect::from_min_max(
                        egui::pos2(x0, rect.top()),
                        egui::pos2(x1, rect.bottom()),
                    ),
                    0.0,
                    Color32::from_rgba_unmultiplied(80, 160, 255, 30),
                );
            }
            // Playhead
            let px = rect.left() + ((play_tick as f32 - scroll as f32) * zoom);
            painter.line_segment(
                [egui::pos2(px, rect.top()), egui::pos2(px, rect.bottom())],
                Stroke::new(1.5, T.clip_playing),
            );
        });

    let _ = view; // view no necesita estado local aquí por ahora
}

fn render_tracks(
    ctx: &egui::Context,
    shared: &SessionShared,
    _view: &mut SessionView,
    snap: &ArrangerSnap,
) {
    egui::SidePanel::left("arranger_tracks")
        .exact_width(TRACK_W)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Pistas").strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let mut h = snap.arrangement.view.track_height;
                    if ui
                        .add(
                            egui::DragValue::new(&mut h)
                                .speed(1.0)
                                .range(24.0..=200.0)
                                .prefix("alt "),
                        )
                        .changed()
                    {
                        set_view(shared, move |v| v.track_height = h);
                    }
                });
            });
            ui.separator();
            egui::ScrollArea::vertical().show(ui, |ui| {
                for (idx, tr) in snap.tracks.iter().enumerate() {
                    let selected = snap.arrangement.view.selected_track == Some(tr.id);
                    let color = Color32::from_rgb(tr.color[0], tr.color[1], tr.color[2]);
                    let kind = kind_label(tr.kind);
                    let source = match tr.source_mode {
                        TrackSourceMode::Launcher => "L",
                        TrackSourceMode::Arranger => "A",
                    };
                    let (rect, resp) = ui.allocate_exact_size(
                        Vec2::new(TRACK_W - 8.0, snap.arrangement.view.track_height.max(24.0)),
                        Sense::click(),
                    );
                    if resp.clicked() {
                        let id = tr.id;
                        set_view(shared, move |v| v.selected_track = Some(id));
                        shared.edit(move |st| st.selected_track = idx);
                    }
                    let painter = ui.painter();
                    let base_bg = if selected { T.panel_raised } else { T.bg };
                    // Pista con color del launcher + overlay muy sutil, no capa blanca/gris opaca.
                    painter.rect_filled(rect, 0.0, base_bg);
                    painter.rect_filled(rect, 0.0, color.gamma_multiply(if selected { 0.16 } else { 0.10 }));
                    painter.rect_filled(
                        egui::Rect::from_min_max(
                            rect.left_top(),
                            egui::pos2(rect.left() + 3.0, rect.bottom()),
                        ),
                        0.0,
                        color,
                    );
                    if rect.height() >= 32.0 {
                        painter.text(
                            rect.left_top() + Vec2::new(8.0, 4.0),
                            egui::Align2::LEFT_TOP,
                            tr.name.clone(),
                            egui::FontId::proportional(12.0),
                            T.text_bright,
                        );
                        painter.text(
                            rect.left_bottom() + Vec2::new(8.0, -12.0),
                            egui::Align2::LEFT_BOTTOM,
                            format!("{} {} {}", kind, source, if tr.arm { "REC" } else { "" }),
                            egui::FontId::proportional(9.0),
                            T.text_dim,
                        );
                    } else {
                        painter.text(
                            rect.left_center() + Vec2::new(8.0, 0.0),
                            egui::Align2::LEFT_CENTER,
                            tr.name.clone(),
                            egui::FontId::proportional(11.0),
                            T.text_bright,
                        );
                    }
                    // Interruptor por pista: launcher ↔ arranger ownership.
                    let btn_rect = egui::Rect::from_min_size(rect.right_top() + Vec2::new(-24.0, 4.0), Vec2::new(20.0, 16.0));
                    let source_label = source.to_string();
                    if ui.put(btn_rect, egui::Button::new(egui::RichText::new(source_label).size(9.0)).sense(Sense::click())).clicked() {
                        let new_mode = match tr.source_mode { TrackSourceMode::Arranger => TrackSourceMode::Launcher, _ => TrackSourceMode::Arranger };
                        shared.edit(move |st| { if let Some(tr) = st.tracks.get_mut(idx) { tr.source_mode = new_mode; } });
                    }
                }
            });
        });
}

fn kind_label(k: TrackKind) -> &'static str {
    match k {
        TrackKind::Instrument => "INST",
        TrackKind::Audio => "AUD",
        TrackKind::Group => "GRP",
        TrackKind::Return => "RET",
        TrackKind::Master => "MST",
    }
}

fn render_canvas(
    ctx: &egui::Context,
    shared: &SessionShared,
    view: &mut SessionView,
    snap: &ArrangerSnap,
    play_tick: u64,
) {
    egui::CentralPanel::default()
        .frame(egui::Frame::none().fill(Color32::from_rgb(10, 10, 12)))
        .show(ctx, |ui| {
            let zoom = snap.arrangement.view.zoom_x.max(0.002);
            let track_h = snap.arrangement.view.track_height.max(24.0);
            let scroll = snap.arrangement.view.scroll_tick;
            let total_w = ui.available_width();
            let total_h = snap.tracks.len() as f32 * track_h;
            let scroll_out = egui::ScrollArea::both()
                .scroll_offset(Vec2::new((scroll as f32 * zoom).min(1e6), 0.0))
                .show(ui, |ui| {
                    let (rect, resp) = ui.allocate_exact_size(
                        Vec2::new(total_w.max(2000.0), total_h.max(100.0)),
                        Sense::click_and_drag(),
                    );
                    let painter = ui.painter();
                    // Fondo + separación por pista
                    for (i, tr) in snap.tracks.iter().enumerate() {
                        let top = rect.top() + i as f32 * track_h;
                        let row = egui::Rect::from_min_max(
                            egui::pos2(rect.left(), top),
                            egui::pos2(rect.right(), top + track_h),
                        );
                        let bg = if i % 2 == 0 {
                            Color32::from_rgb(14, 14, 16)
                        } else {
                            Color32::from_rgb(12, 12, 14)
                        };
                        painter.rect_filled(row, 0.0, bg);
                        let color = Color32::from_rgb(tr.color[0], tr.color[1], tr.color[2]);
                        painter.rect_filled(row, 0.0, color.gamma_multiply(0.075));
                        painter.line_segment(
                            [row.left_bottom(), row.right_bottom()],
                            Stroke::new(1.0, T.strip_border),
                        );
                        painter.rect_filled(
                            egui::Rect::from_min_max(
                                row.left_top(),
                                egui::pos2(row.left() + 2.0, row.bottom()),
                            ),
                            0.0,
                            color.gamma_multiply(0.7),
                        );
                    }
                    // Rejilla de barras
                    let bar_ticks = TimeSignature::default().ticks_per_bar();
                    let visible_ticks = (total_w / zoom).max(1.0) as u64;
                    let mut t = (scroll / bar_ticks) * bar_ticks;
                    while t <= scroll.saturating_add(visible_ticks) {
                        let x = rect.left() + ((t as f32 - scroll as f32) * zoom);
                        painter.line_segment(
                            [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
                            Stroke::new(1.0, Color32::from_rgb(28, 28, 32)),
                        );
                        t = t.saturating_add(bar_ticks);
                    }
                    // Clips: sólo visibles en pistas conocidas + rango de tiempo visible.
                    let visible_ticks = (total_w / zoom).max(1.0) as u64;
                    let by_track = snap.arrangement.clips.iter()
                        .filter(|c| c.start_tick.saturating_add(c.length_tick) >= scroll && c.start_tick <= scroll.saturating_add(visible_ticks));
                    for clip in by_track {
                        if let Some(i) = snap.tracks.iter().position(|tr| tr.id == clip.track_id) {
                            let top = rect.top() + i as f32 * track_h;
                            let x0 =
                                rect.left() + ((clip.start_tick as f32 - scroll as f32) * zoom);
                            let w = (clip.length_tick as f32 * zoom).max(2.0);
                            let r = egui::Rect::from_min_max(
                                egui::pos2(x0, top + 3.0),
                                egui::pos2(x0 + w, top + track_h - 3.0),
                            );
                            let col =
                                Color32::from_rgb(clip.color[0], clip.color[1], clip.color[2]);
                            painter.rect_filled(
                                r,
                                2.0,
                                col.gamma_multiply(if clip.muted { 0.3 } else { 0.85 }),
                            );
                            painter.rect_stroke(r, 2.0, Stroke::new(1.0, col.gamma_multiply(0.5)));
                            paint_clip_waveform(&painter, r, shared, clip, col);
                            paint_midi_preview(&painter, r, shared, clip, col);
                            if w > 24.0 {
                                painter.text(
                                    r.left_top() + Vec2::new(4.0, 3.0),
                                    egui::Align2::LEFT_TOP,
                                    clip.name.clone(),
                                    egui::FontId::proportional(10.0),
                                    Color32::WHITE,
                                );
                            }
                        }
                    }
                    // Playhead
                    let px = rect.left() + ((play_tick as f32 - scroll as f32) * zoom);
                    painter.line_segment(
                        [egui::pos2(px, rect.top()), egui::pos2(px, rect.bottom())],
                        Stroke::new(1.5, T.clip_playing),
                    );
                    // ── M2 clip editing + cursor ──
                    let tool = snap.arrangement.view.tool;
                    let pos = resp.interact_pointer_pos();
                    let tick_at = |p: egui::Pos2| snap.arrangement.snap_tick((scroll as f32 + (p.x - rect.left()) / zoom).max(0.0) as u64);
                    let track_at = |p: egui::Pos2| ((p.y - rect.top()) / track_h).floor().max(0.0) as usize;

                    if resp.clicked() {
                        if let Some(p) = pos {
                            let snapped = tick_at(p);
                            shared.edit(move |st| st.arrangement.view.cursor_tick = snapped);
                            let track_index = track_at(p);
                            let hit = hit_test_clip(snap, track_index, p, rect, scroll, zoom, track_h);
                            let track_id = snap.tracks.get(track_index).map(|t| t.id).unwrap_or(0);
                            match tool {
                                ArrangerTool::Pointer => {
                                    if let Some(h) = hit {
                                        let id = h.id;
                                        let shift = ctx.input(|i| i.modifiers.shift);
                                        let cmd = ctx.input(|i| i.modifiers.command);
                                        if shift || cmd {
                                            let mut sel = view.arranger_selected.clone();
                                            if let Some(pos) = sel.iter().position(|x| *x == id) { sel.remove(pos); } else { sel.push(id); }
                                            set_selection(shared, view, sel);
                                        } else { set_selection(shared, view, vec![id]); }
                                    } else { set_selection(shared, view, vec![]); }
                                }
                                ArrangerTool::Pencil => { if hit.is_none() { create_midi_clip(shared, track_id, snapped, TICKS_PER_BAR); } }
                                ArrangerTool::Blade => { if let Some(h) = hit { apply_edit(shared, ArrangeEdit::SplitClip { id: h.id, at_tick: snapped }); } }
                                ArrangerTool::Eraser => { if let Some(h) = hit { apply_edit(shared, ArrangeEdit::RemoveClip { id: h.id }); } }
                                ArrangerTool::Mute => {
                                    if let Some(h) = hit {
                                        if let Some(c) = snap.arrangement.clip(h.id) {
                                            apply_edit(shared, ArrangeEdit::SetClipMuted { id: h.id, muted: !c.muted });
                                        }
                                    }
                                }
                            }
                        }
                    }

                    // Doble clic abre editor acoplado sin relanzar.
                    if resp.double_clicked() {
                        if let Some(p) = pos {
                            let track_index = track_at(p);
                            if let Some(h) = hit_test_clip(snap, track_index, p, rect, scroll, zoom, track_h) {
                                set_selection(shared, view, vec![h.id]);
                                shared.edit(|st| { st.arrangement.view.dock_open = true; st.arrangement.view.dock_tab = DockTab::Editor; });
                            }
                        }
                    }

                    // Pointer drag: move / resize both edges. Ctrl=copy on release.
                    if resp.drag_started() {
                        if let Some(p) = pos {
                            let track_index = track_at(p);
                            if let Some(h) = hit_test_clip(snap, track_index, p, rect, scroll, zoom, track_h) {
                                let kind = match h.edge { -1 => ArrangerDragKind::ResizeLeft, 1 => ArrangerDragKind::ResizeRight, _ => ArrangerDragKind::Move };
                                if let Some(c) = snap.arrangement.clip(h.id) {
                                    view.arranger_drag = Some(ArrangerDrag {
                                        kind, clip_id: h.id, start_pos: p, start_tick: tick_at(p), start_track: track_index,
                                        orig_start: c.start_tick, orig_len: c.length_tick, orig_track_id: c.track_id,
                                    });
                                }
                            }
                        }
                    }
                    if resp.drag_stopped() {
                        if let Some(d) = view.arranger_drag.take() {
                            if let Some(p) = pos {
                                let dx_ticks = ((p.x - d.start_pos.x) / zoom) as i64;
                                let arrangement = &snap.arrangement;
                                match d.kind {
                                    ArrangerDragKind::Move => {
                                        let new_start = arrangement.snap_tick((d.orig_start as i64 + dx_ticks).max(0) as u64);
                                        let new_track = track_at(p);
                                        let new_track_id = snap.tracks.get(new_track).map(|t| t.id).unwrap_or(d.orig_track_id);
                                        let copy = ctx.input(|i| i.modifiers.command);
                                        if copy {
                                            // Ctrl+drag copia independiente (misma pista; cross-track via Ctrl+C/V).
                                            apply_edit(shared, ArrangeEdit::DuplicateClip {
                                                id: d.clip_id,
                                                dx_ticks: new_start.saturating_sub(d.orig_start),
                                                n: 1,
                                                linked: false,
                                            });
                                        } else {
                                            apply_edit(shared, ArrangeEdit::MoveClip { id: d.clip_id, track_id: new_track_id, start_tick: new_start });
                                        }
                                    }
                                    ArrangerDragKind::ResizeLeft => {
                                        let shift = dx_ticks;
                                        let new_start = arrangement.snap_tick((d.orig_start as i64 + shift).max(0) as u64);
                                        let new_len = (d.orig_len as i64 - shift).max(1) as u64;
                                        apply_edit(shared, ArrangeEdit::ResizeClip { id: d.clip_id, start_tick: new_start, length_tick: new_len });
                                    }
                                    ArrangerDragKind::ResizeRight => {
                                        let new_len = arrangement.snap_tick((d.orig_len as i64 + dx_ticks).max(1) as u64);
                                        apply_edit(shared, ArrangeEdit::ResizeClip { id: d.clip_id, start_tick: d.orig_start, length_tick: new_len });
                                    }
                                    ArrangerDragKind::RubberBand => {}
                                }
                            }
                        }
                    }
                });
            let new_scroll_tick = (scroll_out.state.offset.x / zoom).max(0.0) as u64;
            if new_scroll_tick != scroll {
                shared.edit(move |st| st.arrangement.view.scroll_tick = new_scroll_tick);
            }
        });
}

fn render_dock(
    ctx: &egui::Context,
    shared: &SessionShared,
    view: &mut SessionView,
    snap: &ArrangerSnap,
    audio_on: bool,
) {
    let open = snap.arrangement.view.dock_open;
    let height = snap.arrangement.view.dock_height.max(120.0);
    egui::TopBottomPanel::bottom("arranger_dock")
        .resizable(true)
        .default_height(if open { height } else { 24.0 })
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                let arrow = if open { "▾" } else { "▸" };
                if ui.button(format!("{} Editor / Mixer", arrow)).clicked() {
                    set_view(shared, |v| v.dock_open = !v.dock_open);
                }
                ui.separator();
                // M3 puente launcher → arranger: repetición + longitud configurables.
                let mut repeats = view.arranger_pass_repeats;
                let mut length = view.arranger_pass_length_ticks;
                if ui.add(egui::DragValue::new(&mut repeats).speed(1.0).range(1..=64).prefix("rep ")).changed() { view.arranger_pass_repeats = repeats; }
                if ui.add(egui::DragValue::new(&mut length).speed(480.0).range(0..=1_000_000).prefix("len ")).changed() { view.arranger_pass_length_ticks = length; }
                if ui.button("Pasar escena →").on_hover_text("Crea clips en el arranger desde la escena seleccionada").clicked() {
                    let (scene, at) = {
                        let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                        (st.selected_scene, snap.arrangement.view.cursor_tick)
                    };
                    let length_ticks = if length == 0 { None } else { Some(length) };
                    let _ = pass_scene_to_arranger(shared, scene, at, repeats, length_ticks);
                }
                // M3 captura real-time launcher → arranger.
                let capturing = shared.arranger_capture.load(std::sync::atomic::Ordering::Relaxed);
                if ui.selectable_label(capturing, "Capturar launcher").on_hover_text("Graba lanzamientos/cambios de escena en arranger").clicked() {
                    shared.arranger_capture.store(!capturing, std::sync::atomic::Ordering::Relaxed);
                    // Al activar, preparar la vista ARRANGER; launcher sigue lanzando.
                }
                if open {
                    for tab in [DockTab::Editor, DockTab::Mixer, DockTab::Automation, DockTab::Inspector] {
                        let active = snap.arrangement.view.dock_tab == tab;
                        if ui.selectable_label(active, tab.label()).clicked() {
                            set_view(shared, move |v| v.dock_tab = tab);
                        }
                    }
                }
            });
            if open {
                ui.separator();
                match snap.arrangement.view.dock_tab {
                    DockTab::Editor => {
                        // M4: editor acoplado. Clip MIDI → info + acciones; audio → source.
                        let sel_id = snap.arrangement.view.selected_clip;
                        let clip = sel_id.and_then(|id| snap.arrangement.clip(id));
                        if let Some(clip) = clip {
                            let source = snap.arrangement.source(clip.source_id);
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new(&clip.name).strong());
                                ui.label(format!("ticks {}..{}", clip.start_tick, clip.start_tick + clip.length_tick));
                                if let Some(lanzadera_core::ClipSourceKind::Midi { notes, length_tick }) = source.map(|s| &s.kind) {
                                    ui.label(format!("notas {} · len {}", notes.len(), length_tick));
                                }
                            });
                            ui.horizontal(|ui| {
                                if ui.button("Cuantizar").clicked() { let id=clip.id; shared.edit(|st| apply_arrange_edit(st, ArrangeEdit::QuantizeClip { id, grid: snap.arrangement.view.grid.snap.ticks().max(1), amount: 1.0 })); }
                                if ui.button("+1").clicked() { let id=clip.id; shared.edit(|st| apply_arrange_edit(st, ArrangeEdit::TransposeClip { id, semitones: 1 })); }
                                if ui.button("-1").clicked() { let id=clip.id; shared.edit(|st| apply_arrange_edit(st, ArrangeEdit::TransposeClip { id, semitones: -1 })); }
                                if ui.button("Legato").clicked() { let id=clip.id; shared.edit(|st| apply_arrange_edit(st, ArrangeEdit::LegatoClip { id })); }
                                if ui.button("Split").clicked() { let id=clip.id; let at=snap.arrangement.view.cursor_tick.clamp(clip.start_tick, clip.start_tick+clip.length_tick); shared.edit(|st| apply_arrange_edit(st, ArrangeEdit::SplitClip { id, at_tick: at })); }
                            });
                            ui.label("Piano roll / editor: usa Ctrl+Q, Ctrl+↑/↓, Ctrl+L, cuchilla; doble clic no relanza.");
                            // M4 piano roll acoplado para ClipSourceKind::Midi (sin relanzar).
                            let is_midi = source.map(|s| matches!(s.kind, lanzadera_core::ClipSourceKind::Midi { .. })).unwrap_or(false);
                            if is_midi {
                                ui.separator();
                                view.roll.show_embedded(ui, shared, clip.source_id);
                            }
                            // M2/M4 editor de audio no destructivo: waveform + offset/loop/gain/fades/reverse.
                            let is_audio = source.map(|s| matches!(s.kind, ClipSourceKind::Audio { .. })).unwrap_or(false);
                            if is_audio {
                                ui.separator();
                                ui.label(egui::RichText::new("Editor de audio").strong());
                                let id = clip.id;
                                let mut length = clip.length_tick;
                                let mut content_offset = clip.content_offset_tick;
                                let mut loop_start = clip.loop_start_tick;
                                let mut loop_len = clip.loop_length_tick;
                                let mut loop_count = clip.loop_count;
                                let mut gain = clip.gain_db;
                                let mut fade_in = clip.fade_in.length_tick;
                                let mut fade_out = clip.fade_out.length_tick;
                                let mut reverse = clip.reverse;
                                ui.horizontal(|ui| {
                                    ui.label("longitud");
                                    if ui.add(egui::DragValue::new(&mut length).speed(10.0).range(1..=1_000_000)).changed() {
                                        let start = clip.start_tick;
                                        shared.edit(move |st| apply_arrange_edit(st, ArrangeEdit::ResizeClip { id, start_tick: start, length_tick: length }));
                                    }
                                    ui.label("contenido");
                                    if ui.add(egui::DragValue::new(&mut content_offset).speed(10.0).range(0..=1_000_000)).changed() {
                                        shared.edit(move |st| apply_arrange_edit(st, ArrangeEdit::SetClipContentOffset { id, content_offset_tick: content_offset }));
                                    }
                                });
                                ui.horizontal(|ui| {
                                    ui.label("loop in");
                                    if ui.add(egui::DragValue::new(&mut loop_start).speed(10.0).range(0..=1_000_000)).changed() ||
                                       ui.add(egui::DragValue::new(&mut loop_len).speed(10.0).range(1..=1_000_000)).changed() {
                                        shared.edit(move |st| apply_arrange_edit(st, ArrangeEdit::SetClipLoop { id, loop_start_tick: loop_start, loop_length_tick: loop_len, loop_count }));
                                    }
                                    ui.label("rep");
                                    if ui.add(egui::DragValue::new(&mut loop_count).speed(1.0).range(0..=64)).changed() {
                                        shared.edit(move |st| apply_arrange_edit(st, ArrangeEdit::SetClipLoop { id, loop_start_tick: loop_start, loop_length_tick: loop_len, loop_count }));
                                    }
                                });
                                ui.horizontal(|ui| {
                                    if ui.checkbox(&mut reverse, "Reversa").changed() { shared.edit(move |st| apply_arrange_edit(st, ArrangeEdit::SetClipReverse { id, reverse })); }
                                    ui.label("gain dB");
                                    if ui.add(egui::DragValue::new(&mut gain).speed(0.1).range(-60.0..=12.0)).changed() { shared.edit(move |st| apply_arrange_edit(st, ArrangeEdit::SetClipGain { id, gain_db: gain })); }
                                });
                                ui.horizontal(|ui| {
                                    ui.label("fade in");
                                    if ui.add(egui::DragValue::new(&mut fade_in).speed(10.0).range(0..=1_000_000)).changed() { shared.edit(move |st| apply_arrange_edit(st, ArrangeEdit::SetClipFadeIn { id, length_tick: fade_in })); }
                                    ui.label("fade out");
                                    if ui.add(egui::DragValue::new(&mut fade_out).speed(10.0).range(0..=1_000_000)).changed() { shared.edit(move |st| apply_arrange_edit(st, ArrangeEdit::SetClipFadeOut { id, length_tick: fade_out })); }
                                });
                            }
                        } else { ui.label("Selecciona un clip. Editor acoplado."); }
                    }
                    DockTab::Mixer => {
                        // M4 mixer compartido con el launcher. M7 groups + bounce/export.
                        view.mixer(ui, shared, audio_on);
                        ui.separator();
                        if ui.button("Bounce WAV").on_hover_text("Render arranger a WAV estéreo 48k").clicked() {
                            let out = format!("bounce_{}.wav", snap.arrangement.clips.len());
                            let frames = (snap.arrangement.clips.iter().map(|c| c.start_tick + c.length_tick).max().unwrap_or(lanzadera_core::TICKS_PER_BAR) * 48_000 / (lanzadera_core::PPQ as u64 * 4)).max(1) as usize;
                            match lanzadera_engine::offline::bounce_in_place(shared, &out, frames) { Ok(()) => view.msg = format!("Bounce → {}", out), Err(e) => view.msg = e, }
                        }
                        if ui.button("Stems").on_hover_text("Una WAV por pista en .").clicked() {
                            let frames = 48_000 * 8; let _ = lanzadera_engine::offline::export_stems(shared, ".", frames);
                        }
                    }
                    DockTab::Automation => {
                        // M5 carriles por pista + automatización de clip. Read/Touch/Latch/Write.
                        let track_id = snap.arrangement.view.selected_track;
                        let track = track_id.and_then(|id| snap.tracks.iter().find(|t| t.id == id)).or_else(|| snap.tracks.first());
                        if let Some(track) = track {
                            let track_id = track.id;
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new(format!("Automación · {}", track.name)).strong());
                                for (label, target) in [
                                    ("Vol", lanzadera_core::AutomationTarget::Volume),
                                    ("Pan", lanzadera_core::AutomationTarget::Pan),
                                    ("S1", lanzadera_core::AutomationTarget::Send(0)),
                                    ("S2", lanzadera_core::AutomationTarget::Send(1)),
                                    ("Master", lanzadera_core::AutomationTarget::MasterVolume),
                                    ("Tempo", lanzadera_core::AutomationTarget::Tempo),
                                ] {
                                    if ui.button(label).clicked() {
                                        let target = target.clone();
                                        shared.edit(|st| apply_arrange_edit(st, ArrangeEdit::AddAutomationLane { track_id, target, track_lane: true, clip_id: None }));
                                    }
                                }
                            });
                            egui::ScrollArea::vertical().max_height(120.0).show(ui, |ui| {
                                for (li, lane) in track.automation.iter().enumerate() {
                                    ui.horizontal(|ui| {
                                        ui.label(lane.target.label());
                                        let mut mode = lane.mode;
                                        egui::ComboBox::from_id_source(("auto_mode", track_id, li)).selected_text(format!("{:?}", mode)).width(70.0).show_ui(ui, |ui| {
                                            for m in [lanzadera_core::AutomationMode::Read, lanzadera_core::AutomationMode::Off, lanzadera_core::AutomationMode::Touch, lanzadera_core::AutomationMode::Latch, lanzadera_core::AutomationMode::Write] {
                                                ui.selectable_value(&mut mode, m, format!("{:?}", m));
                                            }
                                        });
                                        if mode != lane.mode { shared.edit(|st| apply_arrange_edit(st, ArrangeEdit::SetAutomationMode { track_id, lane_index: li, mode, track_lane: true, clip_id: None })); }
                                        if ui.small_button("+pt").clicked() {
                                            let tick = snap.arrangement.view.cursor_tick;
                                            shared.edit(|st| apply_arrange_edit(st, ArrangeEdit::AddAutomationPoint { track_id, lane_index: li, tick, value: 0.5, curve: lanzadera_core::arrangement::Curve::Linear, track_lane: true, clip_id: None }));
                                        }
                                        if ui.small_button("clr").clicked() { shared.edit(|st| apply_arrange_edit(st, ArrangeEdit::ClearAutomationPoints { track_id, lane_index: li, track_lane: true, clip_id: None })); }
                                        if ui.small_button("×").clicked() { shared.edit(|st| apply_arrange_edit(st, ArrangeEdit::RemoveAutomationLane { track_id, lane_index: li, track_lane: true, clip_id: None })); }
                                        ui.label(format!("{} pts", lane.points.len()));
                                    });
                                }
                            });
                            ui.label("Plugin (CLAP/VST3)/macros: targets persistidos; aplicación RT aparte. Clip automation en ClipSource.");
                        }
                    }
                    DockTab::Inspector => {
                        ui.label("Inspector de pista/clip.");
                    }
                }
            }
        });
}

fn render_status(
    ctx: &egui::Context,
    shared: &SessionShared,
    _view: &mut SessionView,
    snap: &ArrangerSnap,
    play_tick: u64,
) {
    egui::TopBottomPanel::bottom("arranger_status")
        .exact_height(STATUS_H)
        .show(ctx, |ui| {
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
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |_ui| {
                    let _ = shared; // placeholder dirty/autosave status
                });
            });
        });
}

/// Helper para compatibilidad futura (clip compatible cross-track).
pub fn clip_source_kind<'a>(
    clip: &ArrangeClip,
    arrangement: &'a Arrangement,
) -> Option<&'a ClipSourceKind> {
    arrangement.source(clip.source_id).map(|s| &s.kind)
}

// ── M2 clip editing ────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug)]
struct ClipHit { id: u64, edge: i8 } // edge -1 left, 0 body, 1 right

fn hit_test_clip(
    snap: &ArrangerSnap,
    track_index: usize,
    pos: egui::Pos2,
    rect: egui::Rect,
    scroll: u64,
    zoom: f32,
    track_h: f32,
) -> Option<ClipHit> {
    const EDGE: f32 = 5.0;
    for clip in &snap.arrangement.clips {
        if let Some(i) = snap.tracks.iter().position(|tr| tr.id == clip.track_id) {
            if i != track_index { continue; }
            let top = rect.top() + i as f32 * track_h;
            let x0 = rect.left() + ((clip.start_tick as f32 - scroll as f32) * zoom);
            let w = (clip.length_tick as f32 * zoom).max(2.0);
            let r = egui::Rect::from_min_max(egui::pos2(x0, top + 3.0), egui::pos2(x0 + w, top + track_h - 3.0));
            if !r.contains(pos) { continue; }
            let edge = if pos.x <= r.left() + EDGE { -1 } else if pos.x >= r.right() - EDGE { 1 } else { 0 };
            return Some(ClipHit { id: clip.id, edge });
        }
    }
    None
}

fn apply_edit(shared: &SessionShared, cmd: ArrangeEdit) {
    shared.edit(|st| apply_arrange_edit(st, cmd));
}

fn create_midi_clip(shared: &SessionShared, track_id: u64, at_tick: u64, length_tick: u64) {
    shared.edit(|st| {
        let len = length_tick.max(1);
        let src_id = st.arrangement.alloc_id();
        let id = st.arrangement.alloc_id();
        st.arrangement.sources.push(ClipSource {
            id: src_id,
            kind: ClipSourceKind::Midi { notes: vec![], length_tick: len },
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
        });
    });
}

fn selected_clips(snap: &ArrangerSnap, view: &SessionView) -> Vec<ArrangeClip> {
    let mut ids = view.arranger_selected.clone();
    if ids.is_empty() { if let Some(id) = snap.arrangement.view.selected_clip { ids.push(id); } }
    let mut out = Vec::new();
    for id in ids { if let Some(c) = snap.arrangement.clip(id) { out.push(c.clone()); } }
    out
}

fn set_selection(shared: &SessionShared, view: &mut SessionView, ids: Vec<u64>) {
    view.arranger_selected = ids.clone();
    shared.edit(|st| st.arrangement.view.selected_clip = ids.first().copied());
}

pub fn handle_shortcuts(ctx: &egui::Context, shared: &SessionShared, view: &mut SessionView) {
    use egui::Key;
    let wants_text = ctx.wants_keyboard_input();
    if wants_text { return; }
    // Snapshot actual.
    let snap = {
        let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
        ArrangerSnap { tracks: st.tracks.clone(), arrangement: st.arrangement.clone(), tempo: st.tempo, playing: st.playing }
    };

    let (cmd, shift, alt) = ctx.input(|i| (i.modifiers.command, i.modifiers.shift, i.modifiers.alt));
    let key = |k: Key| ctx.input(|i| i.key_pressed(k));

    // Undo/redo global (incluye launcher + arranger; snapshots).
    if cmd && key(Key::Z) {
        if shift { view.redo(shared); } else { view.undo(shared); }
        return;
    }
    if cmd && key(Key::Y) { view.redo(shared); return; }

    // Transporte sin ratón.
    if key(Key::Space) {
        let playing = snap.playing;
        shared.apply_control(if playing { lanzadera_core::ControlCmd::Stop } else { lanzadera_core::ControlCmd::Play });
    }
    if !cmd && key(Key::R) { shared.apply_control(lanzadera_core::ControlCmd::Record); }

    // Herramientas
    if !cmd {
        if key(Key::V) { shared.edit(|st| st.arrangement.view.tool = ArrangerTool::Pointer); }
        if key(Key::P) { shared.edit(|st| st.arrangement.view.tool = ArrangerTool::Pencil); }
        if key(Key::B) { shared.edit(|st| st.arrangement.view.tool = ArrangerTool::Blade); }
        if key(Key::E) { shared.edit(|st| st.arrangement.view.tool = ArrangerTool::Eraser); }
        if key(Key::M) { shared.edit(|st| st.arrangement.view.tool = ArrangerTool::Mute); }
    }

    let sel = selected_clips(&snap, view);
    // Split seleccionado en cursor
    if key(Key::S) && !cmd {
        for c in &sel {
            let at = snap.arrangement.view.cursor_tick.clamp(c.start_tick, c.start_tick + c.length_tick);
            apply_edit(shared, ArrangeEdit::SplitClip { id: c.id, at_tick: at });
        }
    }

    // Copy/cut/paste
    if cmd && key(Key::C) {
        view.arranger_clipboard.clear();
        for c in &sel {
            let src = snap.arrangement.source(c.source_id).cloned();
            if let Some(src) = src { view.arranger_clipboard.push((c.clone(), src)); }
        }
    }
    if cmd && key(Key::X) {
        view.arranger_clipboard.clear();
        for c in &sel {
            if let Some(src) = snap.arrangement.source(c.source_id).cloned() { view.arranger_clipboard.push((c.clone(), src)); }
            apply_edit(shared, ArrangeEdit::RemoveClip { id: c.id });
        }
    }
    if cmd && key(Key::V) { paste_clipboard(shared, view, snap.arrangement.view.cursor_tick); }
    if cmd && !shift && key(Key::D) { duplicate_selection(shared, view, &snap); }
    if cmd && key(Key::J) { apply_edit(shared, ArrangeEdit::JoinClips { ids: sel.iter().map(|c| c.id).collect() }); }

    // M4 quantize/transpose/legato
    if cmd && key(Key::Q) {
        let grid = snap.arrangement.view.grid.snap.ticks().max(1);
        for c in &sel { apply_edit(shared, ArrangeEdit::QuantizeClip { id: c.id, grid, amount: 1.0 }); }
    }
    if cmd && key(Key::ArrowUp) { for c in &sel { apply_edit(shared, ArrangeEdit::TransposeClip { id: c.id, semitones: 1 }); } }
    if cmd && key(Key::ArrowDown) { for c in &sel { apply_edit(shared, ArrangeEdit::TransposeClip { id: c.id, semitones: -1 }); } }
    if cmd && key(Key::L) { for c in &sel { apply_edit(shared, ArrangeEdit::LegatoClip { id: c.id }); } }

    // Loop region (no selección) / legato (Ctrl+L)
    if !cmd && key(Key::L) && sel.is_empty() { shared.edit(|st| { let l = &mut st.arrangement.loop_region; l.enabled = !l.enabled; }); }

    // Zoom horizontal sin ratón.
    if !cmd {
        if key(Key::Plus) || key(Key::Equals) { let z = (snap.arrangement.view.zoom_x * 1.25).min(0.5); shared.edit(move |st| st.arrangement.view.zoom_x = z); }
        if key(Key::Minus) { let z = (snap.arrangement.view.zoom_x * 0.8).max(0.002); shared.edit(move |st| st.arrangement.view.zoom_x = z); }
    }

    // Cursor / marcadores sin ratón.
    if cmd && key(Key::Home) { shared.edit(|st| st.arrangement.view.cursor_tick = 0); }
    if !cmd && key(Key::Home) { shared.edit(|st| st.arrangement.view.cursor_tick = 0); }

    // Delete
    if key(Key::Delete) || key(Key::Backspace) {
        for c in &sel { apply_edit(shared, ArrangeEdit::RemoveClip { id: c.id }); }
        set_selection(shared, view, vec![]);
    }

    // Nudge
    let grid = snap.arrangement.view.grid.snap.ticks().max(1);
    let step = if snap.arrangement.view.grid.off { 1 } else { grid };
    if key(Key::ArrowLeft) || key(Key::ArrowRight) {
        let d = if key(Key::ArrowLeft) { -(step as i64) } else { step as i64 };
        for c in &sel {
            let new_start = (c.start_tick as i64 + d).max(0) as u64;
            apply_edit(shared, ArrangeEdit::MoveClip { id: c.id, track_id: c.track_id, start_tick: new_start });
        }
    }

    // Insert/delete time
    if cmd && shift && key(Key::I) {
        let at = snap.arrangement.view.cursor_tick;
        shared.edit(|st| st.insert_time(at, TICKS_PER_BAR));
    }
    if cmd && shift && key(Key::D) {
        let at = snap.arrangement.view.cursor_tick;
        shared.edit(|st| st.delete_time(at, TICKS_PER_BAR));
    }
    let _ = alt;
}

fn paste_clipboard(shared: &SessionShared, view: &mut SessionView, at_tick: u64) {
    if view.arranger_clipboard.is_empty() { return; }
    let min_start = view.arranger_clipboard.iter().map(|(c, _)| c.start_tick).min().unwrap_or(0);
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
    let mut created = Vec::new();
    shared.edit(|st| {
        for c in sel {
            // `apply_arrange_edit` reusa source si linked; por defecto copia independiente.
            let id = c.id;
            let _ = id;
            // Implementación directa independiente:
            let new_id = st.arrangement.alloc_id();
            let new_src_id = st.arrangement.alloc_id();
            if let Some(src) = st.arrangement.source(c.source_id).cloned() {
                let mut src = src; src.id = new_src_id; st.arrangement.sources.push(src);
            }
            let mut nc = c.clone();
            nc.id = new_id; nc.source_id = new_src_id; nc.start_tick = nc.start_tick + nc.length_tick; nc.linked = false;
            st.arrangement.add_clip(nc);
            created.push(new_id);
        }
    });
    view.arranger_selected = created;
}

// Pasar escena al arranger
pub fn pass_scene_to_arranger(shared: &SessionShared, scene: usize, at_tick: u64, repeats: u32, length_ticks: Option<u64>) -> Vec<u64> {
    shared.pass_scene(scene, at_tick, repeats, length_ticks)
}

/// M2 audio clip: source `ClipSourceKind::Audio`, no destructivo; `request_arrange_load` decodifica.
pub fn create_audio_clip(shared: &SessionShared, track_id: u64, at_tick: u64, path: String, length_tick: u64) {
    let len = length_tick.max(1);
    let name = std::path::Path::new(&path).file_stem().and_then(|s| s.to_str()).unwrap_or("Audio").to_string();
    let source_id = shared.edit(|st| {
        let src_id = st.arrangement.alloc_id();
        let id = st.arrangement.alloc_id();
        st.arrangement.sources.push(ClipSource {
            id: src_id,
            kind: ClipSourceKind::Audio { path: path.clone(), sample_rate: 48000, channels: 2, frames: 0 },
            automation: vec![],
        });
        st.arrangement.add_clip(ArrangeClip {
            id, track_id, source_id: src_id, start_tick: at_tick, length_tick: len, content_offset_tick: 0,
            loop_start_tick: 0, loop_length_tick: len, loop_count: 0, name, color: [180, 120, 200],
            muted: false, gain_db: 0.0, fade_in: Fade::default(), fade_out: Fade::default(), reverse: false, take: None, linked: false,
        });
        src_id
    });
    shared.request_arrange_load(source_id, path);
}


fn paint_clip_waveform(painter: &egui::Painter, r: egui::Rect, shared: &SessionShared, clip: &ArrangeClip, col: Color32) {
    // Waveform para `ClipSourceKind::Audio`, usando picos pre-calculados por el loader.
    let is_audio = shared.state.lock().unwrap_or_else(|e| e.into_inner()).arrangement.source(clip.source_id).map(|s| matches!(s.kind, ClipSourceKind::Audio { .. })).unwrap_or(false);
    if !is_audio { return; }
    let Some(sample) = shared.arrange_samples.load(clip.source_id) else { return; };
    if sample.peaks.is_empty() || r.width() < 3.0 { return; }
    let mid = r.center().y;
    let h = (r.height() * 0.42).max(1.0);
    let n = sample.peaks.len();
    let step = r.width() / n as f32;
    for (i, peak) in sample.peaks.iter().enumerate() {
        let x = r.left() + step * i as f32 + step * 0.5;
        let amp = peak.clamp(0.0, 1.0) * h;
        painter.line_segment([egui::pos2(x, mid - amp), egui::pos2(x, mid + amp)], Stroke::new(1.0, col.gamma_multiply(0.95)));
    }
    let _ = n;
}


fn paint_midi_preview(painter: &egui::Painter, r: egui::Rect, shared: &SessionShared, clip: &ArrangeClip, col: Color32) {
    // Dibujo MIDI dentro del clip, no solo audio. No consume CPU fuera de pista visible.
    let source = {
        let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
        st.arrangement.source(clip.source_id).cloned()
    };
    let Some(source) = source else { return; };
    let lanzadera_core::ClipSourceKind::Midi { notes, length_tick } = source.kind else { return; };
    if notes.is_empty() || r.width() < 4.0 || r.height() < 8.0 { return; }
    let len = length_tick.max(1) as f32;
    let usable = r.height() - 8.0;
    for n in &notes {
        if n.muted { continue; }
        let nx = r.left() + 2.0 + (n.tick_start as f32 / len) * (r.width() - 4.0).max(1.0);
        let nw = ((n.tick_dur as f32 / len) * (r.width() - 4.0)).max(1.0);
        let ny = r.top() + 4.0 + ((127 - n.note as i32).clamp(0, 127) as f32 / 127.0) * (usable - 4.0).max(1.0);
        let rect = egui::Rect::from_min_size(egui::pos2(nx, ny), Vec2::new(nw.min(r.right() - nx), 2.0));
        painter.rect_filled(rect, 0.5, col.gamma_multiply(0.95));
    }
}
