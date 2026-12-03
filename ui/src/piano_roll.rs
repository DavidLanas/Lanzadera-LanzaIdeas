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

use egui::{pos2, vec2, Align2, Color32, CursorIcon, FontId, Key, Rect, Rounding, Sense, Stroke};
use lanzadera_core::{control::ControlCmd, MidiNote, TICKS_PER_BAR};
use lanzadera_engine::shared::SessionShared;
use crate::theme::T;

const QUANTS: [(u32, &str); 8] = [
    (30, "1/64"), (60, "1/32"), (120, "1/16"), (240, "1/8"),
    (480, "1/4"), (960, "1/2"), (1920, "1/1"), (3840, "2/1"),
];
const KEY_NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
const KEY_W: f32 = 48.0;
const VISIBLE_ROWS: u8 = 24;
const LABEL_ZOOM_THRESHOLD: f32 = 0.18;

fn is_black(k: u8) -> bool { matches!(k % 12, 1|3|6|8|10) }
fn key_name(k: u8) -> String { format!("{}{}", KEY_NAMES[(k%12) as usize], (k as i32/12)-1) }
fn sel_time_bounds(notes: &[MidiNote], sel: &[usize]) -> Option<(u32, u32)> {
    let it = sel.iter().filter_map(|&i| notes.get(i));
    let mut min_t = u32::MAX; let mut max_t = 0u32; let mut any = false;
    for n in it { min_t = min_t.min(n.tick_start); max_t = max_t.max(n.tick_start.saturating_add(n.tick_dur.max(1))); any = true; }
    if any { Some((min_t, max_t)) } else { None }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RollMode { Draw, Select, Cut, Knife }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NoteColorMode { Clip, Velocity, Channel, PitchClass }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NoteLane { Velocity, Release, Gain, Pan, Pitch, Timbre, Pressure }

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
struct MoveDrag { resize: bool, start_x: f32, start_y: f32,
    orig: Vec<(usize, u32, u32, u8)> }
#[derive(Clone)]
struct BandDrag { start: egui::Pos2, cur: egui::Pos2 }

#[derive(Clone, Copy)]
enum PianoToolbarAction { Copy, Cut, Paste, Duplicate }

pub struct PianoRoll {
    pub open: bool, pub target: Option<(usize, usize)>,
    pub mode: RollMode, pub px_per_tick: f32, pub row_h: f32,
    pub scroll_key: u8, pub n_rows: u8, pub quant: u32,
    pub sel: Vec<usize>, pub follow_head: bool,
    drag: Option<MoveDrag>, band: Option<BandDrag>, h_scroll_offset: f32,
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
}

impl Default for PianoRoll {
    fn default() -> Self {
        PianoRoll { open: false, target: None, mode: RollMode::Draw,
            px_per_tick: 0.12, row_h: 14.0, scroll_key: 36, n_rows: VISIBLE_ROWS,
            quant: 120, sel: Vec::new(), follow_head: false,
            drag: None, band: None, h_scroll_offset: 0.0,
            focus_notes_on_open: false, note_clipboard: Vec::new(),
            window_pos: None, window_size: None, audition: false, note_color: NoteColorMode::Clip, note_lane: NoteLane::Velocity,
            quant_amount: 1.0, quant_end_amount: 0.0, humanize_amt: 0.25, humanize_vel: 0.0, quick_chance: 1.0, quick_occurrence: 0, quick_channel: 0, pending_loop_bars: None,
            audition_note: None, time_drag: None, time_selection: None }
    }
}

impl PianoRoll {
    pub fn open_for(&mut self, t: usize, s: usize) {
        self.open = true; self.target = Some((t, s));
        self.sel.clear(); self.drag = None; self.band = None;
        self.focus_notes_on_open = true;
    }

    pub fn selected_note_indices(&self) -> &[usize] { &self.sel }
    pub fn clear_selection(&mut self) { self.sel.clear(); }
    pub fn select_note(&mut self, idx: usize) { self.sel = vec![idx]; }

    pub fn show(&mut self, ctx: &egui::Context, shared: &SessionShared) {
        if !self.open { return; }
        let Some((t, s)) = self.target else { return };
        let clip = shared.state.lock().unwrap().tracks.get(t)
            .and_then(|tr| tr.clips.get(s)).cloned().flatten();
        let Some(clip) = clip else { self.open = false; return };

        let mut notes = clip.midi_notes.clone();
        let loop_ticks = clip.loop_bars.max(1) as u32 * TICKS_PER_BAR as u32;
        let mut changed = false;
        let mut close = false;

        let wants_text = ctx.wants_keyboard_input();
        let (copy_ev, cut_ev, paste_ev, dup_ev, del_ev, undo_k, redo_k) = ctx.input_mut(|i| {
            let cmd = i.modifiers.command && !i.modifiers.shift && !i.modifiers.alt;
            if !wants_text {
                if !cmd && i.key_pressed(Key::D) { self.mode = RollMode::Draw; }
                if !cmd && i.key_pressed(Key::S) { self.mode = RollMode::Select; }
                if !cmd && i.key_pressed(Key::C) { self.mode = RollMode::Cut; }
                if !cmd && i.key_pressed(Key::K) { self.mode = RollMode::Knife; }
                if i.key_pressed(Key::A) && i.modifiers.command {
                    self.sel = (0..notes.len()).collect();
                }
            }
            if i.modifiers.ctrl && i.raw_scroll_delta.y != 0.0 {
                let factor = if i.raw_scroll_delta.y > 0.0 { 1.12 } else { 1.0 / 1.12 };
                self.px_per_tick = (self.px_per_tick * factor).clamp(0.03, 0.9);
            } else if !i.modifiers.ctrl && i.raw_scroll_delta.y != 0.0 {
                let delta = if i.raw_scroll_delta.y > 0.0 { 2i32 } else { -2i32 };
                let max_k = 127i32 - self.n_rows as i32 + 1;
                self.scroll_key = (self.scroll_key as i32 + delta).clamp(0, max_k.max(0)) as u8;
            }
            let shortcuts = !wants_text;
            let mut copy = shortcuts && (i.consume_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, Key::C)) || (cmd && i.key_pressed(Key::C)));
            let mut cut = shortcuts && (i.consume_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, Key::X)) || (cmd && i.key_pressed(Key::X)));
            let mut paste = shortcuts && (i.consume_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, Key::V)) || (cmd && i.key_pressed(Key::V)));
            let dup = shortcuts && (i.consume_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, Key::D)) || (cmd && i.key_pressed(Key::D)));
            let del = shortcuts && (i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace));
            let undo_k = shortcuts && (i.consume_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, Key::Z)) || (cmd && i.key_pressed(Key::Z)));
            let redo_k = shortcuts && (i.consume_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, Key::Y))
                || i.consume_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, Key::Z)));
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
        if copy_ev { self.copy_notes(&notes); }
        if cut_ev { changed |= self.cut_notes(&mut notes); }
        if paste_ev { changed |= self.paste_notes(&mut notes, loop_ticks); }
        if dup_ev { changed |= self.duplicate_notes(&mut notes, loop_ticks); }
        if del_ev && !self.sel.is_empty() {
            let mut idx = self.sel.clone(); idx.sort_unstable(); idx.reverse();
            for i in idx { if i < notes.len() { notes.remove(i); } }
            self.sel.clear(); changed = true;
        }

        let mut open = self.open;
        let mut win = egui::Window::new("Piano Roll")
            .open(&mut open)
            .resizable(true)
            .collapsible(false)
            .default_size(self.window_size.unwrap_or(egui::vec2(980.0, 360.0)))
            .min_size(egui::vec2(520.0, 220.0));
        if let Some(pos) = self.window_pos { win = win.default_pos(pos); }
        let resp = win.show(ctx, |ui| {
            self.show_body(ui, &clip, &mut notes, t, s, shared, loop_ticks, &mut changed, &mut close);
        });
        if let Some(r) = &resp {
            self.window_pos = Some(r.response.rect.left_top());
            self.window_size = Some(r.response.rect.size());
        }
        self.open = open;

        if close { self.open = false; }
        if !self.open {
            if let Some((tsel, note)) = self.audition_note.take() {
                shared.apply_control(ControlCmd::LiveNoteOff { track: tsel as u8, note });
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
                        if let Some(lb) = new_loop_bars { c.loop_bars = lb; }
                    }
                }
            });
            shared.sync_midi(t, s);
        }
    }

    /// M4 piano roll acoplado para `ClipSourceKind::Midi` de arranger. No relanza clip.
    pub fn show_embedded(&mut self, ui: &mut egui::Ui, shared: &SessionShared, source_id: u64) {
        let source = {
            let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            st.arrangement.source(source_id).cloned()
        };
        let Some(source) = source else { return; };
        let lanzadera_core::ClipSourceKind::Midi { notes, length_tick } = source.kind else { return; };
        let mut notes = notes;
        let loop_ticks = length_tick.clamp(1, u32::MAX as u64) as u32;
        let mut clip = lanzadera_core::Clip::default();
        clip.name = "Arranger".into();
        clip.loop_bars = ((loop_ticks / TICKS_PER_BAR as u32).max(1)) as u8;
        clip.midi_notes = notes.clone();
        let mut changed = false;
        let mut close = false;
        self.show_body(ui, &clip, &mut notes, 0, 0, shared, loop_ticks, &mut changed, &mut close);
        if self.focus_notes_on_open { self.focus_on_notes(&notes); self.focus_notes_on_open = false; }
        if changed {
            let new_loop_bars = self.pending_loop_bars.take();
            shared.edit(|st| {
                if let Some(src) = st.arrangement.source_mut(source_id) {
                    if let lanzadera_core::ClipSourceKind::Midi { notes: n, length_tick } = &mut src.kind {
                        *n = notes.clone();
                        if let Some(lb) = new_loop_bars { *length_tick = lb.max(1) as u64 * TICKS_PER_BAR; }
                    }
                }
            });
        }
        // `show_embedded` no relanza el clip; audición sigue siendo live por armada.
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
                PianoToolbarAction::Cut => { *changed |= self.cut_notes(notes); }
                PianoToolbarAction::Paste => { *changed |= self.paste_notes(notes, loop_ticks); }
                PianoToolbarAction::Duplicate => { *changed |= self.duplicate_notes(notes, loop_ticks); }
            }
        }
        ui.separator();

        if self.follow_head && shared.rt.active_scene(t) == Some(s as u8) {
            let head_px = shared.rt.playhead(t) as f32 * self.px_per_tick;
            self.h_scroll_offset = (head_px - 120.0).max(0.0);
        }

        let w_notes = (loop_ticks as f32 * self.px_per_tick).max(300.0);
        let h_keys = self.n_rows as f32 * self.row_h;
        let h_vel = 56.0;
        let ruler_h = 18.0;

        ui.horizontal(|ui| {
            let (krect, _) = ui.allocate_exact_size(vec2(KEY_W, h_keys + h_vel + ruler_h + 8.0), Sense::hover());
            let krect_keys = krect.with_min_y(krect.top() + ruler_h).with_max_y(krect.top() + ruler_h + h_keys);
            let kresp = ui.interact(krect_keys, egui::Id::new(("roll_kbd", t, s)), Sense::click());
            self.paint_keyboard(ui, krect_keys, notes);
            if kresp.clicked() {
                if let Some(pos) = kresp.interact_pointer_pos() {
                    let key = self.key_at_full(krect_keys, pos.y);
                    self.sel = notes.iter().enumerate().filter_map(|(i, n)| (n.note == key).then_some(i)).collect();
                }
            }

            let scroll_id = egui::Id::new(("roll_hscroll", t, s));
            egui::ScrollArea::horizontal().id_source(scroll_id)
                .scroll_offset([self.h_scroll_offset, 0.0].into()).show(ui, |ui| {
                ui.vertical(|ui| {
                    let (rrect, rresp) = ui.allocate_exact_size(vec2(w_notes, ruler_h), Sense::click_and_drag());
                    self.paint_ruler(ui, rrect, loop_ticks);
                    self.interact_ruler(&rresp, rrect, notes, loop_ticks);

                    egui::ScrollArea::vertical()
                        .id_source(egui::Id::new(("roll_vscroll", t, s)))
                        .max_height(h_keys).show(ui, |ui| {
                        let h_full = 128.0 * self.row_h;
                        let (rect, resp) = ui.allocate_exact_size(vec2(w_notes, h_full), Sense::click_and_drag());
                        self.paint_notes(ui, rect, notes, loop_ticks, t, s, shared);
                        *changed |= self.interact_notes(&resp, rect, notes, loop_ticks, shared);
                        self.paint_band_rect(ui, rect);
                    });
                    let (vrect, vresp) = ui.allocate_exact_size(vec2(w_notes, h_vel), Sense::click_and_drag());
                    self.paint_velocity(ui, vrect, notes, t, shared);
                    *changed |= self.interact_velocity(&vresp, vrect, notes);
                });
            });
        });
    }

    fn show_toolbar(&mut self, ui: &mut egui::Ui, clip: &lanzadera_core::Clip,
        notes: &mut Vec<MidiNote>, t: usize, s: usize,
        changed: &mut bool, close: &mut bool, toolbar_action: &mut Option<PianoToolbarAction>) {
        // Barra estilo DAW: título · modos · grid · herramientas · zoom · info
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new(
                    format!("{} · P{} · S{}", clip.name, t+1, s+1))
                    .strong().color(T.accent_gold));
                ui.separator();
                if ui.small_button("Copiar").on_hover_text("Copiar notas (Ctrl+C)").clicked() { *toolbar_action = Some(PianoToolbarAction::Copy); }
                if ui.small_button("Pegar").on_hover_text("Pegar notas (Ctrl+V)").clicked() { *toolbar_action = Some(PianoToolbarAction::Paste); }
                if ui.small_button("Duplicar").on_hover_text("Duplicar selección (Ctrl+D)").clicked() { *toolbar_action = Some(PianoToolbarAction::Duplicate); }
                if ui.small_button("Cortar").on_hover_text("Cortar notas (Ctrl+X)").clicked() { *toolbar_action = Some(PianoToolbarAction::Cut); }
                ui.separator();
                for (m, lbl, tip) in [(RollMode::Draw, "✏ D", "Dibujar (D)"),
                                       (RollMode::Select, "⬚ S", "Seleccionar (S)"),
                                       (RollMode::Cut, "✂ C", "Cortar (C)"),
                                       (RollMode::Knife, "🔪 K", "Cuchillo/Dividir (K)")] {
                    let active = self.mode == m;
                    if ui.add(egui::Button::new(egui::RichText::new(lbl).size(11.0)).small()
                        .fill(if active { T.accent.gamma_multiply(0.45) } else { T.panel_raised }))
                        .on_hover_text(tip).clicked() { self.mode = m; }
                }
                ui.separator();
                ui.label(egui::RichText::new("Grid").size(10.0).color(T.text_dim));
                let qname = QUANTS.iter().find(|(q,_)| *q == self.quant).map(|(_, n)| *n).unwrap_or("1/16");
                egui::ComboBox::from_id_source("roll_quant").selected_text(qname).width(56.0)
                    .show_ui(ui, |ui| { for (q, n) in QUANTS { ui.selectable_value(&mut self.quant, q, n); } });
                ui.add(egui::DragValue::new(&mut self.quant_amount).range(0.0..=1.0).speed(0.01).prefix("Q start ")).on_hover_text("Cantidad de cuantización (inicio)");
                ui.add(egui::DragValue::new(&mut self.quant_end_amount).range(0.0..=1.0).speed(0.01).prefix("Q end ")).on_hover_text("Cantidad de cuantización (final)");
                if ui.small_button("Cuantizar").clicked() {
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

    fn paint_notes(&self, ui: &egui::Ui, rect: Rect, notes: &[MidiNote],
        loop_ticks: u32, t: usize, s: usize, shared: &SessionShared) {
        let p = ui.painter_at(rect); let px = self.px_per_tick;
        p.rect_filled(rect, Rounding::ZERO, T.bg);
        let top = self.top_key();
        let bottom = self.scroll_key as i32;
        for key in (bottom..=top).rev() {
            let key = key as u8;
            let y = self.row_y_full(rect, key);
            if y + self.row_h < rect.top() || y > rect.bottom() { continue; }
            let col = if is_black(key) {
                Color32::from_rgb(24, 26, 31)
            } else if key % 12 == 0 {
                Color32::from_rgb(36, 39, 46)
            } else {
                Color32::from_rgb(30, 33, 39)
            };
            p.rect_filled(Rect::from_min_size(pos2(rect.left(), y), vec2(rect.width(), self.row_h)),
                Rounding::ZERO, col);
            p.line_segment([pos2(rect.left(), y + self.row_h), pos2(rect.right(), y + self.row_h)],
                Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 8)));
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
            p.line_segment([pos2(x, rect.top()), pos2(x, rect.bottom())], Stroke::new(1.0, col));
            tick += q;
        }
        let x_end = rect.left() + loop_ticks as f32 * px;
        p.line_segment([pos2(x_end, rect.top()), pos2(x_end, rect.bottom())],
            Stroke::new(1.5, T.accent.gamma_multiply(0.45)));

        let track_col = shared.state.lock().unwrap_or_else(|e| e.into_inner())
            .tracks.get(t).map(|tr| Color32::from_rgb(tr.color[0], tr.color[1], tr.color[2]))
            .unwrap_or(T.accent);
        for (i, n) in notes.iter().enumerate() {
            let y = self.row_y_full(rect, n.note);
            if y + self.row_h < rect.top() || y > rect.bottom() { continue; }
            let x = rect.left() + n.tick_start as f32 * px;
            let w = (n.tick_dur as f32 * px).max(3.0);
            let r = Rect::from_min_size(pos2(x, y + 1.0), vec2(w, self.row_h - 2.0));
            let v = n.vel as f32 / 127.0;
            let mut base = match self.note_color {
                NoteColorMode::Clip => track_col,
                NoteColorMode::Velocity => Color32::from_rgb((40.0 + 180.0 * v) as u8, (90.0 + 80.0 * (1.0 - v)) as u8, 220),
                NoteColorMode::Channel => {
                    let palette = [T.accent, T.accent_hot, T.accent_gold, Color32::from_rgb(90,180,255), Color32::from_rgb(255,140,90), Color32::from_rgb(180,120,255)];
                    palette[(n.channel as usize) % palette.len()]
                }
                NoteColorMode::PitchClass => {
                    let hue = (n.note % 12) as f32 / 12.0;
                    Color32::from_rgb((120.0 + 120.0 * hue) as u8, (220.0 - 120.0 * hue) as u8, (140.0 + 80.0 * (1.0-hue)) as u8)
                }
            };
            if self.sel.contains(&i) {
                base = Color32::from_rgb(base.r().saturating_add(70), base.g().saturating_add(70), base.b().saturating_add(70));
            }
            let dim = if n.muted { 0.35 } else { 0.45 + 0.55 * v };
            let col = Color32::from_rgba_unmultiplied(
                (base.r() as f32 * dim).min(255.0) as u8,
                (base.g() as f32 * dim).min(255.0) as u8,
                (base.b() as f32 * dim).min(255.0) as u8,
                if n.muted { 120 } else { 255 },
            );
            p.rect_filled(r, Rounding::same(3.0), col);
            p.rect_stroke(r, Rounding::same(3.0), Stroke::new(1.0, if self.sel.contains(&i) { T.accent_gold } else { Color32::from_rgba_unmultiplied(0, 0, 0, 55) }));
            if n.probability < 1.0 {
                p.text(r.right_top() + vec2(-2.0, 1.0), Align2::RIGHT_TOP, format!("{}%", (n.probability * 100.0).round() as i32), FontId::proportional(8.0), T.text_dim);
            }
            if n.occurrence > 0 {
                p.text(r.left_bottom() + vec2(2.0, -1.0), Align2::LEFT_BOTTOM, format!("O{}", n.occurrence), FontId::proportional(8.0), T.accent_hot);
            }
            if self.px_per_tick >= LABEL_ZOOM_THRESHOLD && w > 18.0 {
                let lum = (col.r() as u16 + col.g() as u16 + col.b() as u16) / 3;
                let txt_col = if lum > 140 { Color32::from_rgb(20, 24, 28) } else { Color32::from_rgb(236, 237, 240) };
                p.text(pos2(x + 3.0, y + self.row_h * 0.5), Align2::LEFT_CENTER,
                    key_name(n.note), FontId::proportional(8.5), txt_col);
            }
        }
        if shared.rt.active_scene(t) == Some(s as u8) {
            let x = rect.left() + shared.rt.playhead(t) as f32 * px;
            p.line_segment([pos2(x, rect.top()), pos2(x, rect.bottom())],
                Stroke::new(2.0, T.accent_hot));
            let tri = vec![pos2(x - 5.0, rect.top()), pos2(x + 5.0, rect.top()), pos2(x, rect.top() + 8.0)];
            p.add(egui::Shape::convex_polygon(tri, T.accent_hot, Stroke::NONE));
        }
    }

    fn paint_band_rect(&self, ui: &egui::Ui, rect: Rect) {
        if let Some(b) = &self.band {
            let r = Rect::from_two_pos(b.start, b.cur).intersect(rect);
            if r.is_positive() {
                let p = ui.painter_at(rect);
                p.rect_filled(r, Rounding::same(2.0), Color32::from_rgba_unmultiplied(63, 212, 90, 24));
                p.rect_stroke(r, Rounding::same(2.0), Stroke::new(1.0, T.accent.gamma_multiply(0.8)));
            }
        }
    }

    fn paint_ruler(&self, ui: &egui::Ui, rect: Rect, loop_ticks: u32) {
        let p = ui.painter_at(rect);
        p.rect_filled(rect, Rounding::ZERO, Color32::from_rgb(30, 32, 38));
        let px = self.px_per_tick;
        let bar_ticks = TICKS_PER_BAR as u32;
        if let Some((a, b)) = self.time_selection {
            let x0 = rect.left() + a.min(b) as f32 * px;
            let x1 = rect.left() + a.max(b) as f32 * px;
            let sr = Rect::from_min_max(pos2(x0, rect.top()), pos2(x1, rect.bottom()));
            p.rect_filled(sr, Rounding::ZERO, T.accent.gamma_multiply(0.18));
            p.rect_stroke(sr, Rounding::ZERO, Stroke::new(1.0, T.accent.gamma_multiply(0.55)));
        }
        let mut t = 0u32;
        while t <= loop_ticks {
            let x = rect.left() + t as f32 * px;
            let strong = t % bar_ticks == 0;
            p.line_segment([pos2(x, rect.bottom() - if strong { 10.0 } else { 6.0 }), pos2(x, rect.bottom())],
                Stroke::new(1.0, if strong { T.text_dim } else { Color32::from_rgb(70, 74, 84) }));
            if strong {
                let bar = t / bar_ticks + 1;
                p.text(pos2(x + 3.0, rect.top() + 2.0), Align2::LEFT_TOP, format!("{}", bar), FontId::proportional(9.0), T.text_dim);
            }
            t += self.quant.max(1);
        }
        p.line_segment([pos2(rect.left(), rect.bottom()-1.0), pos2(rect.right(), rect.bottom()-1.0)], Stroke::new(1.0, T.strip_border));
    }

    fn interact_ruler(&mut self, resp: &egui::Response, rect: Rect, notes: &mut [MidiNote], loop_ticks: u32) {
        if !resp.clicked() && !resp.dragged() && !resp.double_clicked() { return; }
        let Some(pos) = resp.interact_pointer_pos() else { return; };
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
            self.sel = notes.iter().enumerate().filter_map(|(i, n)| {
                let end = n.tick_start.saturating_add(n.tick_dur.max(1));
                (end > min_t && n.tick_start < max_t).then_some(i)
            }).collect();
        }
        if resp.drag_stopped() { self.time_drag = None; }
    }

    fn interact_notes(&mut self, resp: &egui::Response, rect: Rect,
        notes: &mut Vec<MidiNote>, loop_ticks: u32, shared: &SessionShared) -> bool {
        let mut changed = false;
        let Some(pos) = resp.interact_pointer_pos() else {
            if resp.drag_stopped() { self.drag = None; self.band = None; }
            return false;
        };
        let px = self.px_per_tick; let q = self.quant.max(1);
        let tk = ((pos.x - rect.left()) / px).max(0.0);
        let key = self.key_at_full(rect, pos.y);
        let hit = notes.iter().position(|n| n.note == key
            && tk >= n.tick_start as f32 && tk < (n.tick_start + n.tick_dur) as f32);
        let edge_hit = notes.iter().enumerate().find_map(|(i, n)| self.note_resize_edge(rect, pos, n).map(|e| (i, e)));
        let hover_resize = edge_hit.is_some() || self.drag.as_ref().map(|d| d.resize).unwrap_or(false);
        if hover_resize { resp.ctx.set_cursor_icon(CursorIcon::ResizeHorizontal); }

        if resp.drag_started() || (resp.clicked() && self.drag.is_none() && self.band.is_none()) {
            match self.mode {
                RollMode::Cut => { if let Some(i) = hit {
                    notes.remove(i); self.sel.retain(|&x| x != i); changed = true;
                } }
                RollMode::Knife => {
                    let split = ((tk / q as f32).round() as u32 * q).clamp(1, loop_ticks.saturating_sub(1));
                    let mut to_split: Vec<usize> = notes.iter().enumerate().filter_map(|(i, n)| {
                        let end = n.tick_start.saturating_add(n.tick_dur.max(1));
                        (split > n.tick_start && split < end).then_some(i)
                    }).collect();
                    to_split.sort_unstable();
                    to_split.reverse();
                    for i in to_split {
                        let n = notes[i];
                        let end = n.tick_start.saturating_add(n.tick_dur.max(1));
                        let right_dur = end.saturating_sub(split);
                        let left_dur = split.saturating_sub(n.tick_start);
                        if left_dur == 0 || right_dur == 0 { continue; }
                        notes[i].tick_dur = left_dur;
                        let mut right = n;
                        right.tick_start = split;
                        right.tick_dur = right_dur;
                        notes.push(right);
                        changed = true;
                    }
                    if changed { self.sel.clear(); }
                }
                RollMode::Draw => {
                    let target = hit.or(edge_hit.map(|(i, _)| i));
                    if let Some(i) = target {
                        if !self.sel.contains(&i) { self.sel = vec![i]; }
                        let n = notes[i];
                        let edge = edge_hit.filter(|(ei, _)| *ei == i).map(|(_, e)| e)
                            .or_else(|| self.note_resize_edge(rect, pos, &n));
                        if let Some(resize_end) = edge {
                            // resize: start_x negative => resize start edge
                            let sx = if resize_end { pos.x } else { -(pos.x.abs() + 1.0) };
                            self.drag = Some(MoveDrag { resize: true, start_x: sx, start_y: pos.y,
                                orig: vec![(i, n.tick_start, n.tick_dur, n.note)] });
                        } else {
                            self.drag = Some(MoveDrag { resize: false, start_x: pos.x, start_y: pos.y,
                                orig: self.sel.iter().filter_map(|&j| notes.get(j)
                                    .map(|nn| (j, nn.tick_start, nn.tick_dur, nn.note))).collect() });
                        }
                    } else {
                        let start = ((tk / q as f32).floor() as u32 * q).min(loop_ticks.saturating_sub(1));
                        notes.push(MidiNote { tick_start: start, tick_dur: q, note: key,
                            vel: 100, channel: 0, occurrence: 0, probability: 1.0, muted: false,
                            release_vel: 64, gain: 1.0, pan: 0.0, pitch_cents: 0.0, timbre: 0.0, pressure: 0.0 });
                        self.sel = vec![notes.len() - 1]; changed = true;
                    }
                }
                RollMode::Select => {
                    let target = hit.or(edge_hit.map(|(i, _)| i));
                    if let Some(i) = target {
                        if !resp.ctx.input(|inp| inp.modifiers.shift) {
                            if !self.sel.contains(&i) { self.sel = vec![i]; }
                        } else if hit.is_some() {
                            if self.sel.contains(&i) { self.sel.retain(|&x| x != i); }
                            else { self.sel.push(i); }
                        }
                        let n = notes[i];
                        let edge = edge_hit.filter(|(ei, _)| *ei == i).map(|(_, e)| e)
                            .or_else(|| self.note_resize_edge(rect, pos, &n));
                        let (resize, sx) = if let Some(end) = edge { (true, if end { pos.x } else { -(pos.x.abs() + 1.0) }) } else { (false, pos.x) };
                        self.drag = Some(MoveDrag { resize, start_x: sx, start_y: pos.y,
                            orig: self.sel.iter().filter_map(|&j| notes.get(j)
                                .map(|nn| (j, nn.tick_start, nn.tick_dur, nn.note))).collect() });
                    } else {
                        if !resp.ctx.input(|inp| inp.modifiers.shift) { self.sel.clear(); }
                        self.band = Some(BandDrag { start: pos, cur: pos });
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
                    if band_rect.intersects(nr) { self.sel.push(i); }
                }
            }
            if let Some(d) = self.drag.clone() {
                let resize_start = d.resize && d.start_x < 0.0;
                let sx = if resize_start { -(d.start_x + 1.0) } else { d.start_x };
                let dt_ticks = ((pos.x - sx) / px / q as f32).round() as i32 * q as i32;
                let dt_semis = ((d.start_y - pos.y) / self.row_h).round() as i32;
                for (i, st0, du0, note0) in &d.orig {
                    if let Some(n) = notes.get_mut(*i) {
                        if d.resize {
                            if resize_start {
                                let new_start = (*st0 as i32 + dt_ticks).clamp(0, *st0 as i32 + *du0 as i32 - q as i32);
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
        if resp.drag_stopped() { self.drag = None; self.band = None; }
        if resp.secondary_clicked() {
            if let Some(i) = hit {
                notes[i].muted = !notes[i].muted;
                changed = true;
            }
        }
        // Audition: dispara al clicar/arrastrar nota; cambia de nota limpiamente y suelta al terminar.
        if self.audition {
            let pointer_released = resp.ctx.input(|i| i.pointer.any_released());
            let want_note = if resp.drag_started() || resp.clicked() || (resp.dragged() && self.audition_note.is_some()) {
                hit.or(edge_hit.map(|(e, _)| e)).and_then(|i| notes.get(i).copied())
            } else {
                None
            };
            if resp.drag_started() || resp.clicked() || resp.dragged() {
                let tsel = shared.state.lock().unwrap_or_else(|e| e.into_inner()).selected_track;
                match (self.audition_note, want_note) {
                    (Some((old_t, old_n)), Some(n)) if old_t == tsel && old_n == n.note => {}
                    (Some((old_t, old_n)), Some(n)) => {
                        shared.apply_control(ControlCmd::LiveNoteOff { track: old_t as u8, note: old_n });
                        shared.apply_control(ControlCmd::LiveNoteOn { track: tsel as u8, note: n.note, vel: n.vel.max(1) });
                        self.audition_note = Some((tsel, n.note));
                    }
                    (Some((old_t, old_n)), None) if resp.dragged() => {
                        shared.apply_control(ControlCmd::LiveNoteOff { track: old_t as u8, note: old_n });
                        self.audition_note = None;
                    }
                    (None, Some(n)) if resp.drag_started() || resp.clicked() => {
                        shared.apply_control(ControlCmd::LiveNoteOn { track: tsel as u8, note: n.note, vel: n.vel.max(1) });
                        self.audition_note = Some((tsel, n.note));
                    }
                    _ => {}
                }
            }
            if pointer_released || resp.drag_stopped() {
                if let Some((tsel, note)) = self.audition_note.take() {
                    shared.apply_control(ControlCmd::LiveNoteOff { track: tsel as u8, note });
                }
            }
        } else if let Some((tsel, note)) = self.audition_note.take() {
            shared.apply_control(ControlCmd::LiveNoteOff { track: tsel as u8, note });
        }
        if resp.clicked() && !resp.dragged() && hit.is_none() && edge_hit.is_none() && self.mode == RollMode::Select {
            // click en piano keyboard area: no-op aquí; keyboard se maneja por separado.
        }
        changed
    }

    fn paint_keyboard(&self, ui: &egui::Ui, rect: Rect, notes: &[MidiNote]) {
        let p = ui.painter_at(rect);
        p.rect_filled(rect, Rounding::ZERO, Color32::from_rgb(27, 29, 35));
        let top = self.top_key();
        let bottom = self.scroll_key as i32;
        for key in (bottom..=top).rev() {
            let key = key as u8;
            let y = self.row_y_full(rect, key);
            if y + self.row_h < rect.top() || y > rect.bottom() { continue; }
            let black = is_black(key);
            let c_note = key % 12 == 0;
            let has_note = notes.iter().any(|n| n.note == key);
            let selected_pitch = self.sel.iter().filter_map(|&i| notes.get(i)).any(|n| n.note == key);
            if black {
                let r = Rect::from_min_size(pos2(rect.left() + 1.0, y + 1.0), vec2(rect.width() * 0.62, self.row_h - 2.0));
                let bg = if selected_pitch { T.accent.gamma_multiply(0.7) } else if has_note { Color32::from_rgb(45, 48, 58) } else { Color32::from_rgb(20, 22, 28) };
                p.rect_filled(r, Rounding::same(2.0), bg);
                p.rect_stroke(r, Rounding::same(2.0), Stroke::new(1.0, Color32::from_rgb(52, 56, 66)));
            } else {
                let bg = if selected_pitch { T.accent.gamma_multiply(0.45) } else if has_note { Color32::from_rgb(170, 205, 180) } else if c_note { Color32::from_rgb(210, 214, 220) } else { Color32::from_rgb(188, 192, 200) };
                p.rect_filled(Rect::from_min_size(pos2(rect.left(), y), vec2(rect.width(), self.row_h)), Rounding::ZERO, bg);
                p.line_segment([pos2(rect.left(), y + self.row_h), pos2(rect.right(), y + self.row_h)],
                    Stroke::new(1.0, Color32::from_rgba_unmultiplied(0, 0, 0, 28)));
                if c_note {
                    p.text(pos2(rect.right() - 4.0, y + self.row_h * 0.5), Align2::RIGHT_CENTER,
                        key_name(key), FontId::proportional(9.0), Color32::from_rgb(55, 60, 70));
                }
            }
        }
        p.line_segment([pos2(rect.right() - 1.0, rect.top()), pos2(rect.right() - 1.0, rect.bottom())],
            Stroke::new(1.0, Color32::from_rgb(52, 56, 66)));
    }

    fn focus_on_notes(&mut self, notes: &[MidiNote]) {
        if notes.is_empty() { return; }
        let min_n = notes.iter().map(|n| n.note).min().unwrap_or(60);
        let max_n = notes.iter().map(|n| n.note).max().unwrap_or(72);
        let center = ((min_n as i32 + max_n as i32) / 2).clamp(0, 127) as u8;
        let half = (self.n_rows / 2).max(1) as i32;
        self.scroll_key = (center as i32 - half).clamp(0, 127 - self.n_rows as i32 + 1).max(0) as u8;
        let min_t = notes.iter().map(|n| n.tick_start).min().unwrap_or(0) as f32;
        self.h_scroll_offset = (min_t * self.px_per_tick - 40.0).max(0.0);
    }

    fn note_resize_edge(&self, rect: Rect, pos: egui::Pos2, note: &MidiNote) -> Option<bool> {
        let px = self.px_per_tick;
        let start_x = rect.left() + note.tick_start as f32 * px;
        let end_x = start_x + (note.tick_dur as f32 * px).max(3.0);
        let y = self.row_y_full(rect, note.note);
        let note_rect = Rect::from_min_size(pos2(start_x, y), vec2((note.tick_dur as f32 * px).max(3.0), self.row_h));
        if !note_rect.expand(3.0).contains(pos) { return None; }
        let near_start = (pos.x - start_x).abs() <= 6.0;
        let near_end = (pos.x - end_x).abs() <= 6.0;
        if near_end { Some(true) } // true = resize end
        else if near_start { Some(false) } // false = resize start
        else { None }
    }

    fn paint_velocity(&self, ui: &egui::Ui, rect: Rect, notes: &[MidiNote], t: usize, shared: &SessionShared) {
        let p = ui.painter_at(rect);
        p.rect_filled(rect, Rounding::ZERO, Color32::from_rgb(24, 26, 31));
        p.line_segment([pos2(rect.left(), rect.top()), pos2(rect.right(), rect.top())],
            Stroke::new(1.0, Color32::from_rgb(52, 56, 66)));
        let px = self.px_per_tick;
        let track_col = shared.state.lock().unwrap_or_else(|e| e.into_inner())
            .tracks.get(t).map(|tr| Color32::from_rgb(tr.color[0], tr.color[1], tr.color[2]))
            .unwrap_or(T.accent);
        let label = match self.note_lane {
            NoteLane::Velocity => "Velocity", NoteLane::Release => "Release Velocity", NoteLane::Gain => "Gain",
            NoteLane::Pan => "Pan", NoteLane::Pitch => "Pitch (cents)", NoteLane::Timbre => "Timbre", NoteLane::Pressure => "Pressure",
        };
        let mid = rect.center().y;
        if matches!(self.note_lane, NoteLane::Pan | NoteLane::Pitch | NoteLane::Timbre) {
            p.line_segment([pos2(rect.left(), mid), pos2(rect.right(), mid)], Stroke::new(1.0, Color32::from_rgb(70, 74, 84)));
        }
        for (i, n) in notes.iter().enumerate() {
            let x = rect.left() + n.tick_start as f32 * px;
            if x < rect.left() - 4.0 || x > rect.right() { continue; }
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
                Color32::from_rgb(base_col.r().saturating_add(40), base_col.g().saturating_add(40), base_col.b().saturating_add(40))
            } else { base_col.gamma_multiply(0.9) };
            let y = rect.bottom() - 4.0 - val01 * (rect.height() - 10.0);
            if matches!(self.note_lane, NoteLane::Pan | NoteLane::Pitch | NoteLane::Timbre) {
                let top = y.min(mid);
                let bot = y.max(mid);
                p.rect_filled(Rect::from_min_max(pos2(x, top), pos2(x + 4.0, bot.max(top + 1.0))), Rounding::same(1.0), col);
            } else {
                let h = val01 * (rect.height() - 10.0);
                p.rect_filled(Rect::from_min_size(pos2(x, rect.bottom() - 4.0 - h), vec2(4.0, h.max(1.0))), Rounding::same(1.0), col);
            }
            p.circle_filled(pos2(x + 2.0, y), 2.0, col);
        }
        p.text(rect.left_top() + vec2(6.0, 4.0), Align2::LEFT_TOP,
            label, FontId::proportional(9.0), T.text_dim);
    }

    fn interact_velocity(&mut self, resp: &egui::Response, rect: Rect,
        notes: &mut Vec<MidiNote>) -> bool {
        let Some(pos) = resp.interact_pointer_pos() else { return false };
        let px = self.px_per_tick;
        let tk = ((pos.x - rect.left()) / px).max(0.0);
        let hit = notes.iter().position(|n| tk >= n.tick_start as f32
            && tk < (n.tick_start + n.tick_dur.max(1)) as f32);
        if let Some(i) = hit {
            if resp.double_clicked() {
                // Doble clic sobre la expresión seleccionada: la borramos
                // (valor neutro de la lane activa), sin tocar la nota ni su duración.
                reset_expr(&mut notes[i], self.note_lane);
                self.sel = vec![i];
                return true;
            }
            if !(resp.dragged() || resp.clicked()) { return false; }
            let v01 = ((rect.bottom() - 3.0 - pos.y) / (rect.height() - 6.0)).clamp(0.0, 1.0);
            let n = &mut notes[i];
            match self.note_lane {
                NoteLane::Velocity => n.vel = (v01 * 127.0).round().clamp(1.0, 127.0) as u8,
                NoteLane::Release => n.release_vel = (v01 * 127.0).round().clamp(0.0, 127.0) as u8,
                NoteLane::Gain => n.gain = (v01 * 2.0).clamp(0.0, 2.0),
                NoteLane::Pan => n.pan = (v01 * 2.0 - 1.0).clamp(-1.0, 1.0),
                NoteLane::Pitch => n.pitch_cents = ((v01 * 2.0 - 1.0) * 4800.0).clamp(-4800.0, 4800.0),
                NoteLane::Timbre => n.timbre = (v01 * 2.0 - 1.0).clamp(-1.0, 1.0),
                NoteLane::Pressure => n.pressure = v01.clamp(0.0, 1.0),
            }
            self.sel = vec![i];
            return true;
        }
        false
    }

    fn copy_notes(&mut self, notes: &[MidiNote]) {
        let src: Vec<MidiNote> = if self.sel.is_empty() { notes.to_vec() } else {
            self.sel.iter().filter_map(|&i| notes.get(i).copied()).collect()
        };
        if src.is_empty() { return; }
        let min_t = src.iter().map(|n| n.tick_start).min().unwrap_or(0);
        self.note_clipboard = src.into_iter().map(|mut n| { n.tick_start = n.tick_start.saturating_sub(min_t); n }).collect();
    }

    fn cut_notes(&mut self, notes: &mut Vec<MidiNote>) -> bool {
        if self.sel.is_empty() { return false; }
        self.copy_notes(notes);
        let mut idx = self.sel.clone(); idx.sort_unstable(); idx.reverse();
        for i in idx { if i < notes.len() { notes.remove(i); } }
        self.sel.clear();
        true
    }

    fn paste_notes(&mut self, notes: &mut Vec<MidiNote>, loop_ticks: u32) -> bool {
        if self.note_clipboard.is_empty() { return false; }
        let base = notes.iter().map(|n| n.tick_start.saturating_add(n.tick_dur)).max().unwrap_or(0);
        let base = ((base as f32 / self.quant.max(1) as f32).ceil() as u32) * self.quant.max(1);
        let start_idx = notes.len();
        for c in &self.note_clipboard {
            let mut n = *c;
            n.tick_start = base.saturating_add(c.tick_start);
            if n.tick_start >= loop_ticks { continue; }
            n.tick_dur = n.tick_dur.min(loop_ticks.saturating_sub(n.tick_start)).max(1);
            notes.push(n);
        }
        if notes.len() > start_idx {
            self.sel = (start_idx..notes.len()).collect();
            true
        } else { false }
    }

    fn duplicate_notes(&mut self, notes: &mut Vec<MidiNote>, loop_ticks: u32) -> bool {
        if self.sel.is_empty() { return false; }
        let src: Vec<MidiNote> = self.sel.iter().filter_map(|&i| notes.get(i).copied()).collect();
        if src.is_empty() { return false; }
        let min_t = src.iter().map(|n| n.tick_start).min().unwrap_or(0);
        let max_end = src.iter().map(|n| n.tick_start.saturating_add(n.tick_dur)).max().unwrap_or(0);
        let span = max_end.saturating_sub(min_t).max(self.quant.max(1));
        let offset = span;
        let start_idx = notes.len();
        for c in src {
            let mut n = c;
            n.tick_start = n.tick_start.saturating_add(offset);
            if n.tick_start >= loop_ticks { continue; }
            n.tick_dur = n.tick_dur.min(loop_ticks.saturating_sub(n.tick_start)).max(1);
            notes.push(n);
        }
        if notes.len() > start_idx {
            self.sel = (start_idx..notes.len()).collect();
            true
        } else { false }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note() -> MidiNote {
        MidiNote {
            tick_start: 0, tick_dur: 120, note: 60, vel: 90, channel: 0,
            occurrence: 0, probability: 1.0, muted: false, release_vel: 20,
            gain: 1.7, pan: -0.8, pitch_cents: 220.0, timbre: 0.4, pressure: 0.9,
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
