// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
use super::session_snapshot::*;
use super::theme_tokens as theme;
use egui::{
    pos2, vec2, Align2, Color32, FontId, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, Ui, Vec2,
};

fn paint_loop_step_dots(ui: &Ui, rect: Rect, len: u8, mask: u8, pass: u32, accent: Color32) {
    let n = (len.clamp(1, 8)) as usize;
    if n <= 1 { return; }
    let r = 2.0f32;
    let gap = 3.0f32;
    let total = n as f32 * (r * 2.0) + (n as f32 - 1.0) * gap;
    let mut x = rect.left() + 8.0 + r;
    // si no cabe a la izquierda, centrar
    if x + total > rect.right() - 30.0 {
        x = rect.center().x - total * 0.5 + r;
    }
    let y = rect.max.y - 13.0;
    let cur = (pass % (n as u32)) as usize;
    for i in 0..n {
        let on = (mask >> i) & 1 == 1;
        let is_cur = i == cur;
        let col = if is_cur {
            if on { accent } else { Color32::from_rgb(220, 160, 80) }
        } else if on {
            Color32::from_rgba_unmultiplied(230, 230, 230, 150)
        } else {
            Color32::from_rgba_unmultiplied(120, 120, 120, 70)
        };
        ui.painter().circle_filled(Pos2::new(x, y), if is_cur { r + 0.8 } else { r }, col);
        if is_cur {
            ui.painter().circle_stroke(Pos2::new(x, y), r + 1.8, Stroke::new(1.0, Color32::from_rgba_unmultiplied(255,255,255,120)));
        }
        x += r * 2.0 + gap;
    }
}

/// Payload para arrastrar un clip entre celdas del grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClipDragPayload {
    pub track: usize,
    pub scene: usize,
}

#[derive(Default, Debug)]
pub struct ClipGridActions {
    pub toggle_clip: Option<(usize, usize)>,
    pub launch_clip: Option<(usize, usize)>,
    pub select_clip: Option<(usize, usize)>,
    /// Crear clip vacío de 8 compases (sin iniciar grabación).
    pub create_clip: Option<(usize, usize)>,
    /// Crear clip vacío en pista armada e iniciar grabación.
    pub create_and_record_clip: Option<(usize, usize)>,
    pub delete_clip: Option<(usize, usize)>,
    pub duplicate_clip: Option<(usize, usize)>,
    pub copy_clip: Option<(usize, usize)>,
    pub cut_clip: Option<(usize, usize)>,
    pub paste_clip: Option<(usize, usize)>,
    pub open_piano_roll: Option<(usize, usize)>,
    pub open_groove_editor: Option<(usize, usize)>,
    pub open_audio_modal: Option<(usize, usize)>,
    pub load_file: Option<(usize, usize, String)>,
    pub select_track: Option<usize>,
    /// Puntero sobre la cabecera de pista: el Inspector debe seguir al hover.
    pub hover_track: Option<usize>,
    pub toggle_arm: Option<usize>,
    /// Groove Machine especial: armar la fila `Groove`, sin `TrackKind::Groove`.
    pub toggle_arm_groove: bool,
    pub toggle_mute_groove: bool,
    pub toggle_solo_groove: bool,
    pub toggle_mute: Option<usize>,
    pub toggle_solo: Option<usize>,
    pub stop_track: Option<usize>,
    pub stop_all: bool,
    pub set_quantize: Option<u8>,
    pub launch_scene: Option<usize>,
    pub add_scene: bool,
    pub remove_scene: Option<usize>,
    /// Añadir una pista al final (botón + del vértice superior izquierdo).
    pub add_track: bool,
    /// Eliminar la pista seleccionada (botón − del vértice superior izquierdo).
    pub remove_track: bool,
    /// Puntero sobre la cabecera Groove del Clip Launch (Inspector del bus).
    pub hover_groove: bool,
    pub select_groove: bool,
    /// Mover/copiar clip: (src_track, src_scene, dst_track, dst_scene, copy)
    pub move_clip: Option<(usize, usize, usize, usize, bool)>,
}

pub fn render_session_matrix(ui: &mut Ui, s: &SessionSnapshot, a: &mut ClipGridActions) {
    render_top_bar(ui, &s.transport, a);
    ui.separator();

    let n_tracks = s.tracks.len() + usize::from(s.groove.is_some());
    let n_tracks = n_tracks.max(1);
    let n_scenes = s.scene_count.max(1);

    let avail = ui.available_size();
    let header_w = 140.0;
    let scene_header_h = 32.0;

    let cell_w =
        ((avail.x - header_w - 40.0) / n_scenes as f32).clamp(theme::MIN_CELL_W, theme::MAX_CELL_W);
    let cell_h = ((avail.y - scene_header_h - 40.0) / n_tracks as f32)
        .clamp(theme::MIN_CELL_H, theme::MAX_CELL_H);

    ScrollArea::both()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            egui::Grid::new("clip_launcher_grid")
                .spacing(vec2(4.0, 4.0))
                .show(ui, |ui| {
                    // Vértice superior izquierdo: dos cuadrados con +/− para
                    // pistas (izquierda) y escenas (derecha).
                    corner_controls(ui, header_w, scene_header_h, a);

                    for si in 0..n_scenes {
                        let scene_name = s.scene_names.get(si).map(|n| n.as_str()).unwrap_or("");
                        scene_header(ui, si, scene_name, cell_w, scene_header_h, a);
                    }
                    ui.end_row();

                    for (ti, track) in s.tracks.iter().enumerate() {
                        let is_selected = ti == s.selected_track;
                        track_header(ui, track, ti, header_w, cell_h, is_selected, a);
                        for si in 0..n_scenes {
                            let clip = track.clips.get(si).and_then(|c| c.as_ref());
                            clip_cell(ui, track, clip, ti, si, cell_w, cell_h, is_selected, a);
                        }
                        ui.end_row();
                    }

                    if let Some(g) = &s.groove {
                        groove_track_header(ui, g, header_w, cell_h, a);
                        for si in 0..n_scenes {
                            groove_cell(
                                ui,
                                g.clips.get(si).and_then(|c| c.as_ref()),
                                si,
                                n_tracks - 1,
                                cell_w,
                                cell_h,
                                a,
                            );
                        }
                        ui.end_row();
                    }
                });
        });
}

fn render_top_bar(ui: &mut Ui, t: &TransportSnapshot, a: &mut ClipGridActions) {
    let bar_rect = ui.available_rect_before_wrap();
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!("{}.{}", t.bar_beat.0, t.bar_beat.1))
                .size(theme::FONT_LARGE)
                .strong(),
        );
        ui.label(if t.metronome { "🔔" } else { "🔕" });
        ui.label(format!("BPM {:.1}", t.bpm));
        ui.separator();
        ui.label(format!("Q {}", t.quantize_bars));
        if ui.small_button("Q4").clicked() {
            a.set_quantize = Some(4);
        }
        if ui.small_button("Q1").clicked() {
            a.set_quantize = Some(1);
        }

        // Stop All centrado respecto a la barra completa, no pegado a la
        // izquierda: se avanza hasta la mitad exacta antes de dibujarlo.
        let btn_w = 92.0;
        let target_x = bar_rect.center().x - btn_w * 0.5;
        let cursor_x = ui.cursor().min.x;
        if target_x > cursor_x {
            ui.add_space(target_x - cursor_x);
        }
        if ui
            .add_sized(vec2(btn_w, 20.0), egui::Button::new("■ Stop All"))
            .on_hover_text("Detener todos los clips y la grabación")
            .clicked()
        {
            a.stop_all = true;
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if t.rec_queued {
                let c = 4_i32 - (t.beat_in_bar as i32 % 4);
                ui.label(
                    RichText::new(format!("● REC {}", c))
                        .color(theme::RED())
                        .strong(),
                );
            }
        });
    });
}

/// Dos cuadrados en el vértice del grid: pistas (+/−) y escenas (+/−).
/// Cada cuadrado se parte en dos mitades clicables.
fn corner_controls(ui: &mut Ui, w: f32, h: f32, a: &mut ClipGridActions) {
    let (cell, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    let sq = (h - 2.0).clamp(20.0, 34.0);
    let top = cell.top() + (h - sq) * 0.5;
    let tracks_rect = Rect::from_min_size(Pos2::new(cell.left(), top), Vec2::splat(sq));
    let scenes_rect = tracks_rect.translate(Vec2::new(sq + 6.0, 0.0));

    let tracks = ui.interact(
        tracks_rect,
        ui.id().with("clip_corner_tracks"),
        Sense::click(),
    );
    let scenes = ui.interact(
        scenes_rect,
        ui.id().with("clip_corner_scenes"),
        Sense::click(),
    );

    let p = ui.painter();
    for (rect, top_lbl, bot_lbl, tip_top, tip_bot, resp, top_action, bot_action) in [
        (
            tracks_rect,
            "+",
            "−",
            "Añadir pista al final",
            "Eliminar la pista seleccionada",
            &tracks,
            0u8,
            1u8,
        ),
        (
            scenes_rect,
            "+",
            "−",
            "Añadir escena al final",
            "Eliminar la escena seleccionada",
            &scenes,
            2u8,
            3u8,
        ),
    ] {
        p.rect_filled(rect, 4.0, theme::TRACK_HEADER_BG());
        p.rect_stroke(rect, 4.0, Stroke::new(1.0, theme::GRID_LINE()));
        let mid = rect.center().y;
        let hover = resp.hover_pos();
        let top_hover = hover.map(|pos| pos.y < mid).unwrap_or(false);
        let bot_hover = hover.map(|pos| pos.y >= mid).unwrap_or(false);
        if top_hover {
            p.rect_filled(
                Rect::from_min_max(rect.min, Pos2::new(rect.max.x, mid)),
                4.0,
                Color32::from_rgba_unmultiplied(
                    crate::theme::theme().state_play.r(),
                    crate::theme::theme().state_play.g(),
                    crate::theme::theme().state_play.b(),
                    26,
                ),
            );
        }
        if bot_hover {
            p.rect_filled(
                Rect::from_min_max(Pos2::new(rect.min.x, mid), rect.max),
                4.0,
                Color32::from_rgba_unmultiplied(
                    crate::theme::theme().state_rec.r(),
                    crate::theme::theme().state_rec.g(),
                    crate::theme::theme().state_rec.b(),
                    26,
                ),
            );
        }
        p.line_segment(
            [
                Pos2::new(rect.left() + 4.0, mid),
                Pos2::new(rect.right() - 4.0, mid),
            ],
            Stroke::new(1.0, theme::GRID_LINE()),
        );
        p.text(
            Pos2::new(rect.center().x, rect.top() + rect.height() * 0.25),
            Align2::CENTER_CENTER,
            top_lbl,
            FontId::proportional(13.0),
            theme::TEXT_COLOR(),
        );
        p.text(
            Pos2::new(rect.center().x, rect.top() + rect.height() * 0.75),
            Align2::CENTER_CENTER,
            bot_lbl,
            FontId::proportional(13.0),
            theme::TEXT_COLOR(),
        );

        let tip = if top_hover {
            tip_top
        } else if bot_hover {
            tip_bot
        } else {
            ""
        };
        if !tip.is_empty() {
            ui.ctx()
                .data_mut(|d| d.insert_temp(egui::Id::new("hover_hint"), tip.to_string()));
            resp.clone().on_hover_text(tip);
        }
        if resp.clicked() {
            if let Some(pos) = resp.interact_pointer_pos() {
                let action = if pos.y < mid { top_action } else { bot_action };
                match action {
                    0 => a.add_track = true,
                    1 => a.remove_track = true,
                    2 => a.add_scene = true,
                    _ => a.remove_scene = Some(usize::MAX),
                }
            }
        }
    }
}

fn scene_header(ui: &mut Ui, si: usize, scene_name: &str, w: f32, h: f32, a: &mut ClipGridActions) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    ui.painter()
        .rect_filled(rect, 3.0, crate::theme::theme().surface_2);
    ui.painter()
        .rect_stroke(rect, 4.0, Stroke::new(1.0, theme::GRID_LINE()));

    let label = if scene_name.trim().is_empty() {
        format!("Escena {}", si + 1)
    } else {
        scene_name.to_string()
    };
    ui.painter().text(
        rect.left_center() + Vec2::new(6.0, 0.0),
        Align2::LEFT_CENTER,
        label,
        crate::theme::semibold_font(theme::FONT_LARGE),
        theme::TEXT_COLOR(),
    );

    let btn_rect = Rect::from_min_size(
        rect.right_center() - Vec2::new(24.0, 10.0),
        Vec2::new(18.0, 18.0),
    );
    ui.painter()
        .rect_filled(btn_rect, 3.0, crate::theme::theme().surface_3);
    ui.painter()
        .rect_stroke(btn_rect, 3.0, Stroke::new(1.0, theme::GRID_LINE()));
    ui.painter().text(
        btn_rect.center(),
        Align2::CENTER_CENTER,
        "▶",
        FontId::proportional(11.0),
        theme::TEXT_COLOR(),
    );

    if resp.hover_pos().is_some_and(|p| btn_rect.contains(p)) {
        let text = if lanzadera_core::prefs::get(&lanzadera_core::prefs::RECORD_ON_SCENE) {
            "▶ Lanzar escena: reproduce sus clips y graba en la pista armada si su ranura está vacía"
        } else {
            "▶ Lanzar escena: solo reproduce sus clips (no graba)"
        };
        ui.ctx().data_mut(|d| {
            d.insert_temp(
                egui::Id::new("hover_hint"),
                crate::view::HoverHint::simple(text),
            )
        });
    }
    if resp.clicked() {
        if let Some(pos) = resp.interact_pointer_pos() {
            if btn_rect.contains(pos) {
                a.launch_scene = Some(si);
            }
        }
    }

    if resp.hovered() {
        ui.painter().rect_filled(
            rect,
            4.0,
            Color32::from_rgba_unmultiplied(
                crate::theme::theme().state_play.r(),
                crate::theme::theme().state_play.g(),
                crate::theme::theme().state_play.b(),
                18,
            ),
        );
    }
    resp.context_menu(|ui| {
        let del = ui.button("🗑 Eliminar escena");
        if del.hovered() {
            ui.ctx().data_mut(|d| {
                d.insert_temp(
                    egui::Id::new("hover_hint"),
                    "Eliminar esta escena".to_string(),
                )
            });
        }
        if del.clicked() {
            a.remove_scene = Some(si);
            ui.close_menu();
        }
        let add = ui.button("+ Añadir escena");
        if add.hovered() {
            ui.ctx().data_mut(|d| {
                d.insert_temp(
                    egui::Id::new("hover_hint"),
                    "Añadir una nueva escena".to_string(),
                )
            });
        }
        if add.clicked() {
            a.add_scene = true;
            ui.close_menu();
        }
    });
}

fn track_header(
    ui: &mut Ui,
    t: &TrackSnapshot,
    track_idx: usize,
    w: f32,
    h: f32,
    is_selected: bool,
    a: &mut ClipGridActions,
) {
    let (outer, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    let p = ui.painter();

    // Fondo de la cabecera de pista.
    p.rect_filled(outer, 2.0, theme::TRACK_HEADER_BG());

    // Color de pista solo en la zona superior (donde está el nombre, hasta antes
    // del área de faders): tinta sutil para legibilidad sobre el fondo.
    let name_h = h.min(22.0); // altura fija pero acotada al height total
    if name_h > 0.0 {
        p.rect_filled(
            Rect::from_min_size(outer.min, Vec2::new(w, name_h)),
            0.0,
            t.color,
        );
    }

    // Barra lateral de 5px con el color completo (siempre visible).
    p.rect_filled(
        Rect::from_min_size(outer.min, Vec2::new(5.0, h)),
        2.0,
        t.color,
    );
    p.rect_stroke(
        outer.shrink(0.5),
        2.0,
        Stroke::new(
            if is_selected { 1.5 } else { 1.0 },
            if is_selected {
                crate::theme::theme().accent_gold
            } else {
                t.color.gamma_multiply(0.35)
            },
        ),
    );

    p.text(
        Pos2::new(outer.left() + 10.0, outer.top() + 6.0),
        Align2::LEFT_TOP,
        &t.name,
        crate::theme::semibold_font(theme::FONT_LARGE),
        crate::bitwig::text_on(t.color),
    );

    let m = Rect::from_min_size(
        Pos2::new(outer.left() + 10.0, outer.bottom() - 8.0),
        Vec2::new(w - 16.0, 4.0),
    );
    p.rect_filled(m, 1.0, theme::METER_BG());
    let meter = t.meter_level.clamp(0.0, 1.0);
    let meter_col = if meter > 0.85 {
        crate::theme::theme().meter_high
    } else {
        theme::METER_FILL()
    };
    p.rect_filled(
        Rect::from_min_size(m.min, Vec2::new(m.width() * meter, 4.0)),
        1.0,
        meter_col,
    );

    let bw = 22.0;
    let bh = 18.0;
    let y = outer.top() + 26.0;
    let x0 = outer.left() + 10.0;

    let arm = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(bw, bh));
    let mute = arm.translate(Vec2::new(bw + 3.0, 0.0));
    let solo = mute.translate(Vec2::new(bw + 3.0, 0.0));
    let stop = solo.translate(Vec2::new(bw + 3.0, 0.0));

    for (r, label, active, col) in [
        (arm, "●", t.armed, crate::theme::theme().state_rec),
        (mute, "M", t.muted, crate::theme::theme().state_trigger),
        (solo, "S", t.soloed, crate::theme::theme().state_stop),
    ] {
        let fill = if active {
            col
        } else {
            crate::theme::theme().surface_3
        };
        let txt = if active && label == "M" {
            crate::theme::theme().surface_0
        } else {
            theme::TEXT_COLOR()
        };
        p.rect_filled(r, 3.0, fill);
        p.rect_stroke(r, 3.0, Stroke::new(1.0, theme::GRID_LINE()));
        p.text(
            r.center(),
            Align2::CENTER_CENTER,
            label,
            FontId::proportional(10.0),
            txt,
        );
    }
    p.rect_filled(stop, 3.0, crate::theme::theme().surface_3);
    p.rect_stroke(stop, 3.0, Stroke::new(1.0, theme::GRID_LINE()));
    p.text(
        stop.center(),
        Align2::CENTER_CENTER,
        "■",
        FontId::proportional(10.0),
        theme::TEXT_COLOR(),
    );

    if resp.hovered() {
        // Al recorrer pistas con el ratón, el Inspector ya muestra los
        // parámetros de esa pista; no hace falta hacer click primero.
        a.hover_track = Some(track_idx);
        if let Some(pos) = ui.ctx().pointer_hover_pos() {
            let tip = if arm.contains(pos) {
                "Armar pista para grabar"
            } else if mute.contains(pos) {
                "Silenciar pista (Mute)"
            } else if solo.contains(pos) {
                "Solo: escuchar solo esta pista"
            } else if stop.contains(pos) {
                "Detener clips de esta pista"
            } else {
                "Pista: clic para seleccionar (doble clic renombra)"
            };
            ui.ctx()
                .data_mut(|d| d.insert_temp(egui::Id::new("hover_hint"), tip.to_string()));
        }
    }
    if resp.clicked() {
        // Cualquier clic izquierdo en la cabecera enfoca la pista (también si
        // cae sobre M/S/R/Stop), para que el Inspector muestre sus parámetros.
        a.select_track = Some(track_idx);
        if let Some(pos) = resp.interact_pointer_pos() {
            if arm.contains(pos) {
                a.toggle_arm = Some(track_idx);
            } else if mute.contains(pos) {
                a.toggle_mute = Some(track_idx);
            } else if solo.contains(pos) {
                a.toggle_solo = Some(track_idx);
            } else if stop.contains(pos) {
                a.stop_track = Some(track_idx);
            }
        }
    }
}

fn groove_track_header(
    ui: &mut Ui,
    g: &GrooveSnapshotRow,
    w: f32,
    h: f32,
    a: &mut ClipGridActions,
) {
    let (outer, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    let p = ui.painter();
    let accent = crate::theme::theme().state_trigger;
    p.rect_filled(outer, 2.0, theme::TRACK_HEADER_BG());
    p.rect_filled(
        Rect::from_min_size(outer.min, Vec2::new(5.0, h)),
        2.0,
        accent,
    );
    p.rect_stroke(outer.shrink(0.5), 2.0, Stroke::new(1.0, theme::GRID_LINE()));
    p.text(
        Pos2::new(outer.left() + 10.0, outer.top() + 10.0),
        Align2::LEFT_TOP,
        &g.name,
        FontId::proportional(theme::FONT_MEDIUM),
        theme::TEXT_COLOR(),
    );
    p.text(
        Pos2::new(outer.left() + 10.0, outer.top() + 30.0),
        Align2::LEFT_TOP,
        "Groove Machine",
        FontId::proportional(theme::FONT_SMALL),
        theme::BADGE_TEXT(),
    );

    if resp.hovered() {
        a.hover_groove = true;
        ui.painter().rect_stroke(
            outer.shrink(0.5),
            2.0,
            Stroke::new(1.2, crate::theme::theme().accent_gold),
        );
    }
    // ARM button, same recording logic as normal tracks; no layout redesign.
    let arm = Rect::from_min_size(
        Pos2::new(outer.left() + 10.0, outer.bottom() - 22.0),
        Vec2::new(22.0, 18.0),
    );
    p.rect_filled(
        arm,
        3.0,
        if g.armed {
            crate::theme::theme().state_rec
        } else {
            crate::theme::theme().surface_3
        },
    );
    p.rect_stroke(arm, 3.0, Stroke::new(1.0, theme::GRID_LINE()));
    p.text(
        arm.center(),
        Align2::CENTER_CENTER,
        "●",
        FontId::proportional(10.0),
        theme::TEXT_COLOR(),
    );
    let mute = arm.translate(Vec2::new(25.0, 0.0));
    let solo = mute.translate(Vec2::new(25.0, 0.0));
    for (r, label, active, col) in [
        (mute, "M", g.muted, crate::theme::theme().state_trigger),
        (solo, "S", g.soloed, crate::theme::theme().state_stop),
    ] {
        let fill = if active {
            col
        } else {
            crate::theme::theme().surface_3
        };
        p.rect_filled(r, 3.0, fill);
        p.rect_stroke(r, 3.0, Stroke::new(1.0, theme::GRID_LINE()));
        p.text(
            r.center(),
            Align2::CENTER_CENTER,
            label,
            FontId::proportional(10.0),
            if active {
                crate::bitwig::text_on(col)
            } else {
                theme::TEXT_COLOR()
            },
        );
    }
    if resp.clicked() {
        a.select_groove = true;
        if let Some(pos) = resp.interact_pointer_pos() {
            if arm.contains(pos) {
                a.toggle_arm_groove = true;
            }
            a.toggle_mute_groove |= mute.contains(pos);
            a.toggle_solo_groove |= solo.contains(pos);
        }
    }
}

fn groove_cell(
    ui: &mut Ui,
    c: Option<&ClipSnapshot>,
    si: usize,
    track_idx: usize,
    w: f32,
    h: f32,
    a: &mut ClipGridActions,
) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click_and_drag());
    let state = c.map(|x| x.state).unwrap_or(ClipStateView::Empty);
    // Groove slots keep their amber identity but follow the same Clip Launch
    // states: el clip grabado se ve sonando/grabando igual que en una pista normal.
    let bg = match state {
        ClipStateView::Playing => Color32::from_rgb(52, 84, 54),
        ClipStateView::Triggered | ClipStateView::RecQueued => Color32::from_rgb(92, 68, 32),
        ClipStateView::Recording | ClipStateView::Overdubbing => Color32::from_rgb(102, 44, 38),
        _ if c.is_some() => Color32::from_rgb(58, 46, 28),
        _ => crate::theme::theme().surface_0,
    };
    ui.painter().rect_filled(rect, 4.0, theme::CLIP_BORDER());
    ui.painter().rect_filled(rect.shrink(1.0), 4.0, bg);
    let label = c.map(|x| x.name.as_str()).unwrap_or("—");
    ui.painter().text(
        rect.min + Vec2::new(6.0, 4.0),
        Align2::LEFT_TOP,
        label,
        FontId::proportional(theme::FONT_SMALL),
        theme::TEXT_COLOR(),
    );
    if let Some(x) = c {
        // Icono 4x4 pads
        let area = Rect::from_min_max(
            pos2(rect.left() + 8.0, rect.top() + 16.0),
            pos2(rect.right() - 6.0, rect.bottom() - 10.0),
        );
        let pad = 2.0;
        let cols = 4.0;
        let rows = 4.0;
        let cell_w = ((area.width() - pad * (cols - 1.0)) / cols).max(3.0);
        let cell_h = ((area.height() - pad * (rows - 1.0)) / rows).max(3.0);
        let grid_w = cell_w * cols + pad * (cols - 1.0);
        let grid_h = cell_h * rows + pad * (rows - 1.0);
        let ox = area.left() + (area.width() - grid_w) * 0.5;
        let oy = area.top() + (area.height() - grid_h) * 0.5;
        for r in 0..4 {
            for cc in 0..4 {
                let x0 = ox + cc as f32 * (cell_w + pad);
                let y0 = oy + r as f32 * (cell_h + pad);
                let cell = Rect::from_min_size(pos2(x0, y0), Vec2::new(cell_w, cell_h));
                let on = (r + cc) % 2 == 0;
                let col = if on {
                    x.color.gamma_multiply(0.85)
                } else {
                    crate::theme::theme().border
                };
                ui.painter().rect_filled(cell, 2.0, col);
            }
        }
        // Longitud real del `PatternSequenceClip` (patrones + FX), no el `loop_bars` heredado.
        let bars = x.loop_bars.max(1);
        ui.painter().text(
            pos2(rect.max.x - 4.0, rect.max.y - 3.0),
            Align2::RIGHT_BOTTOM,
            format!("{bars}c"),
            FontId::proportional(8.0),
            theme::BADGE_TEXT(),
        );
        if x.loop_steps_len > 1 {
            paint_loop_step_dots(ui, rect, x.loop_steps_len, x.loop_steps_mask, x.current_loop_pass, theme::PROGRESS_FILL());
        }
    }
    if resp.hovered() {
        ui.painter().rect_filled(
            rect.shrink(0.5),
            4.0,
            Color32::from_rgba_unmultiplied(
                crate::theme::theme().state_trigger.r(),
                crate::theme::theme().state_trigger.g(),
                crate::theme::theme().state_trigger.b(),
                28,
            ),
        );
    }
    // Arrastre interno de clips Groove (drag source)
    let has_clip = c.is_some();
    if has_clip && resp.drag_started_by(egui::PointerButton::Primary) {
        egui::DragAndDrop::set_payload(
            ui.ctx(),
            ClipDragPayload {
                track: track_idx,
                scene: si,
            },
        );
    }
    let dragging_clip = egui::DragAndDrop::has_payload_of_type::<ClipDragPayload>(ui.ctx());
    // Drop target: solo ranura vacía de pista Groove (G)
    if dragging_clip && c.is_none() {
        let can_drop = ui.rect_contains_pointer(rect);
        if can_drop {
            let copy_mode = ui.input(|i| i.modifiers.alt);
            let stroke_col = if copy_mode { theme::PROGRESS_FILL() } else { theme::TEXT_COLOR() };
            ui.painter().rect_stroke(rect.shrink(1.0), 4.0, Stroke::new(2.0, stroke_col));
            if copy_mode {
                ui.painter().text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    "Copiar",
                    FontId::proportional(theme::FONT_SMALL),
                    stroke_col,
                );
            }
            if ui.input(|i| i.pointer.any_released()) {
                if let Some(src) = egui::DragAndDrop::take_payload::<ClipDragPayload>(ui.ctx()) {
                    if src.track != track_idx || src.scene != si {
                        a.move_clip = Some((src.track, src.scene, track_idx, si, copy_mode));
                    }
                }
            }
        }
    }

    // Groove slots: doble clic abre editor groove (piano roll groove)
    let double_clicked = resp.double_clicked() && !resp.dragged();
    if double_clicked {
        if c.is_some() {
            a.open_groove_editor = Some((track_idx, si));
        } else {
            a.select_clip = Some((track_idx, si));
            a.create_and_record_clip = Some((track_idx, si));
        }
    } else if resp.clicked() && !resp.dragged() {
        a.select_clip = Some((track_idx, si));
        if c.is_none() {
            // Same armed `Groove` + empty slot logic as normal tracks; `view` starts `Record`.
            a.create_and_record_clip = Some((track_idx, si));
        } else {
            a.toggle_clip = Some((track_idx, si));
        }
    }
    resp.context_menu(|ui| {
        let has_clip = c.is_some();
        if has_clip && ui.button("Editor Groove").clicked() {
            a.open_groove_editor = Some((track_idx, si));
            ui.close_menu();
        }
        if !has_clip && ui.button("+ Crear clip").clicked() {
            a.create_and_record_clip = Some((track_idx, si));
            ui.close_menu();
        }
        ui.separator();
        if has_clip && ui.button("Copiar").clicked() {
            a.copy_clip = Some((track_idx, si));
            ui.close_menu();
        }
        if has_clip && ui.button("Cortar").clicked() {
            a.cut_clip = Some((track_idx, si));
            ui.close_menu();
        }
        let can_paste = ui.ctx().data(|d| {
            d.get_temp::<bool>(egui::Id::new("clip_clipboard_has"))
                .unwrap_or(false)
        });
        if ui
            .add_enabled(can_paste, egui::Button::new("Pegar"))
            .clicked()
        {
            a.paste_clip = Some((track_idx, si));
            ui.close_menu();
        }
        if has_clip && ui.button("Duplicar").clicked() {
            a.duplicate_clip = Some((track_idx, si));
            ui.close_menu();
        }
        if has_clip && ui.button("🗑 Borrar clip").clicked() {
            a.delete_clip = Some((track_idx, si));
            ui.close_menu();
        }
        ui.separator();
        if ui.button("◎ Seleccionar").clicked() {
            a.select_clip = Some((track_idx, si));
            ui.close_menu();
        }
    });
}

fn clip_cell(
    ui: &mut Ui,
    t: &TrackSnapshot,
    c: Option<&ClipSnapshot>,
    ti: usize,
    si: usize,
    w: f32,
    h: f32,
    is_selected_track: bool,
    a: &mut ClipGridActions,
) {
    let has_clip = c.is_some();
    let st = c.map(|x| x.state).unwrap_or(ClipStateView::Empty);
    let clip_muted = c.map(|x| x.muted).unwrap_or(false);
    let drag_id = egui::Id::new(("clip_drag", ti, si));
    let payload = ClipDragPayload {
        track: ti,
        scene: si,
    };
    let is_drag_source = ui.ctx().is_being_dragged(drag_id);

    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click_and_drag());

    let track_tint = Color32::from_rgb(t.color[0], t.color[1], t.color[2]);
    let mut bg = if !has_clip {
        // Celda vacía plana, como en Bitwig.
        Color32::from_rgb(38, 38, 40)
    } else {
        let base = match st {
            ClipStateView::Empty => theme::CLIP_BG_STOPPED(),
            ClipStateView::Playing => theme::CLIP_BG_PLAYING(),
            ClipStateView::Triggered | ClipStateView::RecQueued => theme::CLIP_BG_TRIGGERED(),
            ClipStateView::Recording | ClipStateView::Overdubbing => theme::CLIP_BG_RECORDING(),
            ClipStateView::Stopping => theme::CLIP_BG_STOPPED(),
        };
        // Mezcla el color de pista en el fondo del clip para identidad visual.
        Color32::from_rgb(
            ((base.r() as u16 * 72 + track_tint.r() as u16 * 28) / 100) as u8,
            ((base.g() as u16 * 72 + track_tint.g() as u16 * 28) / 100) as u8,
            ((base.b() as u16 * 72 + track_tint.b() as u16 * 28) / 100) as u8,
        )
    };
    if clip_muted {
        bg = Color32::from_rgb(bg.r() / 2, bg.g() / 2, bg.b() / 2);
    }

    // Fondo/borde base (el contenido se atenúa si estamos arrastrando esta celda)
    let alpha_mul = if is_drag_source { 0.35 } else { 1.0 };
    let paint = |col: Color32| -> Color32 {
        Color32::from_rgba_unmultiplied(
            col.r(),
            col.g(),
            col.b(),
            ((col.a() as f32) * alpha_mul) as u8,
        )
    };
    let border = if is_selected_track {
        crate::theme::theme().accent_gold
    } else {
        if has_clip {
            track_tint.gamma_multiply(0.7)
        } else {
            crate::theme::theme().border
        }
    };
    let border_w = if is_selected_track { 1.5 } else { 1.0 };
    ui.painter().rect_filled(rect, 4.0, paint(border));
    ui.painter()
        .rect_filled(rect.shrink(border_w), 4.0, paint(bg));
    // Banda fina de color de pista en el borde superior del clip.
    if has_clip {
        let stripe = Rect::from_min_size(
            rect.shrink(border_w).min,
            Vec2::new(rect.width() - border_w * 2.0, 24.0),
        );
        ui.painter()
            .rect_filled(stripe, 0.0, paint(track_tint));
    }

    let btn = Rect::from_min_size(rect.min + Vec2::new(4.0, 4.0), Vec2::new(18.0, 18.0));
    let YELLOW: Color32 = crate::theme::theme().state_trigger;
    const YELLOW_DIM: Color32 = Color32::from_rgb(110, 90, 30);
    let GREEN: Color32 = crate::theme::theme().state_play;
    let REC_RED: Color32 = crate::theme::theme().state_rec;
    let IDLE: Color32 = crate::theme::theme().text_secondary;
    let time = ui.input(|i| i.time) as f32;
    let blink_on = (time * 5.0).sin() > 0.0;
    let blinking = has_clip && matches!(st, ClipStateView::Triggered | ClipStateView::RecQueued);
    let (sym, col) = if !has_clip {
        (
            if t.armed { "●" } else { "■" },
            if t.armed { REC_RED } else { IDLE },
        )
    } else {
        match st {
            ClipStateView::Empty => ("■", IDLE),
            ClipStateView::Playing => ("▶", GREEN),
            ClipStateView::Stopping => ("■", crate::theme::theme().state_stop),
            ClipStateView::Recording | ClipStateView::Overdubbing => ("●", REC_RED),
            ClipStateView::RecQueued => ("●", if blink_on { YELLOW } else { YELLOW_DIM }),
            ClipStateView::Triggered => ("▶", if blink_on { YELLOW } else { YELLOW_DIM }),
        }
    };
    if blinking {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(50));
    }

    // Botón de estado: indicador + control de transporte/grabación.
    ui.painter()
        .rect_filled(btn, 3.0, paint(Color32::from_rgb(24, 25, 28)));
    ui.painter()
        .rect_stroke(btn, 3.0, Stroke::new(1.0, paint(theme::GRID_LINE())));
    ui.painter().text(
        btn.center(),
        Align2::CENTER_CENTER,
        sym,
        FontId::proportional(11.0),
        paint(col),
    );

    if let Some(x) = c {
        let name_col = if x.muted {
            theme::TEXT_COLOR().gamma_multiply(0.55)
        } else {
            theme::TEXT_COLOR()
        };
        ui.painter().text(
            rect.min + Vec2::new(26.0, 5.0),
            Align2::LEFT_TOP,
            &x.name,
            FontId::proportional(theme::FONT_BASE),
            paint(name_col),
        );
        // Leyenda Audio/MIDI arriba al centro; se corre si el nombre es largo.
        if matches!(x.kind_label, "Audio" | "MIDI") {
            let name_w = ui.fonts(|f| {
                f.layout_no_wrap(
                    x.name.clone(),
                    FontId::proportional(theme::FONT_BASE),
                    Color32::WHITE,
                )
                .size()
                .x
            });
            let cx = rect.center().x.max(rect.left() + 26.0 + name_w + 18.0);
            {
                ui.painter().text(
                    Pos2::new(cx.min(rect.right() - 16.0), rect.top() + 5.0),
                    Align2::CENTER_TOP,
                    x.kind_label,
                    FontId::proportional(9.0),
                    paint(crate::bitwig::text_on(track_tint)),
                );
            }
        }
        if x.muted {
            ui.painter().text(
                rect.right_top() + Vec2::new(-28.0, 4.0),
                Align2::RIGHT_TOP,
                "M",
                FontId::monospace(9.0),
                paint(crate::theme::theme().state_stop),
            );
        }

        if x.is_groove {
            // Icono 4x4 pads para clips Groove
            let area = Rect::from_min_max(
                Pos2::new(rect.left() + 26.0, rect.top() + 18.0),
                Pos2::new(rect.right() - 6.0, rect.bottom() - 12.0),
            );
            let pad = 2.0;
            let cols = 4.0;
            let rows = 4.0;
            let cell_w = ((area.width() - pad * (cols - 1.0)) / cols).max(4.0);
            let cell_h = ((area.height() - pad * (rows - 1.0)) / rows).max(4.0);
            let grid_w = cell_w * cols + pad * (cols - 1.0);
            let grid_h = cell_h * rows + pad * (rows - 1.0);
            let ox = area.left() + (area.width() - grid_w) * 0.5;
            let oy = area.top() + (area.height() - grid_h) * 0.5;
            for r in 0..4 {
                for c in 0..4 {
                    let x0 = ox + c as f32 * (cell_w + pad);
                    let y0 = oy + r as f32 * (cell_h + pad);
                    let cell = Rect::from_min_size(Pos2::new(x0, y0), Vec2::new(cell_w, cell_h));
                    let on = (r + c) % 2 == 0;
                    let col = if on {
                        x.color.gamma_multiply(0.85)
                    } else {
                        crate::theme::theme().border
                    };
                    ui.painter().rect_filled(cell, 2.0, paint(col));
                }
            }
        } else if !x.notes.is_empty()
            && lanzadera_core::prefs::get(&lanzadera_core::prefs::MIDI_CLIP_ROLL)
        {
            // Mini piano roll, como los clips MIDI de Bitwig.
            let area = Rect::from_min_max(
                Pos2::new(rect.left() + 4.0, rect.top() + 26.0),
                Pos2::new(rect.right() - 4.0, (rect.bottom() - 20.0).max(rect.top() + 30.0)),
            );
            let lo = x.notes.iter().map(|n| n.2).min().unwrap_or(48);
            let hi = x.notes.iter().map(|n| n.2).max().unwrap_or(72);
            // Al menos una octava, para que un solo tono no llene todo el clip.
            let span = f32::from(hi - lo).max(11.0) + 1.0;
            let base = f32::from(lo) - (span - f32::from(hi - lo) - 1.0) * 0.5;
            let h = (area.height() / span).clamp(1.5, 5.0);
            let col = paint(Color32::from_rgb(232, 234, 238));
            for &(a, b, note) in &x.notes {
                let y = area.bottom() - (f32::from(note) - base + 0.5) / span * area.height();
                let x0 = area.left() + a * area.width();
                let x1 = (area.left() + b * area.width() - 0.5).max(x0 + 1.5);
                ui.painter().rect_filled(
                    Rect::from_min_max(Pos2::new(x0, y - h * 0.5), Pos2::new(x1, y + h * 0.5)),
                    0.0,
                    col,
                );
            }
        } else if !x.peaks.is_empty() {
            let wv_l = rect.left() + 24.0;
            let wv_t = rect.top() + 18.0;
            let wv_r = (rect.right() - 4.0).max(wv_l + 10.0);
            let wv_b = (rect.bottom() - 12.0).max(wv_t + 10.0);
            let wv = Rect::from_min_max(Pos2::new(wv_l, wv_t), Pos2::new(wv_r, wv_b));
            let wc = Color32::from_rgb(
                x.color.r().saturating_add(90),
                x.color.g().saturating_add(90),
                x.color.b().saturating_add(90),
            );
            let head = if x.progress > 0.0 {
                Some(x.progress)
            } else {
                None
            };
            crate::waveform::paint_cell(ui.painter(), wv, &x.peaks, head, paint(wc));
        }

        let pr = Rect::from_min_size(
            Pos2::new(rect.left() + 4.0, rect.bottom() - 10.0),
            Vec2::new(rect.width() - 8.0, 4.0),
        );
        ui.painter().rect_filled(pr, 2.0, paint(theme::GRID_LINE()));
        ui.painter().rect_filled(
            Rect::from_min_size(
                pr.min,
                Vec2::new(pr.width() * x.progress.clamp(0.0, 1.0), 4.0),
            ),
            2.0,
            paint(theme::PROGRESS_FILL()),
        );

        if x.loop_steps_len > 1 {
            paint_loop_step_dots(ui, rect, x.loop_steps_len, x.loop_steps_mask, x.current_loop_pass, theme::PROGRESS_FILL());
        }

        ui.painter().text(
            rect.right_bottom() + Vec2::new(-4.0, -9.0),
            Align2::RIGHT_BOTTOM,
            format!("{}b Q{}", x.loop_bars, x.quantize_bars),
            FontId::monospace(9.0),
            paint(Color32::from_rgb(235, 236, 240)),
        );

        if let Some(icon) = x.follow_icon {
            ui.painter().text(
                rect.right_bottom() + Vec2::new(-4.0, -14.0),
                Align2::RIGHT_BOTTOM,
                icon,
                FontId::monospace(10.0),
                paint(theme::BADGE_TEXT()),
            );
        }
    } else if t.armed {
        ui.painter().text(
            rect.left_center() + Vec2::new(6.0, 0.0),
            Align2::LEFT_CENTER,
            "●",
            FontId::proportional(theme::FONT_SMALL),
            paint(theme::RED()),
        );
    }

    // Arrastre interno de clips (solo si la celda tiene clip)
    if has_clip && resp.drag_started_by(egui::PointerButton::Primary) {
        egui::DragAndDrop::set_payload(ui.ctx(), payload);
    }
    let dragging_clip = egui::DragAndDrop::has_payload_of_type::<ClipDragPayload>(ui.ctx());
    let dragging_file =
        egui::DragAndDrop::has_payload_of_type::<crate::view::BrowserFile>(ui.ctx());

    if resp.hovered() && !dragging_clip && !dragging_file {
        ui.painter().rect_filled(
            rect.shrink(0.5),
            4.0,
            Color32::from_rgba_unmultiplied(
                crate::theme::theme().state_play.r(),
                crate::theme::theme().state_play.g(),
                crate::theme::theme().state_play.b(),
                14,
            ),
        );
    }

    // Destino de drop de clip interno
    if dragging_clip {
        let can_drop = ui.rect_contains_pointer(rect);
        if can_drop {
            let copy_mode = ui.input(|i| i.modifiers.alt);
            let stroke_col = if copy_mode {
                theme::PROGRESS_FILL()
            } else {
                crate::bitwig::text_on(track_tint)
            };
            ui.painter()
                .rect_stroke(rect.shrink(1.0), 4.0, Stroke::new(2.0, stroke_col));
            if copy_mode {
                ui.painter().text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    "Copiar",
                    FontId::proportional(theme::FONT_SMALL),
                    stroke_col,
                );
            }
            if ui.input(|i| i.pointer.any_released()) {
                if let Some(src) = egui::DragAndDrop::take_payload::<ClipDragPayload>(ui.ctx()) {
                    if src.track != ti || src.scene != si {
                        a.move_clip = Some((src.track, src.scene, ti, si, copy_mode));
                    }
                }
            }
        }
    }

    // ── Interacciones (click/double/right) ──
    // El cuerpo del clip solo selecciona/enfoca. Play/rec se dispara desde el
    // botón de estado (esquina superior izquierda). Evita disparar al terminar drag.
    let clicked = resp.clicked() && !resp.dragged();
    let double_clicked = resp.double_clicked() && !resp.dragged();
    if double_clicked {
        if has_clip {
            a.open_piano_roll = Some((ti, si));
        } else {
            a.select_clip = Some((ti, si));
            a.create_clip = Some((ti, si));
        }
    } else if clicked {
        ui.ctx().memory_mut(|m| {
            if let Some(id) = m.focused() {
                m.surrender_focus(id);
            }
        });
        if let Some(pos) = resp.interact_pointer_pos() {
            if btn.contains(pos) {
                if has_clip {
                    a.toggle_clip = Some((ti, si));
                } else if t.armed {
                    a.create_and_record_clip = Some((ti, si));
                } else {
                    a.create_clip = Some((ti, si));
                }
            } else {
                a.select_clip = Some((ti, si));
            }
        }
    }

    resp.context_menu(|ui| {
        if has_clip {
            if c.as_ref().map(|x| x.is_groove).unwrap_or(false) {
                if ui.button("Editor Groove").clicked() {
                    a.open_groove_editor = Some((ti, si));
                    ui.close_menu();
                }
            } else {
                if ui.button("Piano Roll").clicked() {
                    a.open_piano_roll = Some((ti, si));
                    ui.close_menu();
                }
            }
        }
        if !has_clip && ui.button("+ Crear clip").clicked() {
            a.create_clip = Some((ti, si));
            ui.close_menu();
        }
        if ui.button("📂 Cargar audio/MIDI…").clicked() {
            a.open_audio_modal = Some((ti, si));
            ui.close_menu();
        }
        ui.separator();
        if has_clip && ui.button("Copiar").clicked() {
            a.copy_clip = Some((ti, si));
            ui.close_menu();
        }
        if has_clip && ui.button("Cortar").clicked() {
            a.cut_clip = Some((ti, si));
            ui.close_menu();
        }
        let can_paste = ui.ctx().data(|d| {
            d.get_temp::<bool>(egui::Id::new("clip_clipboard_has"))
                .unwrap_or(false)
        });
        if ui
            .add_enabled(can_paste, egui::Button::new("Pegar"))
            .clicked()
        {
            a.paste_clip = Some((ti, si));
            ui.close_menu();
        }
        if has_clip && ui.button("Duplicar").clicked() {
            a.duplicate_clip = Some((ti, si));
            ui.close_menu();
        }
        if has_clip && ui.button("🗑 Borrar clip").clicked() {
            a.delete_clip = Some((ti, si));
            ui.close_menu();
        }
        ui.separator();
        if ui.button("◎ Seleccionar").clicked() {
            a.select_clip = Some((ti, si));
            ui.close_menu();
        }
    });

    // Drop de archivos externos sobre la celda (browser/OS) o arrastre interno desde Browser.
    let dropped_files = ui.input(|i| i.raw.dropped_files.clone());
    let browser_hover = dragging_file && ui.rect_contains_pointer(rect);
    if browser_hover {
        ui.painter().rect_stroke(
            rect.shrink(1.0),
            4.0,
            Stroke::new(2.0, theme::PROGRESS_FILL()),
        );
        if ui.input(|i| i.pointer.any_released()) {
            if let Some(payload) =
                egui::DragAndDrop::take_payload::<crate::view::BrowserFile>(ui.ctx())
            {
                a.load_file = Some((ti, si, payload.0.clone()));
            }
        }
    }
    if resp.hovered() && !dropped_files.is_empty() {
        if let Some(f) = dropped_files.first() {
            if let Some(path) = &f.path {
                a.load_file = Some((ti, si, path.to_string_lossy().into_owned()));
            }
        }
    }
}

#[allow(dead_code)] // sustituida por waveform::paint_cell (C2b)
fn draw_mini_waveform(painter: &egui::Painter, rect: Rect, peaks: &[f32]) {
    if peaks.is_empty() || rect.width() < 2.0 {
        return;
    }
    let n = peaks.len();
    let mid = rect.center().y;
    let half = rect.height() * 0.5;
    let stroke = Stroke::new(1.0, theme::PROGRESS_FILL());
    for (i, p) in peaks.iter().enumerate() {
        let x = rect.left() + (i as f32 / (n - 1).max(1) as f32) * rect.width();
        let amp = p.abs().clamp(0.0, 1.0) * half;
        painter.line_segment([Pos2::new(x, mid - amp), Pos2::new(x, mid + amp)], stroke);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot() -> SessionSnapshot {
        let tracks = (0..3)
            .map(|i| TrackSnapshot {
                name: format!("Pista {}", i + 1),
                color: crate::theme::theme().state_play,
                armed: false,
                muted: false,
                soloed: false,
                meter_level: 0.0,
                clips: vec![None; 2],
            })
            .collect();
        SessionSnapshot {
            tracks,
            scene_count: 2,
            transport: TransportSnapshot {
                bpm: 120.0,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    fn nuevo_ctx() -> egui::Context {
        let ctx = egui::Context::default();
        crate::theme::apply(&ctx);
        ctx
    }

    fn pantalla() -> Rect {
        Rect::from_min_size(Pos2::ZERO, vec2(1600.0, 900.0))
    }

    /// Ejecuta un fotograma y devuelve las formas pintadas.
    fn paso(
        ctx: &egui::Context,
        snap: &SessionSnapshot,
        a: &mut ClipGridActions,
        eventos: Vec<egui::Event>,
    ) -> Vec<egui::epaint::ClippedShape> {
        let input = egui::RawInput {
            screen_rect: Some(pantalla()),
            events: eventos,
            ..Default::default()
        };
        let salida = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                render_session_matrix(ui, snap, a);
            });
        });
        salida.shapes
    }

    /// El ScrollArea y la barra superior necesitan un par de fotogramas para
    /// asentar su geometría antes de que la interacción sea fiable.
    fn asentar(ctx: &egui::Context, snap: &SessionSnapshot, a: &mut ClipGridActions) {
        let _ = paso(ctx, snap, a, Vec::new());
        let _ = paso(ctx, snap, a, Vec::new());
    }

    fn textos(shapes: &[egui::epaint::ClippedShape]) -> Vec<(String, Rect)> {
        fn recorrer(s: &egui::Shape, out: &mut Vec<(String, Rect)>) {
            match s {
                egui::Shape::Text(t) => {
                    out.push((t.galley.text().to_owned(), t.visual_bounding_rect()))
                }
                egui::Shape::Vec(v) => v.iter().for_each(|s| recorrer(s, out)),
                _ => {}
            }
        }
        let mut out = Vec::new();
        for cs in shapes {
            recorrer(&cs.shape, &mut out);
        }
        out
    }

    fn localizar(textos: &[(String, Rect)], glifo: &str) -> Vec<Rect> {
        let mut v: Vec<Rect> = textos
            .iter()
            .filter(|(s, _)| s == glifo)
            .map(|(_, r)| *r)
            .collect();
        v.sort_by(|a, b| a.center().x.total_cmp(&b.center().x));
        v
    }

    #[test]
    fn el_vertice_del_grid_ofrece_pistas_y_escenas() {
        let ctx = nuevo_ctx();
        let snap = snapshot();
        let mut a = ClipGridActions::default();
        asentar(&ctx, &snap, &mut a);
        let t = textos(&paso(&ctx, &snap, &mut a, Vec::new()));

        let mas = localizar(&t, "+");
        let menos = localizar(&t, "−");
        assert_eq!(
            mas.len(),
            2,
            "esperaba un + para pistas y otro para escenas"
        );
        assert_eq!(
            menos.len(),
            2,
            "esperaba un − para pistas y otro para escenas"
        );

        // Los dos cuadrados están en el vértice: uno al lado del otro y en la
        // misma fila, con el + arriba y el − abajo dentro de cada cuadrado.
        assert!((mas[0].center().y - mas[1].center().y).abs() < 1.0);
        assert!(
            menos[0].center().y > mas[0].center().y,
            "el − debe ir bajo el +"
        );
        assert!(menos[1].center().y > mas[1].center().y);
        assert!(
            mas[1].center().x - mas[0].center().x > 20.0,
            "los cuadrados no se solapan"
        );
    }

    #[test]
    fn stop_all_queda_centrado_en_la_barra() {
        let ctx = nuevo_ctx();
        let snap = snapshot();
        let mut a = ClipGridActions::default();
        asentar(&ctx, &snap, &mut a);
        let t = textos(&paso(&ctx, &snap, &mut a, Vec::new()));
        let (_, stop) = t
            .iter()
            .find(|(s, _)| s.contains("Stop All"))
            .expect("el botón Stop All debe dibujarse");
        let centro_barra = pantalla().center().x;
        assert!(
            (stop.center().x - centro_barra).abs() < 4.0,
            "Stop All descentrado: {} vs {}",
            stop.center().x,
            centro_barra
        );
    }

    /// Clic completo (pulsar y soltar en fotogramas distintos) sobre `pos`.
    fn clic(ctx: &egui::Context, snap: &SessionSnapshot, a: &mut ClipGridActions, pos: Pos2) {
        asentar(ctx, snap, a);
        let boton = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::default(),
        };
        let _ = paso(
            ctx,
            snap,
            a,
            vec![egui::Event::PointerMoved(pos), boton(true)],
        );
        let _ = paso(ctx, snap, a, vec![boton(false)]);
    }

    /// Centros de los cuatro glifos del vértice: (+, −) de pistas y de escenas.
    fn glifos_del_vertice() -> [Pos2; 4] {
        let ctx = nuevo_ctx();
        let snap = snapshot();
        let mut a = ClipGridActions::default();
        asentar(&ctx, &snap, &mut a);
        let t = textos(&paso(&ctx, &snap, &mut a, Vec::new()));
        let mas = localizar(&t, "+");
        let menos = localizar(&t, "−");
        [
            mas[0].center(),
            menos[0].center(),
            mas[1].center(),
            menos[1].center(),
        ]
    }

    fn clic_en_vertice(pos: Pos2) -> ClipGridActions {
        let ctx = nuevo_ctx();
        let snap = snapshot();
        let mut a = ClipGridActions::default();
        clic(&ctx, &snap, &mut a, pos);
        a
    }

    #[test]
    fn los_cuadrados_del_vertice_crean_y_borran() {
        let [mas_pistas, menos_pistas, mas_escenas, menos_escenas] = glifos_del_vertice();

        assert!(
            clic_en_vertice(mas_pistas).add_track,
            "+ pistas añade pista"
        );
        assert!(
            clic_en_vertice(menos_pistas).remove_track,
            "− pistas elimina pista"
        );
        assert!(
            clic_en_vertice(mas_escenas).add_scene,
            "+ escenas añade escena"
        );
        assert_eq!(
            clic_en_vertice(menos_escenas).remove_scene,
            Some(usize::MAX),
            "− escenas elimina la escena seleccionada"
        );
    }
}
