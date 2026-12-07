// SPDX-License-Identifier: AGPL-3.0-or-later
//! Iconos vectoriales simples para la UI (egui painter, sin dependencias).

use egui::{pos2, vec2, Color32, Pos2, Rect, Response, Sense, Stroke, Ui, Vec2};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Pointer,
    Pencil,
    Scissors,
    Eraser,
    Mute,
    TimeSelect,
}

pub fn icon_button(ui: &mut Ui, icon: Icon, selected: bool, tip: &str) -> Response {
    let size = Vec2::splat(22.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let resp = resp.on_hover_text(tip);
    let p = ui.painter();
    let bg = if selected {
        crate::theme::T.accent.gamma_multiply(0.35)
    } else if resp.hovered() {
        crate::theme::T.surface_3
    } else {
        crate::theme::T.panel_raised
    };
    p.rect_filled(rect, 4.0, bg);
    p.rect_stroke(rect, 4.0, Stroke::new(1.0, crate::theme::T.border));
    let c = rect.center();
    let col = if selected {
        crate::theme::T.text_primary
    } else {
        crate::theme::T.text_secondary
    };
    let s = Stroke::new(1.2, col);
    match icon {
        Icon::Pointer => {
            // cursor arrow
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
    }
    resp
}
