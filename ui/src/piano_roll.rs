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

use crate::theme::T;
use egui::{pos2, vec2, Align2, Color32, CursorIcon, FontId, Key, Rect, Rounding, Sense, Stroke};
use lanzadera_core::groove::{
    GrooveCell, GrooveNote, GroovePatternBank, PatternSequenceClip, GROOVE_MAX_BARS,
    GROOVE_STEPS_PER_BAR, GROOVE_TICKS_PER_STEP,
};
use lanzadera_core::track::is_groove_track;
use lanzadera_core::{control::ControlCmd, MidiNote, TICKS_PER_BAR};
use lanzadera_engine::shared::SessionShared;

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
    audition_note: Option<(usize, u8)>, // (track, note)
    time_drag: Option<(f32, f32)>,
    time_selection: Option<(u32, u32)>,
    groove_drag: Option<(u64, usize, usize, i32, bool)>, // (pattern_id, pad, step, start_vel, was_on)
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
            audition_note: None,
            time_drag: None,
            time_selection: None,
            groove_drag: None,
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

    pub fn show(&mut self, ctx: &egui::Context, shared: &SessionShared) {
        if !self.open {
            return;
        }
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
        if is_groove && clip.groove_sequence.is_some() {
            self.show_groove(ctx, shared, &clip, t, s);
            return;
        }

        let mut notes = clip.midi_notes.clone();
        let loop_ticks = clip.loop_bars.max(1) as u32 * TICKS_PER_BAR as u32;
        let mut changed = false;
        let mut close = false;

        let wants_text = ctx.wants_keyboard_input();
        let (copy_ev, cut_ev, paste_ev, dup_ev, del_ev, undo_k, redo_k) = ctx.input_mut(|i| {
            let cmd = i.modifiers.command && !i.modifiers.shift && !i.modifiers.alt;
            if !wants_text {
                if !cmd && i.key_pressed(Key::D) {
                    self.mode = RollMode::Draw;
                }
                if !cmd && i.key_pressed(Key::S) {
                    self.mode = RollMode::Select;
                }
                if !cmd && i.key_pressed(Key::C) {
                    self.mode = RollMode::Cut;
                }
                if !cmd && i.key_pressed(Key::K) {
                    self.mode = RollMode::Knife;
                }
                if i.key_pressed(Key::A) && i.modifiers.command {
                    self.sel = (0..notes.len()).collect();
                }
            }
            if i.modifiers.ctrl && i.raw_scroll_delta.y != 0.0 {
                let factor = if i.raw_scroll_delta.y > 0.0 {
                    1.12
                } else {
                    1.0 / 1.12
                };
                self.px_per_tick = (self.px_per_tick * factor).clamp(0.03, 0.9);
            } else if !i.modifiers.ctrl && i.raw_scroll_delta.y != 0.0 {
                let delta = if i.raw_scroll_delta.y > 0.0 {
                    2i32
                } else {
                    -2i32
                };
                let max_k = 127i32 - self.n_rows as i32 + 1;
                self.scroll_key = (self.scroll_key as i32 + delta).clamp(0, max_k.max(0)) as u8;
            }
            let shortcuts = !wants_text;
            let mut copy = shortcuts
                && (i.consume_shortcut(&egui::KeyboardShortcut::new(
                    egui::Modifiers::COMMAND,
                    Key::C,
                )) || (cmd && i.key_pressed(Key::C)));
            let mut cut = shortcuts
                && (i.consume_shortcut(&egui::KeyboardShortcut::new(
                    egui::Modifiers::COMMAND,
                    Key::X,
                )) || (cmd && i.key_pressed(Key::X)));
            let mut paste = shortcuts
                && (i.consume_shortcut(&egui::KeyboardShortcut::new(
                    egui::Modifiers::COMMAND,
                    Key::V,
                )) || (cmd && i.key_pressed(Key::V)));
            let dup = shortcuts
                && (i.consume_shortcut(&egui::KeyboardShortcut::new(
                    egui::Modifiers::COMMAND,
                    Key::D,
                )) || (cmd && i.key_pressed(Key::D)));
            let del = shortcuts && (i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace));
            let undo_k = shortcuts
                && (i.consume_shortcut(&egui::KeyboardShortcut::new(
                    egui::Modifiers::COMMAND,
                    Key::Z,
                )) || (cmd && i.key_pressed(Key::Z)));
            let redo_k = shortcuts
                && (i.consume_shortcut(&egui::KeyboardShortcut::new(
                    egui::Modifiers::COMMAND,
                    Key::Y,
                )) || i.consume_shortcut(&egui::KeyboardShortcut::new(
                    egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
                    Key::Z,
                )));
            if shortcuts {
                for ev in &i.events {
                    match ev {
                        egui::Event::Copy => copy = true,
                        egui::Event::Cut => cut = true,
                        egui::Event::Paste(_) => paste = true,
                        _ => {}
                    }
                }
            }
            (copy, cut, paste, dup, del, undo_k, redo_k)
        });

        // Undo/redo: delegamos al historial de la vista a través del SessionShared.
        // La vista ya consume Ctrl+Z/Y globalmente; aquí no los duplicamos.
        let _ = (undo_k, redo_k);
        if copy_ev {
            self.copy_notes(&notes);
        }
        if cut_ev {
            changed |= self.cut_notes(&mut notes);
        }
        if paste_ev {
            changed |= self.paste_notes(&mut notes, loop_ticks);
        }
        if dup_ev {
            changed |= self.duplicate_notes(&mut notes, loop_ticks);
        }
        if del_ev && !self.sel.is_empty() {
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
                            c.loop_bars = lb;
                        }
                    }
                }
            });
            shared.sync_midi(t, s);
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

        // ── Toolbar ───────────────────────────────────────────────────
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(format!("{} · Groove · mini-arrange", seq.name)).strong().color(T.accent_gold));
            ui.separator();
            ui.label(egui::RichText::new("Clic vacío = añadir paso · clic nota = quitar · patrón compartido (editar afecta a todos los clips)").small().color(T.text_dim));
            ui.separator();
            // Banco de patrones: color + nombre + uso.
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
                make_unique_clip(shared, t, s);
            }
            if ui.small_button("Hacer único (bloques)").on_hover_text("Clona el patrón de cada bloque y re-enlaza").clicked() {
                make_unique_blocks(shared, t, s);
            }
            ui.separator();
            if ui.small_button("Cuantizar compás").on_hover_text("Ajusta inicio/largo de bloques al compás (mantiene la fluidez musical)").clicked() {
                quantize_groove_blocks_to_bar(shared, t, s);
            }
            if ui.small_button("Cuantizar pasos").on_hover_text("Re-escribe el patrón usado alineando sus pasos a la rejilla").clicked() {
                quantize_groove_patterns_steps(shared, t, s);
            }
        });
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
                    p.line_segment([pos2(x, grid_top + BLOCKS_H), pos2(x, grid_top + blocks_h)], Stroke::new(1.0, T.strip_border));
                    p.text(pos2(x + 2.0, grid_top + BLOCKS_H), Align2::LEFT_TOP, format!("{}", bar + 1), FontId::proportional(9.0), T.text_dim);
                }
                for (bi, b) in seq.blocks.iter().enumerate() {
                    let span = b.length_ticks_total().min(u32::MAX as u64) as u32;
                    let x0 = grid_left + b.start_tick as f32 / step_ticks as f32 * STEP_W;
                    let x1 = x0 + span as f32 / step_ticks as f32 * STEP_W;
                    let rect = Rect::from_min_max(pos2(x0, grid_top), pos2(x1.max(x0 + 1.0), grid_top + BLOCKS_H));
                    let name = bank.pattern(b.pattern_id).map(|p| p.name.clone()).unwrap_or_else(|| format!("#{}", b.pattern_id));
                    let color = bank.pattern(b.pattern_id).map(|p| Color32::from_rgb(p.color[0], p.color[1], p.color[2])).unwrap_or(T.accent_gold);
                    let p = ui.painter();
                    p.rect_filled(rect, 3.0, color.gamma_multiply(if b.muted { 0.18 } else { 0.42 }));
                    p.rect_stroke(rect, 3.0, Stroke::new(1.0, color));
                    let label = if b.repeats > 1 { format!("{name} ×{}", b.repeats) } else { name };
                    p.text(rect.left_top() + vec2(3.0, 2.0), Align2::LEFT_TOP, label, FontId::proportional(10.0), T.text_bright);
                    p.text(rect.left_top() + vec2(3.0, 13.0), Align2::LEFT_TOP, format!("bloque {}", bi + 1), FontId::proportional(8.0), T.text_dim);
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
                    let col = if big { T.strip_border } else { T.strip_border };
                    painter.line_segment([pos2(x, top), pos2(x, top + h)], Stroke::new(if bar { 1.2 } else { 0.5 }, col));
                }
                // filas + etiquetas pad
                for pad in 0..PADS {
                    let y = top + pad as f32 * ROW_H;
                    painter.line_segment([pos2(left, y), pos2(left + w, y)], Stroke::new(0.5, T.strip_border));
                    painter.rect_filled(Rect::from_min_size(pos2(grid.left(), y), vec2(KEY_W - 2.0, ROW_H)), 0.0, if pad % 2 == 0 { T.bg } else { T.panel });
                    painter.text(pos2(grid.left() + 4.0, y + ROW_H * 0.5), Align2::LEFT_CENTER, pad_name(pad), FontId::proportional(9.0), T.text_dim);
                }
                painter.line_segment([pos2(left, top + h), pos2(left + w, top + h)], Stroke::new(1.0, T.strip_border));
                // límites de bloque
                for b in &seq.blocks {
                    let x = left + b.start_tick as f32 / step_ticks as f32 * STEP_W;
                    painter.line_segment([pos2(x, top), pos2(x, top + h)], Stroke::new(1.2, T.accent_gold.gamma_multiply(0.5)));
                }
                // notas coloreadas por patrón (ghost = más tenue)
                for n in notes {
                    let pad = n.pad as usize;
                    if pad >= PADS { continue; }
                    let x = left + n.midi.tick_start as f32 / step_ticks as f32 * STEP_W;
                    let rect = Rect::from_min_size(pos2(x + 1.0, top + pad as f32 * ROW_H + 1.0), vec2(STEP_W - 2.0, ROW_H - 2.0));
                    let color = bank.pattern(n.pattern_id).map(|p| Color32::from_rgb(p.color[0], p.color[1], p.color[2])).unwrap_or(T.accent_gold);
                    let v = 0.45 + 0.55 * (n.midi.vel as f32 / 127.0);
                    let is_ghost = n.midi.vel <= 40; // heurística visual (vel baja)
                    let alpha = if is_ghost { 90u8 } else { 255u8 };
                    let col = Color32::from_rgba_unmultiplied((color.r() as f32 * v) as u8, (color.g() as f32 * v) as u8, (color.b() as f32 * v) as u8, alpha);
                    painter.rect_filled(rect, 2.0, col);
                    painter.rect_stroke(rect, 2.0, Stroke::new(0.5, Color32::from_rgba_unmultiplied(0,0,0,70)));
                    if is_ghost {
                        painter.text(rect.center(), Align2::CENTER_CENTER, "g", FontId::proportional(8.0), T.text_dim);
                    }
                }

                // ── Edición (misma lógica que celdas Groove): click ciclo, secundario ghost, arrastre vertical = vel ──
                let resolve_cell = |pos: egui::Pos2| -> Option<(u64, usize, usize, bool, u8)> {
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
                        return Some((n.pattern_id, n.pad as usize, n.step as usize, cur.on(), cur.vel));
                    }
                    // celda vacía -> mapear a bloque/patrón
                    let bi = block_at(seq, tick)?;
                    let b = &seq.blocks[bi];
                    if b.muted { return None; }
                    let pat = bank.pattern(b.pattern_id)?;
                    let pat_len = pat.length_ticks().max(1);
                    let repeat = (tick.saturating_sub(b.start_tick)) / pat_len;
                    let base = b.start_tick + repeat * pat_len;
                    let step = (((tick.saturating_sub(base)) / GROOVE_TICKS_PER_STEP) % pat.steps() as u64) as usize;
                    let cur = pat.cell_at(pad, step);
                    Some((b.pattern_id, pad, step, cur.on(), cur.vel))
                };

                if resp.drag_started_by(egui::PointerButton::Primary) {
                    if let Some((pid, pad, step, on, vel)) = resp.interact_pointer_pos().and_then(|p| resolve_cell(p)) {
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
                    if let Some((pid, pad, step, _on, _vel)) = resp.interact_pointer_pos().and_then(|p| resolve_cell(p)) {
                        cycle_groove_cell(shared, pid, pad, step);
                    }
                }
                if resp.secondary_clicked() {
                    if let Some((pid, pad, step, _on, _vel)) = resp.interact_pointer_pos().and_then(|p| resolve_cell(p)) {
                        toggle_groove_ghost(shared, pid, pad, step);
                    }
                }
                if resp.hovered() {
                    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("hover_hint"), crate::view::HoverHint::simple("Groove piano roll: clic ciclo (golpe/suave/ghost/vacío) · clic derecho ghost · arrastrar vertical velocidad".to_string())));
                }
            });
        });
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
            ui.label(egui::RichText::new(format!("{} · Groove · mini-arrange", seq.name)).strong().color(T.accent_gold));
            ui.separator();
            ui.label(egui::RichText::new("Clic vacío = añadir paso · clic nota = quitar · patrón compartido (editar afecta a todos los clips)").small().color(T.text_dim));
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
                    p.line_segment([pos2(x, grid_top + BLOCKS_H), pos2(x, grid_top + blocks_h)], Stroke::new(1.0, T.strip_border));
                    p.text(pos2(x + 2.0, grid_top + BLOCKS_H), Align2::LEFT_TOP, format!("{}", bar + 1), FontId::proportional(9.0), T.text_dim);
                }
                for (bi, b) in seq.blocks.iter().enumerate() {
                    let span = b.length_ticks_total().min(u32::MAX as u64) as u32;
                    let x0 = grid_left + b.start_tick as f32 / step_ticks as f32 * STEP_W;
                    let x1 = x0 + span as f32 / step_ticks as f32 * STEP_W;
                    let rect = Rect::from_min_max(pos2(x0, grid_top), pos2(x1.max(x0 + 1.0), grid_top + BLOCKS_H));
                    let name = bank.pattern(b.pattern_id).map(|p| p.name.clone()).unwrap_or_else(|| format!("#{}", b.pattern_id));
                    let color = bank.pattern(b.pattern_id).map(|p| Color32::from_rgb(p.color[0], p.color[1], p.color[2])).unwrap_or(T.accent_gold);
                    let p = ui.painter();
                    p.rect_filled(rect, 3.0, color.gamma_multiply(if b.muted { 0.18 } else { 0.42 }));
                    p.rect_stroke(rect, 3.0, Stroke::new(1.0, color));
                    let label = if b.repeats > 1 { format!("{name} ×{}", b.repeats) } else { name };
                    p.text(rect.left_top() + vec2(3.0, 2.0), Align2::LEFT_TOP, label, FontId::proportional(10.0), T.text_bright);
                    p.text(rect.left_top() + vec2(3.0, 13.0), Align2::LEFT_TOP, format!("bloque {}", bi + 1), FontId::proportional(8.0), T.text_dim);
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
                    let col = if big { T.strip_border } else { T.strip_border };
                    painter.line_segment([pos2(x, top), pos2(x, top + h)], Stroke::new(if bar { 1.2 } else { 0.5 }, col));
                }
                for pad in 0..PADS {
                    let y = top + pad as f32 * ROW_H;
                    painter.line_segment([pos2(left, y), pos2(left + w, y)], Stroke::new(0.5, T.strip_border));
                    painter.rect_filled(Rect::from_min_size(pos2(grid.left(), y), vec2(KEY_W - 2.0, ROW_H)), 0.0, if pad % 2 == 0 { T.bg } else { T.panel });
                    painter.text(pos2(grid.left() + 4.0, y + ROW_H * 0.5), Align2::LEFT_CENTER, pad_name(pad), FontId::proportional(9.0), T.text_dim);
                }
                painter.line_segment([pos2(left, top + h), pos2(left + w, top + h)], Stroke::new(1.0, T.strip_border));
                for b in &seq.blocks {
                    let x = left + b.start_tick as f32 / step_ticks as f32 * STEP_W;
                    painter.line_segment([pos2(x, top), pos2(x, top + h)], Stroke::new(1.2, T.accent_gold.gamma_multiply(0.5)));
                }
                for n in &notes {
                    let pad = n.pad as usize;
                    if pad >= PADS { continue; }
                    let x = left + n.midi.tick_start as f32 / step_ticks as f32 * STEP_W;
                    let rect = Rect::from_min_size(pos2(x + 1.0, top + pad as f32 * ROW_H + 1.0), vec2(STEP_W - 2.0, ROW_H - 2.0));
                    let color = bank.pattern(n.pattern_id).map(|p| Color32::from_rgb(p.color[0], p.color[1], p.color[2])).unwrap_or(T.accent_gold);
                    let v = 0.45 + 0.55 * (n.midi.vel as f32 / 127.0);
                    let is_ghost = n.midi.vel <= 40;
                    let alpha = if is_ghost { 90u8 } else { 255u8 };
                    let col = Color32::from_rgba_unmultiplied((color.r() as f32 * v) as u8, (color.g() as f32 * v) as u8, (color.b() as f32 * v) as u8, alpha);
                    painter.rect_filled(rect, 2.0, col);
                    painter.rect_stroke(rect, 2.0, Stroke::new(0.5, Color32::from_rgba_unmultiplied(0,0,0,70)));
                    if is_ghost { painter.text(rect.center(), Align2::CENTER_CENTER, "g", FontId::proportional(8.0), T.text_dim); }
                }

                let resolve_cell = |pos: egui::Pos2| -> Option<(u64, usize, usize, bool, u8)> {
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
                        return Some((n.pattern_id, n.pad as usize, n.step as usize, cur.on(), cur.vel));
                    }
                    let bi = block_at(&seq, tick)?;
                    let b = &seq.blocks[bi];
                    if b.muted { return None; }
                    let pat = bank.pattern(b.pattern_id)?;
                    let pat_len = pat.length_ticks().max(1);
                    let repeat = (tick.saturating_sub(b.start_tick)) / pat_len;
                    let base = b.start_tick + repeat * pat_len;
                    let step = (((tick.saturating_sub(base)) / GROOVE_TICKS_PER_STEP) % pat.steps() as u64) as usize;
                    let cur = pat.cell_at(pad, step);
                    Some((b.pattern_id, pad, step, cur.on(), cur.vel))
                };

                let drag_id = egui::Id::new(("groove_src_drag", source_id));
                if resp.drag_started_by(egui::PointerButton::Primary) {
                    if let Some((pid, pad, step, on, vel)) = resp.interact_pointer_pos().and_then(|p| resolve_cell(p)) {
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
                    if let Some((pid, pad, step, _on, _vel)) = resp.interact_pointer_pos().and_then(|p| resolve_cell(p)) {
                        cycle_groove_cell(shared, pid, pad, step);
                    }
                }
                if resp.secondary_clicked() {
                    if let Some((pid, pad, step, _on, _vel)) = resp.interact_pointer_pos().and_then(|p| resolve_cell(p)) {
                        toggle_groove_ghost(shared, pid, pad, step);
                    }
                }
                if resp.hovered() {
                    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("hover_hint"), crate::view::HoverHint::simple("Groove piano roll: clic ciclo (golpe/suave/ghost/vacío) · clic derecho ghost · arrastrar vertical velocidad".to_string())));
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
        // Panel Info/Ayuda estilo Lynx (consistente con editor de muestra)
        let hint = ui
            .ctx()
            .data(|d| d.get_temp::<crate::view::HoverHint>(egui::Id::new("hover_hint")))
            .unwrap_or_else(|| {
                crate::view::HoverHint::simple(
                    "Piano roll: edita notas. Pasa el mouse por un control para ver ayuda."
                        .to_string(),
                )
            });
        egui::Frame::none()
            .fill(egui::Color32::from_rgb(30, 32, 38))
            .stroke(egui::Stroke::new(1.0, egui::Color32::from_rgb(58, 62, 72)))
            .inner_margin(egui::Margin::symmetric(8.0, 4.0))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        egui::RichText::new("INFO / AYUDA")
                            .size(9.5)
                            .strong()
                            .color(egui::Color32::from_rgb(170, 190, 220)),
                    );
                    ui.separator();
                    ui.label(
                        egui::RichText::new(&hint.text)
                            .size(9.5)
                            .color(if hint.active {
                                egui::Color32::from_rgb(235, 210, 140)
                            } else {
                                egui::Color32::from_rgb(190, 195, 205)
                            }),
                    );
                    if let Some(v) = &hint.value {
                        ui.label(
                            egui::RichText::new(format!("· {v}"))
                                .size(9.5)
                                .color(egui::Color32::from_rgb(140, 210, 255)),
                        );
                    }
                });
            });
        ui.add_space(2.0);

        if self.follow_head && shared.rt.active_scene(t) == Some(s as u8) {
            let head_px = shared.rt.playhead(t) as f32 * self.px_per_tick;
            self.h_scroll_offset = (head_px - 120.0).max(0.0);
        }

        let w_notes = (loop_ticks as f32 * self.px_per_tick).max(300.0);
        let h_keys = self.n_rows as f32 * self.row_h;
        let h_vel = 56.0;
        let ruler_h = 18.0;

        ui.horizontal(|ui| {
            let (krect, _) =
                ui.allocate_exact_size(vec2(KEY_W, h_keys + h_vel + ruler_h + 8.0), Sense::hover());
            let krect_keys = krect
                .with_min_y(krect.top() + ruler_h)
                .with_max_y(krect.top() + ruler_h + h_keys);
            let kresp = ui.interact(
                krect_keys,
                egui::Id::new(("roll_kbd", t, s)),
                Sense::click(),
            );
            self.paint_keyboard(ui, krect_keys, notes);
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
            egui::ScrollArea::horizontal()
                .id_source(scroll_id)
                .scroll_offset([self.h_scroll_offset, 0.0].into())
                .show(ui, |ui| {
                    ui.vertical(|ui| {
                        let (rrect, rresp) =
                            ui.allocate_exact_size(vec2(w_notes, ruler_h), Sense::click_and_drag());
                        self.paint_ruler(ui, rrect, loop_ticks);
                        self.interact_ruler(&rresp, rrect, notes, loop_ticks);

                        egui::ScrollArea::vertical()
                            .id_source(egui::Id::new(("roll_vscroll", t, s)))
                            .max_height(h_keys)
                            .show(ui, |ui| {
                                let h_full = 128.0 * self.row_h;
                                let (rect, resp) = ui.allocate_exact_size(
                                    vec2(w_notes, h_full),
                                    Sense::click_and_drag(),
                                );
                                self.paint_notes(ui, rect, notes, loop_ticks, t, s, shared);
                                *changed |=
                                    self.interact_notes(&resp, rect, notes, loop_ticks, shared);
                                self.paint_band_rect(ui, rect);
                            });
                        let (vrect, vresp) =
                            ui.allocate_exact_size(vec2(w_notes, h_vel), Sense::click_and_drag());
                        self.paint_velocity(ui, vrect, notes, t, shared);
                        *changed |= self.interact_velocity(&vresp, vrect, notes);

                        // Automatización mínima del clip (Lote 2)
                        self.show_clip_automation(ui, shared, t, s, w_notes, loop_ticks);
                    });
                });
        });
    }

    fn show_clip_automation(
        &mut self,
        ui: &mut egui::Ui,
        shared: &SessionShared,
        t: usize,
        s: usize,
        w_notes: f32,
        loop_ticks: u32,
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
                    .color(T.accent_gold),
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
                        .color(T.text_dim),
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
            let (rect, resp) = ui.allocate_exact_size(vec2(w_notes, lane_h), Sense::click());
            let p = ui.painter_at(rect);
            p.rect_filled(rect, 2.0, T.panel);
            p.rect_stroke(rect, 2.0, Stroke::new(1.0, T.strip_border));
            // grid
            let bar = TICKS_PER_BAR as f32;
            let mut x = 0.0f32;
            while x <= loop_ticks as f32 {
                let px = rect.left() + x * self.px_per_tick;
                p.line_segment(
                    [pos2(px, rect.top()), pos2(px, rect.bottom())],
                    Stroke::new(1.0, T.strip_border.gamma_multiply(0.5)),
                );
                x += bar;
            }
            // line
            let mut pts = lane.points.clone();
            pts.sort_by_key(|pt| pt.tick);
            if pts.len() >= 2 {
                for w in pts.windows(2) {
                    let a = &w[0];
                    let b = &w[1];
                    let x0 = rect.left() + a.tick as f32 * self.px_per_tick;
                    let x1 = rect.left() + b.tick as f32 * self.px_per_tick;
                    let y0 = rect.bottom() - a.value.clamp(0.0, 1.0) * rect.height();
                    let y1 = rect.bottom() - b.value.clamp(0.0, 1.0) * rect.height();
                    p.line_segment(
                        [pos2(x0, y0), pos2(x1, y1)],
                        Stroke::new(1.5, T.accent_gold),
                    );
                }
            }
            for pt in &pts {
                let x = rect.left() + pt.tick as f32 * self.px_per_tick;
                let y = rect.bottom() - pt.value.clamp(0.0, 1.0) * rect.height();
                p.circle_filled(pos2(x, y), 3.0, T.accent_gold);
            }
            // click add point
            if resp.clicked() {
                if let Some(pos) = resp.interact_pointer_pos() {
                    let tick = (((pos.x - rect.left()) / self.px_per_tick).max(0.0) as u32)
                        .min(loop_ticks);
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
                    let tick = (((pos.x - rect.left()) / self.px_per_tick).max(0.0) as u32)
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
        // Barra estilo DAW: título · modos · grid · herramientas · zoom · info
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(
                    format!("{} · P{} · S{}", clip.name, t+1, s+1))
                    .strong().color(T.accent_gold));
                ui.separator();
                let b = ui.small_button("Copiar").on_hover_text("Copiar notas (Ctrl+C)"); if b.hovered() { ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("hover_hint"), crate::view::HoverHint::simple("Copiar notas seleccionadas (Ctrl+C)".to_string()))); } if b.clicked() { *toolbar_action = Some(PianoToolbarAction::Copy); }
                let b = ui.small_button("Pegar").on_hover_text("Pegar notas (Ctrl+V)"); if b.hovered() { ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("hover_hint"), crate::view::HoverHint::simple("Pegar notas (Ctrl+V)".to_string()))); } if b.clicked() { *toolbar_action = Some(PianoToolbarAction::Paste); }
                let b = ui.small_button("Duplicar").on_hover_text("Duplicar selección (Ctrl+D)"); if b.hovered() { ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("hover_hint"), crate::view::HoverHint::simple("Duplicar selección (Ctrl+D)".to_string()))); } if b.clicked() { *toolbar_action = Some(PianoToolbarAction::Duplicate); }
                let b = ui.small_button("Cortar").on_hover_text("Cortar notas (Ctrl+X)"); if b.hovered() { ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("hover_hint"), crate::view::HoverHint::simple("Cortar notas (Ctrl+X)".to_string()))); } if b.clicked() { *toolbar_action = Some(PianoToolbarAction::Cut); }
                ui.separator();
                for (m, lbl, tip) in [(RollMode::Draw, "✏ D", "Dibujar notas (D)"),
                                       (RollMode::Select, "⬚ S", "Seleccionar notas (S)"),
                                       (RollMode::Cut, "✂ C", "Cortar notas (C)"),
                                       (RollMode::Knife, "🔪 K", "Cuchillo/Dividir notas (K)")] {
                    let active = self.mode == m;
                    let r = ui.add(egui::Button::new(egui::RichText::new(lbl).size(11.0)).small()
                        .fill(if active { T.accent.gamma_multiply(0.45) } else { T.panel_raised }))
                        .on_hover_text(tip);
                    if r.hovered() { ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("hover_hint"), crate::view::HoverHint::simple(tip.to_string()))); }
                    if r.clicked() { self.mode = m; }
                }
                ui.separator();
                ui.label(egui::RichText::new("Grid").size(10.0).color(T.text_dim));
                let qname = QUANTS.iter().find(|(q,_)| *q == self.quant).map(|(_, n)| *n).unwrap_or("1/16");
                egui::ComboBox::from_id_source("roll_quant").selected_text(qname).width(56.0)
                    .show_ui(ui, |ui| { for (q, n) in QUANTS { ui.selectable_value(&mut self.quant, q, n); } });
                ui.add(egui::DragValue::new(&mut self.quant_amount).range(0.0..=1.0).speed(0.01).prefix("Q start ")).on_hover_text("Cantidad de cuantización (inicio)");
                ui.add(egui::DragValue::new(&mut self.quant_end_amount).range(0.0..=1.0).speed(0.01).prefix("Q end ")).on_hover_text("Cantidad de cuantización (final)");
                let qbtn = ui.small_button("Cuantizar").on_hover_text("Cuantizar notas al grid seleccionado");
                if qbtn.hovered() { ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("hover_hint"), crate::view::HoverHint::simple("Cuantizar notas al grid (inicio/final)".to_string()))); }
                if qbtn.clicked() {
                    let q = self.quant.max(1) as f32;
                    let amt_s = self.quant_amount.clamp(0.0, 1.0);
                    let amt_e = self.quant_end_amount.clamp(0.0, 1.0);
                    let targets: Vec<usize> = if self.sel.is_empty() { (0..notes.len()).collect() } else { self.sel.clone() };
                    for i in targets {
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
                if ui.small_button("Vel 100").clicked() {
                    let targets: Vec<usize> = if self.sel.is_empty() { (0..notes.len()).collect() } else { self.sel.clone() };
                    for i in targets { if let Some(n) = notes.get_mut(i) { n.vel = 100; } }
                    *changed = true;
                }
                ui.add(egui::DragValue::new(&mut self.humanize_amt).range(0.0..=1.0).speed(0.01).prefix("Hum T")).on_hover_text("Humanize timing amount");
                ui.add(egui::DragValue::new(&mut self.humanize_vel).range(0.0..=1.0).speed(0.01).prefix("Hum V")).on_hover_text("Humanize velocity amount");
                if ui.small_button("Humanize").clicked() {
                    let q = self.quant.max(4) as f32 * self.humanize_amt.clamp(0.0, 1.0);
                    let vamt = (self.humanize_vel.clamp(0.0, 1.0) * 24.0) as i32;
                    let targets: Vec<usize> = if self.sel.is_empty() { (0..notes.len()).collect() } else { self.sel.clone() };
                    for i in targets {
                        if let Some(n) = notes.get_mut(i) {
                            let seed_t = (n.tick_start.wrapping_mul(1103515245).wrapping_add(12345)) as i32;
                            let range = (q as i32).max(1);
                            let dt = (seed_t % (range * 2 + 1)) - range;
                            n.tick_start = n.tick_start.saturating_add_signed(dt).max(0);
                            if vamt > 0 {
                                let seed_v = (n.tick_start ^ (n.note as u32).wrapping_mul(2654435761)) as i32;
                                let dv = (seed_v % (vamt * 2 + 1)) - vamt;
                                n.vel = (n.vel as i32 + dv).clamp(1, 127) as u8;
                            }
                        }
                    }
                    *changed = true;
                }
            });
            ui.add_space(2.0);
            ui.horizontal_wrapped(|ui| {
                let mode_txt = match self.mode { RollMode::Draw => "Draw: click crea, arrastra mueve/redimensiona", RollMode::Select => "Select: banda/rango selecciona, arrastra mueve", RollMode::Cut => "Cut: click borra nota", RollMode::Knife => "Knife: click divide nota en grid" };
                ui.label(egui::RichText::new(mode_txt).size(9.0).color(T.text_dim));
                ui.label(egui::RichText::new("Ruler: doble click limpia · lane: doble click borra expresión · click der. nota: mute").size(9.0).color(T.text_dim));
                ui.separator();
                ui.label(egui::RichText::new("Zoom").size(10.0).color(T.text_dim));
                ui.add(egui::Slider::new(&mut self.px_per_tick, 0.03..=0.9).show_value(false));
                ui.toggle_value(&mut self.follow_head, "👁").on_hover_text("Seguir playhead");
                ui.checkbox(&mut self.audition, "Audition").on_hover_text("Audition: reproduce nota al clicar/arrastrar (LiveNoteOn/Off).");
                egui::ComboBox::from_id_source("note_color_mode").selected_text(match self.note_color { NoteColorMode::Clip=>"Color: Clip", NoteColorMode::Velocity=>"Color: Vel", NoteColorMode::Channel=>"Color: Ch", NoteColorMode::PitchClass=>"Color: Pitch" })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.note_color, NoteColorMode::Clip, "Clip");
                        ui.selectable_value(&mut self.note_color, NoteColorMode::Velocity, "Velocity");
                        ui.selectable_value(&mut self.note_color, NoteColorMode::Channel, "Channel");
                        ui.selectable_value(&mut self.note_color, NoteColorMode::PitchClass, "Pitch class");
                    });
                egui::ComboBox::from_id_source("note_lane").selected_text(match self.note_lane {
                        NoteLane::Velocity=>"Lane: Vel", NoteLane::Release=>"Lane: Release", NoteLane::Gain=>"Lane: Gain",
                        NoteLane::Pan=>"Lane: Pan", NoteLane::Pitch=>"Lane: Pitch", NoteLane::Timbre=>"Lane: Timbre", NoteLane::Pressure=>"Lane: Pressure",
                    }).show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.note_lane, NoteLane::Velocity, "Velocity");
                        ui.selectable_value(&mut self.note_lane, NoteLane::Release, "Release Velocity");
                        ui.selectable_value(&mut self.note_lane, NoteLane::Gain, "Gain");
                        ui.selectable_value(&mut self.note_lane, NoteLane::Pan, "Pan");
                        ui.selectable_value(&mut self.note_lane, NoteLane::Pitch, "Pitch (cents)");
                        ui.selectable_value(&mut self.note_lane, NoteLane::Timbre, "Timbre");
                        ui.selectable_value(&mut self.note_lane, NoteLane::Pressure, "Pressure");
                    });
                ui.separator();
                ui.add(egui::DragValue::new(&mut self.quick_chance).range(0.0..=1.0).speed(0.01).prefix("Chance ")).on_hover_text("Chance para notas seleccionadas");
                ui.add(egui::DragValue::new(&mut self.quick_occurrence).range(0..=4).prefix("Occ ")).on_hover_text("0=siempre, 1-4=ciclo de 4");
                ui.add(egui::DragValue::new(&mut self.quick_channel).range(0..=15).prefix("Ch "));
                if ui.small_button("Aplicar").clicked() {
                    let targets: Vec<usize> = if self.sel.is_empty() { (0..notes.len()).collect() } else { self.sel.clone() };
                    for i in targets { if let Some(n) = notes.get_mut(i) { n.probability = self.quick_chance; n.occurrence = self.quick_occurrence; n.channel = self.quick_channel; } }
                    *changed = true;
                }
                if ui.small_button("Mute").clicked() {
                    let targets: Vec<usize> = if self.sel.is_empty() { (0..notes.len()).collect() } else { self.sel.clone() };
                    for i in targets { if let Some(n) = notes.get_mut(i) { n.muted = !n.muted; } }
                    *changed = true;
                }
                if ui.small_button("Loop Sel").clicked() {
                    if let Some((min_t, max_t)) = sel_time_bounds(notes, &self.sel) {
                        let len = (max_t - min_t).max(self.quant.max(1));
                        let q = self.quant.max(1);
                        let min_t_q = (min_t / q) * q;
                        let mut kept: Vec<MidiNote> = notes.iter().cloned().filter(|n| {
                            let end = n.tick_start.saturating_add(n.tick_dur.max(1));
                            end > min_t && n.tick_start < max_t
                        }).collect();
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
                ui.separator();
                ui.label(egui::RichText::new(format!("{} notas · {} comp", notes.len(), clip.loop_bars)).size(10.0).color(T.text_dim));
                if ui.button("✖").on_hover_text("Cerrar").clicked() { *close = true; }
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
    ) {
        let p = ui.painter_at(rect);
        let px = self.px_per_tick;
        p.rect_filled(rect, Rounding::ZERO, T.bg);
        let top = self.top_key();
        let bottom = self.scroll_key as i32;
        for key in (bottom..=top).rev() {
            let key = key as u8;
            let y = self.row_y_full(rect, key);
            if y + self.row_h < rect.top() || y > rect.bottom() {
                continue;
            }
            let col = if is_black(key) {
                T.surface_0
            } else if key % 12 == 0 {
                T.surface_2
            } else {
                T.surface_1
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
            let x = rect.left() + tick as f32 * px;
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
        let x_end = rect.left() + loop_ticks as f32 * px;
        p.line_segment(
            [pos2(x_end, rect.top()), pos2(x_end, rect.bottom())],
            Stroke::new(1.5, T.accent.gamma_multiply(0.45)),
        );

        let track_col = shared
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .tracks
            .get(t)
            .map(|tr| Color32::from_rgb(tr.color[0], tr.color[1], tr.color[2]))
            .unwrap_or(T.accent);
        for (i, n) in notes.iter().enumerate() {
            let y = self.row_y_full(rect, n.note);
            if y + self.row_h < rect.top() || y > rect.bottom() {
                continue;
            }
            let x = rect.left() + n.tick_start as f32 * px;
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
                        T.accent,
                        T.accent_hot,
                        T.accent_gold,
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
                        T.accent_gold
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
                    T.text_dim,
                );
            }
            if n.occurrence > 0 {
                p.text(
                    r.left_bottom() + vec2(2.0, -1.0),
                    Align2::LEFT_BOTTOM,
                    format!("O{}", n.occurrence),
                    FontId::proportional(8.0),
                    T.accent_hot,
                );
            }
            if self.px_per_tick >= LABEL_ZOOM_THRESHOLD && w > 18.0 {
                let lum = (col.r() as u16 + col.g() as u16 + col.b() as u16) / 3;
                let txt_col = if lum > 140 {
                    T.surface_0
                } else {
                    T.text_primary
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
            let x = rect.left() + shared.rt.playhead(t) as f32 * px;
            p.line_segment(
                [pos2(x, rect.top()), pos2(x, rect.bottom())],
                Stroke::new(2.0, T.accent_hot),
            );
            let tri = vec![
                pos2(x - 5.0, rect.top()),
                pos2(x + 5.0, rect.top()),
                pos2(x, rect.top() + 8.0),
            ];
            p.add(egui::Shape::convex_polygon(tri, T.accent_hot, Stroke::NONE));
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
                    Color32::from_rgba_unmultiplied(T.accent.r(), T.accent.g(), T.accent.b(), 24),
                );
                p.rect_stroke(
                    r,
                    Rounding::same(2.0),
                    Stroke::new(1.0, T.accent.gamma_multiply(0.8)),
                );
            }
        }
    }

    fn paint_ruler(&self, ui: &egui::Ui, rect: Rect, loop_ticks: u32) {
        let p = ui.painter_at(rect);
        p.rect_filled(rect, Rounding::ZERO, T.surface_1);
        let px = self.px_per_tick;
        let bar_ticks = TICKS_PER_BAR as u32;
        if let Some((a, b)) = self.time_selection {
            let x0 = rect.left() + a.min(b) as f32 * px;
            let x1 = rect.left() + a.max(b) as f32 * px;
            let sr = Rect::from_min_max(pos2(x0, rect.top()), pos2(x1, rect.bottom()));
            p.rect_filled(sr, Rounding::ZERO, T.accent.gamma_multiply(0.18));
            p.rect_stroke(
                sr,
                Rounding::ZERO,
                Stroke::new(1.0, T.accent.gamma_multiply(0.55)),
            );
        }
        let mut t = 0u32;
        while t <= loop_ticks {
            let x = rect.left() + t as f32 * px;
            let strong = t % bar_ticks == 0;
            p.line_segment(
                [
                    pos2(x, rect.bottom() - if strong { 10.0 } else { 6.0 }),
                    pos2(x, rect.bottom()),
                ],
                Stroke::new(1.0, if strong { T.text_dim } else { T.border_strong }),
            );
            if strong {
                let bar = t / bar_ticks + 1;
                p.text(
                    pos2(x + 3.0, rect.top() + 2.0),
                    Align2::LEFT_TOP,
                    format!("{}", bar),
                    FontId::proportional(9.0),
                    T.text_dim,
                );
            }
            t += self.quant.max(1);
        }
        p.line_segment(
            [
                pos2(rect.left(), rect.bottom() - 1.0),
                pos2(rect.right(), rect.bottom() - 1.0),
            ],
            Stroke::new(1.0, T.strip_border),
        );
    }

    fn interact_ruler(
        &mut self,
        resp: &egui::Response,
        rect: Rect,
        notes: &mut [MidiNote],
        loop_ticks: u32,
    ) {
        if !resp.clicked() && !resp.dragged() && !resp.double_clicked() {
            return;
        }
        let Some(pos) = resp.interact_pointer_pos() else {
            return;
        };
        if resp.double_clicked() {
            self.time_selection = None;
            return;
        }
        let px = self.px_per_tick.max(0.0001);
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
    }

    fn interact_notes(
        &mut self,
        resp: &egui::Response,
        rect: Rect,
        notes: &mut Vec<MidiNote>,
        loop_ticks: u32,
        shared: &SessionShared,
    ) -> bool {
        let mut changed = false;
        let Some(pos) = resp.interact_pointer_pos() else {
            if resp.drag_stopped() {
                self.drag = None;
                self.band = None;
            }
            return false;
        };
        let px = self.px_per_tick;
        let q = self.quant.max(1);
        let tk = ((pos.x - rect.left()) / px).max(0.0);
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
                            tick_dur: q,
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
                b.cur = pos;
                let band_rect = Rect::from_two_pos(b.start, b.cur);
                self.sel.clear();
                for (i, n) in notes.iter().enumerate() {
                    let ny = self.row_y_full(rect, n.note);
                    let nx = rect.left() + n.tick_start as f32 * px;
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
                let dt_ticks = ((pos.x - sx) / px / q as f32).round() as i32 * q as i32;
                let dt_semis = ((d.start_y - pos.y) / self.row_h).round() as i32;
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
        p.rect_filled(rect, Rounding::ZERO, T.surface_1);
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
                    T.accent.gamma_multiply(0.7)
                } else if has_note {
                    T.surface_2
                } else {
                    T.surface_0
                };
                p.rect_filled(r, Rounding::same(2.0), bg);
                p.rect_stroke(r, Rounding::same(2.0), Stroke::new(1.0, T.border));
            } else {
                let bg = if selected_pitch {
                    T.accent.gamma_multiply(0.45)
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
                        T.border,
                    );
                }
            }
        }
        p.line_segment(
            [
                pos2(rect.right() - 1.0, rect.top()),
                pos2(rect.right() - 1.0, rect.bottom()),
            ],
            Stroke::new(1.0, T.border),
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
    ) {
        let p = ui.painter_at(rect);
        p.rect_filled(rect, Rounding::ZERO, T.surface_0);
        p.line_segment(
            [
                pos2(rect.left(), rect.top()),
                pos2(rect.right(), rect.top()),
            ],
            Stroke::new(1.0, T.border),
        );
        let px = self.px_per_tick;
        let track_col = shared
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .tracks
            .get(t)
            .map(|tr| Color32::from_rgb(tr.color[0], tr.color[1], tr.color[2]))
            .unwrap_or(T.accent);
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
                Stroke::new(1.0, T.border_strong),
            );
        }
        for (i, n) in notes.iter().enumerate() {
            let x = rect.left() + n.tick_start as f32 * px;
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
            T.text_dim,
        );
    }

    fn interact_velocity(
        &mut self,
        resp: &egui::Response,
        rect: Rect,
        notes: &mut Vec<MidiNote>,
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

    fn copy_notes(&mut self, notes: &[MidiNote]) {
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

    fn cut_notes(&mut self, notes: &mut Vec<MidiNote>) -> bool {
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

    fn paste_notes(&mut self, notes: &mut Vec<MidiNote>, loop_ticks: u32) -> bool {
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

    fn duplicate_notes(&mut self, notes: &mut Vec<MidiNote>, loop_ticks: u32) -> bool {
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
        let mut remap: Vec<(u64, u64)> = Vec::new();
        for id in ids {
            if let Some(new_id) = bank_duplicate(&mut bank, id) {
                remap.push((id, new_id));
            }
        }
        if let Some(seq) = st
            .tracks
            .get_mut(t)
            .and_then(|tr| tr.clips.get_mut(s))
            .and_then(|c| c.as_mut())
            .and_then(|c| c.groove_sequence.as_mut())
        {
            for b in &mut seq.blocks {
                if let Some((_, n)) = remap.iter().find(|(o, _)| *o == b.pattern_id) {
                    b.pattern_id = *n;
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
