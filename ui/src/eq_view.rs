// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Curva de EQ estilo ProQ3 simplificado: 3 bandas arrastrables sobre una
//! respuesta en frecuencia logarítmica (20 Hz – 20 kHz).
//!
//! Interacción ProQ-like:
//! - Drag vertical → gain
//! - Scroll de rueda sobre el handle del MID → Q (campana)
//! - Drag horizontal sobre handle → frecuencia (mid)
//! - Doble click → reset
use crate::theme::theme;
use egui::{pos2, vec2, Align2, Color32, FontId, Rect, Rounding, Sense, Stroke};

const F_MIN: f32 = 20.0;
const F_MAX: f32 = 20000.0;

/// Estado de las 3 bandas (lo/mid/hi). Mid es peaking con Q variable.
#[derive(Clone, Copy)]
pub struct EqParams {
    pub lo: f32,    // dB
    pub mid: f32,   // dB
    pub hi: f32,    // dB
    pub mid_f: f32, // Hz (default 1000)
    pub mid_q: f32, // Q de la campana (default ~0.7)
}

impl Default for EqParams {
    fn default() -> Self {
        EqParams {
            lo: 0.0,
            mid: 0.0,
            hi: 0.0,
            mid_f: 1000.0,
            mid_q: 0.7,
        }
    }
}

fn x_of(f: f32, r: Rect) -> f32 {
    r.left() + r.width() * ((f / F_MIN).ln() / (F_MAX / F_MIN).ln())
}
fn y_of(db: f32, r: Rect) -> f32 {
    r.center().y - (db / 18.0) * (r.height() * 0.5 - 4.0)
}

fn gain_db(f: f32, p: EqParams) -> f32 {
    let mut sum = 0.0;
    // Low shelf approx (gaussian)
    let l = (f / 120.0).ln();
    sum += p.lo * (-l * l / (2.0 * 0.85 * 0.85)).exp();
    // Mid peaking
    let l = (f / p.mid_f.max(20.0)).ln();
    let w = (1.0 / p.mid_q.max(0.1)).clamp(0.15, 2.5);
    sum += p.mid * (-l * l / (2.0 * w * w)).exp();
    // High shelf
    let l = (f / 6000.0).ln();
    sum += p.hi * (-l * l / (2.0 * 0.85 * 0.85)).exp();
    sum
}

/// Dibuja la curva y permite editar gain (drag), Q (rueda en mid) y freq mid (drag horizontal).
/// Devuelve true si cambió algo. Los parámetros se mutan in-place.
pub fn curve_full(ui: &mut egui::Ui, p: &mut EqParams) -> bool {
    curve_impl(ui, p, None)
}

/// Igual que `curve_full`, con el espectro post-EQ en vivo dibujado detrás.
pub fn curve_analyzer(
    ui: &mut egui::Ui,
    p: &mut EqParams,
    rt: &lanzadera_engine::rt::RtStore,
) -> bool {
    curve_impl(ui, p, Some(rt))
}

const Q_MIN: f32 = 0.15;
const Q_MAX: f32 = 8.0;

/// Perilla de Q en escala logarítmica (doble clic: 0,7).
pub fn q_knob(ui: &mut egui::Ui, q: &mut f32) -> bool {
    let norm = |q: f32| (q / Q_MIN).ln() / (Q_MAX / Q_MIN).ln();
    let mut t = norm(q.clamp(Q_MIN, Q_MAX));
    let changed = crate::widgets::knob(ui, &mut t, 0.0, 1.0, norm(0.7), "Q");
    if changed {
        *q = Q_MIN * (Q_MAX / Q_MIN).powf(t);
    }
    changed
}

const FFT_N: usize = 2048;
const POINTS: usize = 160;
const FLOOR_DB: f32 = -84.0;

/// Niveles normalizados (0..1) en escala logarítmica de 20 Hz a 20 kHz,
/// con inclinación de 4,5 dB/oct como la vista por defecto de Pro-Q 3.
fn spectrum_levels(samples: &[f32], sr: f32) -> [f32; POINTS] {
    let mut re = [0.0f32; FFT_N];
    let mut im = [0.0f32; FFT_N];
    for i in 0..FFT_N {
        let w = 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / (FFT_N - 1) as f32).cos();
        re[i] = samples[i] * w;
    }
    crate::view::spectrum::fft_in_place(&mut re, &mut im);
    let mag: Vec<f32> = (0..FFT_N / 2)
        .map(|i| re[i].hypot(im[i]) / (FFT_N as f32 * 0.25))
        .collect();
    let freq = |k: f32| F_MIN * (F_MAX / F_MIN).powf(k / (POINTS - 1) as f32);
    std::array::from_fn(|k| {
        let bin = |f: f32| (f * FFT_N as f32 / sr).clamp(0.0, (FFT_N / 2 - 2) as f32);
        let a = bin(freq(k as f32 - 0.5));
        let b = bin(freq(k as f32 + 0.5));
        // En graves hay menos de un bin por punto: se interpola.
        let m = if b - a < 1.0 {
            let x = bin(freq(k as f32));
            let i = x as usize;
            mag[i] + (mag[i + 1] - mag[i]) * x.fract()
        } else {
            mag[a as usize..=b as usize]
                .iter()
                .fold(0.0f32, |m, v| m.max(*v))
        };
        if m <= 1e-7 {
            return 0.0;
        }
        let db = 20.0 * m.log10() + 4.5 * (freq(k as f32) / 1000.0).log2();
        ((db - FLOOR_DB) / -FLOOR_DB).clamp(0.0, 1.0)
    })
}

pub fn paint_live_spectrum(ui: &egui::Ui, rect: Rect, rt: &lanzadera_engine::rt::RtStore, id: egui::Id) {
    let mut samples = vec![0.0f32; FFT_N];
    let sr = rt.eq_snapshot(&mut samples) as f32;
    let now = spectrum_levels(&samples, sr);
    let mut shown: Vec<f32> = ui
        .ctx()
        .data(|d| d.get_temp(id))
        .unwrap_or_else(|| vec![0.0; POINTS]);
    let dt = ui.input(|i| i.stable_dt).min(0.1);
    for (s, n) in shown.iter_mut().zip(now) {
        // Ataque rápido y caída lenta.
        let speed = if n > *s { 30.0 } else { 6.0 };
        *s += (n - *s) * (1.0 - (-speed * dt).exp());
    }
    let painter = ui.painter_at(rect);
    let mut mesh = egui::Mesh::default();
    let mut line = Vec::with_capacity(POINTS);
    let top_col = Color32::from_rgba_unmultiplied(120, 190, 235, 85);
    let low_col = Color32::from_rgba_unmultiplied(120, 190, 235, 12);
    for (k, v) in shown.iter().enumerate() {
        let x = rect.left() + rect.width() * k as f32 / (POINTS - 1) as f32;
        let y = rect.bottom() - v * (rect.height() - 2.0);
        line.push(pos2(x, y));
        mesh.colored_vertex(pos2(x, y), top_col);
        mesh.colored_vertex(pos2(x, rect.bottom()), low_col);
        if k > 0 {
            let i = (k * 2) as u32;
            mesh.add_triangle(i - 2, i - 1, i);
            mesh.add_triangle(i - 1, i + 1, i);
        }
    }
    painter.add(egui::Shape::mesh(mesh));
    painter.add(egui::Shape::line(
        line,
        Stroke::new(1.0, Color32::from_rgba_unmultiplied(160, 215, 250, 150)),
    ));
    ui.ctx().data_mut(|d| d.insert_temp(id, shown));
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_millis(33));
}

fn paint_spectrum(ui: &egui::Ui, rect: Rect, rt: &lanzadera_engine::rt::RtStore) {
    let id = ui.id().with("eq_spectrum");
    paint_live_spectrum(ui, rect, rt, id);
}

fn curve_impl(
    ui: &mut egui::Ui,
    p: &mut EqParams,
    analyzer: Option<&lanzadera_engine::rt::RtStore>,
) -> bool {
    let w = ui.available_width().max(180.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, if analyzer.is_some() { 150.0 } else { 100.0 }), Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, Rounding::same(4.0), theme().fader_track);

    if let Some(rt) = analyzer {
        paint_spectrum(ui, rect, rt);
    }

    // Rejilla 0 dB + décadas
    painter.line_segment(
        [
            pos2(rect.left(), rect.center().y),
            pos2(rect.right(), rect.center().y),
        ],
        Stroke::new(1.0, Color32::from_gray(70)),
    );
    for f in [100.0, 1000.0, 10000.0] {
        let x = x_of(f, rect);
        painter.line_segment(
            [pos2(x, rect.top()), pos2(x, rect.bottom())],
            Stroke::new(1.0, Color32::from_gray(42)),
        );
        painter.text(
            pos2(x, rect.bottom() - 2.0),
            Align2::CENTER_BOTTOM,
            if f >= 1000.0 {
                format!("{}k", f as i32 / 1000)
            } else {
                format!("{}", f as i32)
            },
            FontId::proportional(8.0),
            theme().text_dim,
        );
    }

    // Curva
    let mut pts = Vec::with_capacity(96);
    for i in 0..96 {
        let f = F_MIN * (F_MAX / F_MIN).powf(i as f32 / 95.0);
        pts.push(pos2(x_of(f, rect), y_of(gain_db(f, *p), rect)));
    }
    painter.add(egui::Shape::line(pts, Stroke::new(2.0, theme().knob_arc)));

    // Handles: lo (120), mid (variable), hi (6k)
    let bands = [
        (120.0, p.lo, false),
        (p.mid_f, p.mid, true),
        (6000.0, p.hi, false),
    ];
    for (i, (f0, g, is_mid)) in bands.iter().enumerate() {
        let c = pos2(x_of(*f0, rect), y_of(*g, rect));
        let r = if *is_mid { 5.5 } else { 4.5 };
        painter.circle_filled(c, r, if *is_mid { theme().accent_gold } else { theme().accent });
        painter.circle_stroke(c, r, Stroke::new(1.0, Color32::WHITE));
        // Q visual: radio de la campana del mid
        if *is_mid {
            let q_vis = (1.0 / p.mid_q.max(0.15)).clamp(0.3, 3.0) * 8.0;
            painter.circle_stroke(
                c,
                q_vis,
                Stroke::new(1.0, Color32::from_rgba_unmultiplied(200, 165, 80, 90)),
            );
        }
        let _ = i;
    }

    let mut changed = false;

    // La rueda ajusta Q solo si el EQ tiene el foco (clic dentro) y el puntero
    // está encima; en cualquier otro caso desplaza el inspector como siempre.
    let focus_id = ui.id().with("eq_wheel_focus");
    let mut focused = ui.ctx().data(|d| d.get_temp(focus_id)).unwrap_or(false);
    if ui.input(|i| i.pointer.any_pressed()) {
        focused = resp.hovered();
        ui.ctx().data_mut(|d| d.insert_temp(focus_id, focused));
    }
    if focused {
        painter.rect_stroke(rect, Rounding::same(4.0), Stroke::new(1.0, theme().accent));
        if resp.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll != 0.0 {
                let factor = 1.0 + (-scroll * 0.004).clamp(-0.25, 0.25);
                p.mid_q = (p.mid_q * factor).clamp(Q_MIN, Q_MAX);
                changed = true;
                // Se consume para que el ScrollArea del inspector no se mueva.
                ui.input_mut(|i| i.smooth_scroll_delta = egui::Vec2::ZERO);
            }
        }
    }

    if resp.dragged() {
        if let Some(pos) = resp.interact_pointer_pos() {
            // Banda más cercana en X
            let candidates = [120.0, p.mid_f, 6000.0];
            let mut best = 0usize;
            let mut bd = f32::MAX;
            for (i, f0) in candidates.iter().enumerate() {
                let d = (x_of(*f0, rect) - pos.x).abs();
                if d < bd {
                    bd = d;
                    best = i;
                }
            }
            let db =
                ((rect.center().y - pos.y) / (rect.height() * 0.5 - 4.0) * 18.0).clamp(-15.0, 15.0);
            match best {
                0 => p.lo = db,
                1 => {
                    p.mid = db;
                    // Drag horizontal mueve la frecuencia del mid
                    let rel = ((pos.x - rect.left()) / rect.width()).clamp(0.02, 0.98);
                    p.mid_f = F_MIN * (F_MAX / F_MIN).powf(rel);
                    p.mid_f = p.mid_f.clamp(80.0, 12000.0);
                }
                _ => p.hi = db,
            }
            changed = true;
        }
    }

    if resp.double_clicked() {
        *p = EqParams::default();
        changed = true;
    }

    // Tooltip / valores
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
        let tip = format!(
            "Low {:+.1} dB  ·  Mid {:+.1} dB @ {:.0} Hz  Q={:.2}  ·  High {:+.1} dB\nClic en el EQ y rueda = Q (campana)",
            p.lo, p.mid, p.mid_f, p.mid_q, p.hi
        );
        resp.on_hover_text(tip);
    }

    changed
}

/// Compatibilidad con la API antigua (solo 3 gains).
pub fn curve(ui: &mut egui::Ui, lo: &mut f32, mid: &mut f32, hi: &mut f32) -> bool {
    let mut p = EqParams {
        lo: *lo,
        mid: *mid,
        hi: *hi,
        mid_f: 1000.0,
        mid_q: 0.7,
    };
    let changed = curve_full(ui, &mut p);
    *lo = p.lo;
    *mid = p.mid;
    *hi = p.hi;
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_seno_de_1khz_marca_su_pico_en_1khz() {
        let sr = 48_000.0;
        let x: Vec<f32> = (0..FFT_N)
            .map(|i| 0.5 * (std::f32::consts::TAU * 1000.0 * i as f32 / sr).sin())
            .collect();
        let lv = spectrum_levels(&x, sr);
        let k = (0..POINTS).max_by(|a, b| lv[*a].total_cmp(&lv[*b])).unwrap();
        let f = F_MIN * (F_MAX / F_MIN).powf(k as f32 / (POINTS - 1) as f32);
        assert!((900.0..1100.0).contains(&f), "pico en {f} Hz");
        assert_eq!(spectrum_levels(&[0.0; FFT_N], sr), [0.0; POINTS]);
    }
}
