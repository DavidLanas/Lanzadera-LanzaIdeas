// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Widgets custom estilo consola Vibez: knob con arco, fader vertical con
//! meter LED al lado. Todo con Painter (canvas), sin imágenes.
use crate::theme::theme;
use egui::{pos2, vec2, Align2, Color32, FontId, Rect, Rounding, Sense, Stroke};

/// Knob de arrastre vertical. Doble click → valor por defecto.
/// Shift = ajuste fino (encoder fino).
pub fn knob(
    ui: &mut egui::Ui,
    value: &mut f32,
    min: f32,
    max: f32,
    default: f32,
    label: &str,
) -> bool {
    knob_with_effective(ui, value, min, max, default, label, None)
}

/// Knob compacto para la barra superior: misma interacción, menos alto.
pub fn knob_compact(
    ui: &mut egui::Ui,
    value: &mut f32,
    min: f32,
    max: f32,
    default: f32,
    label: &str,
) -> bool {
    knob_impl(
        ui,
        value,
        min,
        max,
        default,
        label,
        None,
        vec2(44.0, 38.0),
        10.0,
    )
}

/// Igual que `knob`, pero marca con un punto dorado la posición *efectiva*
/// (base + modulación) cuando el control está siendo modulado.
pub fn knob_with_effective(
    ui: &mut egui::Ui,
    value: &mut f32,
    min: f32,
    max: f32,
    default: f32,
    label: &str,
    effective: Option<f32>,
) -> bool { knob_with_effective_colored(ui, value, min, max, default, label, effective, None) }

pub fn knob_with_effective_colored(
    ui: &mut egui::Ui,
    value: &mut f32,
    min: f32,
    max: f32,
    default: f32,
    label: &str,
    effective: Option<f32>,
    color: Option<egui::Color32>,
) -> bool {
    knob_impl(
        ui,
        value,
        min,
        max,
        default,
        label,
        effective,
        vec2(40.0, 50.0),
        13.0,
    )
}

/// Knob compacto (para envíos FX, etc.)
pub fn knob_small(
    ui: &mut egui::Ui,
    value: &mut f32,
    min: f32,
    max: f32,
    default: f32,
    label: &str,
    effective: Option<f32>,
) -> bool { knob_small_colored(ui, value, min, max, default, label, effective, None) }

pub fn knob_small_colored(
    ui: &mut egui::Ui,
    value: &mut f32,
    min: f32,
    max: f32,
    default: f32,
    label: &str,
    effective: Option<f32>,
    color: Option<egui::Color32>,
) -> bool {
    knob_impl(
        ui,
        value,
        min,
        max,
        default,
        label,
        effective,
        vec2(30.0, 40.0),
        9.0,
    )
}

#[allow(clippy::too_many_arguments)]
fn knob_impl(
    ui: &mut egui::Ui,
    value: &mut f32,
    min: f32,
    max: f32,
    default: f32,
    label: &str,
    effective: Option<f32>,
    size: egui::Vec2,
    r: f32,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let mut changed = false;
    if resp.dragged() {
        let fine = if ui.input(|i| i.modifiers.shift) {
            0.15
        } else {
            1.0
        };
        *value = (*value - resp.drag_delta().y * (max - min) / 150.0 * fine).clamp(min, max);
        changed = true;
    }
    if resp.double_clicked() {
        *value = default;
        changed = true;
    }
    let hint_text = if label.is_empty() {
        "Arrastrar para ajustar · doble clic = valor por defecto · Shift = ajuste fino".to_string()
    } else {
        format!("{label}: arrastrar · doble clic = defecto · Shift = fino")
    };
    let val_str = if (max - min) >= 10.0 {
        format!("{:.1}", *value)
    } else {
        format!("{:.2}", *value)
    };
    resp.clone()
        .on_hover_text(format!("{hint_text}  [{val_str}]"));
    if resp.hovered() || resp.dragged() {
        crate::view::set_hover_hint(
            ui.ctx(),
            crate::view::HoverHint::with_value(
                if label.is_empty() {
                    "Valor".to_string()
                } else {
                    label.to_string()
                },
                val_str.clone(),
                resp.dragged(),
            ),
        );
    }

    let c = rect.center() - vec2(0.0, size.y * 0.12);
    let p = ui.painter();
    p.circle_filled(c, r, theme().knob_bg);
    p.circle_stroke(c, r, Stroke::new(1.0, theme().border_strong));
    let t = ((*value - min) / (max - min)).clamp(0.0, 1.0);
    let mut pts = Vec::new();
    let steps = 24;
    for k in 0..=steps {
        let a = (-225.0 + 270.0 * t * k as f32 / steps as f32).to_radians();
        pts.push(c + vec2(a.cos(), a.sin()) * (r - 2.0));
    }
    p.add(egui::Shape::line(pts, Stroke::new(2.5, theme().knob_arc)));
    let ang = (-225.0 + 270.0 * t).to_radians();
    p.line_segment(
        [c, c + vec2(ang.cos(), ang.sin()) * (r - 4.0)],
        Stroke::new(2.0, Color32::WHITE),
    );
    if let Some(eff) = effective.filter(|v| v.is_finite()) {
        if (eff - *value).abs() > 0.005 {
            let te = ((eff - min) / (max - min)).clamp(0.0, 1.0);
            let ae = (-225.0 + 270.0 * te).to_radians();
            p.circle_filled(c + vec2(ae.cos(), ae.sin()) * (r + 2.0), 3.0, theme().accent_gold);
        }
    }
    p.text(
        rect.center_bottom(),
        Align2::CENTER_BOTTOM,
        label,
        FontId::proportional(9.0),
        theme().text_dim,
    );
    changed
}

/// Fader vertical + meter LED. Click fija el valor; arrastrar lo mueve.
/// Shift = ajuste fino.
pub fn fader(ui: &mut egui::Ui, value: &mut f32, height: f32, level: f32) -> bool {
    fader_with_effective(ui, value, height, level, None)
}

/// Igual que `fader`, pero dibuja una línea dorada en el nivel efectivo
/// (base + modulación) cuando el control está siendo modulado.
pub fn fader_with_effective(
    ui: &mut egui::Ui,
    value: &mut f32,
    height: f32,
    level: f32,
    effective: Option<f32>,
) -> bool {
    fader_impl(
        ui,
        value,
        height,
        level,
        effective,
        34.0,
        24.0,
        6.0,
        false,
        lanzadera_core::MeterScaleLaw::LinearDb,
        0.0,
        false,
        false,
    )
}

/// Fader del inspector: medidor dB ancho, graduación fina y peak hold.
pub fn fader_inspector(
    ui: &mut egui::Ui,
    value: &mut f32,
    height: f32,
    level: f32,
    effective: Option<f32>,
    meter_scale: lanzadera_core::MeterScaleLaw,
    peak_hold: f32,
    clip_latch: bool,
) -> bool {
    fader_impl(
        ui,
        value,
        height,
        level,
        effective,
        68.0,
        30.0,
        22.0,
        true,
        meter_scale,
        peak_hold,
        clip_latch,
        true,
    )
}

/// Fader del mixer. En vista ancha el medidor es más grande y lleva
/// graduaciones en dB; en vista estrecha mide 6 px como el fader clásico.
pub fn fader_mixer(
    ui: &mut egui::Ui,
    value: &mut f32,
    height: f32,
    level: f32,
    effective: Option<f32>,
    wide: bool,
    meter_scale: lanzadera_core::MeterScaleLaw,
    peak_hold: f32,
    clip_latch: bool,
) -> bool {
    if wide {
        fader_impl(
            ui,
            value,
            height,
            level,
            effective,
            78.0,
            22.0,
            26.0,
            true,
            meter_scale,
            peak_hold,
            clip_latch,
            false,
        )
    } else {
        fader_impl(
            ui,
            value,
            height,
            level,
            effective,
            40.0,
            22.0,
            12.0,
            false,
            meter_scale,
            peak_hold,
            clip_latch,
            false,
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn fader_impl(
    ui: &mut egui::Ui,
    value: &mut f32,
    height: f32,
    level: f32,
    effective: Option<f32>,
    width: f32,
    meter_x: f32,
    meter_w: f32,
    db_scale: bool,
    meter_scale: lanzadera_core::MeterScaleLaw,
    peak_hold: f32,
    clip_latch: bool,
    fine_scale: bool,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(width, height), Sense::click_and_drag());
    let mut changed = false;
    if resp.dragged() {
        let fine = if ui.input(|i| i.modifiers.shift) {
            0.15
        } else {
            1.0
        };
        *value = (*value - resp.drag_delta().y / height * fine).clamp(0.0, 1.0);
        changed = true;
    }
    if resp.clicked() {
        if let Some(p) = resp.interact_pointer_pos() {
            *value = ((rect.bottom() - p.y) / height).clamp(0.0, 1.0);
            changed = true;
        }
    }
    let db_val = if *value <= 0.00001 {
        -60.0
    } else {
        20.0 * (*value).max(1e-6).log10()
    };
    let hint_text = "Fader: arrastrar o clic para ajustar · Shift = ajuste fino".to_string();
    let val_str = format!("{db_val:+.1} dB");
    resp.clone()
        .on_hover_text(format!("{hint_text}  [{val_str}]"));
    if resp.hovered() || resp.dragged() {
        crate::view::set_hover_hint(
            ui.ctx(),
            crate::view::HoverHint::with_value("Volumen", val_str, resp.dragged()),
        );
    }
    let track = Rect::from_min_size(rect.min + vec2(6.0, 0.0), vec2(10.0, height));
    let p = ui.painter();
    p.rect_filled(track, Rounding::same(3.0), theme().fader_track);
    let y = rect.bottom() - *value * height;
    p.rect_filled(
        Rect::from_min_max(pos2(track.min.x, y), track.max),
        Rounding::same(3.0),
        Color32::from_rgba_unmultiplied(theme().accent.r(), theme().accent.g(), theme().accent.b(), 40),
    );
    let thumb = Rect::from_center_size(pos2(track.center().x, y), vec2(22.0, 8.0));
    p.rect_filled(thumb, Rounding::same(2.0), theme().fader_thumb);
    if let Some(eff) = effective.filter(|v| v.is_finite()) {
        if (eff - *value).abs() > 0.005 {
            let ey = rect.bottom() - eff.clamp(0.0, 1.0) * height;
            p.line_segment(
                [pos2(track.min.x - 3.0, ey), pos2(track.max.x + 3.0, ey)],
                Stroke::new(2.0, theme().accent_gold),
            );
        }
    }

    // Medidor. En vista ancha usa escala dB (fuente única en core).
    let m = Rect::from_min_size(rect.min + vec2(meter_x, 0.0), vec2(meter_w, height));
    p.rect_filled(m, Rounding::same(2.0), theme().fader_track);
    let denom = height.max(1.0);
    if db_scale {
        let pos_db = |db: f32| m.bottom() - lanzadera_core::db_to_norm(db, meter_scale) * denom;
        let db = if level <= 0.00001 {
            -60.0
        } else {
            20.0 * level.max(1e-6).log10()
        };
        let db = db.clamp(-60.0, 6.0);
        let fill_top = pos_db(db).clamp(m.top(), m.bottom());
        let green_top = pos_db(-12.0);
        let yellow_top = pos_db(-3.0);
        if fill_top < m.bottom() {
            let g = Rect::from_min_max(pos2(m.left(), green_top.max(fill_top)), m.max);
            if g.height() > 0.5 {
                p.rect_filled(g, Rounding::same(2.0), theme().meter_low);
            }
        }
        if fill_top < yellow_top {
            let y0 = yellow_top.max(fill_top);
            let yr = Rect::from_min_max(pos2(m.left(), y0), pos2(m.right(), green_top));
            if yr.height() > 0.5 {
                p.rect_filled(yr, Rounding::same(2.0), theme().meter_mid);
            }
        }
        if fill_top < pos_db(0.0) {
            let hr = Rect::from_min_max(pos2(m.left(), fill_top), pos2(m.right(), yellow_top));
            if hr.height() > 0.5 {
                p.rect_filled(hr, Rounding::same(2.0), theme().meter_high);
            }
        }
        let marks = if fine_scale {
            lanzadera_core::scale_marks_detailed(height, 8.0, meter_scale)
        } else {
            lanzadera_core::scale_marks_for_law(height, 11.0, meter_scale)
        };
        // Graduación secundaria (solo Inspector): marcas cada 3 dB que no
        // colisionen con las etiquetadas, para ganar fineza sin llenar el riel.
        if fine_scale {
            for db in (-60..=6).step_by(3) {
                if marks.contains(&db) {
                    continue;
                }
                let ty = pos_db(db as f32);
                if ty < m.top() + 2.0 || ty > m.bottom() - 2.0 {
                    continue;
                }
                let too_close = marks.iter().any(|mk| {
                    (pos_db(*mk as f32) - ty).abs() < 3.0
                });
                if too_close {
                    continue;
                }
                p.line_segment(
                    [pos2(m.left(), ty), pos2(m.left() + m.width() * 0.45, ty)],
                    Stroke::new(0.6, Color32::from_rgba_unmultiplied(0, 0, 0, 85)),
                );
            }
        }
        for dbm in marks {
            let ty = pos_db(dbm as f32).clamp(m.top() + 1.0, m.bottom() - 1.0);
            let major = !fine_scale || lanzadera_core::is_major_mark(dbm);
            p.line_segment(
                [pos2(m.left(), ty), pos2(m.right(), ty)],
                Stroke::new(
                    if major { 0.9 } else { 0.6 },
                    Color32::from_rgba_unmultiplied(0, 0, 0, if major { 130 } else { 85 }),
                ),
            );
            if major || !fine_scale {
                let label = lanzadera_core::format_db_mark(dbm);
                let col = if dbm == 0 {
                    theme().text_bright
                } else {
                    theme().text_dim
                };
                p.text(
                    pos2(m.right() + 2.0, ty),
                    Align2::LEFT_CENTER,
                    label,
                    FontId::proportional(if fine_scale { 7.0 } else { 7.5 }),
                    col,
                );
            }
        }
        // marca 0dB en riel
        let y0 = pos_db(0.0);
        p.line_segment(
            [pos2(track.min.x - 2.0, y0), pos2(track.max.x + 2.0, y0)],
            Stroke::new(1.0, theme().text_dim.gamma_multiply(0.5)),
        );
        if peak_hold > 0.00001 {
            let ph_db = (20.0 * peak_hold.max(1e-6).log10()).clamp(-60.0, 6.0);
            let py = pos_db(ph_db).clamp(m.top() + 1.0, m.bottom() - 1.0);
            p.line_segment(
                [pos2(m.left(), py), pos2(m.right(), py)],
                Stroke::new(1.5, theme().text_bright),
            );
        }
        if clip_latch {
            p.rect_filled(
                Rect::from_min_size(pos2(m.left(), m.top()), vec2(m.width(), 3.0)),
                1.0,
                theme().meter_high,
            );
        }
    } else {
        let lv = level.clamp(0.0, 1.0).sqrt();
        let mh = lv * height;
        let col = if lv > 0.85 {
            theme().meter_high
        } else if lv > 0.55 {
            theme().meter_mid
        } else {
            theme().meter_low
        };
        if mh > 0.5 {
            p.rect_filled(
                Rect::from_min_max(pos2(m.min.x, m.bottom() - mh), m.max),
                Rounding::same(2.0),
                col,
            );
        }
        if peak_hold > 0.001 {
            let py = m.bottom() - peak_hold.clamp(0.0, 1.0).sqrt() * height;
            p.line_segment(
                [pos2(m.left(), py), pos2(m.right(), py)],
                Stroke::new(1.5, theme().text_bright),
            );
        }
        if clip_latch {
            p.rect_filled(
                Rect::from_min_size(pos2(m.left(), m.top()), vec2(m.width(), 3.0)),
                1.0,
                theme().meter_high,
            );
        }
    }
    changed
}
