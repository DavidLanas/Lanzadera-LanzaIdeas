// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! PianoRoll (Fase 3I) — mejoras sobre Fase 3:
//!
//!  * Scroll vertical continuo (rango MIDI 0-127 accesible sin saltos).
//!  * Selección por rectángulo (rubber-band) en modo Select.
//!  * Seguimiento automático del playhead (opción "seguir").
//!  * Zoom con Ctrl + rueda del ratón.
//!  * Etiquetas de nota sobre bloques cuando el zoom es suficiente.
//!  * Teclado mejorado: teclas blancas/negras con ancho relativo correcto
//!    y resaltado de octava activa.
//!  * Menú contextual con clic derecho (eliminar, seleccionar octava).
//!
//! # Atribución
//! Conceptos de rubber-band y seguimiento de playhead inspirados en patrones
//! públicos de Lemon Studio (GPL-3.0) y nxtakt (MIT); implementación limpia,
//! sin código copiado. Lemon Studio hoy es GPL-3.0, no MIT.
//! El cálculo de posición de teclas negras sigue el estándar de piano físico.

use crate::theme::theme;
use egui::{pos2, vec2, Align2, Color32, CursorIcon, FontId, Key, Rect, Rounding, Sense, Stroke};
use lanzadera_core::groove::{
    GrooveCell, GrooveNote, GroovePatternBank, PatternSequenceClip, GROOVE_MAX_BARS,
    GROOVE_STEPS_PER_BAR, GROOVE_TICKS_PER_STEP,
};
use lanzadera_core::track::is_groove_track;
use lanzadera_core::{control::ControlCmd, MidiNote, TICKS_PER_BAR};
use crate::roll_ui::{self, Scale};
use lanzadera_engine::shared::SessionShared;

/// Zona de agarre de la bandera de fin del loop en la regla (px a cada lado, toda la altura).
const LOOP_HIT: f32 = 12.0;
/// Compases extra que se muestran más allá del final del loop para poder estirarlo arrastrando.
const LOOP_EXTRA_BARS: u32 = 2;
const LOOP_H: f32 = 16.0;

/// El compás anterior al primero es el -1 (no hay compás 0).
fn bar_label(index: i32) -> i32 {
    if index >= 0 { index + 1 } else { index }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LoopPart {
    Start,
    End,
    Move,
}

impl LoopPart {
    /// Compases que se mueve cada borde al arrastrar `d` compases.
    fn edges(self, d: i32) -> (i32, i32) {
        match self {
            LoopPart::Start => (d, 0),
            LoopPart::End => (0, d),
            LoopPart::Move => (d, d),
        }
    }
}
const QUANTS: [(u32, &str); 8] = [
    (30, "1/64"),
    (60, "1/32"),
    (120, "1/16"),
    (240, "1/8"),
    (480, "1/4"),
    (960, "1/2"),
    (1920, "1/1"),
    (3840, "2/1"),
];
const KEY_NAMES: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];
const KEY_W: f32 = 48.0;
const VISIBLE_ROWS: u8 = 24;
const LABEL_ZOOM_THRESHOLD: f32 = 0.18;

/// Mezcla `base` con `with` en la proporción `t` (0 = base, 1 = with).
fn tint(base: Color32, with: Color32, t: f32) -> Color32 {
    let l = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgb(l(base.r(), with.r()), l(base.g(), with.g()), l(base.b(), with.b()))
}

fn is_black(k: u8) -> bool {
    matches!(k % 12, 1 | 3 | 6 | 8 | 10)
}
fn key_name(k: u8) -> String {
    format!("{}{}", KEY_NAMES[(k % 12) as usize], (k as i32 / 12) - 1)
}
fn sel_time_bounds(notes: &[MidiNote], sel: &[usize]) -> Option<(u32, u32)> {
    let it = sel.iter().filter_map(|&i| notes.get(i));
    let mut min_t = u32::MAX;
    let mut max_t = 0u32;
    let mut any = false;
    for n in it {
        min_t = min_t.min(n.tick_start);
        max_t = max_t.max(n.tick_start.saturating_add(n.tick_dur.max(1)));
        any = true;
    }
    if any {
        Some((min_t, max_t))
    } else {
        None
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RollMode {
    Draw,
    Select,
    Cut,
    Knife,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NoteColorMode {
    Clip,
    Velocity,
    Channel,
    PitchClass,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NoteLane {
    Velocity,
    Release,
    Gain,
    Pan,
    Pitch,
    Timbre,
    Pressure,
}

/// "Eliminar expresión" = volver al valor neutro de esa lane.
fn reset_expr(note: &mut MidiNote, lane: NoteLane) {
    match lane {
        NoteLane::Velocity => note.vel = 100,
        NoteLane::Release => note.release_vel = 64,
        NoteLane::Gain => note.gain = 1.0,
        NoteLane::Pan => note.pan = 0.0,
        NoteLane::Pitch => note.pitch_cents = 0.0,
        NoteLane::Timbre => note.timbre = 0.0,
        NoteLane::Pressure => note.pressure = 0.0,
    }
}

#[derive(Clone)]
struct MoveDrag {
    resize: bool,
    start_x: f32,
    start_y: f32,
    orig: Vec<(usize, u32, u32, u8)>,
}
#[derive(Clone)]
struct BandDrag {
    start: egui::Pos2,
    cur: egui::Pos2,
}

#[derive(Clone, Copy)]
enum PianoToolbarAction {
    Copy,
    Cut,
    Paste,
    Duplicate,
}

#[derive(Clone, Copy, Debug)]
pub enum NoteTarget {
    Slot(usize, usize),
    Source(u64),
}

#[derive(Clone, Copy, Debug)]
pub enum NoteOp {
    Copy,
    Cut,
    Paste,
    Duplicate,
    Delete,
    SelectAll,
}

pub struct PianoRoll {
    pub open: bool,
    pub target: Option<(usize, usize)>,
    pub mode: RollMode,
    pub px_per_tick: f32,
    pub row_h: f32,
    pub scroll_key: u8,
    pub n_rows: u8,
    pub quant: u32,
    pub sel: Vec<usize>,
    pub follow_head: bool,
    drag: Option<MoveDrag>,
    band: Option<BandDrag>,
    h_scroll_offset: f32,
    focus_notes_on_open: bool,
    note_clipboard: Vec<MidiNote>,
    pub window_pos: Option<egui::Pos2>,
    pub window_size: Option<egui::Vec2>,
    pub audition: bool,
    pub note_color: NoteColorMode,
    pub note_lane: NoteLane,
    pub quant_amount: f32,
    pub quant_end_amount: f32,
    pub humanize_amt: f32,
    pub humanize_vel: f32,
    pub quick_chance: f32,
    pub quick_occurrence: u8,
    pub quick_channel: u8,
    pending_loop_bars: Option<u8>,
    /// Cambio pedido a los bordes del loop: (inicio, fin) en compases.
    pending_loop_move: Option<(i32, i32)>,
    /// Petición de activar/desactivar el loop (botón de la fila de loop).
    pending_loop_toggle: bool,
    /// Arrastre de la barra de loop: (parte, x donde empezó, compases).
    loop_drag: Option<(LoopPart, f32, i32)>,
    /// El editor embebido del Arranger no tiene barra de loop.
    embedded: bool,
    /// Zona (del último cuadro) donde la rueda central desplaza la vista.
    pan_rect: Option<Rect>,
    panning: bool,
    audition_note: Option<(usize, u8)>, // (track, note)
    time_drag: Option<(f32, f32)>,
    time_selection: Option<(u32, u32)>,
    groove_drag: Option<(u64, usize, usize, i32, bool)>, // (pattern_id, pad, step, start_vel, was_on)
    /// Ayuda del control bajo el ratón en este frame: (texto, valor).
    hint: Option<(String, Option<String>)>,
    /// Copia de la ayuda del frame anterior.
    hint_last: Option<(String, Option<String>)>,
    /// false = el Arranger muestra la ayuda en su propia columna de información.
    pub show_info_strip: bool,
    pub scale_root: u8,
    pub scale: crate::roll_ui::Scale,
    pub quick_vel: u8,
    hum_seed: u32,
    /// Área (teclado + rejilla) del frame anterior.
    last_rect: Option<Rect>,
    last_source: Option<u64>,
    /// Rect de la ventana/área del roll (para activación por hover).
    pub rect: egui::Rect,
    /// Hot = hover+interacción activa (set por show()).
    pub hot: bool,
    /// El clip actual mostrado es de secuencia groove.
    pub groove_clip: bool,
}

impl Default for PianoRoll {
    fn default() -> Self {
        PianoRoll {
            open: false,
            target: None,
            mode: RollMode::Draw,
            px_per_tick: 0.12,
            row_h: 14.0,
            scroll_key: 36,
            n_rows: VISIBLE_ROWS,
            quant: 120,
            sel: Vec::new(),
            follow_head: false,
            drag: None,
            band: None,
            h_scroll_offset: 0.0,
            focus_notes_on_open: false,
            note_clipboard: Vec::new(),
            window_pos: None,
            window_size: None,
            audition: false,
            note_color: NoteColorMode::Clip,
            note_lane: NoteLane::Velocity,
            quant_amount: 1.0,
            quant_end_amount: 0.0,
            humanize_amt: 0.25,
            humanize_vel: 0.0,
            quick_chance: 1.0,
            quick_occurrence: 0,
            quick_channel: 0,
            pending_loop_bars: None,
            pending_loop_move: None,
            pending_loop_toggle: false,
            loop_drag: None,
            embedded: false,
            pan_rect: None,
            panning: false,
            audition_note: None,
            time_drag: None,
            time_selection: None,
            groove_drag: None,
            hint: None,
            hint_last: None,
            show_info_strip: true,
            scale_root: 0,
            scale: crate::roll_ui::Scale::Off,
            quick_vel: 100,
            hum_seed: 0x9E37_79B9,
            last_rect: None,
            last_source: None,
            rect: egui::Rect::NOTHING,
            hot: false,
            groove_clip: false,
        }
    }
}

impl PianoRoll {
    pub fn open_for(&mut self, t: usize, s: usize) {
        self.open = true;
        self.target = Some((t, s));
        self.sel.clear();
        self.drag = None;
        self.band = None;
        self.focus_notes_on_open = true;
    }

    pub fn selected_note_indices(&self) -> &[usize] {
        &self.sel
    }
    pub fn clear_selection(&mut self) {
        self.sel.clear();
    }
    pub fn select_note(&mut self, idx: usize) {
        self.sel = vec![idx];
    }

    /// Ayuda (texto, valor) del control bajo el ratón, para el inspector del Arranger.
    pub fn take_hover_hint(&mut self) -> Option<(String, Option<String>)> {
        self.hint.take()
    }

    /// Resumen para la ficha del inspector: (herramienta, cuadrícula, escala).
    pub fn status_labels(&self) -> (&'static str, &'static str, String) {
        let tool = match self.mode {
            RollMode::Draw => "Dibujar",
            RollMode::Select => "Seleccionar",
            RollMode::Cut => "Borrar",
            RollMode::Knife => "Dividir",
        };
        let grid = QUANTS
            .iter()
            .find(|(q, _)| *q == self.quant)
            .map(|(_, n)| *n)
            .unwrap_or("1/16");
        let scale = if self.scale == Scale::Off {
            "sin escala".to_string()
        } else {
            format!(
                "{} {}",
                roll_ui::ROOT_NAMES[(self.scale_root % 12) as usize],
                self.scale.name()
            )
        };
        (tool, grid, scale)
    }

    /// Cantidad de notas seleccionadas (para la ficha del inspector).
    pub fn selected_count(&self) -> usize {
        self.sel.len()
    }

    /// Atajos de teclado del piano roll (los comparten la ventana y el roll embebido).
    /// `gate` = false → no hace nada (p. ej. el puntero no está sobre el roll embebido).
    /// Devuelve true si cambió alguna nota.
    fn handle_input(
        &mut self,
        ctx: &egui::Context,
        notes: &mut Vec<MidiNote>,
        loop_ticks: u32,
        gate: bool,
    ) -> bool {
        if !gate || ctx.wants_keyboard_input() {
            return false;
        }
        use egui::{KeyboardShortcut as Ks, Modifiers as M};
        let has_sel = !self.sel.is_empty();
        let q = self.quant.max(1) as i32;
        let (copy, cut, paste, dup, del, all, tool, dt, ds) = ctx.input_mut(|i| {
            let plain = !i.modifiers.command && !i.modifiers.alt && !i.modifiers.shift;
            let tool = if !plain {
                None
            } else if i.key_pressed(Key::D) {
                Some(RollMode::Draw)
            } else if i.key_pressed(Key::S) {
                Some(RollMode::Select)
            } else if i.key_pressed(Key::C) {
                Some(RollMode::Cut)
            } else if i.key_pressed(Key::K) {
                Some(RollMode::Knife)
            } else {
                None
            };
            let mut copy = i.consume_shortcut(&Ks::new(M::COMMAND, Key::C));
            let mut cut = i.consume_shortcut(&Ks::new(M::COMMAND, Key::X));
            let mut paste = i.consume_shortcut(&Ks::new(M::COMMAND, Key::V));
            let dup = i.consume_shortcut(&Ks::new(M::COMMAND, Key::D));
            let all = i.consume_shortcut(&Ks::new(M::COMMAND, Key::A));
            for ev in &i.events {
                match ev {
                    egui::Event::Copy => copy = true,
                    egui::Event::Cut => cut = true,
                    egui::Event::Paste(_) => paste = true,
                    _ => {}
                }
            }
            let del = i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace);
            // Flechas: mover la selección (paso de cuadrícula, 1 tick con Alt, semitono, octava).
            let (mut dt, mut ds) = (0i32, 0i32);
            if has_sel {
                // egui compara «lógicamente»: un patrón sin Alt/Mayús también casa con
                // la tecla pulsada con Alt/Mayús, así que se consume primero lo más específico.
                if i.consume_key(M::ALT, Key::ArrowLeft) {
                    dt -= 1;
                } else if i.consume_key(M::NONE, Key::ArrowLeft) {
                    dt -= q;
                }
                if i.consume_key(M::ALT, Key::ArrowRight) {
                    dt += 1;
                } else if i.consume_key(M::NONE, Key::ArrowRight) {
                    dt += q;
                }
                if i.consume_key(M::SHIFT, Key::ArrowUp) {
                    ds += 12;
                } else if i.consume_key(M::NONE, Key::ArrowUp) {
                    ds += 1;
                }
                if i.consume_key(M::SHIFT, Key::ArrowDown) {
                    ds -= 12;
                } else if i.consume_key(M::NONE, Key::ArrowDown) {
                    ds -= 1;
                }
            }
            (copy, cut, paste, dup, del, all, tool, dt, ds)
        });
        let mut changed = false;
        if let Some(m) = tool {
            self.mode = m;
        }
        if all {
            self.sel = (0..notes.len()).collect();
        }
        if copy {
            self.copy_notes(&notes[..]);
        }
        if cut {
            changed |= self.cut_notes(notes);
        }
        if paste {
            changed |= self.paste_notes(notes, loop_ticks);
        }
        if dup {
            changed |= self.duplicate_notes(notes, loop_ticks);
        }
        if del && !self.sel.is_empty() {
            let mut idx = self.sel.clone();
            idx.sort_unstable();
            idx.reverse();
            for i in idx {
                if i < notes.len() {
                    notes.remove(i);
                }
            }
            self.sel.clear();
            changed = true;
        }
        if dt != 0 || ds != 0 {
            let sel = self.sel.clone();
            changed |= roll_ui::nudge(notes, &sel, dt, ds, loop_ticks);
        }
        changed
    }

    /// Rueda del ratón SOLO cuando el puntero está sobre el roll (antes se leía de toda la
    /// ventana y movía el roll aunque el ratón estuviera en otro panel).
    ///   rueda = subir/bajar · Ctrl = zoom horizontal · Alt = zoom vertical · Mayús = desplazar.
    fn handle_wheel(&mut self, ui: &mut egui::Ui) {
        let Some(r) = self.last_rect else { return };
        let (raw, mods) = ui.input(|i| (i.raw_scroll_delta, i.modifiers));
        let r = match self.pan_rect {
            Some(all) if mods.shift => all,
            _ => r,
        };
        if !ui.rect_contains_pointer(r) {
            return;
        }
        if raw == egui::Vec2::ZERO {
            return;
        }
        // consumir: ni el ScrollArea del Arranger ni el resto lo vuelven a usar
        ui.input_mut(|i| {
            i.smooth_scroll_delta = egui::Vec2::ZERO;
            i.raw_scroll_delta = egui::Vec2::ZERO;
        });
        let dy = if raw.y != 0.0 { raw.y } else { raw.x };
        let up = dy > 0.0;
        if mods.command || mods.ctrl {
            let f = if up { 1.12 } else { 1.0 / 1.12 };
            self.px_per_tick = (self.px_per_tick * f).clamp(0.03, 0.9);
        } else if mods.alt {
            let f = if up { 1.1 } else { 1.0 / 1.1 };
            self.row_h = (self.row_h * f).clamp(9.0, 28.0);
        } else if mods.shift {
            self.h_scroll_offset = (self.h_scroll_offset - dy).max(0.0);
        } else {
            let delta = if up { 2i32 } else { -2i32 };
            let max_k = 127i32 - self.n_rows as i32 + 1;
            self.scroll_key = (self.scroll_key as i32 + delta).clamp(0, max_k.max(0)) as u8;
        }
    }

    /// Ayuda según la región de la rejilla bajo el ratón (herramienta activa, nota, borde).
    fn publish_grid_hint(&mut self, resp: &egui::Response, rect: Rect, notes: &[MidiNote]) {
        let Some(pos) = resp.hover_pos() else { return };
        let tk = ((pos.x - rect.left()) / self.px_per_tick).max(0.0) as u32;
        let key = self.key_at_full(rect, pos.y);
        let over = notes.iter().any(|n| {
            n.note == key && tk >= n.tick_start && tk < n.tick_start.saturating_add(n.tick_dur)
        });
        let edge = notes
            .iter()
            .any(|n| self.note_resize_edge(rect, pos, n).is_some());
        let (title, text) = match self.mode {
            _ if edge => ("Borde de nota", "arrastra para cambiar su duración"),
            RollMode::Draw if over => (
                "Nota",
                "arrastra para moverla (↑↓ cambia el tono); clic derecho la silencia",
            ),
            RollMode::Draw => (
                "Dibujar",
                "clic crea una nota con la duración de la cuadrícula; Alt = sin cuadrícula",
            ),
            RollMode::Select => (
                "Seleccionar",
                "arrastra un rectángulo para elegir notas; Mayús suma; arrastra las notas para moverlas",
            ),
            RollMode::Cut => ("Borrar", "clic sobre una nota la elimina"),
            RollMode::Knife => (
                "Dividir",
                "clic parte las notas en ese punto (ajustado a la cuadrícula)",
            ),
        };
        self.hint = Some((
            format!("{title}: {text}"),
            Some(format!("{} · {}", key_name(key), roll_ui::bar_beat_str(tk))),
        ));
    }

    /// Franja de color en el borde del teclado para las teclas que pertenecen a la escala.
    fn paint_scale_marks(&self, ui: &egui::Ui, rect: Rect) {
        if self.scale == Scale::Off {
            return;
        }
        let p = ui.painter_at(rect);
        for key in self.scroll_key as i32..=self.top_key() {
            let key = key as u8;
            if !self.scale.contains(self.scale_root, key) {
                continue;
            }
            let y = self.row_y_full(rect, key);
            let w = if key % 12 == self.scale_root % 12 { 5.0 } else { 3.0 };
            p.rect_filled(
                Rect::from_min_size(pos2(rect.right() - w, y + 1.0), vec2(w, self.row_h - 2.0)),
                0.0,
                theme().accent,
            );
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, shared: &SessionShared) {
        if !self.open {
            return;
        }
        self.embedded = false;
        let Some((t, s)) = self.target else { return };
        let clip = shared
            .state
            .lock()
            .unwrap()
            .tracks
            .get(t)
            .and_then(|tr| tr.clips.get(s))
            .cloned()
            .flatten();
        let Some(clip) = clip else {
            self.open = false;
            return;
        };

        // Groove clip (`PatternSequenceClip`): mismo piano roll, notas generadas
        // desde el banco global con color por patrón y edición sobre patrones
        // compartidos. No toca `midi_notes`. Solo pista `Groove`.
        let is_groove = shared
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .tracks
            .get(t)
            .map(is_groove_track)
            .unwrap_or(false);
        self.groove_clip = is_groove && clip.groove_sequence.is_some();
        if self.groove_clip {
            self.show_groove(ctx, shared, &clip, t, s);
            return;
        }
        self.groove_clip = false;

        let mut notes = clip.midi_notes.clone();
        let loop_ticks = clip.loop_bars.max(1) as u32 * TICKS_PER_BAR as u32;
        let mut changed = false;
        let mut close = false;

        // Scroll/zoom (los atajos van por el dispatch unificado en view/keymap.rs).
        ctx.input_mut(|i| {
            if i.modifiers.ctrl && i.raw_scroll_delta.y != 0.0 {
                let factor = if i.raw_scroll_delta.y > 0.0 { 1.12 } else { 1.0 / 1.12 };
                self.px_per_tick = (self.px_per_tick * factor).clamp(0.03, 0.9);
            } else if !i.modifiers.ctrl && i.raw_scroll_delta.y != 0.0 {
                let delta = if i.raw_scroll_delta.y > 0.0 { 2i32 } else { -2i32 };
                let max_k = 127i32 - self.n_rows as i32 + 1;
                self.scroll_key = (self.scroll_key as i32 + delta).clamp(0, max_k.max(0)) as u8;
            }
        });

        let mut open = self.open;
        let mut win = egui::Window::new("Piano Roll")
            .open(&mut open)
            .resizable(true)
            .collapsible(false)
            .default_size(self.window_size.unwrap_or(egui::vec2(980.0, 360.0)))
            .min_size(egui::vec2(520.0, 220.0));
        if let Some(pos) = self.window_pos {
            win = win.default_pos(pos);
        }
        let resp = win.show(ctx, |ui| {
            self.show_body(
                ui,
                &clip,
                &mut notes,
                t,
                s,
                shared,
                loop_ticks,
                &mut changed,
                &mut close,
            );
        });
        if let Some(r) = &resp {
            self.window_pos = Some(r.response.rect.left_top());
            self.window_size = Some(r.response.rect.size());
            self.rect = r.response.rect;
            let hover = ctx.pointer_hover_pos().map(|p| r.response.rect.contains(p)).unwrap_or(false);
            self.hot = r.response.hovered() || r.response.has_focus() || hover;
        } else {
            self.hot = false;
            self.rect = egui::Rect::NOTHING;
        }
        self.open = open;

        if close {
            self.open = false;
        }
        if !self.open {
            if let Some((tsel, note)) = self.audition_note.take() {
                shared.apply_control(ControlCmd::LiveNoteOff {
                    track: tsel as u8,
                    note,
                });
            }
        }
        if self.focus_notes_on_open {
            self.focus_on_notes(&notes);
            self.focus_notes_on_open = false;
        }

        if changed {
            let new_loop_bars = self.pending_loop_bars.take();
            shared.edit(|st| {
                if let Some(tr) = st.tracks.get_mut(t) {
                    if let Some(Some(c)) = tr.clips.get_mut(s) {
                        c.midi_notes = notes;
                        if let Some(lb) = new_loop_bars {
                            // «Loop = selección» recorta de verdad: no queda material oculto.
                            c.loop_bars = lb;
                            c.loop_start_bar = 0;
                            c.loop_enabled = true;
                            c.hidden_notes.clear();
                            c.hidden_points.clear();
                        }
                    }
                }
            });
            shared.sync_midi(t, s);
        }
        if let Some((d_start, d_end)) = self.pending_loop_move.take() {
            shared.edit(|st| {
                let tempo = st.tempo;
                if let Some(Some(c)) = st.tracks.get_mut(t).and_then(|tr| tr.clips.get_mut(s)) {
                    c.move_loop_edges(d_start, d_end, tempo);
                }
            });
            shared.sync_midi(t, s);
            self.sel.clear();
        }
        if self.pending_loop_toggle {
            self.pending_loop_toggle = false;
            shared.edit(|st| {
                if let Some(Some(c)) = st.tracks.get_mut(t).and_then(|tr| tr.clips.get_mut(s)) {
                    c.loop_enabled = !c.loop_enabled;
                }
            });
        }
    }

    /// Piano roll para clips Groove (`PatternSequenceClip`). Reutiliza esta
    /// ventana; no crea editor nuevo. Notas generadas desde el banco global
    /// con color por patrón; editar togglea celdas del patrón compartido.
    fn show_groove(
        &mut self,
        ctx: &egui::Context,
        shared: &SessionShared,
        clip: &lanzadera_core::Clip,
        t: usize,
        s: usize,
    ) {
        let (seq, bank) = {
            let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            let seq = clip.groove_sequence.clone().unwrap_or_default();
            (seq, st.groove_pattern_bank.clone())
        };
        let notes = seq.to_groove_notes(&bank, 36);
        let mut open = self.open;
        let mut win = egui::Window::new("Piano Roll · Groove clip")
            .open(&mut open)
            .resizable(true)
            .collapsible(false)
            .default_size(self.window_size.unwrap_or(egui::vec2(1000.0, 380.0)))
            .min_size(egui::vec2(560.0, 240.0));
        if let Some(pos) = self.window_pos {
            win = win.default_pos(pos);
        }
        let resp = win.show(ctx, |ui| {
            self.show_groove_body(ui, shared, t, s, &seq, &bank, &notes)
        });
        if let Some(r) = &resp {
            self.window_pos = Some(r.response.rect.left_top());
            self.window_size = Some(r.response.rect.size());
        }
        self.open = open;
    }

    fn show_groove_body(
        &mut self,
        ui: &mut egui::Ui,
        shared: &SessionShared,
        t: usize,
        s: usize,
        seq: &PatternSequenceClip,
        bank: &GroovePatternBank,
        notes: &[GrooveNote],
    ) {
        const PADS: usize = 25;
        const ROW_H: f32 = 14.0;
        const STEP_W: f32 = 15.0;
        const KEY_W: f32 = 64.0;
        const RULER_H: f32 = 22.0;
        const BLOCKS_H: f32 = 26.0;
        let step_ticks = GROOVE_TICKS_PER_STEP as u32;
        let clip_len = seq.length_ticks_total().min(u32::MAX as u64) as u32;
        let total_steps = (clip_len / step_ticks).max(1) as usize;
        let bar_ticks = (TICKS_PER_BAR as u32).max(step_ticks);

        // ── Toolbar (diseño alineado al Piano Roll) ──────────────────
        use crate::icons::Icon;
        self.hint = None;
        let mut density = seq.density.min(100);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing = vec2(3.0, 4.0);
            // Fila 1: identidad + acciones de clip/patrón
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    egui::RichText::new(format!("{} · Groove · P{} · S{}", seq.name, t + 1, s + 1))
                        .strong()
                        .color(theme().accent_gold),
                );
                roll_ui::vsep(ui);
                let mut bars = ((seq.length_ticks_total() as f32 / TICKS_PER_BAR as f32).ceil().max(1.0)) as i32;
                ui.label(egui::RichText::new("Compases").size(10.0).color(theme().text_dim));
                let r = ui.add(egui::DragValue::new(&mut bars).range(1..=64));
                if r.hovered() || r.dragged() {
                    self.hint = Some(("Compases: duración total del clip de groove.".into(), Some(format!("{}", bars))));
                }
                if r.changed() {
                    let new_ticks = (bars.clamp(1, 64) as u64) * TICKS_PER_BAR;
                    shared.edit(|st| {
                        if let Some(c) = st.tracks.get_mut(t).and_then(|tr| tr.clips.get_mut(s)).and_then(|c| c.as_mut()) {
                            c.loop_bars = bars.clamp(1, 255) as u8;
                            if let Some(g) = c.groove_sequence.as_mut() { g.length_ticks = new_ticks; }
                        }
                    });
                }
                roll_ui::vsep(ui);
                if roll_ui::tool_button(ui, &mut self.hint, Icon::Quantize, false, true, "Cuantizar compás", None,
                    "ajusta inicio y largo de los bloques al compás (mantiene la fluidez musical)", None) {
                    quantize_groove_blocks_to_bar(shared, t, s);
                }
                if roll_ui::tool_button(ui, &mut self.hint, Icon::Quantize, false, true, "Cuantizar pasos", None,
                    "re-escribe el patrón usado alineando sus pasos a la rejilla", None) {
                    quantize_groove_patterns_steps(shared, t, s);
                }
                roll_ui::vsep(ui);
                if roll_ui::tool_button(ui, &mut self.hint, Icon::Duplicate, false, true, "Hacer único (clip)", None,
                    "clona los patrones usados y re-enlaza solo este clip (no afecta otros clips)", None) {
                    make_unique_clip(shared, t, s);
                }
                if roll_ui::tool_button(ui, &mut self.hint, Icon::Duplicate, false, true, "Hacer único (bloques)", None,
                    "clona el patrón de cada bloque y re-enlaza", None) {
                    make_unique_blocks(shared, t, s);
                }
                roll_ui::vsep(ui);
                ui.label(egui::RichText::new(format!("{} variaciones", seq.blocks.len())).size(10.0).color(theme().text_dim));
            });

            // Fila 2: densidad del clip + vista/leyenda
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new("Densidad").size(10.0).color(theme().text_dim));
                ui.spacing_mut().slider_width = 120.0;
                let r = ui.add(egui::Slider::new(&mut density, 0u8..=100u8).suffix("%").show_value(true));
                if r.hovered() || r.dragged() {
                    self.hint = Some((
                        "Densidad del clip: 100% = todo. Al bajar quedan kick+snare (≈10%), solo kick (≈5%), y en 0% solo el kick del primer compás. Solo afecta a este clip.".into(),
                        Some(format!("{}%", density)),
                    ));
                }
                if r.changed() {
                    shared.edit(|st| {
                        if let Some(c) = st.tracks.get_mut(t).and_then(|tr| tr.clips.get_mut(s)).and_then(|c| c.as_mut()) {
                            if let Some(g) = c.groove_sequence.as_mut() { g.density = density; }
                        }
                    });
                }
                roll_ui::vsep(ui);
                ui.label(egui::RichText::new("Patrones").size(10.0).color(theme().text_dim));
                let mut used: Vec<u64> = notes.iter().map(|n| n.pattern_id).collect();
                used.extend(seq.blocks.iter().map(|b| b.pattern_id));
                used.sort_unstable();
                used.dedup();
                for id in &used {
                    if let Some(p) = bank.pattern(*id) {
                        let c = Color32::from_rgb(p.color[0], p.color[1], p.color[2]);
                        let (rr, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                        ui.painter().rect_filled(rr, 2.0, c);
                        ui.label(egui::RichText::new(&p.name).small());
                    }
                }
                roll_ui::vsep(ui);
                ui.label(egui::RichText::new("Clic: ciclo paso · rueda central: ciclo único · arrastrar ↑↓: velocidad · clic der.: ghost").size(10.0).color(theme().text_dim));
            });
        });
        if self.show_info_strip {
            roll_ui::hint_strip(ui, &self.hint_last);
        }
        ui.separator();

        let w = total_steps as f32 * STEP_W;
        let h = PADS as f32 * ROW_H;
        let blocks_h = BLOCKS_H + RULER_H;

        egui::ScrollArea::horizontal().id_source(("groove_roll_scroll", t, s)).show(ui, |ui| {
            ui.vertical(|ui| {
                // ── Fila de bloques de patrón ─────────────────────────
                let (blocks_rect, _) = ui.allocate_exact_size(vec2(KEY_W + w, blocks_h), Sense::hover());
                let grid_left = blocks_rect.left() + KEY_W;
                let grid_top = blocks_rect.top();
                // regla de compases
                for bar in 0..=(clip_len / bar_ticks) {
                    let x = grid_left + (bar * bar_ticks) as f32 / step_ticks as f32 * STEP_W;
                    let p = ui.painter();
                    p.line_segment([pos2(x, grid_top + BLOCKS_H), pos2(x, grid_top + blocks_h)], Stroke::new(1.0, theme().strip_border));
                    p.text(pos2(x + 2.0, grid_top + BLOCKS_H), Align2::LEFT_TOP, format!("{}", bar + 1), FontId::proportional(9.0), theme().text_dim);
                }
                for (bi, b) in seq.blocks.iter().enumerate() {
                    let span = b.length_ticks_total().min(u32::MAX as u64) as u32;
                    let x0 = grid_left + b.start_tick as f32 / step_ticks as f32 * STEP_W;
                    let x1 = x0 + span as f32 / step_ticks as f32 * STEP_W;
                    let rect = Rect::from_min_max(pos2(x0, grid_top), pos2(x1.max(x0 + 1.0), grid_top + BLOCKS_H));
                    let name = bank.pattern(b.pattern_id).map(|p| p.name.clone()).unwrap_or_else(|| format!("#{}", b.pattern_id));
                    let color = bank.pattern(b.pattern_id).map(|p| Color32::from_rgb(p.color[0], p.color[1], p.color[2])).unwrap_or(theme().accent_gold);
                    let p = ui.painter();
                    p.rect_filled(rect, 3.0, color.gamma_multiply(if b.muted { 0.18 } else { 0.42 }));
                    p.rect_stroke(rect, 3.0, Stroke::new(1.0, color));
                    let label = if b.repeats > 1 { format!("{name} ×{}", b.repeats) } else { name };
                    p.text(rect.left_top() + vec2(3.0, 2.0), Align2::LEFT_TOP, label, FontId::proportional(10.0), theme().text_bright);
                    p.text(rect.left_top() + vec2(3.0, 13.0), Align2::LEFT_TOP, format!("bloque {}", bi + 1), FontId::proportional(8.0), theme().text_dim);
                    // repeticiones internas
                    if let Some(pat) = bank.pattern(b.pattern_id) {
                        let pat_steps = pat.steps().max(1);
                        let total = (span / step_ticks).max(1) as usize;
                        let reps = total.div_ceil(pat_steps);
                        for r in 1..reps {
                            let xr = x0 + (r * pat_steps) as f32 * STEP_W;
                            if xr < x1 { ui.painter().line_segment([pos2(xr, rect.top()), pos2(xr, rect.bottom())], Stroke::new(1.0, color.gamma_multiply(0.6))); }
                        }
                    }
                }

                // ── Grid ──────────────────────────────────────────────
                let (grid, resp) = ui.allocate_exact_size(vec2(KEY_W + w, h), Sense::click_and_drag());
                let left = grid.left() + KEY_W;
                let top = grid.top();
                let painter = ui.painter().clone();
                // columnas
                for stp in 0..=total_steps {
                    let x = left + stp as f32 * STEP_W;
                    let bar = (stp % GROOVE_STEPS_PER_BAR) == 0;
                    let big = ((stp * step_ticks as usize) % bar_ticks as usize) == 0;
                    let col = if big { theme().strip_border } else { theme().strip_border };
                    painter.line_segment([pos2(x, top), pos2(x, top + h)], Stroke::new(if bar { 1.2 } else { 0.5 }, col));
                }
                // filas + etiquetas pad
                for pad in 0..PADS {
                    let y = top + pad as f32 * ROW_H;
                    painter.line_segment([pos2(left, y), pos2(left + w, y)], Stroke::new(0.5, theme().strip_border));
                    painter.rect_filled(Rect::from_min_size(pos2(grid.left(), y), vec2(KEY_W - 2.0, ROW_H)), 0.0, if pad % 2 == 0 { theme().bg } else { theme().panel });
                    painter.text(pos2(grid.left() + 4.0, y + ROW_H * 0.5), Align2::LEFT_CENTER, pad_name(pad), FontId::proportional(9.0), theme().text_dim);
                }
                painter.line_segment([pos2(left, top + h), pos2(left + w, top + h)], Stroke::new(1.0, theme().strip_border));
                // límites de bloque
                for b in &seq.blocks {
                    let x = left + b.start_tick as f32 / step_ticks as f32 * STEP_W;
                    painter.line_segment([pos2(x, top), pos2(x, top + h)], Stroke::new(1.2, theme().accent_gold.gamma_multiply(0.5)));
                }
                // notas coloreadas por patrón (ghost = más tenue)
                for n in notes {
                    let pad = n.pad as usize;
                    if pad >= PADS { continue; }
                    let x = left + n.midi.tick_start as f32 / step_ticks as f32 * STEP_W;
                    let rect = Rect::from_min_size(pos2(x + 1.0, top + pad as f32 * ROW_H + 1.0), vec2(STEP_W - 2.0, ROW_H - 2.0));
                    let color = bank.pattern(n.pattern_id).map(|p| Color32::from_rgb(p.color[0], p.color[1], p.color[2])).unwrap_or(theme().accent_gold);
                    let v = 0.45 + 0.55 * (n.midi.vel as f32 / 127.0);
                    let is_ghost = n.midi.vel <= 40; // heurística visual (vel baja)
                    let alpha = if is_ghost { 90u8 } else { 255u8 };
                    let col = Color32::from_rgba_unmultiplied((color.r() as f32 * v) as u8, (color.g() as f32 * v) as u8, (color.b() as f32 * v) as u8, alpha);
                    painter.rect_filled(rect, 2.0, col);
                    painter.rect_stroke(rect, 2.0, Stroke::new(0.5, Color32::from_rgba_unmultiplied(0,0,0,70)));
                    if is_ghost {
                        painter.text(rect.center(), Align2::CENTER_CENTER, "g", FontId::proportional(8.0), theme().text_dim);
                    }
                }

                // ── Edición (misma lógica que celdas Groove): click ciclo, secundario ghost, arrastre vertical = vel ──
                // resolve: (pattern_id, pad, step, on, vel, block_index, repeat)
                let resolve_cell = |pos: egui::Pos2| -> Option<(u64, usize, usize, bool, u8, usize, u32)> {
                    let gx = pos.x - left; let gy = pos.y - top;
                    if gx < 0.0 || gy < 0.0 || gx >= w || gy >= h { return None; }
                    let pad = ((gy / ROW_H) as usize).min(PADS - 1);
                    let abs_step = (gx / STEP_W) as u64;
                    let tick = abs_step * step_ticks as u64;
                    // hit en nota renderizada
                    if let Some(n) = notes.iter().find(|n| {
                        let nx = left + n.midi.tick_start as f32 / step_ticks as f32 * STEP_W;
                        let ny = top + n.pad as f32 * ROW_H;
                        pos.x >= nx && pos.x < nx + STEP_W && pos.y >= ny && pos.y < ny + ROW_H
                    }) {
                        let cur = bank.pattern(n.pattern_id).map(|p| p.cell_at(n.pad as usize, n.step as usize)).unwrap_or_default();
                        return Some((n.pattern_id, n.pad as usize, n.step as usize, cur.on(), cur.vel, n.block_index, n.repeat));
                    }
                    // celda vacía -> mapear a bloque/patrón
                    let bi = block_at(seq, tick)?;
                    let b = &seq.blocks[bi];
                    if b.muted { return None; }
                    let pat = bank.pattern(b.pattern_id)?;
                    let pat_len = pat.length_ticks().max(1);
                    let repeat = ((tick.saturating_sub(b.start_tick)) / pat_len) as u32;
                    let base = b.start_tick + repeat as u64 * pat_len;
                    let step = (((tick.saturating_sub(base)) / GROOVE_TICKS_PER_STEP) % pat.steps() as u64) as usize;
                    let cur = pat.cell_at(pad, step);
                    Some((b.pattern_id, pad, step, cur.on(), cur.vel, bi, repeat))
                };

                if resp.drag_started_by(egui::PointerButton::Primary) {
                    if let Some((pid, pad, step, on, vel, _bi, _rep)) = resp.interact_pointer_pos().and_then(|p| resolve_cell(p)) {
                        self.groove_drag = Some((pid, pad, step, vel as i32, on));
                    }
                }
                if resp.dragged_by(egui::PointerButton::Primary) {
                    if let (Some(d), Some(pos), Some(o)) = (self.groove_drag, resp.interact_pointer_pos(), ui.input(|i| i.pointer.press_origin())) {
                        if d.4 { // was_on
                            set_groove_cell_vel(shared, d.0, d.1, d.2, d.3 + ((o.y - pos.y) * 1.3) as i32);
                        }
                    }
                }
                if resp.drag_stopped() { self.groove_drag = None; }
                if resp.clicked_by(egui::PointerButton::Primary) {
                    if let Some((pid, pad, step, _on, _vel, _bi, _rep)) = resp.interact_pointer_pos().and_then(|p| resolve_cell(p)) {
                        cycle_groove_cell(shared, pid, pad, step);
                    }
                }
                if resp.secondary_clicked() {
                    if let Some((pid, pad, step, _on, _vel, _bi, _rep)) = resp.interact_pointer_pos().and_then(|p| resolve_cell(p)) {
                        toggle_groove_ghost(shared, pid, pad, step);
                    }
                }
                // Clic rueda central: edición única (no repetida en patrón repetido).
                let mid_drag_id = ui.id().with(("groove_mid_drag", t, s));
                if resp.drag_started_by(egui::PointerButton::Middle) {
                    if let Some((pid, pad, step, on, vel, bi, rep)) = resp.interact_pointer_pos().and_then(|p| resolve_cell(p)) {
                        let (pid2, step2) = make_unique_occurrence_clip(shared, t, s, bi, rep, pid, step);
                        ui.ctx().data_mut(|d| d.insert_temp(mid_drag_id, (pid2, pad, step2, vel as i32, on, true)));
                    }
                }
                if resp.dragged_by(egui::PointerButton::Middle) {
                    let d = ui.ctx().data(|d| d.get_temp::<(u64, usize, usize, i32, bool, bool)>(mid_drag_id));
                    if let (Some(d), Some(pos), Some(o)) = (d, resp.interact_pointer_pos(), ui.input(|i| i.pointer.press_origin())) {
                        if d.4 {
                            set_groove_cell_vel(shared, d.0, d.1, d.2, d.3 + ((o.y - pos.y) * 1.3) as i32);
                        }
                    }
                }
                if resp.drag_stopped_by(egui::PointerButton::Middle) {
                    let d = ui.ctx().data(|d| d.get_temp::<(u64, usize, usize, i32, bool, bool)>(mid_drag_id));
                    if let Some(d) = d {
                        // si no hubo arrastre real (vel no cambió mucho), tratar como click: ciclo único
                        let dragged = ui.input(|i| i.pointer.press_origin().zip(i.pointer.interact_pos()).map(|(a,b)|(a.y-b.y).abs() > 3.0).unwrap_or(false));
                        if !dragged {
                            cycle_groove_cell(shared, d.0, d.1, d.2);
                        }
                        ui.ctx().data_mut(|dm| dm.remove::<(u64, usize, usize, i32, bool, bool)>(mid_drag_id));
                    }
                }
                if resp.hovered() {
                    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("hover_hint"), crate::view::HoverHint::simple("Groove piano roll: clic ciclo (repetido) · rueda central ciclo único (no repetido) · arrastrar vertical velocidad · clic derecho ghost".to_string())));
                }
            });
        });
        self.hint_last = self.hint.clone();
    }

    /// M4 piano roll acoplado para `ClipSourceKind::Midi` de arranger. No relanza clip.
    pub fn show_embedded(&mut self, ui: &mut egui::Ui, shared: &SessionShared, source_id: u64) {
        let source = {
            let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            st.arrangement.source(source_id).cloned()
        };
        let Some(source) = source else {
            return;
        };
        let lanzadera_core::ClipSourceKind::Midi { notes, length_tick } = source.kind else {
            return;
        };
        let mut notes = notes;
        let loop_ticks = length_tick.clamp(1, u32::MAX as u64) as u32;
        let mut clip = lanzadera_core::Clip::default();
        clip.name = "Arranger".into();
        clip.loop_bars = ((loop_ticks / TICKS_PER_BAR as u32).max(1)) as u8;
        clip.midi_notes = notes.clone();
        let mut changed = false;
        let mut close = false;
        // Al cambiar de clip: la selección de otro clip dejaba índices que apuntaban a notas
        // equivocadas, y la vista se quedaba en un registro sin notas.
        if self.last_source != Some(source_id) {
            self.last_source = Some(source_id);
            self.sel.clear();
            self.drag = None;
            self.band = None;
            self.focus_notes_on_open = true;
        }
        // Atajos de teclado también en el roll embebido, solo con el puntero encima.
        let over = self.last_rect.map(|r| ui.rect_contains_pointer(r)).unwrap_or(false);
        changed |= self.handle_input(ui.ctx(), &mut notes, loop_ticks, over);
        self.show_body(
            ui,
            &clip,
            &mut notes,
            0,
            0,
            shared,
            loop_ticks,
            &mut changed,
            &mut close,
        );
        if self.focus_notes_on_open {
            self.focus_on_notes(&notes);
            self.focus_notes_on_open = false;
        }
        if changed {
            let new_loop_bars = self.pending_loop_bars.take();
            shared.edit(|st| {
                if let Some(src) = st.arrangement.source_mut(source_id) {
                    if let lanzadera_core::ClipSourceKind::Midi {
                        notes: n,
                        length_tick,
                    } = &mut src.kind
                    {
                        *n = notes.clone();
                        if let Some(lb) = new_loop_bars {
                            *length_tick = lb.max(1) as u64 * TICKS_PER_BAR;
                        }
                    }
                }
            });
        }
        // `show_embedded` no relanza el clip; audición sigue siendo live por armada.
    }

    /// Editor Groove para `ClipSourceKind::GroovePatternSequence` del Arranger.
    /// Misma UI que el piano roll groove de clips (bloques + grid + edición).
    pub fn show_groove_source_embedded(
        &mut self,
        ui: &mut egui::Ui,
        shared: &SessionShared,
        source_id: u64,
    ) {
        let (seq, bank) = {
            let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            let seq = st
                .arrangement
                .source(source_id)
                .and_then(|src| match &src.kind {
                    lanzadera_core::ClipSourceKind::GroovePatternSequence { sequence, .. } => {
                        Some(sequence.clone())
                    }
                    _ => None,
                })
                .unwrap_or_default();
            (seq, st.groove_pattern_bank.clone())
        };
        let notes = seq.to_groove_notes(&bank, 36);
        const PADS: usize = 25;
        const ROW_H: f32 = 14.0;
        const STEP_W: f32 = 15.0;
        const KEY_W: f32 = 64.0;
        const RULER_H: f32 = 22.0;
        const BLOCKS_H: f32 = 26.0;
        let step_ticks = GROOVE_TICKS_PER_STEP as u32;
        let clip_len = seq.length_ticks_total().min(u32::MAX as u64) as u32;
        let total_steps = (clip_len / step_ticks).max(1) as usize;
        let bar_ticks = (TICKS_PER_BAR as u32).max(step_ticks);

        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(format!("{} · Groove · mini-arrange", seq.name)).strong().color(theme().accent_gold));
            ui.separator();
            let mut bars = ((seq.length_ticks_total() as f32 / TICKS_PER_BAR as f32).ceil().max(1.0)) as i32;
            ui.label("Compases");
            if ui.add(egui::DragValue::new(&mut bars).range(1..=64)).changed() {
                let new_ticks = (bars.clamp(1,64) as u64) * TICKS_PER_BAR;
                shared.edit(|st| {
                    if let Some(src) = st.arrangement.source_mut(source_id) {
                        if let lanzadera_core::ClipSourceKind::GroovePatternSequence { sequence, length_tick } = &mut src.kind {
                            sequence.length_ticks = new_ticks;
                            *length_tick = new_ticks;
                        }
                    }
                });
            }
            ui.label(egui::RichText::new(format!("· {} variaciones", seq.blocks.len())).small().color(theme().text_dim));
            ui.separator();
            ui.label(egui::RichText::new("Clic vacío = añadir paso · clic nota = quitar · patrón compartido (editar afecta a todos los clips)").small().color(theme().text_dim));
            ui.separator();
            let mut used: Vec<u64> = notes.iter().map(|n| n.pattern_id).collect();
            used.extend(seq.blocks.iter().map(|b| b.pattern_id));
            used.sort_unstable(); used.dedup();
            for id in &used {
                if let Some(p) = bank.pattern(*id) {
                    let c = Color32::from_rgb(p.color[0], p.color[1], p.color[2]);
                    let (r, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                    ui.painter().rect_filled(r, 2.0, c);
                    ui.label(egui::RichText::new(&p.name).small());
                }
            }
            ui.separator();
            if ui.small_button("Hacer único (clip)").on_hover_text("Clona los patrones usados y re-enlaza solo este clip").clicked() {
                make_unique_clip_source(shared, source_id);
            }
            if ui.small_button("Hacer único (bloques)").on_hover_text("Clona el patrón de cada bloque y re-enlaza").clicked() {
                make_unique_blocks_source(shared, source_id);
            }
            ui.separator();
            if ui.small_button("Cuantizar compás").on_hover_text("Ajusta inicio/largo de bloques al compás").clicked() {
                quantize_groove_blocks_to_bar_source(shared, source_id);
            }
            if ui.small_button("Cuantizar pasos").on_hover_text("Alinea patrones usados a la rejilla").clicked() {
                quantize_groove_patterns_steps_source(shared, source_id);
            }
        });
        ui.separator();

        let w = total_steps as f32 * STEP_W;
        let h = PADS as f32 * ROW_H;
        let blocks_h = BLOCKS_H + RULER_H;

        egui::ScrollArea::horizontal().id_source(("groove_roll_scroll_src", source_id)).show(ui, |ui| {
            ui.vertical(|ui| {
                let (blocks_rect, _) = ui.allocate_exact_size(vec2(KEY_W + w, blocks_h), Sense::hover());
                let grid_left = blocks_rect.left() + KEY_W;
                let grid_top = blocks_rect.top();
                for bar in 0..=(clip_len / bar_ticks) {
                    let x = grid_left + (bar * bar_ticks) as f32 / step_ticks as f32 * STEP_W;
                    let p = ui.painter();
                    p.line_segment([pos2(x, grid_top + BLOCKS_H), pos2(x, grid_top + blocks_h)], Stroke::new(1.0, theme().strip_border));
                    p.text(pos2(x + 2.0, grid_top + BLOCKS_H), Align2::LEFT_TOP, format!("{}", bar + 1), FontId::proportional(9.0), theme().text_dim);
                }
                for (bi, b) in seq.blocks.iter().enumerate() {
                    let span = b.length_ticks_total().min(u32::MAX as u64) as u32;
                    let x0 = grid_left + b.start_tick as f32 / step_ticks as f32 * STEP_W;
                    let x1 = x0 + span as f32 / step_ticks as f32 * STEP_W;
                    let rect = Rect::from_min_max(pos2(x0, grid_top), pos2(x1.max(x0 + 1.0), grid_top + BLOCKS_H));
                    let name = bank.pattern(b.pattern_id).map(|p| p.name.clone()).unwrap_or_else(|| format!("#{}", b.pattern_id));
                    let color = bank.pattern(b.pattern_id).map(|p| Color32::from_rgb(p.color[0], p.color[1], p.color[2])).unwrap_or(theme().accent_gold);
                    let p = ui.painter();
                    p.rect_filled(rect, 3.0, color.gamma_multiply(if b.muted { 0.18 } else { 0.42 }));
                    p.rect_stroke(rect, 3.0, Stroke::new(1.0, color));
                    let label = if b.repeats > 1 { format!("{name} ×{}", b.repeats) } else { name };
                    p.text(rect.left_top() + vec2(3.0, 2.0), Align2::LEFT_TOP, label, FontId::proportional(10.0), theme().text_bright);
                    p.text(rect.left_top() + vec2(3.0, 13.0), Align2::LEFT_TOP, format!("bloque {}", bi + 1), FontId::proportional(8.0), theme().text_dim);
                    if let Some(pat) = bank.pattern(b.pattern_id) {
                        let pat_steps = pat.steps().max(1);
                        let total = (span / step_ticks).max(1) as usize;
                        let reps = total.div_ceil(pat_steps);
                        for r in 1..reps {
                            let xr = x0 + (r * pat_steps) as f32 * STEP_W;
                            if xr < x1 { ui.painter().line_segment([pos2(xr, rect.top()), pos2(xr, rect.bottom())], Stroke::new(1.0, color.gamma_multiply(0.6))); }
                        }
                    }
                }

                let (grid, resp) = ui.allocate_exact_size(vec2(KEY_W + w, h), Sense::click_and_drag());
                let left = grid.left() + KEY_W;
                let top = grid.top();
                let painter = ui.painter().clone();
                for stp in 0..=total_steps {
                    let x = left + stp as f32 * STEP_W;
                    let bar = (stp % GROOVE_STEPS_PER_BAR) == 0;
                    let big = ((stp * step_ticks as usize) % bar_ticks as usize) == 0;
                    let col = if big { theme().strip_border } else { theme().strip_border };
                    painter.line_segment([pos2(x, top), pos2(x, top + h)], Stroke::new(if bar { 1.2 } else { 0.5 }, col));
                }
                for pad in 0..PADS {
                    let y = top + pad as f32 * ROW_H;
                    painter.line_segment([pos2(left, y), pos2(left + w, y)], Stroke::new(0.5, theme().strip_border));
                    painter.rect_filled(Rect::from_min_size(pos2(grid.left(), y), vec2(KEY_W - 2.0, ROW_H)), 0.0, if pad % 2 == 0 { theme().bg } else { theme().panel });
                    painter.text(pos2(grid.left() + 4.0, y + ROW_H * 0.5), Align2::LEFT_CENTER, pad_name(pad), FontId::proportional(9.0), theme().text_dim);
                }
                painter.line_segment([pos2(left, top + h), pos2(left + w, top + h)], Stroke::new(1.0, theme().strip_border));
                for b in &seq.blocks {
                    let x = left + b.start_tick as f32 / step_ticks as f32 * STEP_W;
                    painter.line_segment([pos2(x, top), pos2(x, top + h)], Stroke::new(1.2, theme().accent_gold.gamma_multiply(0.5)));
                }
                for n in &notes {
                    let pad = n.pad as usize;
                    if pad >= PADS { continue; }
                    let x = left + n.midi.tick_start as f32 / step_ticks as f32 * STEP_W;
                    let rect = Rect::from_min_size(pos2(x + 1.0, top + pad as f32 * ROW_H + 1.0), vec2(STEP_W - 2.0, ROW_H - 2.0));
                    let color = bank.pattern(n.pattern_id).map(|p| Color32::from_rgb(p.color[0], p.color[1], p.color[2])).unwrap_or(theme().accent_gold);
                    let v = 0.45 + 0.55 * (n.midi.vel as f32 / 127.0);
                    let is_ghost = n.midi.vel <= 40;
                    let alpha = if is_ghost { 90u8 } else { 255u8 };
                    let col = Color32::from_rgba_unmultiplied((color.r() as f32 * v) as u8, (color.g() as f32 * v) as u8, (color.b() as f32 * v) as u8, alpha);
                    painter.rect_filled(rect, 2.0, col);
                    painter.rect_stroke(rect, 2.0, Stroke::new(0.5, Color32::from_rgba_unmultiplied(0,0,0,70)));
                    if is_ghost { painter.text(rect.center(), Align2::CENTER_CENTER, "g", FontId::proportional(8.0), theme().text_dim); }
                }

                let resolve_cell = |pos: egui::Pos2| -> Option<(u64, usize, usize, bool, u8, usize, u32)> {
                    let gx = pos.x - left; let gy = pos.y - top;
                    if gx < 0.0 || gy < 0.0 || gx >= w || gy >= h { return None; }
                    let pad = ((gy / ROW_H) as usize).min(PADS - 1);
                    let abs_step = (gx / STEP_W) as u64;
                    let tick = abs_step * step_ticks as u64;
                    if let Some(n) = notes.iter().find(|n| {
                        let nx = left + n.midi.tick_start as f32 / step_ticks as f32 * STEP_W;
                        let ny = top + n.pad as f32 * ROW_H;
                        pos.x >= nx && pos.x < nx + STEP_W && pos.y >= ny && pos.y < ny + ROW_H
                    }) {
                        let cur = bank.pattern(n.pattern_id).map(|p| p.cell_at(n.pad as usize, n.step as usize)).unwrap_or_default();
                        return Some((n.pattern_id, n.pad as usize, n.step as usize, cur.on(), cur.vel, n.block_index, n.repeat));
                    }
                    let bi = block_at(&seq, tick)?;
                    let b = &seq.blocks[bi];
                    if b.muted { return None; }
                    let pat = bank.pattern(b.pattern_id)?;
                    let pat_len = pat.length_ticks().max(1);
                    let repeat = ((tick.saturating_sub(b.start_tick)) / pat_len) as u32;
                    let base = b.start_tick + repeat as u64 * pat_len;
                    let step = (((tick.saturating_sub(base)) / GROOVE_TICKS_PER_STEP) % pat.steps() as u64) as usize;
                    let cur = pat.cell_at(pad, step);
                    Some((b.pattern_id, pad, step, cur.on(), cur.vel, bi, repeat))
                };

                let drag_id = egui::Id::new(("groove_src_drag", source_id));
                if resp.drag_started_by(egui::PointerButton::Primary) {
                    if let Some((pid, pad, step, on, vel, _bi, _rep)) = resp.interact_pointer_pos().and_then(|p| resolve_cell(p)) {
                        ui.ctx().data_mut(|d| d.insert_temp(drag_id, (pid, pad, step, vel as i32, on)));
                    }
                }
                if resp.dragged_by(egui::PointerButton::Primary) {
                    let d = ui.ctx().data(|d| d.get_temp::<(u64, usize, usize, i32, bool)>(drag_id));
                    if let (Some(d), Some(pos), Some(o)) = (d, resp.interact_pointer_pos(), ui.input(|i| i.pointer.press_origin())) {
                        if d.4 {
                            set_groove_cell_vel(shared, d.0, d.1, d.2, d.3 + ((o.y - pos.y) * 1.3) as i32);
                        }
                    }
                }
                if resp.drag_stopped() { ui.ctx().data_mut(|d| d.remove::<(u64, usize, usize, i32, bool)>(drag_id)); }
                if resp.clicked_by(egui::PointerButton::Primary) {
                    if let Some((pid, pad, step, _on, _vel, _bi, _rep)) = resp.interact_pointer_pos().and_then(|p| resolve_cell(p)) {
                        cycle_groove_cell(shared, pid, pad, step);
                    }
                }
                if resp.secondary_clicked() {
                    if let Some((pid, pad, step, _on, _vel, _bi, _rep)) = resp.interact_pointer_pos().and_then(|p| resolve_cell(p)) {
                        toggle_groove_ghost(shared, pid, pad, step);
                    }
                }
                let mid_drag_id = ui.id().with(("groove_src_mid_drag", source_id));
                if resp.drag_started_by(egui::PointerButton::Middle) {
                    if let Some((pid, pad, step, on, vel, bi, rep)) = resp.interact_pointer_pos().and_then(|p| resolve_cell(p)) {
                        let (pid2, step2) = make_unique_occurrence_source(shared, source_id, bi, rep, pid, step);
                        ui.ctx().data_mut(|d| d.insert_temp(mid_drag_id, (pid2, pad, step2, vel as i32, on, true)));
                    }
                }
                if resp.dragged_by(egui::PointerButton::Middle) {
                    let d = ui.ctx().data(|d| d.get_temp::<(u64, usize, usize, i32, bool, bool)>(mid_drag_id));
                    if let (Some(d), Some(pos), Some(o)) = (d, resp.interact_pointer_pos(), ui.input(|i| i.pointer.press_origin())) {
                        if d.4 {
                            set_groove_cell_vel(shared, d.0, d.1, d.2, d.3 + ((o.y - pos.y) * 1.3) as i32);
                        }
                    }
                }
                if resp.drag_stopped_by(egui::PointerButton::Middle) {
                    let d = ui.ctx().data(|d| d.get_temp::<(u64, usize, usize, i32, bool, bool)>(mid_drag_id));
                    if let Some(d) = d {
                        let dragged = ui.input(|i| i.pointer.press_origin().zip(i.pointer.interact_pos()).map(|(a,b)|(a.y-b.y).abs() > 3.0).unwrap_or(false));
                        if !dragged {
                            cycle_groove_cell(shared, d.0, d.1, d.2);
                        }
                        ui.ctx().data_mut(|dm| dm.remove::<(u64, usize, usize, i32, bool, bool)>(mid_drag_id));
                    }
                }
                if resp.hovered() {
                    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("hover_hint"), crate::view::HoverHint::simple("Groove piano roll: clic ciclo (repetido) · rueda central ciclo único (no repetido) · arrastrar vertical velocidad · clic derecho ghost".to_string())));
                }
            });
        });
    }

    fn show_body(
        &mut self,
        ui: &mut egui::Ui,
        clip: &lanzadera_core::Clip,
        notes: &mut Vec<MidiNote>,
        t: usize,
        s: usize,
        shared: &SessionShared,
        loop_ticks: u32,
        changed: &mut bool,
        close: &mut bool,
    ) {
        let notes = notes; // silence
        self.hint = None;
        let mut toolbar_action: Option<PianoToolbarAction> = None;
        self.show_toolbar(ui, clip, notes, t, s, changed, close, &mut toolbar_action);
        if let Some(act) = toolbar_action {
            match act {
                PianoToolbarAction::Copy => self.copy_notes(notes),
                PianoToolbarAction::Cut => {
                    *changed |= self.cut_notes(notes);
                }
                PianoToolbarAction::Paste => {
                    *changed |= self.paste_notes(notes, loop_ticks);
                }
                PianoToolbarAction::Duplicate => {
                    *changed |= self.duplicate_notes(notes, loop_ticks);
                }
            }
        }
        ui.separator();
        if self.show_info_strip {
            roll_ui::hint_strip(ui, &self.hint_last);
        }
        ui.add_space(2.0);

        // Rueda central + arrastrar: desplaza la vista en horizontal.
        let (mid_down, origin, delta) = ui.input(|i| {
            (i.pointer.middle_down(), i.pointer.press_origin(), i.pointer.delta())
        });
        self.panning = mid_down
            && origin.zip(self.pan_rect).is_some_and(|(p, r)| r.contains(p));
        if self.panning {
            self.h_scroll_offset = (self.h_scroll_offset - delta.x).max(0.0);
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
        if !self.embedded {
            self.show_loop_controls(ui, clip);
        }

        // Inicio absoluto de la ventana de reproducción (barra de loop).
        let loop_win0 = if clip.loop_enabled {
            clip.loop_start_bar as f32 * TICKS_PER_BAR as f32
        } else {
            0.0
        };
        if !self.panning && self.follow_head && shared.rt.active_scene(t) == Some(s as u8) {
            let head_px = (loop_win0 + shared.rt.playhead(t) as f32) * self.px_per_tick;
            self.h_scroll_offset = (head_px - 120.0).max(0.0);
        }

        let view_start_bar = clip.loop_start_bar.min(0);
        let end_bar = (clip.loop_start_bar + clip.loop_bars.max(1) as i32).max(loop_ticks as i32 / TICKS_PER_BAR as i32);
        let total_bars = (end_bar - view_start_bar).max(1) as u32;
        let w_notes = (((total_bars + LOOP_EXTRA_BARS) as f32) * TICKS_PER_BAR as f32 * self.px_per_tick).max(300.0);
        let x0_notes = view_start_bar as f32 * TICKS_PER_BAR as f32;
        let h_keys = self.n_rows as f32 * self.row_h;
        let h_vel = 56.0;
        let ruler_h = 18.0;
        let loop_h = if self.embedded { 0.0 } else { LOOP_H };

        ui.horizontal(|ui| {
            let (krect, _) =
                ui.allocate_exact_size(vec2(KEY_W, h_keys + h_vel + ruler_h + loop_h + 8.0), Sense::hover());
            let top = loop_h + ruler_h + if loop_h > 0.0 { ui.spacing().item_spacing.y } else { 0.0 };
            let krect_keys = krect
                .with_min_y(krect.top() + top)
                .with_max_y(krect.top() + top + h_keys);
            let kresp = ui.interact(
                krect_keys,
                egui::Id::new(("roll_kbd", t, s)),
                Sense::click(),
            );
            self.paint_keyboard(ui, krect_keys, notes);
            self.paint_scale_marks(ui, krect_keys);
            if kresp.clicked() {
                if let Some(pos) = kresp.interact_pointer_pos() {
                    let key = self.key_at_full(krect_keys, pos.y);
                    self.sel = notes
                        .iter()
                        .enumerate()
                        .filter_map(|(i, n)| (n.note == key).then_some(i))
                        .collect();
                }
            }

            let scroll_id = egui::Id::new(("roll_hscroll", t, s));
            let scroll_out = egui::ScrollArea::horizontal()
                .id_source(scroll_id)
                .scroll_offset([self.h_scroll_offset, 0.0].into())
                .show(ui, |ui| {
                    ui.vertical(|ui| {
                        if !self.embedded {
                            self.loop_brace(ui, clip, w_notes);
                        }
                        let (rrect, rresp) =
                            ui.allocate_exact_size(vec2(w_notes, ruler_h), Sense::click_and_drag());
                        self.paint_ruler(ui, rrect, loop_ticks, clip.loop_start_bar);
                        if !self.panning {
                            *changed |= self.interact_ruler(ui, &rresp, rrect, notes, loop_ticks);
                        }

                        // Sin ScrollArea vertical propio: el desplazamiento lo manda `scroll_key`
                        // (teclado y rejilla comparten el mismo mapeo). Antes la rueda movía las
                        // dos cosas a la vez y la rejilla se desalineaba del teclado.
                        ui.scope(|ui| {
                                let h_full = h_keys;
                                let (rect, resp) = ui.allocate_exact_size(
                                    vec2(w_notes, h_full),
                                    Sense::click_and_drag(),
                                );
                                let x0 = rect.left() - x0_notes * self.px_per_tick;
                                self.paint_notes(ui, rect, notes, loop_ticks, t, s, shared, x0, loop_win0);
                                if clip.loop_enabled {
                                    let lp = ui.painter_at(rect);
                                    let l_start = clip.loop_start_bar as f32 * TICKS_PER_BAR as f32;
                                    let l_end = l_start + clip.loop_bars.max(1) as f32 * TICKS_PER_BAR as f32;
                                    let x_ls = x0 + l_start * self.px_per_tick;
                                    let x_le = x0 + l_end * self.px_per_tick;
                                    if x_ls > rect.left() { lp.rect_filled(Rect::from_min_max(rect.left_top(), pos2(x_ls.min(rect.right()), rect.bottom())), Rounding::ZERO, Color32::from_black_alpha(80)); }
                                    if x_le < rect.right() { lp.rect_filled(Rect::from_min_max(pos2(x_le.max(rect.left()), rect.top()), rect.right_bottom()), Rounding::ZERO, Color32::from_black_alpha(80)); }
                                }
                                if !self.panning {
                                    *changed |=
                                        self.interact_notes(&resp, rect, notes, loop_ticks, shared, x0);
                                }
                                self.paint_band_rect(ui, rect);
                                self.publish_grid_hint(&resp, rect, notes);
                                let vis = rect.intersect(ui.clip_rect());
                                self.last_rect = Some(Rect::from_min_max(
                                    pos2(krect_keys.left(), vis.top()),
                                    vis.max,
                                ));
                            });
                        let (vrect, vresp) =
                            ui.allocate_exact_size(vec2(w_notes, h_vel), Sense::click_and_drag());
                        let x0v = vrect.left() - x0_notes * self.px_per_tick;
                        self.paint_velocity(ui, vrect, notes, t, shared, x0v);
                        if !self.panning {
                            *changed |= self.interact_velocity(&vresp, vrect, notes, x0v);
                        }

                    });
                });
            self.h_scroll_offset = scroll_out.state.offset.x;
            let view_w = scroll_out.inner_rect.width();
            // Automatización debajo del piano roll (fila inferior), no al costado.
            // (se dibuja fuera de este horizontal)
            let _ = view_w;
        });
        let view_w = ui.available_width() - KEY_W - ui.spacing().item_spacing.x;
        self.show_clip_automation(ui, shared, t, s, view_w, loop_ticks, x0_notes);
        let body_rect = ui.min_rect();
        self.pan_rect = Some(body_rect);
        self.handle_wheel(ui);
        self.hint_last = self.hint.clone();
    }

    fn show_clip_automation(
        &mut self,
        ui: &mut egui::Ui,
        shared: &SessionShared,
        t: usize,
        s: usize,
        view_w: f32,
        loop_ticks: u32,
        x0_notes: f32,
    ) {
        use lanzadera_core::arrangement::{
            AutomationLane, AutomationMode, AutomationPoint, AutomationTarget, Curve,
        };
        ui.add_space(4.0);
        ui.separator();
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Automatización de clip")
                    .size(10.0)
                    .color(theme().accent_gold),
            );
            let add = |label: &str,
                       target: AutomationTarget,
                       ui: &mut egui::Ui,
                       shared: &SessionShared,
                       t: usize,
                       s: usize| {
                let b = ui.small_button(label);
                if b.hovered() {
                    ui.ctx().data_mut(|d| {
                        d.insert_temp(
                            egui::Id::new("hover_hint"),
                            format!("Agregar lane de automatización: {}", label),
                        )
                    });
                }
                if b.clicked() {
                    shared.edit(|st| {
                        if let Some(clip) = st
                            .tracks
                            .get_mut(t)
                            .and_then(|tr| tr.clips.get_mut(s))
                            .and_then(|c| c.as_mut())
                        {
                            if !clip.automation.iter().any(|l| l.target == target) {
                                let mut lane = AutomationLane::new(target);
                                lane.mode = AutomationMode::Read;
                                clip.automation.push(lane);
                            }
                        }
                    });
                }
            };
            add("Vol", AutomationTarget::Volume, ui, shared, t, s);
            add("Pan", AutomationTarget::Pan, ui, shared, t, s);
            add("Send1", AutomationTarget::Send(0), ui, shared, t, s);
            add("Send2", AutomationTarget::Send(1), ui, shared, t, s);
            add("Send3", AutomationTarget::Send(2), ui, shared, t, s);
            add("Send4", AutomationTarget::Send(3), ui, shared, t, s);
        });

        let lanes = {
            let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            st.tracks
                .get(t)
                .and_then(|tr| tr.clips.get(s))
                .and_then(|c| c.as_ref())
                .map(|c| c.automation.clone())
                .unwrap_or_default()
        };
        let lane_h = 42.0f32;
        for (li, lane) in lanes.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(lane.target.label())
                        .size(9.0)
                        .color(theme().text_dim),
                );
                let mut mode = lane.mode;
                egui::ComboBox::from_id_source(("clip_auto_mode", t, s, li))
                    .width(70.0)
                    .selected_text(format!("{:?}", mode))
                    .show_ui(ui, |ui| {
                        for m in [
                            AutomationMode::Read,
                            AutomationMode::Off,
                            AutomationMode::Touch,
                            AutomationMode::Latch,
                            AutomationMode::Write,
                        ] {
                            if ui
                                .selectable_value(&mut mode, m, format!("{:?}", m))
                                .clicked()
                            {
                                let m2 = m;
                                shared.edit(|st| {
                                    if let Some(l) = st
                                        .tracks
                                        .get_mut(t)
                                        .and_then(|tr| tr.clips.get_mut(s))
                                        .and_then(|c| c.as_mut())
                                        .and_then(|c| c.automation.get_mut(li))
                                    {
                                        l.mode = m2;
                                    }
                                });
                            }
                        }
                    });
                if ui.small_button("Limpiar").clicked() {
                    shared.edit(|st| {
                        if let Some(l) = st
                            .tracks
                            .get_mut(t)
                            .and_then(|tr| tr.clips.get_mut(s))
                            .and_then(|c| c.as_mut())
                            .and_then(|c| c.automation.get_mut(li))
                        {
                            l.points.clear();
                        }
                    });
                }
                if crate::icons::small_icon_button(ui, crate::icons::Icon::Close, "Quitar")
                    .clicked()
                {
                    shared.edit(|st| {
                        if let Some(c) = st
                            .tracks
                            .get_mut(t)
                            .and_then(|tr| tr.clips.get_mut(s))
                            .and_then(|c| c.as_mut())
                        {
                            if li < c.automation.len() {
                                c.automation.remove(li);
                            }
                        }
                    });
                }
            });
            let (rect, resp) = ui.horizontal(|ui| {
                ui.add_space(KEY_W + ui.spacing().item_spacing.x);
                ui.allocate_exact_size(vec2(view_w.max(100.0), lane_h), Sense::click())
            }).inner;
            let p = ui.painter_at(rect);
            p.rect_filled(rect, 2.0, theme().panel);
            p.rect_stroke(rect, 2.0, Stroke::new(1.0, theme().strip_border));
            let x0 = rect.left() - self.h_scroll_offset - x0_notes * self.px_per_tick;
            let bar = TICKS_PER_BAR as f32;
            let mut xg = 0.0f32;
            while xg <= loop_ticks as f32 {
                let pxl = x0 + xg * self.px_per_tick;
                if pxl >= rect.left() - 2.0 && pxl <= rect.right() + 2.0 {
                    p.line_segment([pos2(pxl, rect.top()), pos2(pxl, rect.bottom())], Stroke::new(1.0, theme().strip_border.gamma_multiply(0.5)));
                }
                xg += bar;
            }
            let mut pts = lane.points.clone();
            pts.sort_by_key(|pt| pt.tick);
            if pts.len() >= 2 {
                for w in pts.windows(2) {
                    let a = &w[0]; let b = &w[1];
                    let xa = x0 + a.tick as f32 * self.px_per_tick;
                    let xb = x0 + b.tick as f32 * self.px_per_tick;
                    let y0 = rect.bottom() - a.value.clamp(0.0, 1.0) * rect.height();
                    let y1 = rect.bottom() - b.value.clamp(0.0, 1.0) * rect.height();
                    p.line_segment([pos2(xa, y0), pos2(xb, y1)], Stroke::new(1.5, theme().accent_gold));
                }
            }
            for pt in &pts {
                let xpt = x0 + pt.tick as f32 * self.px_per_tick;
                let y = rect.bottom() - pt.value.clamp(0.0, 1.0) * rect.height();
                p.circle_filled(pos2(xpt, y), 3.0, theme().accent_gold);
            }
            if resp.clicked() {
                if let Some(pos) = resp.interact_pointer_pos() {
                    let tick = (((pos.x - x0) / self.px_per_tick).max(0.0) as u32).min(loop_ticks);
                    let value = (1.0 - ((pos.y - rect.top()) / rect.height()).clamp(0.0, 1.0))
                        .clamp(0.0, 1.0);
                    shared.edit(|st| {
                        if let Some(l) = st
                            .tracks
                            .get_mut(t)
                            .and_then(|tr| tr.clips.get_mut(s))
                            .and_then(|c| c.as_mut())
                            .and_then(|c| c.automation.get_mut(li))
                        {
                            l.points.retain(|p| p.tick != tick as u64);
                            l.points.push(AutomationPoint {
                                tick: tick as u64,
                                value,
                                curve: Curve::Linear,
                            });
                            l.points.sort_by_key(|p| p.tick);
                        }
                    });
                }
            }
            // right click remove nearest
            if resp.secondary_clicked() {
                if let Some(pos) = resp.interact_pointer_pos() {
                    let tick = (((pos.x - x0) / self.px_per_tick).max(0.0) as u32)
                        .min(loop_ticks);
                    shared.edit(|st| {
                        if let Some(l) = st
                            .tracks
                            .get_mut(t)
                            .and_then(|tr| tr.clips.get_mut(s))
                            .and_then(|c| c.as_mut())
                            .and_then(|c| c.automation.get_mut(li))
                        {
                            if let Some((idx, _)) = l
                                .points
                                .iter()
                                .enumerate()
                                .min_by_key(|(_, p)| (p.tick as i64 - tick as i64).abs())
                            {
                                if (l.points[idx].tick as i64 - tick as i64).abs()
                                    < (self.px_per_tick * 10.0) as i64 + 120
                                {
                                    l.points.remove(idx);
                                }
                            }
                        }
                    });
                }
            }
            if resp.hovered() {
                ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("hover_hint"), crate::view::HoverHint::simple("Automatización de clip: clic añade punto, clic derecho borra punto cercano".to_string())));
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn show_toolbar(
        &mut self,
        ui: &mut egui::Ui,
        clip: &lanzadera_core::Clip,
        notes: &mut Vec<MidiNote>,
        t: usize,
        s: usize,
        changed: &mut bool,
        close: &mut bool,
        toolbar_action: &mut Option<PianoToolbarAction>,
    ) {
        use crate::icons::Icon;
        let loop_ticks = clip.loop_bars.max(1) as u32 * TICKS_PER_BAR as u32;
        let has_sel = !self.sel.is_empty();
        // Los botones de edición actúan sobre la selección; sin selección, sobre todas las notas.
        let targets_of = |sel: &Vec<usize>, n: usize| -> Vec<usize> {
            if sel.is_empty() {
                (0..n).collect()
            } else {
                sel.clone()
            }
        };
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing = vec2(3.0, 4.0);
            // ── fila 1: herramientas · portapapeles · cuadrícula · edición ──
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    egui::RichText::new(format!("{} · P{} · S{}", clip.name, t + 1, s + 1))
                        .strong()
                        .color(theme().accent_gold),
                );
                roll_ui::vsep(ui);
                for (m, icon, name, key, help) in [
                    (RollMode::Draw, Icon::Pencil, "Dibujar", "D", "clic crea una nota; arrastra para moverla o cambiar su duración"),
                    (RollMode::Select, Icon::Pointer, "Seleccionar", "S", "arrastra un rectángulo para elegir notas; Mayús suma"),
                    (RollMode::Cut, Icon::Eraser, "Borrar", "C", "clic sobre una nota la elimina"),
                    (RollMode::Knife, Icon::Knife, "Dividir", "K", "clic parte las notas en ese punto (ajustado a la cuadrícula)"),
                ] {
                    if roll_ui::tool_button(ui, &mut self.hint, icon, self.mode == m, true, name, Some(key), help, None) {
                        self.mode = m;
                    }
                }
                roll_ui::vsep(ui);
                if roll_ui::tool_button(ui, &mut self.hint, Icon::Copy, false, has_sel, "Copiar", Some("Ctrl+C"), "copia las notas seleccionadas", None) {
                    *toolbar_action = Some(PianoToolbarAction::Copy);
                }
                let can_paste = !self.note_clipboard.is_empty();
                if roll_ui::tool_button(ui, &mut self.hint, Icon::Paste, false, can_paste, "Pegar", Some("Ctrl+V"), "pega las notas copiadas", None) {
                    *toolbar_action = Some(PianoToolbarAction::Paste);
                }
                if roll_ui::tool_button(ui, &mut self.hint, Icon::Duplicate, false, has_sel, "Duplicar", Some("Ctrl+D"), "duplica la selección justo después de ella", None) {
                    *toolbar_action = Some(PianoToolbarAction::Duplicate);
                }
                if roll_ui::tool_button(ui, &mut self.hint, Icon::Scissors, false, has_sel, "Cortar", Some("Ctrl+X"), "corta las notas seleccionadas al portapapeles", None) {
                    *toolbar_action = Some(PianoToolbarAction::Cut);
                }
                roll_ui::vsep(ui);
                ui.label(egui::RichText::new("Grid").size(10.0).color(theme().text_dim));
                let qname = QUANTS.iter().find(|(q, _)| *q == self.quant).map(|(_, n)| *n).unwrap_or("1/16");
                let cb = egui::ComboBox::from_id_source("roll_quant")
                    .selected_text(qname)
                    .width(52.0)
                    .show_ui(ui, |ui| {
                        for (q, n) in QUANTS {
                            ui.selectable_value(&mut self.quant, q, n);
                        }
                    });
                if cb.response.hovered() {
                    self.hint = Some(("Cuadrícula: tamaño del paso al dibujar, mover y cuantizar. Alt = sin cuadrícula".into(), Some(qname.to_string())));
                }
                let pct = |v: f64, _r: std::ops::RangeInclusive<usize>| format!("{:.0} %", v * 100.0);
                let parse_pct = |s: &str| s.trim().trim_end_matches('%').trim().parse::<f64>().ok().map(|v| v / 100.0);
                for (label, which, help) in [
                    ("inicio", 0, "cuánto se acerca el inicio de cada nota a la cuadrícula al cuantizar (100 % = exacto)"),
                    ("fin", 1, "cuánto se acerca el final de cada nota a la cuadrícula al cuantizar (0 % = no lo toca)"),
                ] {
                    let v = if which == 0 { &mut self.quant_amount } else { &mut self.quant_end_amount };
                    let r = ui.add(
                        egui::DragValue::new(v)
                            .range(0.0..=1.0)
                            .speed(0.01)
                            .custom_formatter(pct)
                            .custom_parser(parse_pct)
                            .prefix(format!("{label} ")),
                    );
                    if r.hovered() || r.dragged() {
                        self.hint = Some((format!("Cuantizar {label}: {help}"), Some(format!("{:.0} %", *v * 100.0))));
                    }
                }
                if roll_ui::tool_button(
                    ui, &mut self.hint, Icon::Quantize, false, true, "Cuantizar", None,
                    "ajusta inicio y final de las notas a la cuadrícula (selección, o todas si no hay)",
                    Some(format!("inicio {:.0} % · fin {:.0} %", self.quant_amount * 100.0, self.quant_end_amount * 100.0)),
                ) {
                    let q = self.quant.max(1) as f32;
                    let amt_s = self.quant_amount.clamp(0.0, 1.0);
                    let amt_e = self.quant_end_amount.clamp(0.0, 1.0);
                    for i in targets_of(&self.sel, notes.len()) {
                        if let Some(n) = notes.get_mut(i) {
                            let end = n.tick_start.saturating_add(n.tick_dur.max(1));
                            let qs = ((n.tick_start as f32 / q).round() * q).max(0.0);
                            let qe = ((end as f32 / q).round() * q).max(qs + 1.0);
                            let ns = (n.tick_start as f32 + (qs - n.tick_start as f32) * amt_s).round().max(0.0) as u32;
                            let ne = (end as f32 + (qe - end as f32) * amt_e).round().max(ns as f32 + 1.0) as u32;
                            n.tick_start = ns;
                            n.tick_dur = ne.saturating_sub(ns).max(1);
                        }
                    }
                    *changed = true;
                }
                if roll_ui::tool_button(
                    ui, &mut self.hint, Icon::Humanize, false, true, "Humanizar", None,
                    "mueve un poco al azar el inicio y la velocidad (cantidades en «Notas seleccionadas»)",
                    Some(format!("tiempo {:.0} % · velocidad {:.0} %", self.humanize_amt * 100.0, self.humanize_vel * 100.0)),
                ) {
                    let t_range = (self.quant.max(4) as f32 * self.humanize_amt.clamp(0.0, 1.0)).round() as i32;
                    let v_range = (self.humanize_vel.clamp(0.0, 1.0) * 24.0).round() as i32;
                    self.hum_seed = self.hum_seed.wrapping_mul(1664525).wrapping_add(1013904223) ^ (notes.len() as u32);
                    let targets = targets_of(&self.sel, notes.len());
                    roll_ui::humanize(notes, &targets, t_range, v_range, loop_ticks, self.hum_seed);
                    *changed = true;
                }
                if roll_ui::tool_button(ui, &mut self.hint, Icon::Mute, false, true, "Silenciar notas", None, "silencia o reactiva las notas seleccionadas (clic derecho sobre una nota hace lo mismo)", None) {
                    for i in targets_of(&self.sel, notes.len()) {
                        if let Some(n) = notes.get_mut(i) {
                            n.muted = !n.muted;
                        }
                    }
                    *changed = true;
                }
            });
            // ── fila 2: vista · escala · color · carril ──
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new("Zoom").size(10.0).color(theme().text_dim));
                ui.spacing_mut().slider_width = 80.0;
                let r = ui.add(egui::Slider::new(&mut self.px_per_tick, 0.03..=0.9).show_value(false));
                if r.hovered() || r.dragged() {
                    self.hint = Some(("Zoom horizontal: ancho del tiempo. Ctrl + rueda también".into(), Some(format!("{:.2} px/tick", self.px_per_tick))));
                }
                ui.label(egui::RichText::new("Alto").size(10.0).color(theme().text_dim));
                ui.spacing_mut().slider_width = 50.0;
                let r = ui.add(egui::Slider::new(&mut self.row_h, 9.0..=28.0).show_value(false));
                if r.hovered() || r.dragged() {
                    self.hint = Some(("Zoom vertical: alto de cada tecla. Alt + rueda también".into(), Some(format!("{:.0} px", self.row_h))));
                }
                if roll_ui::tool_button(ui, &mut self.hint, Icon::Eye, self.follow_head, true, "Seguir", None, "la vista acompaña al cursor de reproducción", Some(if self.follow_head { "activado".into() } else { "desactivado".into() })) {
                    self.follow_head = !self.follow_head;
                }
                if roll_ui::tool_button(ui, &mut self.hint, Icon::Speaker, self.audition, true, "Escuchar", None, "suena la nota al hacer clic o arrastrar", Some(if self.audition { "activado".into() } else { "desactivado".into() })) {
                    self.audition = !self.audition;
                }
                roll_ui::vsep(ui);
                ui.label(egui::RichText::new("Escala").size(10.0).color(theme().text_dim));
                let rc = egui::ComboBox::from_id_source("roll_scale_root")
                    .selected_text(roll_ui::ROOT_NAMES[(self.scale_root % 12) as usize])
                    .width(40.0)
                    .show_ui(ui, |ui| {
                        for (k, n) in roll_ui::ROOT_NAMES.iter().enumerate() {
                            ui.selectable_value(&mut self.scale_root, k as u8, *n);
                        }
                    });
                let rs = egui::ComboBox::from_id_source("roll_scale_kind")
                    .selected_text(self.scale.name())
                    .width(116.0)
                    .show_ui(ui, |ui| {
                        for sc in Scale::ALL {
                            ui.selectable_value(&mut self.scale, sc, sc.name());
                        }
                    });
                if rc.response.hovered() || rs.response.hovered() {
                    self.hint = Some((
                        "Escala: resalta en la rejilla las notas de la escala (tónica + tipo); las demás se oscurecen".into(),
                        Some(format!("{} {}", roll_ui::ROOT_NAMES[(self.scale_root % 12) as usize], self.scale.name())),
                    ));
                }
                roll_ui::vsep(ui);
                egui::ComboBox::from_id_source("note_color_mode")
                    .selected_text(match self.note_color {
                        NoteColorMode::Clip => "Color: Clip",
                        NoteColorMode::Velocity => "Color: Velocidad",
                        NoteColorMode::Channel => "Color: Canal",
                        NoteColorMode::PitchClass => "Color: Nota",
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.note_color, NoteColorMode::Clip, "Clip");
                        ui.selectable_value(&mut self.note_color, NoteColorMode::Velocity, "Velocidad");
                        ui.selectable_value(&mut self.note_color, NoteColorMode::Channel, "Canal");
                        ui.selectable_value(&mut self.note_color, NoteColorMode::PitchClass, "Nota (clase de tono)");
                    });
                egui::ComboBox::from_id_source("note_lane")
                    .selected_text(match self.note_lane {
                        NoteLane::Velocity => "Carril: Velocidad",
                        NoteLane::Release => "Carril: Release",
                        NoteLane::Gain => "Carril: Ganancia",
                        NoteLane::Pan => "Carril: Pan",
                        NoteLane::Pitch => "Carril: Tono fino",
                        NoteLane::Timbre => "Carril: Timbre",
                        NoteLane::Pressure => "Carril: Presión",
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.note_lane, NoteLane::Velocity, "Velocidad");
                        ui.selectable_value(&mut self.note_lane, NoteLane::Release, "Velocidad de release");
                        ui.selectable_value(&mut self.note_lane, NoteLane::Gain, "Ganancia");
                        ui.selectable_value(&mut self.note_lane, NoteLane::Pan, "Pan");
                        ui.selectable_value(&mut self.note_lane, NoteLane::Pitch, "Tono fino (cents)");
                        ui.selectable_value(&mut self.note_lane, NoteLane::Timbre, "Timbre");
                        ui.selectable_value(&mut self.note_lane, NoteLane::Pressure, "Presión");
                    });
                roll_ui::vsep(ui);
                ui.label(egui::RichText::new(format!("{} notas · {} comp", notes.len(), clip.loop_bars)).size(10.0).color(theme().text_dim));
                if roll_ui::tool_button(ui, &mut self.hint, Icon::Close, false, true, "Cerrar", None, "cierra el piano roll", None) {
                    *close = true;
                }
            });
            // ── fila 3 (plegable): propiedades de las notas seleccionadas ──
            egui::CollapsingHeader::new(
                egui::RichText::new(format!("NOTAS SELECCIONADAS ({})", self.sel.len()))
                    .size(10.0)
                    .strong()
                    .color(theme().text_secondary),
            )
            .default_open(false)
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let r = ui.add(egui::DragValue::new(&mut self.quick_vel).range(1..=127).prefix("Velocidad "));
                    if r.hovered() || r.dragged() {
                        self.hint = Some(("Velocidad: fuerza de las notas (1–127). «Fijar» la escribe en la selección".into(), Some(format!("{}", self.quick_vel))));
                    }
                    let r = ui.small_button("Fijar");
                    if r.hovered() {
                        self.hint = Some(("Fijar velocidad: pone esa velocidad a las notas seleccionadas (o a todas si no hay selección)".into(), Some(format!("{}", self.quick_vel))));
                    }
                    if r.clicked() {
                        for i in targets_of(&self.sel, notes.len()) {
                            if let Some(n) = notes.get_mut(i) {
                                n.vel = self.quick_vel;
                            }
                        }
                        *changed = true;
                    }
                    roll_ui::vsep(ui);
                    let pct = |v: f64, _r: std::ops::RangeInclusive<usize>| format!("{:.0} %", v * 100.0);
                    let parse_pct = |s: &str| s.trim().trim_end_matches('%').trim().parse::<f64>().ok().map(|v| v / 100.0);
                    let r = ui.add(egui::DragValue::new(&mut self.quick_chance).range(0.0..=1.0).speed(0.01).custom_formatter(pct).custom_parser(parse_pct).prefix("Probabilidad "));
                    if r.hovered() || r.dragged() {
                        self.hint = Some(("Probabilidad: con qué frecuencia suena la nota (100 % = siempre)".into(), Some(format!("{:.0} %", self.quick_chance * 100.0))));
                    }
                    let r = ui.add(egui::DragValue::new(&mut self.quick_occurrence).range(0..=4).prefix("Ocurrencia "));
                    if r.hovered() || r.dragged() {
                        self.hint = Some(("Ocurrencia: 0 = suena siempre; 1–4 = solo en esa repetición de un ciclo de 4".into(), Some(format!("{}", self.quick_occurrence))));
                    }
                    let r = ui.add(egui::DragValue::new(&mut self.quick_channel).range(0..=15).prefix("Canal "));
                    if r.hovered() || r.dragged() {
                        self.hint = Some(("Canal: canal MIDI de las notas (0–15)".into(), Some(format!("{}", self.quick_channel))));
                    }
                    let r = ui.small_button("Aplicar");
                    if r.hovered() {
                        self.hint = Some(("Aplicar: escribe probabilidad, ocurrencia y canal en la selección (o en todas si no hay selección)".into(), None));
                    }
                    if r.clicked() {
                        for i in targets_of(&self.sel, notes.len()) {
                            if let Some(n) = notes.get_mut(i) {
                                n.probability = self.quick_chance;
                                n.occurrence = self.quick_occurrence;
                                n.channel = self.quick_channel;
                            }
                        }
                        *changed = true;
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    let pct = |v: f64, _r: std::ops::RangeInclusive<usize>| format!("{:.0} %", v * 100.0);
                    let parse_pct = |s: &str| s.trim().trim_end_matches('%').trim().parse::<f64>().ok().map(|v| v / 100.0);
                    let r = ui.add(egui::DragValue::new(&mut self.humanize_amt).range(0.0..=1.0).speed(0.01).custom_formatter(pct).custom_parser(parse_pct).prefix("Humanizar tiempo "));
                    if r.hovered() || r.dragged() {
                        self.hint = Some(("Humanizar tiempo: cuánto puede moverse el inicio (100 % = un paso de cuadrícula)".into(), Some(format!("{:.0} %", self.humanize_amt * 100.0))));
                    }
                    let r = ui.add(egui::DragValue::new(&mut self.humanize_vel).range(0.0..=1.0).speed(0.01).custom_formatter(pct).custom_parser(parse_pct).prefix("Humanizar velocidad "));
                    if r.hovered() || r.dragged() {
                        self.hint = Some(("Humanizar velocidad: cuánto puede variar la fuerza (100 % = ±24)".into(), Some(format!("{:.0} %", self.humanize_vel * 100.0))));
                    }
                    roll_ui::vsep(ui);
                    if roll_ui::tool_button(ui, &mut self.hint, Icon::SetLoop, false, has_sel, "Loop = selección", None, "recorta el clip a las notas seleccionadas y ajusta su longitud en compases", None) {
                        if let Some((min_t, max_t)) = sel_time_bounds(notes, &self.sel) {
                            let len = (max_t - min_t).max(self.quant.max(1));
                            let q = self.quant.max(1);
                            let min_t_q = (min_t / q) * q;
                            let mut kept: Vec<MidiNote> = notes
                                .iter()
                                .cloned()
                                .filter(|n| {
                                    let end = n.tick_start.saturating_add(n.tick_dur.max(1));
                                    end > min_t && n.tick_start < max_t
                                })
                                .collect();
                            for n in &mut kept {
                                let start = n.tick_start.max(min_t);
                                let end = n.tick_start.saturating_add(n.tick_dur.max(1)).min(max_t);
                                n.tick_start = start.saturating_sub(min_t_q);
                                n.tick_dur = end.saturating_sub(start).max(1);
                            }
                            *notes = kept;
                            self.sel.clear();
                            self.pending_loop_bars = Some(((len as f32 / TICKS_PER_BAR as f32).ceil().max(1.0) as u8).max(1));
                            *changed = true;
                        }
                    }
                });
            });
        });
    }

    fn top_key(&self) -> i32 {
        self.scroll_key as i32 + self.n_rows as i32 - 1
    }
    fn row_y_full(&self, rect: Rect, key: u8) -> f32 {
        rect.top() + (self.top_key() - key as i32) as f32 * self.row_h
    }
    fn key_at_full(&self, rect: Rect, y: f32) -> u8 {
        let row = ((y - rect.top()) / self.row_h).floor() as i32;
        (self.top_key() - row).clamp(0, 127) as u8
    }

    fn paint_notes(
        &self,
        ui: &egui::Ui,
        rect: Rect,
        notes: &[MidiNote],
        loop_ticks: u32,
        t: usize,
        s: usize,
        shared: &SessionShared,
        x0: f32,
        loop_win0: f32,
    ) {
        let p = ui.painter_at(rect);
        let px = self.px_per_tick;
        p.rect_filled(rect, Rounding::ZERO, theme().bg);
        let top = self.top_key();
        let bottom = self.scroll_key as i32;
        for key in (bottom..=top).rev() {
            let key = key as u8;
            let y = self.row_y_full(rect, key);
            if y + self.row_h < rect.top() || y > rect.bottom() {
                continue;
            }
            let col = if is_black(key) {
                theme().surface_0
            } else if key % 12 == 0 {
                theme().surface_2
            } else {
                theme().surface_1
            };
            let col = if self.scale != crate::roll_ui::Scale::Off {
                if self.scale.contains(self.scale_root, key) {
                    let amt = if key % 12 == self.scale_root % 12 { 0.28 } else { 0.12 };
                    tint(col, theme().accent, amt)
                } else {
                    tint(col, Color32::BLACK, 0.30)
                }
            } else {
                col
            };
            p.rect_filled(
                Rect::from_min_size(pos2(rect.left(), y), vec2(rect.width(), self.row_h)),
                Rounding::ZERO,
                col,
            );
            p.line_segment(
                [
                    pos2(rect.left(), y + self.row_h),
                    pos2(rect.right(), y + self.row_h),
                ],
                Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 8)),
            );
        }
        let q = self.quant.max(1);
        let mut tick = 0u32;
        while tick <= loop_ticks {
            let x = x0 + tick as f32 * px;
            let bar = tick % TICKS_PER_BAR as u32 == 0;
            let beat = tick % (TICKS_PER_BAR as u32 / 4) == 0;
            let col = if bar {
                Color32::from_rgba_unmultiplied(255, 255, 255, 34)
            } else if beat {
                Color32::from_rgba_unmultiplied(255, 255, 255, 18)
            } else {
                Color32::from_rgba_unmultiplied(255, 255, 255, 9)
            };
            p.line_segment(
                [pos2(x, rect.top()), pos2(x, rect.bottom())],
                Stroke::new(1.0, col),
            );
            tick += q;
        }
        let x_end = x0 + loop_ticks as f32 * px;
        p.line_segment(
            [pos2(x_end, rect.top()), pos2(x_end, rect.bottom())],
            Stroke::new(1.5, theme().accent.gamma_multiply(0.45)),
        );

        let track_col = shared
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .tracks
            .get(t)
            .map(|tr| Color32::from_rgb(tr.color[0], tr.color[1], tr.color[2]))
            .unwrap_or(theme().accent);
        for (i, n) in notes.iter().enumerate() {
            let y = self.row_y_full(rect, n.note);
            if y + self.row_h < rect.top() || y > rect.bottom() {
                continue;
            }
            let x = x0 + n.tick_start as f32 * px;
            let w = (n.tick_dur as f32 * px).max(3.0);
            let r = Rect::from_min_size(pos2(x, y + 1.0), vec2(w, self.row_h - 2.0));
            let v = n.vel as f32 / 127.0;
            let mut base = match self.note_color {
                NoteColorMode::Clip => track_col,
                NoteColorMode::Velocity => Color32::from_rgb(
                    (40.0 + 180.0 * v) as u8,
                    (90.0 + 80.0 * (1.0 - v)) as u8,
                    220,
                ),
                NoteColorMode::Channel => {
                    let palette = [
                        theme().accent,
                        theme().accent_hot,
                        theme().accent_gold,
                        Color32::from_rgb(90, 180, 255),
                        Color32::from_rgb(255, 140, 90),
                        Color32::from_rgb(180, 120, 255),
                    ];
                    palette[(n.channel as usize) % palette.len()]
                }
                NoteColorMode::PitchClass => {
                    let hue = (n.note % 12) as f32 / 12.0;
                    Color32::from_rgb(
                        (120.0 + 120.0 * hue) as u8,
                        (220.0 - 120.0 * hue) as u8,
                        (140.0 + 80.0 * (1.0 - hue)) as u8,
                    )
                }
            };
            if self.sel.contains(&i) {
                base = Color32::from_rgb(
                    base.r().saturating_add(70),
                    base.g().saturating_add(70),
                    base.b().saturating_add(70),
                );
            }
            let dim = if n.muted { 0.35 } else { 0.45 + 0.55 * v };
            let col = Color32::from_rgba_unmultiplied(
                (base.r() as f32 * dim).min(255.0) as u8,
                (base.g() as f32 * dim).min(255.0) as u8,
                (base.b() as f32 * dim).min(255.0) as u8,
                if n.muted { 120 } else { 255 },
            );
            p.rect_filled(r, Rounding::same(3.0), col);
            p.rect_stroke(
                r,
                Rounding::same(3.0),
                Stroke::new(
                    1.0,
                    if self.sel.contains(&i) {
                        theme().accent_gold
                    } else {
                        Color32::from_rgba_unmultiplied(0, 0, 0, 55)
                    },
                ),
            );
            if n.probability < 1.0 {
                p.text(
                    r.right_top() + vec2(-2.0, 1.0),
                    Align2::RIGHT_TOP,
                    format!("{}%", (n.probability * 100.0).round() as i32),
                    FontId::proportional(8.0),
                    theme().text_dim,
                );
            }
            if n.occurrence > 0 {
                p.text(
                    r.left_bottom() + vec2(2.0, -1.0),
                    Align2::LEFT_BOTTOM,
                    format!("O{}", n.occurrence),
                    FontId::proportional(8.0),
                    theme().accent_hot,
                );
            }
            if self.px_per_tick >= LABEL_ZOOM_THRESHOLD && w > 18.0 {
                let lum = (col.r() as u16 + col.g() as u16 + col.b() as u16) / 3;
                let txt_col = if lum > 140 {
                    theme().surface_0
                } else {
                    theme().text_primary
                };
                p.text(
                    pos2(x + 3.0, y + self.row_h * 0.5),
                    Align2::LEFT_CENTER,
                    key_name(n.note),
                    FontId::proportional(8.5),
                    txt_col,
                );
            }
        }
        if shared.rt.active_scene(t) == Some(s as u8) {
            let x = x0 + (loop_win0 + shared.rt.playhead(t) as f32) * px;
            p.line_segment(
                [pos2(x, rect.top()), pos2(x, rect.bottom())],
                Stroke::new(2.0, theme().accent_hot),
            );
            let tri = vec![
                pos2(x - 5.0, rect.top()),
                pos2(x + 5.0, rect.top()),
                pos2(x, rect.top() + 8.0),
            ];
            p.add(egui::Shape::convex_polygon(tri, theme().accent_hot, Stroke::NONE));
        }
    }

    fn paint_band_rect(&self, ui: &egui::Ui, rect: Rect) {
        if let Some(b) = &self.band {
            let r = Rect::from_two_pos(b.start, b.cur).intersect(rect);
            if r.is_positive() {
                let p = ui.painter_at(rect);
                p.rect_filled(
                    r,
                    Rounding::same(2.0),
                    Color32::from_rgba_unmultiplied(theme().accent.r(), theme().accent.g(), theme().accent.b(), 24),
                );
                p.rect_stroke(
                    r,
                    Rounding::same(2.0),
                    Stroke::new(1.0, theme().accent.gamma_multiply(0.8)),
                );
            }
        }
    }

    /// Fila fija con el rango del loop y botones para mover cada borde.
    fn show_loop_controls(&mut self, ui: &mut egui::Ui, clip: &lanzadera_core::Clip) {
        let (ds, de) = (0, 0); // sin arrastre de brace (se conserva la bandera de la regla)
        let len = clip.loop_bars.max(1) as i32;
        let ds = ds.min(len + de - 1);
        let start = clip.loop_start_bar + ds;
        let new_len = (len - ds + de).clamp(1, 255);
        ui.horizontal(|ui| {
            if roll_ui::tool_button(
                ui,
                &mut self.hint,
                crate::icons::Icon::SetLoop,
                clip.loop_enabled,
                true,
                "Loop",
                None,
                "activado: solo suena el rango de la barra de loop · desactivado: suena el clip completo",
                None,
            ) {
                self.pending_loop_toggle = true;
            }
            ui.separator();
            ui.label(
                egui::RichText::new(format!(
                    "Loop: compás {} a {} · {} comp{}",
                    bar_label(start),
                    bar_label(start + new_len - 1),
                    new_len,
                    if clip.loop_enabled { "" } else { " · OFF (clip completo)" }
                ))
                .size(11.0)
                .color(if clip.loop_enabled { theme().accent_gold } else { theme().text_dim }),
            );
            for (title, part) in [
                ("Inicio", LoopPart::Start),
                ("Fin", LoopPart::End),
                ("Mover", LoopPart::Move),
            ] {
                ui.separator();
                ui.label(egui::RichText::new(title).size(10.0).color(theme().text_dim));
                for (label, d) in [("◀", -1), ("▶", 1)] {
                    if ui.small_button(label).clicked() {
                        self.pending_loop_move = Some(part.edges(d));
                    }
                }
            }
        });
    }

    /// Barra de loop absoluta (estilo Hikaru): mueve solo el rango, no las notas.
    fn loop_brace(&mut self, ui: &mut egui::Ui, clip: &lanzadera_core::Clip, width: f32) {
        let (rect, resp) = ui.allocate_exact_size(vec2(width, LOOP_H), Sense::click_and_drag());
        let bar_px = TICKS_PER_BAR as f32 * self.px_per_tick;
        let start_bar = clip.loop_start_bar;
        let len = clip.loop_bars.max(1) as i32;
        let view_start = start_bar.min(0);
        let x0 = rect.left() - view_start as f32 * bar_px;
        let x_start = x0 + start_bar as f32 * bar_px;
        let x_end = x0 + (start_bar + len) as f32 * bar_px;
        let part_at = |x: f32| {
            let grip = 10.0f32.min(bar_px / 3.0);
            if (x - x_start).abs() <= grip || (x < x_start && x > x_start - grip) { LoopPart::Start }
            else if (x - x_end).abs() <= grip || (x > x_end && x < x_end + grip) { LoopPart::End }
            else { LoopPart::Move }
        };
        if resp.drag_started_by(egui::PointerButton::Primary) { if let Some(p) = ui.input(|i| i.pointer.press_origin()) { self.loop_drag = Some((part_at(p.x), p.x, 0)); } }
        if let (Some(drag), Some(p)) = (self.loop_drag.as_mut(), resp.interact_pointer_pos()) { drag.2 = ((p.x - drag.1) / bar_px).round() as i32; }
        let (ds, de) = self.loop_drag.map_or((0, 0), |(part, _, d)| part.edges(d));
        let ds = ds.min(len + de - 1);
        let new_len = (len - ds + de).max(1);
        let ds = len + de - new_len;
        if resp.drag_stopped() && self.loop_drag.take().is_some() && (ds, de) != (0, 0) { self.pending_loop_move = Some((ds, de)); }
        if let Some(p) = resp.hover_pos() { ui.ctx().set_cursor_icon(match part_at(p.x) { LoopPart::Move => egui::CursorIcon::Grab, _ => egui::CursorIcon::ResizeHorizontal }); }
        let p = ui.painter_at(rect);
        p.rect_filled(rect, Rounding::ZERO, theme().surface_0);
        let bar = Rect::from_min_max(pos2(x_start + ds as f32 * bar_px, rect.top() + 2.0), pos2(x_end + de as f32 * bar_px, rect.bottom() - 2.0));
        let brace_col = if clip.loop_enabled { theme().accent } else { theme().text_dim };
        p.rect_filled(bar, 2.0, brace_col.gamma_multiply(0.45));
        for x in [bar.left(), bar.right() - 6.0] { let h = Rect::from_min_size(pos2(x, bar.top()), vec2(6.0, bar.height())); p.rect_filled(h, 2.0, brace_col); }
    }

    fn paint_ruler(&self, ui: &egui::Ui, rect: Rect, loop_ticks: u32, loop_start_bar: i32) {
        let p = ui.painter_at(rect);
        p.rect_filled(rect, Rounding::ZERO, theme().surface_1);
        let px = self.px_per_tick;
        let bar_ticks = TICKS_PER_BAR as u32;
        let view_start_bar = loop_start_bar.min(0);
        let x0_base = rect.left() - view_start_bar as f32 * bar_ticks as f32 * px;
        if let Some((a, b)) = self.time_selection {
            let xs = x0_base + a.min(b) as f32 * px;
            let xe = x0_base + a.max(b) as f32 * px;
            let sr = Rect::from_min_max(pos2(xs, rect.top()), pos2(xe, rect.bottom()));
            p.rect_filled(sr, Rounding::ZERO, theme().accent.gamma_multiply(0.18));
            p.rect_stroke(sr, Rounding::ZERO, Stroke::new(1.0, theme().accent.gamma_multiply(0.55)));
        }
        let t_start = view_start_bar as i64 * bar_ticks as i64;
        let t_end = ((loop_start_bar.max(0) as i64 + (loop_ticks as i64 / bar_ticks as i64)) + LOOP_EXTRA_BARS as i64) * bar_ticks as i64;
        let mut t = t_start;
        let step = self.quant.max(1) as i64;
        let loop_start_tick = loop_start_bar as i64 * bar_ticks as i64;
        let loop_end_tick = loop_start_tick + loop_ticks as i64;
        while t <= t_end {
            let x = x0_base + t as f32 * px;
            let strong = t.rem_euclid(bar_ticks as i64) == 0;
            let beyond = t < loop_start_tick || t > loop_end_tick;
            let dim = if beyond { 0.45 } else { 1.0 };
            p.line_segment([pos2(x, rect.bottom() - if strong { 10.0 } else { 6.0 }), pos2(x, rect.bottom())],
                Stroke::new(1.0, if strong { theme().text_dim } else { theme().border_strong }.gamma_multiply(dim)));
            if strong {
                let bar = bar_label((t / bar_ticks as i64) as i32);
                p.text(pos2(x + 3.0, rect.top() + 2.0), Align2::LEFT_TOP, format!("{}", bar),
                    FontId::proportional(9.0), theme().text_dim.gamma_multiply(dim));
            }
            t += step;
        }
        p.line_segment([pos2(rect.left(), rect.bottom() - 1.0), pos2(rect.right(), rect.bottom() - 1.0)], Stroke::new(1.0, theme().strip_border));
    }

    /// Rectángulos de los botones de longitud rápida (1 · 2 · 4 · 8 · 16 · ÷2 · ×2), pegados al
    /// borde derecho de la parte VISIBLE de la regla.
    fn loop_preset_rects(vis: Rect) -> [Rect; 7] {
        let (w, gap) = (24.0_f32, 2.0_f32);
        let total = 7.0 * w + 6.0 * gap;
        let x0 = vis.right() - total - 6.0;
        std::array::from_fn(|i| {
            Rect::from_min_size(
                pos2(x0 + i as f32 * (w + gap), vis.top() + 1.0),
                vec2(w, 12.0),
            )
        })
    }

    /// Interacción de la regla: selección de tiempo (el loop se controla con la barra/controles).
    fn interact_ruler(
        &mut self,
        _ui: &egui::Ui,
        resp: &egui::Response,
        rect: Rect,
        notes: &mut [MidiNote],
        loop_ticks: u32,
    ) -> bool {
        let px = self.px_per_tick.max(0.0001);
        if !resp.clicked() && !resp.dragged() && !resp.double_clicked() {
            return false;
        }
        let Some(pos) = resp.interact_pointer_pos() else {
            return false;
        };
        if resp.double_clicked() {
            self.time_selection = None;
            return false;
        }
        let q = self.quant.max(1) as f32;
        let tick = (((pos.x - rect.left()) / px) / q).round() * q;
        let tick = tick.clamp(0.0, loop_ticks as f32) as u32;
        if resp.drag_started() || (resp.clicked() && self.time_drag.is_none()) {
            self.time_drag = Some((tick as f32, tick as f32));
        }
        if let Some((a, _b)) = self.time_drag {
            self.time_drag = Some((a, tick as f32));
            let min_t = a.min(tick as f32) as u32;
            let max_t = a.max(tick as f32) as u32;
            self.time_selection = Some((min_t, max_t));
            self.sel = notes
                .iter()
                .enumerate()
                .filter_map(|(i, n)| {
                    let end = n.tick_start.saturating_add(n.tick_dur.max(1));
                    (end > min_t && n.tick_start < max_t).then_some(i)
                })
                .collect();
        }
        if resp.drag_stopped() {
            self.time_drag = None;
        }
        false
    }

    fn interact_notes(
        &mut self,
        resp: &egui::Response,
        rect: Rect,
        notes: &mut Vec<MidiNote>,
        loop_ticks: u32,
        shared: &SessionShared,
        x0: f32,
    ) -> bool {
        let mut changed = false;
        let Some(pos) = resp.interact_pointer_pos() else {
            if resp.drag_stopped() {
                self.drag = None;
                self.band = None;
            }
            return false;
        };
        let cur = pos;
        let alt = resp.ctx.input(|i| i.modifiers.alt);
        // El arrastre se detecta unos píxeles DESPUÉS de pulsar: las decisiones de inicio
        // (¿nota?, ¿borde?, ¿crear?) se toman donde se PULSÓ, no donde ya está el ratón
        // (antes, al agarrar el borde de una nota pequeña se creaba otra nota).
        let pos = if resp.drag_started() {
            resp.ctx.input(|i| i.pointer.press_origin()).unwrap_or(cur)
        } else {
            cur
        };
        let px = self.px_per_tick;
        // Alt = sin cuadrícula
        let q = roll_ui::effective_quant(self.quant, alt);
        let tk = ((pos.x - x0) / px).max(0.0);
        let key = self.key_at_full(rect, pos.y);
        let hit = notes.iter().position(|n| {
            n.note == key && tk >= n.tick_start as f32 && tk < (n.tick_start + n.tick_dur) as f32
        });
        let edge_hit = notes
            .iter()
            .enumerate()
            .find_map(|(i, n)| self.note_resize_edge(rect, pos, n).map(|e| (i, e)));
        let hover_resize =
            edge_hit.is_some() || self.drag.as_ref().map(|d| d.resize).unwrap_or(false);
        if hover_resize {
            resp.ctx.set_cursor_icon(CursorIcon::ResizeHorizontal);
        }

        if resp.drag_started() || (resp.clicked() && self.drag.is_none() && self.band.is_none()) {
            match self.mode {
                RollMode::Cut => {
                    if let Some(i) = hit {
                        notes.remove(i);
                        self.sel.retain(|&x| x != i);
                        changed = true;
                    }
                }
                RollMode::Knife => {
                    let split =
                        ((tk / q as f32).round() as u32 * q).clamp(1, loop_ticks.saturating_sub(1));
                    let mut to_split: Vec<usize> = notes
                        .iter()
                        .enumerate()
                        .filter_map(|(i, n)| {
                            let end = n.tick_start.saturating_add(n.tick_dur.max(1));
                            (split > n.tick_start && split < end).then_some(i)
                        })
                        .collect();
                    to_split.sort_unstable();
                    to_split.reverse();
                    for i in to_split {
                        let n = notes[i];
                        let end = n.tick_start.saturating_add(n.tick_dur.max(1));
                        let right_dur = end.saturating_sub(split);
                        let left_dur = split.saturating_sub(n.tick_start);
                        if left_dur == 0 || right_dur == 0 {
                            continue;
                        }
                        notes[i].tick_dur = left_dur;
                        let mut right = n;
                        right.tick_start = split;
                        right.tick_dur = right_dur;
                        notes.push(right);
                        changed = true;
                    }
                    if changed {
                        self.sel.clear();
                    }
                }
                RollMode::Draw => {
                    let target = hit.or(edge_hit.map(|(i, _)| i));
                    if let Some(i) = target {
                        if !self.sel.contains(&i) {
                            self.sel = vec![i];
                        }
                        let n = notes[i];
                        let edge = edge_hit
                            .filter(|(ei, _)| *ei == i)
                            .map(|(_, e)| e)
                            .or_else(|| self.note_resize_edge(rect, pos, &n));
                        if let Some(resize_end) = edge {
                            // resize: start_x negative => resize start edge
                            let sx = if resize_end {
                                pos.x
                            } else {
                                -(pos.x.abs() + 1.0)
                            };
                            self.drag = Some(MoveDrag {
                                resize: true,
                                start_x: sx,
                                start_y: pos.y,
                                orig: vec![(i, n.tick_start, n.tick_dur, n.note)],
                            });
                        } else {
                            self.drag = Some(MoveDrag {
                                resize: false,
                                start_x: pos.x,
                                start_y: pos.y,
                                orig: self
                                    .sel
                                    .iter()
                                    .filter_map(|&j| {
                                        notes
                                            .get(j)
                                            .map(|nn| (j, nn.tick_start, nn.tick_dur, nn.note))
                                    })
                                    .collect(),
                            });
                        }
                    } else {
                        let start =
                            ((tk / q as f32).floor() as u32 * q).min(loop_ticks.saturating_sub(1));
                        notes.push(MidiNote {
                            tick_start: start,
                            tick_dur: self.quant.max(1),
                            note: key,
                            vel: 100,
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
                        });
                        self.sel = vec![notes.len() - 1];
                        changed = true;
                    }
                }
                RollMode::Select => {
                    let target = hit.or(edge_hit.map(|(i, _)| i));
                    if let Some(i) = target {
                        if !resp.ctx.input(|inp| inp.modifiers.shift) {
                            if !self.sel.contains(&i) {
                                self.sel = vec![i];
                            }
                        } else if hit.is_some() {
                            if self.sel.contains(&i) {
                                self.sel.retain(|&x| x != i);
                            } else {
                                self.sel.push(i);
                            }
                        }
                        let n = notes[i];
                        let edge = edge_hit
                            .filter(|(ei, _)| *ei == i)
                            .map(|(_, e)| e)
                            .or_else(|| self.note_resize_edge(rect, pos, &n));
                        let (resize, sx) = if let Some(end) = edge {
                            (true, if end { pos.x } else { -(pos.x.abs() + 1.0) })
                        } else {
                            (false, pos.x)
                        };
                        self.drag = Some(MoveDrag {
                            resize,
                            start_x: sx,
                            start_y: pos.y,
                            orig: self
                                .sel
                                .iter()
                                .filter_map(|&j| {
                                    notes
                                        .get(j)
                                        .map(|nn| (j, nn.tick_start, nn.tick_dur, nn.note))
                                })
                                .collect(),
                        });
                    } else {
                        if !resp.ctx.input(|inp| inp.modifiers.shift) {
                            self.sel.clear();
                        }
                        self.band = Some(BandDrag {
                            start: pos,
                            cur: pos,
                        });
                    }
                }
            }
        }

        if resp.dragged() {
            if let Some(b) = self.band.as_mut() {
                b.cur = cur;
                let band_rect = Rect::from_two_pos(b.start, b.cur);
                self.sel.clear();
                for (i, n) in notes.iter().enumerate() {
                    let ny = self.row_y_full(rect, n.note);
                    let nx = x0 + n.tick_start as f32 * px;
                    let nw = (n.tick_dur as f32 * px).max(3.0);
                    let nr = Rect::from_min_size(pos2(nx, ny), vec2(nw, self.row_h));
                    if band_rect.intersects(nr) {
                        self.sel.push(i);
                    }
                }
            }
            if let Some(d) = self.drag.clone() {
                let resize_start = d.resize && d.start_x < 0.0;
                let sx = if resize_start {
                    -(d.start_x + 1.0)
                } else {
                    d.start_x
                };
                let dt_ticks = ((cur.x - sx) / px / q as f32).round() as i32 * q as i32;
                let dt_semis = ((d.start_y - cur.y) / self.row_h).round() as i32;
                // mover: recortar el desplazamiento del GRUPO para no deformar acordes ni ritmo
                let (dt_ticks, dt_semis) = if d.resize {
                    (dt_ticks, dt_semis)
                } else {
                    let pairs: Vec<(u32, u8)> = d.orig.iter().map(|o| (o.1, o.3)).collect();
                    roll_ui::clamp_move(&pairs, dt_ticks, dt_semis, loop_ticks)
                };
                for (i, st0, du0, note0) in &d.orig {
                    if let Some(n) = notes.get_mut(*i) {
                        if d.resize {
                            if resize_start {
                                let new_start = (*st0 as i32 + dt_ticks)
                                    .clamp(0, *st0 as i32 + *du0 as i32 - q as i32);
                                let end = *st0 as i32 + *du0 as i32;
                                n.tick_start = new_start.max(0) as u32;
                                n.tick_dur = (end - n.tick_start as i32).max(q as i32) as u32;
                            } else {
                                n.tick_dur = ((*du0 as i32 + dt_ticks).max(q as i32)) as u32;
                            }
                        } else {
                            n.tick_start = (*st0 as i32 + dt_ticks).max(0) as u32;
                            n.note = (*note0 as i32 + dt_semis).clamp(0, 127) as u8;
                        }
                    }
                }
                changed = true;
            }
        }
        if resp.drag_stopped() {
            self.drag = None;
            self.band = None;
        }
        if resp.secondary_clicked() {
            if let Some(i) = hit {
                notes[i].muted = !notes[i].muted;
                changed = true;
            }
        }
        // Audition: dispara al clicar/arrastrar nota; cambia de nota limpiamente y suelta al terminar.
        if self.audition {
            let pointer_released = resp.ctx.input(|i| i.pointer.any_released());
            let want_note = if resp.drag_started()
                || resp.clicked()
                || (resp.dragged() && self.audition_note.is_some())
            {
                hit.or(edge_hit.map(|(e, _)| e))
                    .and_then(|i| notes.get(i).copied())
            } else {
                None
            };
            if resp.drag_started() || resp.clicked() || resp.dragged() {
                let tsel = shared
                    .state
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .selected_track;
                match (self.audition_note, want_note) {
                    (Some((old_t, old_n)), Some(n)) if old_t == tsel && old_n == n.note => {}
                    (Some((old_t, old_n)), Some(n)) => {
                        shared.apply_control(ControlCmd::LiveNoteOff {
                            track: old_t as u8,
                            note: old_n,
                        });
                        shared.apply_control(ControlCmd::LiveNoteOn {
                            track: tsel as u8,
                            note: n.note,
                            vel: n.vel.max(1),
                        });
                        self.audition_note = Some((tsel, n.note));
                    }
                    (Some((old_t, old_n)), None) if resp.dragged() => {
                        shared.apply_control(ControlCmd::LiveNoteOff {
                            track: old_t as u8,
                            note: old_n,
                        });
                        self.audition_note = None;
                    }
                    (None, Some(n)) if resp.drag_started() || resp.clicked() => {
                        shared.apply_control(ControlCmd::LiveNoteOn {
                            track: tsel as u8,
                            note: n.note,
                            vel: n.vel.max(1),
                        });
                        self.audition_note = Some((tsel, n.note));
                    }
                    _ => {}
                }
            }
            if pointer_released || resp.drag_stopped() {
                if let Some((tsel, note)) = self.audition_note.take() {
                    shared.apply_control(ControlCmd::LiveNoteOff {
                        track: tsel as u8,
                        note,
                    });
                }
            }
        } else if let Some((tsel, note)) = self.audition_note.take() {
            shared.apply_control(ControlCmd::LiveNoteOff {
                track: tsel as u8,
                note,
            });
        }
        if resp.clicked()
            && !resp.dragged()
            && hit.is_none()
            && edge_hit.is_none()
            && self.mode == RollMode::Select
        {
            // click en piano keyboard area: no-op aquí; keyboard se maneja por separado.
        }
        changed
    }

    fn paint_keyboard(&self, ui: &egui::Ui, rect: Rect, notes: &[MidiNote]) {
        let p = ui.painter_at(rect);
        p.rect_filled(rect, Rounding::ZERO, theme().surface_1);
        let top = self.top_key();
        let bottom = self.scroll_key as i32;
        for key in (bottom..=top).rev() {
            let key = key as u8;
            let y = self.row_y_full(rect, key);
            if y + self.row_h < rect.top() || y > rect.bottom() {
                continue;
            }
            let black = is_black(key);
            let c_note = key % 12 == 0;
            let has_note = notes.iter().any(|n| n.note == key);
            let selected_pitch = self
                .sel
                .iter()
                .filter_map(|&i| notes.get(i))
                .any(|n| n.note == key);
            if black {
                let r = Rect::from_min_size(
                    pos2(rect.left() + 1.0, y + 1.0),
                    vec2(rect.width() * 0.62, self.row_h - 2.0),
                );
                let bg = if selected_pitch {
                    theme().accent.gamma_multiply(0.7)
                } else if has_note {
                    theme().surface_2
                } else {
                    theme().surface_0
                };
                p.rect_filled(r, Rounding::same(2.0), bg);
                p.rect_stroke(r, Rounding::same(2.0), Stroke::new(1.0, theme().border));
            } else {
                let bg = if selected_pitch {
                    theme().accent.gamma_multiply(0.45)
                } else if has_note {
                    Color32::from_rgb(170, 205, 180)
                } else if c_note {
                    Color32::from_rgb(210, 214, 220)
                } else {
                    Color32::from_rgb(188, 192, 200)
                };
                p.rect_filled(
                    Rect::from_min_size(pos2(rect.left(), y), vec2(rect.width(), self.row_h)),
                    Rounding::ZERO,
                    bg,
                );
                p.line_segment(
                    [
                        pos2(rect.left(), y + self.row_h),
                        pos2(rect.right(), y + self.row_h),
                    ],
                    Stroke::new(1.0, Color32::from_rgba_unmultiplied(0, 0, 0, 28)),
                );
                if c_note {
                    p.text(
                        pos2(rect.right() - 4.0, y + self.row_h * 0.5),
                        Align2::RIGHT_CENTER,
                        key_name(key),
                        FontId::proportional(9.0),
                        theme().border,
                    );
                }
            }
        }
        p.line_segment(
            [
                pos2(rect.right() - 1.0, rect.top()),
                pos2(rect.right() - 1.0, rect.bottom()),
            ],
            Stroke::new(1.0, theme().border),
        );
    }

    fn focus_on_notes(&mut self, notes: &[MidiNote]) {
        if notes.is_empty() {
            return;
        }
        let min_n = notes.iter().map(|n| n.note).min().unwrap_or(60);
        let max_n = notes.iter().map(|n| n.note).max().unwrap_or(72);
        let center = ((min_n as i32 + max_n as i32) / 2).clamp(0, 127) as u8;
        let half = (self.n_rows / 2).max(1) as i32;
        self.scroll_key = (center as i32 - half)
            .clamp(0, 127 - self.n_rows as i32 + 1)
            .max(0) as u8;
        let min_t = notes.iter().map(|n| n.tick_start).min().unwrap_or(0) as f32;
        self.h_scroll_offset = (min_t * self.px_per_tick - 40.0).max(0.0);
    }

    fn note_resize_edge(&self, rect: Rect, pos: egui::Pos2, note: &MidiNote) -> Option<bool> {
        let px = self.px_per_tick;
        let start_x = rect.left() + note.tick_start as f32 * px;
        let end_x = start_x + (note.tick_dur as f32 * px).max(3.0);
        let y = self.row_y_full(rect, note.note);
        let note_rect = Rect::from_min_size(
            pos2(start_x, y),
            vec2((note.tick_dur as f32 * px).max(3.0), self.row_h),
        );
        if !note_rect.expand(3.0).contains(pos) {
            return None;
        }
        let near_start = (pos.x - start_x).abs() <= 6.0;
        let near_end = (pos.x - end_x).abs() <= 6.0;
        if near_end {
            Some(true)
        }
        // true = resize end
        else if near_start {
            Some(false)
        }
        // false = resize start
        else {
            None
        }
    }

    fn paint_velocity(
        &self,
        ui: &egui::Ui,
        rect: Rect,
        notes: &[MidiNote],
        t: usize,
        shared: &SessionShared,
        x0: f32,
    ) {
        let p = ui.painter_at(rect);
        p.rect_filled(rect, Rounding::ZERO, theme().surface_0);
        p.line_segment(
            [
                pos2(rect.left(), rect.top()),
                pos2(rect.right(), rect.top()),
            ],
            Stroke::new(1.0, theme().border),
        );
        let px = self.px_per_tick;
        let track_col = shared
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .tracks
            .get(t)
            .map(|tr| Color32::from_rgb(tr.color[0], tr.color[1], tr.color[2]))
            .unwrap_or(theme().accent);
        let label = match self.note_lane {
            NoteLane::Velocity => "Velocity",
            NoteLane::Release => "Release Velocity",
            NoteLane::Gain => "Gain",
            NoteLane::Pan => "Pan",
            NoteLane::Pitch => "Pitch (cents)",
            NoteLane::Timbre => "Timbre",
            NoteLane::Pressure => "Pressure",
        };
        let mid = rect.center().y;
        if matches!(
            self.note_lane,
            NoteLane::Pan | NoteLane::Pitch | NoteLane::Timbre
        ) {
            p.line_segment(
                [pos2(rect.left(), mid), pos2(rect.right(), mid)],
                Stroke::new(1.0, theme().border_strong),
            );
        }
        for (i, n) in notes.iter().enumerate() {
            let x = x0 + n.tick_start as f32 * px;
            if x < rect.left() - 4.0 || x > rect.right() {
                continue;
            }
            let val01 = match self.note_lane {
                NoteLane::Velocity => n.vel as f32 / 127.0,
                NoteLane::Release => n.release_vel as f32 / 127.0,
                NoteLane::Gain => (n.gain / 2.0).clamp(0.0, 1.0),
                NoteLane::Pan => ((n.pan + 1.0) * 0.5).clamp(0.0, 1.0),
                NoteLane::Pitch => ((n.pitch_cents / 4800.0) * 0.5 + 0.5).clamp(0.0, 1.0),
                NoteLane::Timbre => ((n.timbre + 1.0) * 0.5).clamp(0.0, 1.0),
                NoteLane::Pressure => n.pressure.clamp(0.0, 1.0),
            };
            let selected = self.sel.contains(&i);
            let base_col = match self.note_lane {
                NoteLane::Velocity => track_col,
                NoteLane::Release => Color32::from_rgb(180, 140, 255),
                NoteLane::Gain => Color32::from_rgb(120, 220, 150),
                NoteLane::Pan => Color32::from_rgb(120, 190, 255),
                NoteLane::Pitch => Color32::from_rgb(255, 180, 120),
                NoteLane::Timbre => Color32::from_rgb(255, 120, 180),
                NoteLane::Pressure => Color32::from_rgb(255, 220, 120),
            };
            let col = if selected {
                Color32::from_rgb(
                    base_col.r().saturating_add(40),
                    base_col.g().saturating_add(40),
                    base_col.b().saturating_add(40),
                )
            } else {
                base_col.gamma_multiply(0.9)
            };
            let y = rect.bottom() - 4.0 - val01 * (rect.height() - 10.0);
            if matches!(
                self.note_lane,
                NoteLane::Pan | NoteLane::Pitch | NoteLane::Timbre
            ) {
                let top = y.min(mid);
                let bot = y.max(mid);
                p.rect_filled(
                    Rect::from_min_max(pos2(x, top), pos2(x + 4.0, bot.max(top + 1.0))),
                    Rounding::same(1.0),
                    col,
                );
            } else {
                let h = val01 * (rect.height() - 10.0);
                p.rect_filled(
                    Rect::from_min_size(pos2(x, rect.bottom() - 4.0 - h), vec2(4.0, h.max(1.0))),
                    Rounding::same(1.0),
                    col,
                );
            }
            p.circle_filled(pos2(x + 2.0, y), 2.0, col);
        }
        p.text(
            rect.left_top() + vec2(6.0, 4.0),
            Align2::LEFT_TOP,
            label,
            FontId::proportional(9.0),
            theme().text_dim,
        );
    }

    fn interact_velocity(
        &mut self,
        resp: &egui::Response,
        rect: Rect,
        notes: &mut Vec<MidiNote>,
        x0: f32,
    ) -> bool {
        let Some(pos) = resp.interact_pointer_pos() else {
            return false;
        };
        let px = self.px_per_tick;
        let tk = ((pos.x - rect.left()) / px).max(0.0);
        let hit = notes.iter().position(|n| {
            tk >= n.tick_start as f32 && tk < (n.tick_start + n.tick_dur.max(1)) as f32
        });
        if let Some(i) = hit {
            if resp.double_clicked() {
                // Doble clic sobre la expresión seleccionada: la borramos
                // (valor neutro de la lane activa), sin tocar la nota ni su duración.
                reset_expr(&mut notes[i], self.note_lane);
                self.sel = vec![i];
                return true;
            }
            if !(resp.dragged() || resp.clicked()) {
                return false;
            }
            let v01 = ((rect.bottom() - 3.0 - pos.y) / (rect.height() - 6.0)).clamp(0.0, 1.0);
            let n = &mut notes[i];
            match self.note_lane {
                NoteLane::Velocity => n.vel = (v01 * 127.0).round().clamp(1.0, 127.0) as u8,
                NoteLane::Release => n.release_vel = (v01 * 127.0).round().clamp(0.0, 127.0) as u8,
                NoteLane::Gain => n.gain = (v01 * 2.0).clamp(0.0, 2.0),
                NoteLane::Pan => n.pan = (v01 * 2.0 - 1.0).clamp(-1.0, 1.0),
                NoteLane::Pitch => {
                    n.pitch_cents = ((v01 * 2.0 - 1.0) * 4800.0).clamp(-4800.0, 4800.0)
                }
                NoteLane::Timbre => n.timbre = (v01 * 2.0 - 1.0).clamp(-1.0, 1.0),
                NoteLane::Pressure => n.pressure = v01.clamp(0.0, 1.0),
            }
            self.sel = vec![i];
            return true;
        }
        false
    }

    pub fn notes_op(&mut self, shared: &SessionShared, target: NoteTarget, op: NoteOp) -> String {
        match target {
            NoteTarget::Slot(t, s) => {
                let mut notes = {
                    let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                    st.tracks.get(t).and_then(|tr| tr.clips.get(s)).and_then(|c| c.as_ref()).map(|c| c.midi_notes.clone()).unwrap_or_default()
                };
                let loop_ticks = {
                    let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                    st.tracks.get(t).and_then(|tr| tr.clips.get(s)).and_then(|c| c.as_ref()).map(|c| c.loop_bars.max(1) as u32 * lanzadera_core::TICKS_PER_BAR as u32).unwrap_or(lanzadera_core::TICKS_PER_BAR as u32)
                };
                let mut changed = false;
                let msg = match op {
                    NoteOp::SelectAll => { self.sel = (0..notes.len()).collect(); "Notas seleccionadas".to_string() }
                    NoteOp::Copy => { self.copy_notes(&notes); "Notas copiadas".to_string() }
                    NoteOp::Cut => { changed = self.cut_notes(&mut notes); if changed { "Notas cortadas".into() } else { String::new() } }
                    NoteOp::Paste => { changed = self.paste_notes(&mut notes, loop_ticks); if changed { "Notas pegadas".into() } else { String::new() } }
                    NoteOp::Duplicate => { changed = self.duplicate_notes(&mut notes, loop_ticks); if changed { "Notas duplicadas".into() } else { String::new() } }
                    NoteOp::Delete => {
                        if self.sel.is_empty() { String::new() } else {
                            let mut idx = self.sel.clone(); idx.sort_unstable(); idx.dedup(); idx.reverse();
                            for i in idx { if i < notes.len() { notes.remove(i); } }
                            self.sel.clear(); changed = true; "Notas borradas".into()
                        }
                    }
                };
                if changed {
                    shared.edit(|st| {
                        if let Some(c) = st.tracks.get_mut(t).and_then(|tr| tr.clips.get_mut(s)).and_then(|c| c.as_mut()) {
                            c.midi_notes = notes;
                        }
                    });
                    shared.sync_midi(t, s);
                }
                msg
            }
            NoteTarget::Source(source_id) => {
                // Caso embebido en Arranger: editar notas de la fuente MIDI.
                let (mut notes, loop_ticks) = {
                    let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                    let src = st.arrangement.source(source_id);
                    let notes = match src.map(|s| &s.kind) {
                        Some(lanzadera_core::ClipSourceKind::Midi { notes, .. }) => notes.clone(),
                        _ => Vec::new(),
                    };
                    let len: u32 = st.arrangement.clips.iter().find(|c| c.source_id == source_id).map(|c| c.length_tick.max(1) as u32).unwrap_or(lanzadera_core::TICKS_PER_BAR as u32);
                    (notes, len)
                };
                let mut changed = false;
                let msg = match op {
                    NoteOp::SelectAll => { self.sel = (0..notes.len()).collect(); "Notas seleccionadas".to_string() }
                    NoteOp::Copy => { self.copy_notes(&notes); "Notas copiadas".to_string() }
                    NoteOp::Cut => { changed = self.cut_notes(&mut notes); if changed { "Notas cortadas".into() } else { String::new() } }
                    NoteOp::Paste => { changed = self.paste_notes(&mut notes, loop_ticks); if changed { "Notas pegadas".into() } else { String::new() } }
                    NoteOp::Duplicate => { changed = self.duplicate_notes(&mut notes, loop_ticks); if changed { "Notas duplicadas".into() } else { String::new() } }
                    NoteOp::Delete => {
                        if self.sel.is_empty() { String::new() } else {
                            let mut idx = self.sel.clone(); idx.sort_unstable(); idx.dedup(); idx.reverse();
                            for i in idx { if i < notes.len() { notes.remove(i); } }
                            self.sel.clear(); changed = true; "Notas borradas".into()
                        }
                    }
                };
                if changed {
                    shared.edit(|st| {
                        if let Some(src) = st.arrangement.source_mut(source_id) {
                            if let lanzadera_core::ClipSourceKind::Midi { notes: n, .. } = &mut src.kind {
                                *n = notes.clone();
                            }
                        }
                    });
                }
                msg
            }
        }
    }

    pub(crate) fn copy_notes(&mut self, notes: &[MidiNote]) {
        let src: Vec<MidiNote> = if self.sel.is_empty() {
            notes.to_vec()
        } else {
            self.sel
                .iter()
                .filter_map(|&i| notes.get(i).copied())
                .collect()
        };
        if src.is_empty() {
            return;
        }
        let min_t = src.iter().map(|n| n.tick_start).min().unwrap_or(0);
        self.note_clipboard = src
            .into_iter()
            .map(|mut n| {
                n.tick_start = n.tick_start.saturating_sub(min_t);
                n
            })
            .collect();
    }

    pub(crate) fn cut_notes(&mut self, notes: &mut Vec<MidiNote>) -> bool {
        if self.sel.is_empty() {
            return false;
        }
        self.copy_notes(notes);
        let mut idx = self.sel.clone();
        idx.sort_unstable();
        idx.reverse();
        for i in idx {
            if i < notes.len() {
                notes.remove(i);
            }
        }
        self.sel.clear();
        true
    }

    pub(crate) fn paste_notes(&mut self, notes: &mut Vec<MidiNote>, loop_ticks: u32) -> bool {
        if self.note_clipboard.is_empty() {
            return false;
        }
        let base = notes
            .iter()
            .map(|n| n.tick_start.saturating_add(n.tick_dur))
            .max()
            .unwrap_or(0);
        let base = ((base as f32 / self.quant.max(1) as f32).ceil() as u32) * self.quant.max(1);
        let start_idx = notes.len();
        for c in &self.note_clipboard {
            let mut n = *c;
            n.tick_start = base.saturating_add(c.tick_start);
            if n.tick_start >= loop_ticks {
                continue;
            }
            n.tick_dur = n
                .tick_dur
                .min(loop_ticks.saturating_sub(n.tick_start))
                .max(1);
            notes.push(n);
        }
        if notes.len() > start_idx {
            self.sel = (start_idx..notes.len()).collect();
            true
        } else {
            false
        }
    }

    pub(crate) fn duplicate_notes(&mut self, notes: &mut Vec<MidiNote>, loop_ticks: u32) -> bool {
        if self.sel.is_empty() {
            return false;
        }
        let src: Vec<MidiNote> = self
            .sel
            .iter()
            .filter_map(|&i| notes.get(i).copied())
            .collect();
        if src.is_empty() {
            return false;
        }
        let min_t = src.iter().map(|n| n.tick_start).min().unwrap_or(0);
        let max_end = src
            .iter()
            .map(|n| n.tick_start.saturating_add(n.tick_dur))
            .max()
            .unwrap_or(0);
        let span = max_end.saturating_sub(min_t).max(self.quant.max(1));
        let offset = span;
        let start_idx = notes.len();
        for c in src {
            let mut n = c;
            n.tick_start = n.tick_start.saturating_add(offset);
            if n.tick_start >= loop_ticks {
                continue;
            }
            n.tick_dur = n
                .tick_dur
                .min(loop_ticks.saturating_sub(n.tick_start))
                .max(1);
            notes.push(n);
        }
        if notes.len() > start_idx {
            self.sel = (start_idx..notes.len()).collect();
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note() -> MidiNote {
        MidiNote {
            tick_start: 0,
            tick_dur: 120,
            note: 60,
            vel: 90,
            channel: 0,
            occurrence: 0,
            probability: 1.0,
            muted: false,
            release_vel: 20,
            gain: 1.7,
            pan: -0.8,
            pitch_cents: 220.0,
            timbre: 0.4,
            pressure: 0.9,
        }
    }

    #[test]
    fn doble_click_en_lane_restablece_solo_esa_expresion() {
        let mut n = note();
        reset_expr(&mut n, NoteLane::Velocity);
        assert_eq!(n.vel, 100);
        assert_eq!(n.release_vel, 20);
        assert!((n.gain - 1.7).abs() < 0.0001);

        let mut n = note();
        reset_expr(&mut n, NoteLane::Pressure);
        assert!((n.pressure - 0.0).abs() < 0.0001);
        assert_eq!(n.vel, 90);
        assert!((n.pan + 0.8).abs() < 0.0001);
    }
}

// ── Groove clip piano-roll helpers ───────────────────────────────────────
fn pad_name(pad: usize) -> String {
    format!("Pad {}", pad + 1)
}

fn block_at(seq: &PatternSequenceClip, tick: u64) -> Option<usize> {
    seq.blocks.iter().position(|b| {
        tick >= b.start_tick && tick < b.start_tick.saturating_add(b.length_ticks_total())
    })
}

/// Ciclo como Groove grid: vacío -> golpe(100) -> suave(60) -> ghost(35) -> vacío.
fn cycle_groove_cell(shared: &SessionShared, pattern_id: u64, pad: usize, step: usize) {
    if pad >= 25 {
        return;
    }
    let (cur, slot) = {
        let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
        let cur = st
            .groove_pattern_bank
            .pattern(pattern_id)
            .map(|p| p.cell_at(pad, step))
            .unwrap_or_default();
        let slot = st
            .groove_pattern_bank
            .caja_slots
            .iter()
            .position(|&id| id == pattern_id);
        (cur, slot)
    };
    let new_cell = if !cur.on() {
        GrooveCell {
            vel: 100,
            ghost: false,
        }
    } else if !cur.ghost && cur.vel > 80 {
        GrooveCell {
            vel: 60,
            ghost: false,
        }
    } else if !cur.ghost {
        GrooveCell {
            vel: 35,
            ghost: true,
        }
    } else {
        GrooveCell {
            vel: 0,
            ghost: false,
        }
    };
    shared.edit(|st| {
        if let Some(p) = st.groove_pattern_bank.pattern_mut(pattern_id) {
            p.set_cell(pad, step, new_cell);
        }
    });
    if let Some(slot) = slot {
        shared
            .groove
            .edit_caja_cell(slot, pad, step, new_cell.vel, new_cell.ghost);
    }
}

fn toggle_groove_ghost(shared: &SessionShared, pattern_id: u64, pad: usize, step: usize) {
    if pad >= 25 {
        return;
    }
    let (cur, slot) = {
        let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
        let cur = st
            .groove_pattern_bank
            .pattern(pattern_id)
            .map(|p| p.cell_at(pad, step))
            .unwrap_or_default();
        let slot = st
            .groove_pattern_bank
            .caja_slots
            .iter()
            .position(|&id| id == pattern_id);
        (cur, slot)
    };
    let new_cell = if cur.on() {
        GrooveCell {
            vel: cur.vel.max(1),
            ghost: !cur.ghost,
        }
    } else {
        GrooveCell {
            vel: 35,
            ghost: true,
        }
    };
    shared.edit(|st| {
        if let Some(p) = st.groove_pattern_bank.pattern_mut(pattern_id) {
            p.set_cell(pad, step, new_cell);
        }
    });
    if let Some(slot) = slot {
        shared
            .groove
            .edit_caja_cell(slot, pad, step, new_cell.vel, new_cell.ghost);
    }
}

fn set_groove_cell_vel(shared: &SessionShared, pattern_id: u64, pad: usize, step: usize, vel: i32) {
    if pad >= 25 {
        return;
    }
    let (cur, slot) = {
        let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
        let cur = st
            .groove_pattern_bank
            .pattern(pattern_id)
            .map(|p| p.cell_at(pad, step))
            .unwrap_or_default();
        let slot = st
            .groove_pattern_bank
            .caja_slots
            .iter()
            .position(|&id| id == pattern_id);
        (cur, slot)
    };
    if !cur.on() {
        return;
    }
    let new_cell = GrooveCell {
        vel: (vel.clamp(1, 127)) as u8,
        ghost: cur.ghost,
    };
    shared.edit(|st| {
        if let Some(p) = st.groove_pattern_bank.pattern_mut(pattern_id) {
            p.set_cell(pad, step, new_cell);
        }
    });
    if let Some(slot) = slot {
        shared
            .groove
            .edit_caja_cell(slot, pad, step, new_cell.vel, new_cell.ghost);
    }
}

/// `Hacer único` a nivel de clip: clona cada patrón usado y re-enlaza este clip.
fn make_unique_clip(shared: &SessionShared, t: usize, s: usize) {
    shared.edit(|st| {
        let mut bank = std::mem::take(&mut st.groove_pattern_bank);
        let mut ids: Vec<u64> = Vec::new();
        if let Some(seq) = st.tracks.get(t).and_then(|tr| tr.clips.get(s)).and_then(|c| c.as_ref()).and_then(|c| c.groove_sequence.as_ref()) {
            ids = seq.blocks.iter().map(|b| b.pattern_id).collect();
        }
        ids.sort_unstable();
        ids.dedup();
        // solo los compartidos (referenciados fuera de este clip)
        let mut remap: Vec<(u64, u64)> = Vec::new();
        for id in ids {
            let mut uses_outside = 0usize;
            for (ti,tr) in st.tracks.iter().enumerate() {
                for (si, slot) in tr.clips.iter().enumerate() {
                    if ti == t && si == s { continue; }
                    let Some(c) = slot.as_ref() else { continue; };
                    let Some(gs) = c.groove_sequence.as_ref() else { continue; };
                    if gs.blocks.iter().any(|bb| bb.pattern_id == id) { uses_outside += 1; }
                }
            }
            if uses_outside > 0 {
                if let Some(new_id) = bank_duplicate(&mut bank, id) { remap.push((id, new_id)); }
            }
        }
        if !remap.is_empty() {
            if let Some(seq) = st.tracks.get_mut(t).and_then(|tr| tr.clips.get_mut(s)).and_then(|c| c.as_mut()).and_then(|c| c.groove_sequence.as_mut()) {
                for b in &mut seq.blocks {
                    if let Some((_, n)) = remap.iter().find(|(o, _)| *o == b.pattern_id) { b.pattern_id = *n; }
                }
            }
        }
        st.groove_pattern_bank = bank;
    });
}

/// `Hacer único` a nivel de bloque para todos los bloques del clip.
fn make_unique_blocks(shared: &SessionShared, t: usize, s: usize) {
    shared.edit(|st| {
        let mut bank = std::mem::take(&mut st.groove_pattern_bank);
        if let Some(seq) = st
            .tracks
            .get_mut(t)
            .and_then(|tr| tr.clips.get_mut(s))
            .and_then(|c| c.as_mut())
            .and_then(|c| c.groove_sequence.as_mut())
        {
            for bi in 0..seq.blocks.len() {
                let id = seq.blocks[bi].pattern_id;
                if let Some(new_id) = bank_duplicate(&mut bank, id) {
                    seq.blocks[bi].pattern_id = new_id;
                }
            }
        }
        st.groove_pattern_bank = bank;
    });
}

fn bank_duplicate(bank: &mut GroovePatternBank, id: u64) -> Option<u64> {
    let mut p = bank.pattern(id)?.clone();
    let new_id = bank.next_id.max(1);
    bank.next_id = new_id.saturating_add(1);
    p.id = new_id;
    p.name = format!("{} unique", p.name);
    bank.patterns.push(p);
    Some(new_id)
}

/// Cuantiza inicio y longitud de bloques del clip de Groove al compás.
fn quantize_groove_blocks_to_bar(shared: &SessionShared, t: usize, s: usize) {
    let bar = TICKS_PER_BAR as u64;
    shared.edit(|st| {
        if let Some(seq) = st
            .tracks
            .get_mut(t)
            .and_then(|tr| tr.clips.get_mut(s))
            .and_then(|c| c.as_mut())
            .and_then(|c| c.groove_sequence.as_mut())
        {
            for b in &mut seq.blocks {
                b.start_tick = (b.start_tick / bar) * bar;
                let len = b.length_ticks_total().max(bar);
                let qlen = ((len + bar - 1) / bar) * bar;
                b.length_ticks = qlen;
                b.repeats = 1;
            }
            // Reordenar por inicio y evitar solapes simples.
            seq.blocks.sort_by_key(|b| b.start_tick);
            let mut cursor = 0u64;
            for b in &mut seq.blocks {
                if b.start_tick < cursor {
                    b.start_tick = cursor;
                }
                cursor = b.start_tick.saturating_add(b.length_ticks_total());
            }
        }
    });
}

/// "Cuantizar pasos": asegura que los patrones usados tengan barras enteras.
fn quantize_groove_patterns_steps(shared: &SessionShared, t: usize, s: usize) {
    shared.edit(|st| {
        let mut ids: Vec<u64> = Vec::new();
        if let Some(seq) = st
            .tracks
            .get(t)
            .and_then(|tr| tr.clips.get(s))
            .and_then(|c| c.as_ref())
            .and_then(|c| c.groove_sequence.as_ref())
        {
            ids = seq.blocks.iter().map(|b| b.pattern_id).collect();
        }
        ids.sort_unstable();
        ids.dedup();
        for id in ids {
            if let Some(p) = st.groove_pattern_bank.pattern_mut(id) {
                p.bars = p.bars.clamp(1, GROOVE_MAX_BARS);
            }
        }
    });
}

/// Clic rueda central: hace única la ocurrencia (repetición) del patrón dentro de un bloque
/// del clip de secuencia Groove. Devuelve (pattern_id efectivo, step efectivo) para editar.
/// Si la ocurrencia ya es única (1 compás, repeats==1), no modifica.
fn make_unique_occurrence_clip(
    shared: &SessionShared,
    t: usize,
    s: usize,
    block_index: usize,
    repeat: u32,
    pattern_id: u64,
    step: usize,
) -> (u64, usize) {
    let mut out = (pattern_id, step);
    shared.edit(|st| {
        let mut bank = std::mem::take(&mut st.groove_pattern_bank);
        let Some(seq) = st
            .tracks
            .get_mut(t)
            .and_then(|tr| tr.clips.get_mut(s))
            .and_then(|c| c.as_mut())
            .and_then(|c| c.groove_sequence.as_mut())
        else {
            st.groove_pattern_bank = bank;
            return;
        };
        let Some(b) = seq.blocks.get(block_index).cloned() else {
            st.groove_pattern_bank = bank;
            return;
        };
        if b.pattern_id != pattern_id { st.groove_pattern_bank = bank; return; }
        let Some(pat) = bank.pattern(pattern_id).cloned() else { st.groove_pattern_bank = bank; return; };
        let pat_len = pat.length_ticks().max(1);
        let span = b.length_ticks_total();
        let total_reps = (span / pat_len).max(1) as u32;
        // si solo hay una ocurrencia total, ya es única: editar patrón directo
        if total_reps <= 1 && b.repeats <= 1 {
            out = (pattern_id, step);
            st.groove_pattern_bank = bank;
            return;
        }
        let rep = repeat.min(total_reps.saturating_sub(1));
        let occ_start = b.start_tick + rep as u64 * pat_len;
        let occ_len = pat_len.min(span.saturating_sub(rep as u64 * pat_len)).max(1);
        // clonar patrón para esta ocurrencia
        let new_id = bank.next_id.max(1);
        bank.next_id = new_id.saturating_add(1);
        let mut p2 = pat.clone();
        p2.id = new_id;
        p2.name = format!("{} unique", p2.name);
        bank.patterns.push(p2);
        // reconstruir bloques: antes + ocurrencia única + después
        let mut new_blocks: Vec<lanzadera_core::groove::PatternBlock> = Vec::new();
        // antes
        if rep > 0 {
            let mut before = b.clone();
            before.repeats = rep;
            before.length_ticks = pat_len;
            new_blocks.push(before);
        }
        // ocurrencia única
        let mut mid = b.clone();
        mid.pattern_id = new_id;
        mid.start_tick = occ_start;
        mid.length_ticks = occ_len;
        mid.repeats = 1;
        new_blocks.push(mid);
        // después
        let after_reps = total_reps.saturating_sub(rep + 1);
        if after_reps > 0 {
            let mut after = b.clone();
            after.start_tick = occ_start + occ_len;
            after.repeats = after_reps;
            after.length_ticks = pat_len;
            new_blocks.push(after);
        }
        // reemplazar bloque original
        seq.blocks.remove(block_index);
        let insert_at = block_index.min(seq.blocks.len());
        for (i, nb) in new_blocks.into_iter().enumerate() {
            seq.blocks.insert(insert_at + i, nb);
        }
        out = (new_id, step);
        st.groove_pattern_bank = bank;
    });
    out
}

/// Versión para source (arranger).
fn make_unique_occurrence_source(
    shared: &SessionShared,
    source_id: u64,
    block_index: usize,
    repeat: u32,
    pattern_id: u64,
    step: usize,
) -> (u64, usize) {
    let mut out = (pattern_id, step);
    shared.edit(|st| {
        let mut bank = std::mem::take(&mut st.groove_pattern_bank);
        let Some(seq) = groove_seq_source_mut(st, source_id) else {
            st.groove_pattern_bank = bank; return;
        };
        let Some(b) = seq.blocks.get(block_index).cloned() else { st.groove_pattern_bank = bank; return; };
        if b.pattern_id != pattern_id { st.groove_pattern_bank = bank; return; }
        let Some(pat) = bank.pattern(pattern_id).cloned() else { st.groove_pattern_bank = bank; return; };
        let pat_len = pat.length_ticks().max(1);
        let span = b.length_ticks_total();
        let total_reps = (span / pat_len).max(1) as u32;
        if total_reps <= 1 && b.repeats <= 1 { out = (pattern_id, step); st.groove_pattern_bank = bank; return; }
        let rep = repeat.min(total_reps.saturating_sub(1));
        let occ_start = b.start_tick + rep as u64 * pat_len;
        let occ_len = pat_len.min(span.saturating_sub(rep as u64 * pat_len)).max(1);
        let new_id = bank.next_id.max(1);
        bank.next_id = new_id.saturating_add(1);
        let mut p2 = pat.clone();
        p2.id = new_id;
        p2.name = format!("{} unique", p2.name);
        bank.patterns.push(p2);
        let mut new_blocks: Vec<lanzadera_core::groove::PatternBlock> = Vec::new();
        if rep > 0 { let mut before = b.clone(); before.repeats = rep; before.length_ticks = pat_len; new_blocks.push(before); }
        let mut mid = b.clone(); mid.pattern_id = new_id; mid.start_tick = occ_start; mid.length_ticks = occ_len; mid.repeats = 1; new_blocks.push(mid);
        let after_reps = total_reps.saturating_sub(rep + 1);
        if after_reps > 0 { let mut after = b.clone(); after.start_tick = occ_start + occ_len; after.repeats = after_reps; after.length_ticks = pat_len; new_blocks.push(after); }
        seq.blocks.remove(block_index);
        let insert_at = block_index.min(seq.blocks.len());
        for (i, nb) in new_blocks.into_iter().enumerate() { seq.blocks.insert(insert_at + i, nb); }
        out = (new_id, step);
        st.groove_pattern_bank = bank;
    });
    out
}

fn groove_seq_source_mut(
    st: &mut lanzadera_core::SessionState,
    source_id: u64,
) -> Option<&mut PatternSequenceClip> {
    st.arrangement
        .source_mut(source_id)
        .and_then(|src| match &mut src.kind {
            lanzadera_core::ClipSourceKind::GroovePatternSequence { sequence, .. } => {
                Some(sequence)
            }
            _ => None,
        })
}
fn groove_seq_source_ref(
    st: &lanzadera_core::SessionState,
    source_id: u64,
) -> Option<&PatternSequenceClip> {
    st.arrangement
        .source(source_id)
        .and_then(|src| match &src.kind {
            lanzadera_core::ClipSourceKind::GroovePatternSequence { sequence, .. } => {
                Some(sequence)
            }
            _ => None,
        })
}

fn make_unique_clip_source(shared: &SessionShared, source_id: u64) {
    shared.edit(|st| {
        let mut bank = std::mem::take(&mut st.groove_pattern_bank);
        let mut ids: Vec<u64> = groove_seq_source_ref(st, source_id)
            .map(|seq| seq.blocks.iter().map(|b| b.pattern_id).collect())
            .unwrap_or_default();
        ids.sort_unstable();
        ids.dedup();
        let mut remap: Vec<(u64, u64)> = Vec::new();
        for id in ids {
            if let Some(new_id) = bank_duplicate(&mut bank, id) {
                remap.push((id, new_id));
            }
        }
        if let Some(seq) = groove_seq_source_mut(st, source_id) {
            for b in &mut seq.blocks {
                if let Some((_, n)) = remap.iter().find(|(o, _)| *o == b.pattern_id) {
                    b.pattern_id = *n;
                }
            }
        }
        st.groove_pattern_bank = bank;
    });
}

fn make_unique_blocks_source(shared: &SessionShared, source_id: u64) {
    shared.edit(|st| {
        let mut bank = std::mem::take(&mut st.groove_pattern_bank);
        if let Some(seq) = groove_seq_source_mut(st, source_id) {
            for bi in 0..seq.blocks.len() {
                let id = seq.blocks[bi].pattern_id;
                if let Some(new_id) = bank_duplicate(&mut bank, id) {
                    seq.blocks[bi].pattern_id = new_id;
                }
            }
        }
        st.groove_pattern_bank = bank;
    });
}

fn quantize_groove_blocks_to_bar_source(shared: &SessionShared, source_id: u64) {
    let bar = TICKS_PER_BAR as u64;
    shared.edit(|st| {
        if let Some(seq) = groove_seq_source_mut(st, source_id) {
            for b in &mut seq.blocks {
                b.start_tick = (b.start_tick / bar) * bar;
                let len = b.length_ticks_total().max(bar);
                let qlen = ((len + bar - 1) / bar) * bar;
                b.length_ticks = qlen;
                b.repeats = 1;
            }
            seq.blocks.sort_by_key(|b| b.start_tick);
            let mut cursor = 0u64;
            for b in &mut seq.blocks {
                if b.start_tick < cursor {
                    b.start_tick = cursor;
                }
                cursor = b.start_tick.saturating_add(b.length_ticks_total());
            }
        }
    });
}

fn quantize_groove_patterns_steps_source(shared: &SessionShared, source_id: u64) {
    shared.edit(|st| {
        let mut ids: Vec<u64> = groove_seq_source_ref(st, source_id)
            .map(|seq| seq.blocks.iter().map(|b| b.pattern_id).collect())
            .unwrap_or_default();
        ids.sort_unstable();
        ids.dedup();
        for id in ids {
            if let Some(p) = st.groove_pattern_bank.pattern_mut(id) {
                p.bars = p.bars.clamp(1, GROOVE_MAX_BARS);
            }
        }
    });
}
