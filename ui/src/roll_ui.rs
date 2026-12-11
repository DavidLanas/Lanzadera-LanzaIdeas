// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Piano roll: lógica pura (con tests) y widgets compartidos.
//!
//! * `humanize`: variación de tiempo/velocidad simétrica y acotada al loop. Cada pulsación
//!   usa una semilla distinta (antes el resultado salía casi igual al repetir y sesgado
//!   hacia atrás).
//! * `clamp_move` / `nudge`: mover un grupo de notas sin deformar el acorde ni el ritmo en
//!   los límites (tono 0–127, inicio 0 y fin de loop).
//! * `Scale`: escalas para resaltar filas.
//! * `tool_button`, `info_panel`: botón de icono con tooltip «nombre (atajo)», frase de
//!   ayuda para el inspector y panel de información con los atajos reales del piano roll.
use crate::icons::{self, Icon};
use crate::theme::T;
use crate::view::HoverHint;
use egui::{pos2, vec2, Align2, FontId, RichText, Sense, Stroke};
use lanzadera_core::MidiNote;

// ───────────────────────────── escalas ─────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scale {
    Off,
    Major,
    Minor,
    Dorian,
    Mixolydian,
    PentMajor,
    PentMinor,
    Blues,
}

pub const ROOT_NAMES: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];

impl Scale {
    pub const ALL: [Scale; 8] = [
        Scale::Off,
        Scale::Major,
        Scale::Minor,
        Scale::Dorian,
        Scale::Mixolydian,
        Scale::PentMajor,
        Scale::PentMinor,
        Scale::Blues,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Scale::Off => "Sin escala",
            Scale::Major => "Mayor",
            Scale::Minor => "Menor natural",
            Scale::Dorian => "Dórica",
            Scale::Mixolydian => "Mixolidia",
            Scale::PentMajor => "Pentatónica mayor",
            Scale::PentMinor => "Pentatónica menor",
            Scale::Blues => "Blues",
        }
    }

    fn intervals(self) -> &'static [u8] {
        match self {
            Scale::Off => &[],
            Scale::Major => &[0, 2, 4, 5, 7, 9, 11],
            Scale::Minor => &[0, 2, 3, 5, 7, 8, 10],
            Scale::Dorian => &[0, 2, 3, 5, 7, 9, 10],
            Scale::Mixolydian => &[0, 2, 4, 5, 7, 9, 10],
            Scale::PentMajor => &[0, 2, 4, 7, 9],
            Scale::PentMinor => &[0, 3, 5, 7, 10],
            Scale::Blues => &[0, 3, 5, 6, 7, 10],
        }
    }

    /// ¿La nota MIDI `key` pertenece a la escala con tónica `root` (0 = C)? `Off` → nunca.
    pub fn contains(self, root: u8, key: u8) -> bool {
        let rel = (key % 12 + 12 - root % 12) % 12;
        self.intervals().contains(&rel)
    }
}

// ───────────────────────────── humanize ─────────────────────────────

/// Generador xorshift32 (determinista dada la semilla; no hace falta más para jitter).
struct Xs(u32);
impl Xs {
    fn new(seed: u32) -> Self {
        Xs(if seed == 0 { 0x9E37_79B9 } else { seed })
    }
    fn next(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }
    /// Entero uniforme en [-r, r].
    fn sym(&mut self, r: i32) -> i32 {
        if r <= 0 {
            return 0;
        }
        (self.next() % (2 * r as u32 + 1)) as i32 - r
    }
}

/// Mueve el inicio ±`t_range` ticks y la velocidad ±`v_range` en las notas `targets`.
/// El inicio queda siempre dentro del loop (`< loop_ticks`) y nunca baja de 0.
pub fn humanize(
    notes: &mut [MidiNote],
    targets: &[usize],
    t_range: i32,
    v_range: i32,
    loop_ticks: u32,
    seed: u32,
) {
    let mut rng = Xs::new(seed);
    let max_start = loop_ticks.saturating_sub(1) as i64;
    for &i in targets {
        let Some(n) = notes.get_mut(i) else { continue };
        let dt = rng.sym(t_range);
        let dv = rng.sym(v_range);
        if t_range > 0 {
            n.tick_start = (n.tick_start as i64 + dt as i64).clamp(0, max_start) as u32;
        }
        if v_range > 0 {
            n.vel = (n.vel as i32 + dv).clamp(1, 127) as u8;
        }
    }
}

// ───────────────────────────── mover / nudge ─────────────────────────────

/// Recorta el desplazamiento (ticks, semitonos) para que NINGUNA nota del grupo salga de
/// rango: así el acorde y el ritmo relativo no se deforman al chocar con un límite.
/// `orig` = (inicio, tono) de cada nota.
pub fn clamp_move(orig: &[(u32, u8)], dt_ticks: i32, dt_semis: i32, loop_ticks: u32) -> (i32, i32) {
    if orig.is_empty() {
        return (0, 0);
    }
    let min_start = orig.iter().map(|o| o.0).min().unwrap_or(0) as i64;
    let max_start = orig.iter().map(|o| o.0).max().unwrap_or(0) as i64;
    let min_note = orig.iter().map(|o| o.1).min().unwrap_or(0) as i64;
    let max_note = orig.iter().map(|o| o.1).max().unwrap_or(127) as i64;
    let last = loop_ticks.saturating_sub(1) as i64;
    let dt_hi = (last - max_start).max(0);
    let dt = (dt_ticks as i64).clamp(-min_start, dt_hi);
    let ds = (dt_semis as i64).clamp(-min_note, 127 - max_note);
    (dt as i32, ds as i32)
}

/// Mueve las notas `targets` (ticks / semitonos). Devuelve true si algo cambió.
pub fn nudge(notes: &mut [MidiNote], targets: &[usize], dt: i32, ds: i32, loop_ticks: u32) -> bool {
    let orig: Vec<(u32, u8)> = targets
        .iter()
        .filter_map(|&i| notes.get(i).map(|n| (n.tick_start, n.note)))
        .collect();
    let (dt, ds) = clamp_move(&orig, dt, ds, loop_ticks);
    if dt == 0 && ds == 0 {
        return false;
    }
    for &i in targets {
        if let Some(n) = notes.get_mut(i) {
            n.tick_start = (n.tick_start as i64 + dt as i64).max(0) as u32;
            n.note = (n.note as i32 + ds).clamp(0, 127) as u8;
        }
    }
    true
}

/// Cuantización efectiva: Alt = sin cuadrícula (1 tick).
pub fn effective_quant(grid: u32, alt: bool) -> u32 {
    if alt {
        1
    } else {
        grid.max(1)
    }
}

/// «compás.tiempo.semicorchea» (1-based) de un tick (4/4, 480 ticks por negra).
pub fn bar_beat_str(tick: u32) -> String {
    let bar = tick / 1920 + 1;
    let beat = (tick % 1920) / 480 + 1;
    let sixteenth = (tick % 480) / 120 + 1;
    format!("{bar}.{beat}.{sixteenth}")
}

// ───────────────────────────── widgets ─────────────────────────────

/// Botón de icono: tooltip «nombre (atajo)», publica su frase al inspector y admite
/// estado desactivado (atenuado, con su explicación). Devuelve true si se pulsó.
#[allow(clippy::too_many_arguments)]
pub fn tool_button(
    ui: &mut egui::Ui,
    hint: &mut Option<(String, Option<String>)>,
    icon: Icon,
    selected: bool,
    enabled: bool,
    name: &str,
    shortcut: Option<&str>,
    help: &str,
    value: Option<String>,
) -> bool {
    let tip = match shortcut {
        Some(k) => format!("{name} ({k})"),
        None => name.to_string(),
    };
    let r = icons::icon_button_ex(ui, icon, selected, enabled, &tip);
    if r.hovered() || r.has_focus() {
        let text = if enabled {
            help.to_string()
        } else {
            format!("{help} · no disponible ahora")
        };
        *hint = Some((format!("{name}: {text}"), value));
    }
    enabled && r.clicked()
}

pub fn vsep(ui: &mut egui::Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(7.0, 18.0), Sense::hover());
    ui.painter().line_segment(
        [pos2(r.center().x, r.top() + 2.0), pos2(r.center().x, r.bottom() - 2.0)],
        Stroke::new(1.0, T.border),
    );
}

/// Franja de ayuda de una línea (ventana flotante): título, explicación y valor.
pub fn hint_strip(ui: &mut egui::Ui, hint: &Option<(String, Option<String>)>) {
    let w = ui.available_width().max(60.0);
    let (r, _) = ui.allocate_exact_size(vec2(w, 22.0), Sense::hover());
    let p = ui.painter_at(r);
    p.rect_filled(r, 3.0, T.surface_1);
    p.rect_stroke(r, 3.0, Stroke::new(1.0, T.border));
    p.text(
        pos2(r.left() + 8.0, r.center().y),
        Align2::LEFT_CENTER,
        "AYUDA",
        FontId::proportional(9.0),
        T.text_dim,
    );
    let mut x = r.left() + 52.0;
    match hint {
        Some((text, value)) => {
            let (title, body) = match text.find(": ") {
                Some(i) if i <= 30 => (&text[..i], text[i + 2..].trim()),
                _ => ("", text.trim()),
            };
            if !title.is_empty() {
                let rr = p.text(
                    pos2(x, r.center().y),
                    Align2::LEFT_CENTER,
                    title,
                    crate::theme::semibold_font(10.5),
                    T.text_primary,
                );
                x = rr.right() + 8.0;
            }
            p.with_clip_rect(egui::Rect::from_min_max(pos2(x, r.top()), pos2(r.right() - 90.0, r.bottom())))
                .text(
                    pos2(x, r.center().y),
                    Align2::LEFT_CENTER,
                    body,
                    FontId::proportional(10.0),
                    T.text_secondary,
                );
            if let Some(v) = value {
                p.text(
                    pos2(r.right() - 8.0, r.center().y),
                    Align2::RIGHT_CENTER,
                    v,
                    crate::theme::semibold_font(10.5),
                    egui::Color32::from_rgb(140, 210, 255),
                );
            }
        }
        None => {
            p.text(
                pos2(x, r.center().y),
                Align2::LEFT_CENTER,
                "Pasa el ratón por un botón o por la rejilla para ver qué hace",
                FontId::proportional(10.0),
                T.text_dim,
            );
        }
    }
}

// ───────────────────────────── inspector de información ─────────────────────────────

pub struct RollInfo<'a> {
    pub name: &'a str,
    pub notes: usize,
    pub selected: usize,
    pub bars: f32,
    pub tool: &'a str,
    pub grid: &'a str,
    pub scale: &'a str,
}

pub const ROLL_SHORTCUTS: [(&str, &str); 12] = [
    ("D · S · C · K", "herramientas"),
    ("Ctrl + C / X / V", "copiar · cortar · pegar"),
    ("Ctrl + D", "duplicar selección"),
    ("Supr", "borrar selección"),
    ("Ctrl + A", "seleccionar todo"),
    ("← →", "mover un paso"),
    ("↑ ↓", "mover un semitono"),
    ("Mayús + ↑ ↓", "mover una octava"),
    ("Alt + arrastrar", "sin cuadrícula"),
    ("Rueda", "subir / bajar"),
    ("Ctrl + rueda", "zoom horizontal"),
    ("Alt + rueda", "zoom vertical"),
];

/// Columna de información del piano roll (junto al editor, como la del editor de muestras).
pub fn info_panel(ui: &mut egui::Ui, i: &RollInfo, hint: &HoverHint) {
    use crate::sample_side::{column_header, help_box, panel_frame, shortcut_row, INFO_W};
    panel_frame().show(ui, |ui| {
        ui.set_width(INFO_W);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            column_header(ui, "INFO / AYUDA", None);
            ui.add_space(3.0);
            ui.add(
                egui::Label::new(RichText::new(i.name).size(12.0).strong().color(T.text_primary))
                    .truncate(),
            );
            ui.label(
                RichText::new(format!(
                    "{} notas · {} seleccionadas · {:.0} comp",
                    i.notes, i.selected, i.bars
                ))
                .size(10.0)
                .color(T.text_dim),
            );
            ui.label(
                RichText::new(format!("{} · cuadrícula {} · {}", i.tool, i.grid, i.scale))
                    .size(10.0)
                    .color(T.text_dim),
            );
            ui.add_space(4.0);
            help_box(ui, hint);
            ui.add_space(4.0);
            let (hr, _) = ui.allocate_exact_size(vec2(ui.available_width(), 12.0), Sense::hover());
            let p = ui.painter_at(hr);
            let r = p.text(
                pos2(hr.left(), hr.center().y),
                Align2::LEFT_CENTER,
                "ATAJOS",
                FontId::proportional(9.0),
                T.text_dim,
            );
            p.line_segment(
                [pos2(r.right() + 5.0, hr.center().y), pos2(hr.right(), hr.center().y)],
                Stroke::new(1.0, T.border),
            );
            for (k, d) in ROLL_SHORTCUTS {
                shortcut_row(ui, k, d);
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(start: u32, note: u8, vel: u8) -> MidiNote {
        MidiNote {
            tick_start: start,
            tick_dur: 120,
            note,
            vel,
            channel: 0,
            occurrence: 0,
            probability: 1.0,
            muted: false,
            release_vel: 64,
            gain: 1.0,
            pan: 0.0,
            pitch_cents: 0.0,
            timbre: 0.0,
            pressure: 0.0,
        }
    }

    #[test]
    fn humanize_es_simetrico() {
        let mut notes: Vec<MidiNote> = (0..4000).map(|_| n(960, 60, 80)).collect();
        let idx: Vec<usize> = (0..notes.len()).collect();
        humanize(&mut notes, &idx, 20, 0, 7680, 12345);
        let dts: Vec<i64> = notes.iter().map(|x| x.tick_start as i64 - 960).collect();
        let mean = dts.iter().sum::<i64>() as f64 / dts.len() as f64;
        assert!(dts.iter().all(|d| d.abs() <= 20), "fuera de rango");
        assert!(mean.abs() < 1.0, "sesgo {mean}");
        assert!(dts.iter().any(|&d| d < -15) && dts.iter().any(|&d| d > 15));
    }

    #[test]
    fn humanize_no_saca_notas_del_loop() {
        let mut notes = vec![n(0, 60, 80), n(7679, 60, 80), n(5, 62, 80)];
        for seed in 1..200u32 {
            humanize(&mut notes, &[0, 1, 2], 50, 10, 7680, seed);
            assert!(notes.iter().all(|x| x.tick_start < 7680));
            assert!(notes.iter().all(|x| (1..=127).contains(&x.vel)));
        }
    }

    #[test]
    fn humanize_cambia_con_la_semilla_y_cero_no_hace_nada() {
        let base: Vec<MidiNote> = (0..16).map(|i| n(i * 120, 60, 80)).collect();
        let idx: Vec<usize> = (0..16).collect();
        let (mut a, mut b, mut c) = (base.clone(), base.clone(), base.clone());
        humanize(&mut a, &idx, 20, 8, 7680, 1);
        humanize(&mut b, &idx, 20, 8, 7680, 2);
        assert_ne!(
            a.iter().map(|x| x.tick_start).collect::<Vec<_>>(),
            b.iter().map(|x| x.tick_start).collect::<Vec<_>>()
        );
        humanize(&mut c, &idx, 0, 0, 7680, 3);
        assert_eq!(
            c.iter().map(|x| (x.tick_start, x.vel)).collect::<Vec<_>>(),
            base.iter().map(|x| (x.tick_start, x.vel)).collect::<Vec<_>>()
        );
    }

    #[test]
    fn clamp_move_no_deforma_el_acorde() {
        // acorde en el borde superior: no puede subir, y no se aplasta
        let orig = [(0u32, 124u8), (0, 127)];
        assert_eq!(clamp_move(&orig, 0, 5, 1920), (0, 0));
        assert_eq!(clamp_move(&orig, 0, -3, 1920), (0, -3));
        // a la izquierda: se detiene cuando la primera nota llega a 0
        let orig = [(100u32, 60u8), (400, 64)];
        assert_eq!(clamp_move(&orig, -300, 0, 1920).0, -100);
        // a la derecha: la última nota queda dentro del loop
        assert_eq!(clamp_move(&orig, 5000, 0, 1920).0, 1919 - 400);
        assert_eq!(clamp_move(&[], 5, 5, 1920), (0, 0));
    }

    #[test]
    fn nudge_mueve_el_grupo_entero() {
        let mut notes = vec![n(0, 60, 80), n(240, 64, 80), n(480, 67, 80)];
        assert!(nudge(&mut notes, &[0, 1], 120, 12, 1920));
        assert_eq!((notes[0].tick_start, notes[0].note), (120, 72));
        assert_eq!((notes[1].tick_start, notes[1].note), (360, 76));
        assert_eq!((notes[2].tick_start, notes[2].note), (480, 67));
        // contra el techo: no se mueve ni se deforma
        let mut hi = vec![n(0, 120, 80), n(0, 127, 80)];
        assert!(!nudge(&mut hi, &[0, 1], 0, 12, 1920));
        assert_eq!((hi[0].note, hi[1].note), (120, 127));
    }

    #[test]
    fn escalas() {
        assert!(Scale::Major.contains(0, 60) && Scale::Major.contains(0, 64));
        assert!(!Scale::Major.contains(0, 61));
        // La menor natural (tónica 9): La Si Do Re Mi Fa Sol
        for k in [57u8, 59, 60, 62, 64, 65, 67] {
            assert!(Scale::Minor.contains(9, k), "{k}");
        }
        assert!(!Scale::Minor.contains(9, 61));
        assert!(!Scale::Off.contains(0, 60));
    }

    #[test]
    fn posicion_compas_tiempo_semicorchea() {
        assert_eq!(bar_beat_str(0), "1.1.1");
        assert_eq!(bar_beat_str(1920 + 480 + 120), "2.2.2");
        assert_eq!(bar_beat_str(1919), "1.4.4");
    }

    #[test]
    fn alt_desactiva_la_cuadricula() {
        assert_eq!(effective_quant(120, false), 120);
        assert_eq!(effective_quant(120, true), 1);
        assert_eq!(effective_quant(0, false), 1);
    }
}
