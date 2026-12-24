// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Visor LCD de transporte y icono de metrónomo estilo Bitwig.
//! Distribución adaptada de Hikaru OpenLive (`views/header.rs`, AGPL-3.0-or-later).
//! Contorno del metrónomo: Tabler Icons (MIT, ver `ui/assets/TABLER-LICENSE.txt`).
use crate::theme::theme;
use egui::{pos2, vec2, Color32, Painter, Pos2, Rect, Rounding, Stroke, Ui};

pub const CYAN: Color32 = Color32::from_rgb(68, 184, 255);
pub const IDLE: Color32 = Color32::from_rgb(112, 116, 124);
const BEZEL: Color32 = Color32::from_rgb(18, 20, 23);
const DIVIDER: Color32 = Color32::from_rgb(36, 38, 44);

/// Anchos de las secciones: DSP, tempo/compás, posición/tiempo, metrónomo.
pub const COLS: [f32; 4] = [38.0, 62.0, 88.0, 30.0];
pub const HEIGHT: f32 = 32.0;

pub fn font(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name("lcd".into()))
}

/// Pinta el marco hundido y devuelve el rectángulo de cada sección.
pub fn bezel(ui: &mut Ui) -> [Rect; 4] {
    let (rect, _) = ui.allocate_exact_size(vec2(COLS.iter().sum(), HEIGHT), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, Rounding::same(3.0), BEZEL);
    p.rect_stroke(rect, Rounding::same(3.0), Stroke::new(1.0, theme().border));
    let mut x = rect.left();
    let cols = COLS.map(|w| {
        let r = Rect::from_min_size(pos2(x, rect.top()), vec2(w, HEIGHT));
        x += w;
        r
    });
    for c in &cols[..3] {
        p.line_segment(
            [pos2(c.right(), c.top() + 3.0), pos2(c.right(), c.bottom() - 3.0)],
            Stroke::new(1.0, DIVIDER),
        );
    }
    cols
}

/// `compás.tiempo.semicorchea.centésima` en 4/4.
pub fn position(ticks: u64) -> String {
    let ppq = lanzadera_core::PPQ as u64;
    let bar = 1 + ticks / lanzadera_core::TICKS_PER_BAR;
    let beat = 1 + (ticks % lanzadera_core::TICKS_PER_BAR) / ppq;
    let in_beat = ticks % ppq;
    let step = ppq / 4;
    format!(
        "{}.{}.{}.{:02}",
        bar,
        beat,
        1 + in_beat / step,
        (in_beat % step) * 100 / step
    )
}

/// `minutos:segundos.milisegundos`.
pub fn timecode(ticks: u64, bpm: f64) -> String {
    let secs = ticks as f64 / lanzadera_core::PPQ as f64 * 60.0 / bpm.max(1.0);
    let ms = (secs * 1000.0) as u64;
    format!("{}:{:02}.{:03}", ms / 60_000, ms / 1000 % 60, ms % 1000)
}

/// Chip de DSP con su barra de carga y flechas de E/S (verdes con audio activo).
pub fn dsp(p: &Painter, r: Rect, load: f32, audio_on: bool) {
    let chip = Rect::from_center_size(pos2(r.left() + 10.0, r.top() + 10.0), vec2(7.0, 7.0));
    let s = Stroke::new(1.1, CYAN);
    p.rect_stroke(chip, 1.0, s);
    for off in [-1.8, 1.8] {
        let c = chip.center();
        for (a, b) in [
            (vec2(off, -3.5), vec2(off, -5.5)),
            (vec2(off, 3.5), vec2(off, 5.5)),
            (vec2(-3.5, off), vec2(-5.5, off)),
            (vec2(3.5, off), vec2(5.5, off)),
        ] {
            p.line_segment([c + a, c + b], s);
        }
    }
    let bar = Rect::from_min_size(pos2(r.left() + 19.0, r.top() + 8.5), vec2(15.0, 3.0));
    p.rect_filled(bar, 0.5, DIVIDER);
    let fill = if load < 0.7 { CYAN } else if load < 0.9 { theme().accent } else { theme().state_rec };
    p.rect_filled(
        Rect::from_min_size(bar.min, vec2(bar.width() * load.clamp(0.0, 1.0), 3.0)),
        0.5,
        fill,
    );
    let s = Stroke::new(1.2, if audio_on { theme().state_play } else { IDLE });
    let c = pos2(r.center().x, r.top() + 23.0);
    for (y, dir) in [(-2.5, 1.0), (2.5, -1.0)] {
        let tip = c + vec2(9.0 * dir, y);
        p.line_segment([c + vec2(-9.0 * dir, y), tip], s);
        p.line_segment([tip + vec2(-3.0 * dir, -2.0), tip], s);
    }
}

/// Icono de metrónomo (contorno Tabler 24×24).
pub fn metronome_icon(p: &Painter, rect: Rect, color: Color32) {
    let side = rect.width().min(rect.height());
    let o = rect.center() - vec2(side, side) * 0.5;
    let k = side / 24.0;
    let m = |x: f32, y: f32| -> Pos2 { o + vec2(x, y) * k };
    let mut pts = vec![m(14.153, 8.188), m(13.433, 4.952)];
    let cubic = |pts: &mut Vec<Pos2>, a: Pos2, b: Pos2, c: Pos2| {
        let start = *pts.last().unwrap();
        for i in 1..=8 {
            let t = i as f32 / 8.0;
            let u = 1.0 - t;
            let v = start.to_vec2() * (u * u * u)
                + a.to_vec2() * (3.0 * u * u * t)
                + b.to_vec2() * (3.0 * u * t * t)
                + c.to_vec2() * (t * t * t);
            pts.push(v.to_pos2());
        }
    };
    cubic(&mut pts, m(13.179, 3.812), m(12.168, 3.0), m(10.999, 3.0));
    cubic(&mut pts, m(9.831, 3.0), m(8.82, 3.812), m(8.566, 4.952));
    pts.push(m(5.541, 18.566));
    cubic(&mut pts, m(5.409, 19.158), m(5.554, 19.778), m(5.933, 20.251));
    cubic(&mut pts, m(6.313, 20.724), m(6.886, 21.0), m(7.493, 21.0));
    pts.push(m(14.507, 21.0));
    cubic(&mut pts, m(15.114, 21.0), m(15.687, 20.724), m(16.067, 20.251));
    cubic(&mut pts, m(16.446, 19.778), m(16.591, 19.158), m(16.459, 18.566));
    pts.push(m(15.935, 16.209));
    let s = Stroke::new(1.3, color);
    p.add(egui::Shape::line(pts, s));
    p.line_segment([m(11.0, 18.0), m(20.0, 5.0)], s);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formatea_posicion_y_tiempo() {
        assert_eq!(position(0), "1.1.1.00");
        assert_eq!(position(1920 + 480 + 120 + 60), "2.2.2.50");
        assert_eq!(timecode(0, 120.0), "0:00.000");
        assert_eq!(timecode(480 * 121, 120.0), "1:00.500");
    }
}
