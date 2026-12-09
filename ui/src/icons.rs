// SPDX-License-Identifier: AGPL-3.0-or-later
//! Iconos vectoriales simples para la UI (egui painter, sin dependencias).

use egui::{pos2, vec2, Pos2, Rect, Response, Sense, Stroke, Ui, Vec2};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Pointer,
    Pencil,
    Scissors,
    Eraser,
    Mute,
    TimeSelect,
    Close,
    ChevronLeft,
    ChevronRight,
    Refresh,
    ZoomIn,
    ZoomOut,
    Fit,
    Loop,
    SetLoop,
    SelectAll,
    Trim,
    Silence,
    FadeIn,
    FadeOut,
    Reverse,
    Normalize,
}

pub fn icon_button(ui: &mut Ui, icon: Icon, selected: bool, tip: &str) -> Response {
    icon_button_sized(ui, icon, selected, tip, 22.0)
}

pub fn small_icon_button(ui: &mut Ui, icon: Icon, tip: &str) -> Response {
    icon_button_sized(ui, icon, false, tip, 16.0)
}

/// Botón de icono con estado desactivado: atenuado, sin clic, pero con su tooltip
/// (así el usuario ve qué hace y por qué no está disponible).
pub fn icon_button_ex(
    ui: &mut Ui,
    icon: Icon,
    selected: bool,
    enabled: bool,
    tip: &str,
) -> Response {
    icon_button_full(ui, icon, selected, enabled, tip, 22.0)
}

fn icon_button_sized(ui: &mut Ui, icon: Icon, selected: bool, tip: &str, side: f32) -> Response {
    icon_button_full(ui, icon, selected, true, tip, side)
}

fn icon_button_full(
    ui: &mut Ui,
    icon: Icon,
    selected: bool,
    enabled: bool,
    tip: &str,
    side: f32,
) -> Response {
    let size = Vec2::splat(side);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    let resp = resp.on_hover_text(tip);
    let p = ui.painter();
    let bg = if !enabled {
        crate::theme::T.panel
    } else if selected {
        crate::theme::T.accent.gamma_multiply(0.35)
    } else if resp.hovered() {
        crate::theme::T.surface_3
    } else {
        crate::theme::T.panel_raised
    };
    p.rect_filled(rect, 4.0, bg);
    p.rect_stroke(rect, 4.0, Stroke::new(1.0, crate::theme::T.border));
    let c = rect.center();
    let col = if !enabled {
        crate::theme::T.text_disabled
    } else if selected {
        crate::theme::T.text_primary
    } else {
        crate::theme::T.text_secondary
    };
    let s = Stroke::new(1.2, col);
    match icon {
        Icon::Pointer => {
            let pts = [
                pos2(c.x - 4.0, c.y - 6.0),
                pos2(c.x - 4.0, c.y + 6.0),
                pos2(c.x - 1.0, c.y + 2.0),
                pos2(c.x + 4.0, c.y + 5.0),
                pos2(c.x + 5.0, c.y + 3.0),
                pos2(c.x + 0.0, c.y + 0.0),
                pos2(c.x + 4.0, c.y - 1.0),
            ];
            p.add(egui::Shape::closed_line(
                pts.to_vec(),
                Stroke::new(1.0, col),
            ));
        }
        Icon::Pencil => {
            p.line_segment([pos2(c.x - 5.0, c.y + 5.0), pos2(c.x + 4.0, c.y - 4.0)], s);
            p.line_segment([pos2(c.x + 2.0, c.y - 6.0), pos2(c.x + 6.0, c.y - 2.0)], s);
            p.line_segment([pos2(c.x - 6.0, c.y + 6.0), pos2(c.x - 3.0, c.y + 5.0)], s);
        }
        Icon::Scissors => {
            p.circle_stroke(pos2(c.x - 3.0, c.y - 3.0), 2.0, s);
            p.circle_stroke(pos2(c.x - 3.0, c.y + 3.0), 2.0, s);
            p.line_segment([pos2(c.x - 1.0, c.y - 2.0), pos2(c.x + 6.0, c.y + 5.0)], s);
            p.line_segment([pos2(c.x - 1.0, c.y + 2.0), pos2(c.x + 6.0, c.y - 5.0)], s);
        }
        Icon::Eraser => {
            let r = Rect::from_center_size(pos2(c.x, c.y), vec2(10.0, 7.0));
            p.rect_stroke(r, 1.0, s);
            p.line_segment(
                [
                    pos2(r.left() + 3.0, r.top()),
                    pos2(r.left() + 3.0, r.bottom()),
                ],
                s,
            );
        }
        Icon::Mute => {
            p.circle_stroke(c, 5.5, s);
            p.line_segment([pos2(c.x - 4.0, c.y + 4.0), pos2(c.x + 4.0, c.y - 4.0)], s);
        }
        Icon::TimeSelect => {
            p.line_segment([pos2(c.x - 6.0, c.y), pos2(c.x + 6.0, c.y)], s);
            p.line_segment([pos2(c.x - 6.0, c.y), pos2(c.x - 3.0, c.y - 3.0)], s);
            p.line_segment([pos2(c.x - 6.0, c.y), pos2(c.x - 3.0, c.y + 3.0)], s);
            p.line_segment([pos2(c.x + 6.0, c.y), pos2(c.x + 3.0, c.y - 3.0)], s);
            p.line_segment([pos2(c.x + 6.0, c.y), pos2(c.x + 3.0, c.y + 3.0)], s);
        }
        Icon::Close => {
            p.line_segment([pos2(c.x - 4.0, c.y - 4.0), pos2(c.x + 4.0, c.y + 4.0)], s);
            p.line_segment([pos2(c.x - 4.0, c.y + 4.0), pos2(c.x + 4.0, c.y - 4.0)], s);
        }
        Icon::ChevronLeft => {
            p.line_segment([pos2(c.x + 2.0, c.y - 5.0), pos2(c.x - 3.0, c.y)], s);
            p.line_segment([pos2(c.x - 3.0, c.y), pos2(c.x + 2.0, c.y + 5.0)], s);
        }
        Icon::ChevronRight => {
            p.line_segment([pos2(c.x - 2.0, c.y - 5.0), pos2(c.x + 3.0, c.y)], s);
            p.line_segment([pos2(c.x + 3.0, c.y), pos2(c.x - 2.0, c.y + 5.0)], s);
        }
        Icon::Refresh => {
            let r = Rect::from_center_size(c, vec2(9.0, 9.0));
            p.circle_stroke(c, 4.5, s);
            p.line_segment(
                [
                    pos2(r.right() - 1.0, r.top() - 1.0),
                    pos2(r.right() - 1.0, r.top() + 3.0),
                ],
                s,
            );
            p.line_segment(
                [
                    pos2(r.right() - 4.0, r.top() + 2.0),
                    pos2(r.right() - 1.0, r.top() + 3.0),
                ],
                s,
            );
        }
        Icon::ZoomIn => {
            p.circle_stroke(pos2(c.x - 1.0, c.y - 1.0), 4.0, s);
            p.line_segment([pos2(c.x + 2.0, c.y + 2.0), pos2(c.x + 6.0, c.y + 6.0)], s);
            p.line_segment([pos2(c.x - 3.5, c.y - 1.0), pos2(c.x + 1.5, c.y - 1.0)], s);
            p.line_segment([pos2(c.x - 1.0, c.y - 3.5), pos2(c.x - 1.0, c.y + 1.5)], s);
        }
        Icon::ZoomOut => {
            p.circle_stroke(pos2(c.x - 1.0, c.y - 1.0), 4.0, s);
            p.line_segment([pos2(c.x + 2.0, c.y + 2.0), pos2(c.x + 6.0, c.y + 6.0)], s);
            p.line_segment([pos2(c.x - 3.5, c.y - 1.0), pos2(c.x + 1.5, c.y - 1.0)], s);
        }
        Icon::Fit => {
            let r = Rect::from_center_size(c, vec2(10.0, 8.0));
            p.rect_stroke(r, 1.0, s);
            p.line_segment([pos2(r.left() - 1.0, c.y), pos2(r.left() + 2.0, c.y)], s);
            p.line_segment([pos2(r.right() - 2.0, c.y), pos2(r.right() + 1.0, c.y)], s);
            p.line_segment([pos2(c.x, r.top() - 1.0), pos2(c.x, r.top() + 2.0)], s);
            p.line_segment(
                [pos2(c.x, r.bottom() - 2.0), pos2(c.x, r.bottom() + 1.0)],
                s,
            );
        }
        Icon::Loop => {
            let r = Rect::from_center_size(c, vec2(10.0, 8.0));
            p.line_segment([pos2(r.left(), r.top()), pos2(r.right() - 2.0, r.top())], s);
            p.line_segment(
                [
                    pos2(r.right() - 2.0, r.top()),
                    pos2(r.right() - 2.0, r.bottom()),
                ],
                s,
            );
            p.line_segment(
                [
                    pos2(r.right() - 2.0, r.bottom()),
                    pos2(r.left() + 2.0, r.bottom()),
                ],
                s,
            );
            p.line_segment(
                [
                    pos2(r.left() + 2.0, r.bottom()),
                    pos2(r.left() + 2.0, r.top() + 2.0),
                ],
                s,
            );
            p.line_segment(
                [
                    pos2(r.left() + 2.0, r.top() + 2.0),
                    pos2(r.left() + 4.5, r.top()),
                ],
                s,
            );
            p.line_segment(
                [
                    pos2(r.left() + 2.0, r.top() + 2.0),
                    pos2(r.left() + 4.5, r.top() + 4.0),
                ],
                s,
            );
        }
        Icon::SetLoop => {
            // corchetes [ ] con una flecha de loop entre ellos
            p.line_segment([pos2(c.x - 6.0, c.y - 5.0), pos2(c.x - 6.0, c.y + 5.0)], s);
            p.line_segment([pos2(c.x - 6.0, c.y - 5.0), pos2(c.x - 4.0, c.y - 5.0)], s);
            p.line_segment([pos2(c.x - 6.0, c.y + 5.0), pos2(c.x - 4.0, c.y + 5.0)], s);
            p.line_segment([pos2(c.x + 6.0, c.y - 5.0), pos2(c.x + 6.0, c.y + 5.0)], s);
            p.line_segment([pos2(c.x + 6.0, c.y - 5.0), pos2(c.x + 4.0, c.y - 5.0)], s);
            p.line_segment([pos2(c.x + 6.0, c.y + 5.0), pos2(c.x + 4.0, c.y + 5.0)], s);
            p.line_segment([pos2(c.x - 2.5, c.y), pos2(c.x + 2.5, c.y)], s);
            p.line_segment([pos2(c.x + 0.5, c.y - 2.0), pos2(c.x + 2.5, c.y)], s);
            p.line_segment([pos2(c.x + 0.5, c.y + 2.0), pos2(c.x + 2.5, c.y)], s);
        }
        Icon::SelectAll => {
            // rectángulo de trazos con esquinas marcadas
            let r = Rect::from_center_size(c, vec2(12.0, 10.0));
            for (a, b) in [
                (r.left_top(), r.left_top() + vec2(4.0, 0.0)),
                (r.left_top(), r.left_top() + vec2(0.0, 4.0)),
                (r.right_top(), r.right_top() + vec2(-4.0, 0.0)),
                (r.right_top(), r.right_top() + vec2(0.0, 4.0)),
                (r.left_bottom(), r.left_bottom() + vec2(4.0, 0.0)),
                (r.left_bottom(), r.left_bottom() + vec2(0.0, -4.0)),
                (r.right_bottom(), r.right_bottom() + vec2(-4.0, 0.0)),
                (r.right_bottom(), r.right_bottom() + vec2(0.0, -4.0)),
            ] {
                p.line_segment([a, b], s);
            }
            p.line_segment([pos2(c.x - 2.0, c.y), pos2(c.x + 2.0, c.y)], s);
        }
        Icon::Trim => {
            // la parte que se queda entre dos cortes
            p.line_segment([pos2(c.x - 5.0, c.y - 6.0), pos2(c.x - 5.0, c.y + 6.0)], s);
            p.line_segment([pos2(c.x + 5.0, c.y - 6.0), pos2(c.x + 5.0, c.y + 6.0)], s);
            for dx in [-2.0f32, 0.0, 2.0] {
                let h = 2.0 + (2.0 - dx.abs());
                p.line_segment([pos2(c.x + dx, c.y - h), pos2(c.x + dx, c.y + h)], s);
            }
            p.line_segment([pos2(c.x - 8.0, c.y - 6.0), pos2(c.x - 5.0, c.y - 6.0)], s);
            p.line_segment([pos2(c.x + 5.0, c.y + 6.0), pos2(c.x + 8.0, c.y + 6.0)], s);
        }
        Icon::Silence => {
            // línea plana tachada
            p.line_segment([pos2(c.x - 6.0, c.y), pos2(c.x + 6.0, c.y)], s);
            p.line_segment([pos2(c.x - 3.0, c.y + 4.5), pos2(c.x + 3.0, c.y - 4.5)], s);
            p.line_segment([pos2(c.x - 6.0, c.y - 4.0), pos2(c.x - 6.0, c.y + 4.0)], s);
            p.line_segment([pos2(c.x + 6.0, c.y - 4.0), pos2(c.x + 6.0, c.y + 4.0)], s);
        }
        Icon::FadeIn => {
            let (l, r, t, b) = (c.x - 6.0, c.x + 6.0, c.y - 5.0, c.y + 5.0);
            p.add(egui::Shape::convex_polygon(
                vec![pos2(l, b), pos2(r, t), pos2(r, b)],
                col.gamma_multiply(0.25),
                Stroke::NONE,
            ));
            p.line_segment([pos2(l, b), pos2(r, t)], s);
            p.line_segment([pos2(l, b), pos2(r, b)], Stroke::new(1.0, col));
        }
        Icon::FadeOut => {
            let (l, r, t, b) = (c.x - 6.0, c.x + 6.0, c.y - 5.0, c.y + 5.0);
            p.add(egui::Shape::convex_polygon(
                vec![pos2(l, t), pos2(r, b), pos2(l, b)],
                col.gamma_multiply(0.25),
                Stroke::NONE,
            ));
            p.line_segment([pos2(l, t), pos2(r, b)], s);
            p.line_segment([pos2(l, b), pos2(r, b)], Stroke::new(1.0, col));
        }
        Icon::Reverse => {
            // dos triángulos que apuntan a la izquierda
            for dx in [-3.0f32, 3.0] {
                p.add(egui::Shape::convex_polygon(
                    vec![
                        pos2(c.x + dx - 3.5, c.y),
                        pos2(c.x + dx + 2.5, c.y - 4.5),
                        pos2(c.x + dx + 2.5, c.y + 4.5),
                    ],
                    col.gamma_multiply(0.35),
                    s,
                ));
            }
        }
        Icon::Normalize => {
            // las barras suben hasta la línea de tope
            p.line_segment([pos2(c.x - 7.0, c.y - 5.5), pos2(c.x + 7.0, c.y - 5.5)], s);
            for (dx, h) in [(-4.5f32, 5.0f32), (0.0, 9.0), (4.5, 7.0)] {
                p.line_segment(
                    [pos2(c.x + dx, c.y + 6.0), pos2(c.x + dx, c.y + 6.0 - h)],
                    s,
                );
            }
            p.line_segment([pos2(c.x - 2.0, c.y - 3.0), pos2(c.x, c.y - 5.5)], s);
            p.line_segment([pos2(c.x + 2.0, c.y - 3.0), pos2(c.x, c.y - 5.5)], s);
        }
    }
    resp
}
