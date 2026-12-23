// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Piezas visuales estilo Bitwig (cápsulas biseladas, cabeceras de panel).
//! Colores y geometría adaptados de Hikaru OpenLive (AGPL-3.0-or-later,
//! `theme.rs` / `ui/bitwig_kit.rs`), reescritos con el painter de egui 0.28.
use crate::theme::{semibold_font, theme};
use egui::{pos2, vec2, Align2, Color32, Rect, Response, Rounding, Sense, Stroke, Ui, Vec2};

pub const RADIUS: f32 = 3.0;
pub const PANEL_HEADER_H: f32 = 24.0;

/// Texto oscuro sobre fondos claros, claro sobre oscuros.
pub fn text_on(bg: Color32) -> Color32 {
    let lum = 0.299 * bg.r() as f32 + 0.587 * bg.g() as f32 + 0.114 * bg.b() as f32;
    if lum > 118.0 {
        Color32::from_rgb(18, 18, 20)
    } else {
        Color32::from_rgb(238, 240, 244)
    }
}

/// Fondo de cápsula: relleno plano, borde oscuro y filo superior claro (bisel).
pub fn capsule(painter: &egui::Painter, rect: Rect, fill: Color32) {
    painter.rect_filled(rect, Rounding::same(RADIUS), fill);
    painter.rect_stroke(
        rect,
        Rounding::same(RADIUS),
        Stroke::new(1.0, theme().border),
    );
    painter.line_segment(
        [
            pos2(rect.left() + RADIUS, rect.top() + 1.5),
            pos2(rect.right() - RADIUS, rect.top() + 1.5),
        ],
        Stroke::new(1.0, Color32::from_white_alpha(28)),
    );
}

/// Botón de texto en cápsula. `accent` es el color cuando está activo.
pub fn button(
    ui: &mut Ui,
    label: &str,
    active: bool,
    accent: Color32,
    size: Vec2,
    enabled: bool,
) -> Response {
    let font = semibold_font(12.5);
    let text_w = ui
        .fonts(|f| f.layout_no_wrap(label.to_owned(), font.clone(), Color32::WHITE))
        .size()
        .x;
    let size = vec2(size.x.max(text_w + 14.0), size.y);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    let fill = if active {
        accent
    } else if enabled && resp.hovered() {
        theme().surface_3
    } else {
        theme().surface_2
    };
    capsule(ui.painter(), rect, fill);
    let fg = if !enabled {
        theme().text_disabled
    } else {
        text_on(fill)
    };
    ui.painter()
        .text(rect.center(), Align2::CENTER_CENTER, label, font, fg);
    resp
}

/// Cabecera de panel acoplado. Devuelve `true` si se pulsa cerrar.
pub fn panel_header(ui: &mut Ui, title: &str) -> bool {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(w, PANEL_HEADER_H), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, Rounding::ZERO, theme().transport_bg);
    // Marca naranja a la izquierda, como las pestañas de Bitwig.
    p.rect_filled(
        Rect::from_min_size(rect.min, vec2(3.0, rect.height())),
        0.0,
        theme().accent,
    );
    p.text(
        rect.left_center() + vec2(10.0, 0.0),
        Align2::LEFT_CENTER,
        title,
        semibold_font(13.0),
        theme().text_primary,
    );
    let x = Rect::from_center_size(pos2(rect.right() - 13.0, rect.center().y), vec2(18.0, 18.0));
    let resp = ui.interact(x, ui.id().with(("panel_close", title)), Sense::click());
    let col = if resp.hovered() {
        theme().text_primary
    } else {
        theme().text_secondary
    };
    let c = x.center();
    let s = Stroke::new(1.4, col);
    let p = ui.painter();
    p.line_segment([c + vec2(-4.0, -4.0), c + vec2(4.0, 4.0)], s);
    p.line_segment([c + vec2(-4.0, 4.0), c + vec2(4.0, -4.0)], s);
    resp.clicked()
}

/// Marco sin redondeo para los paneles acoplados.
pub fn dock_frame() -> egui::Frame {
    egui::Frame::none()
        .fill(theme().surface_1)
        .stroke(Stroke::new(1.0, theme().border))
}
