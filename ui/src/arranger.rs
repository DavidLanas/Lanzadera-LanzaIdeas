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
    ArrangeClip, Arrangement, ArrangerTool, ClipSourceKind, DockTab, Snap, Track, TrackKind,
    TrackSourceMode,
};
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

/// Render del modo Arranger. `view` es la sesión egui; el modelo vive en `SessionState.arrangement`.
pub fn render(ctx: &egui::Context, shared: &SessionShared, view: &mut SessionView) {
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
    render_dock(ctx, shared, view, &snap);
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
                    let bg = if selected { T.panel_raised } else { T.bg };
                    painter.rect_filled(rect, 0.0, bg);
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
    _view: &mut SessionView,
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
                        painter.line_segment(
                            [row.left_bottom(), row.right_bottom()],
                            Stroke::new(1.0, T.strip_border),
                        );
                        let color = Color32::from_rgb(tr.color[0], tr.color[1], tr.color[2]);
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
                    // Clips: sólo visibles en pistas conocidas.
                    let by_track = snap.arrangement.clips.iter().filter(|c| !c.muted || true);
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
                    // Click set cursor
                    if resp.clicked() {
                        if let Some(pos) = resp.interact_pointer_pos() {
                            let tick =
                                (scroll as f32 + (pos.x - rect.left()) / zoom).max(0.0) as u64;
                            let snapped = snap.arrangement.snap_tick(tick);
                            shared.edit(move |st| st.arrangement.view.cursor_tick = snapped);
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
    _view: &mut SessionView,
    snap: &ArrangerSnap,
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
                        ui.label("Editor (piano roll / audio) — doble clic en un clip abre aquí sin relanzar.");
                    }
                    DockTab::Mixer => {
                        ui.label("Mixer compartido con el launcher.");
                    }
                    DockTab::Automation => {
                        ui.label("Carriles de automatización por pista.");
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
