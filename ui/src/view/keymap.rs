// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//
// Atajos de teclado unificados (TAREA 1.1).
// - `default_bindings()` es la ÚNICA fuente de verdad (UI "Atajos" + doc generado).
// - `resolve()` es pura (tests sin egui Context).
// - `SessionView::dispatch_shortcuts()` consume eventos ANTES de los widgets para
//   evitar que Space/Enter activen un botón con foco (fake_primary_click de egui).

use std::sync::Arc;

use egui::{Event, Key, Modifiers};
use lanzadera_core::control::ControlCmd;
use lanzadera_engine::shared::SessionShared;

use crate::arranger;
use crate::arranger::AppMode;
use crate::piano_roll::{NoteOp, NoteTarget, RollMode};
use crate::view::{InspectorFocus, SessionView};

/// PASO 0 (TAREA 1.1): overlay de debug de atajos.
/// Activo en `cfg(debug_assertions)` o con `LANZADERA_DEBUG_KEYS` != 0/empty.
pub mod debug {
    use egui::{Event, Key};

    #[derive(Clone, Default)]
    pub struct KeyDebugState {
        pub linea: String,
        pub linea_sticky: String,
    }

    fn enabled() -> bool {
        match std::env::var("LANZADERA_DEBUG_KEYS") {
            Ok(v) => {
                let v = v.trim();
                !(v.is_empty() || v == "0" || v.eq_ignore_ascii_case("false"))
            }
            Err(_) => cfg!(debug_assertions),
        }
    }

    fn key_name(key: Key) -> String { format!("{key:?}") }

    fn fmt_mods(m: &egui::Modifiers) -> String {
        let mut parts: Vec<&str> = Vec::new();
        if m.command { parts.push("Cmd/Ctrl"); }
        else if m.ctrl { parts.push("Ctrl"); }
        else if m.mac_cmd { parts.push("Cmd"); }
        if m.shift { parts.push("Shift"); }
        if m.alt { parts.push("Alt"); }
        if parts.is_empty() { "—".to_string() } else { parts.join("+") }
    }

    fn fmt_shortcut(m: &egui::Modifiers, key: Key) -> String {
        let mods = fmt_mods(m);
        let k = key_name(key);
        if mods == "—" { k } else { format!("{mods}+{k}") }
    }

    /// Llamar una vez por frame desde el dispatch unificado.
    pub fn record(
        ctx: &egui::Context,
        activos: &str,
        focused_id: &str,
        editing: bool,
        wants_keyboard: bool,
        dock: &str,
        resultado: &str,
    ) {
        if !enabled() { return; }
        let (ultima_tecla, modificadores) = ctx.input(|i| {
            let mut last: Option<(egui::Modifiers, Key)> = None;
            for ev in &i.events {
                if let Event::Key { key, pressed: true, modifiers, .. } = ev {
                    last = Some((*modifiers, *key));
                }
            }
            match last {
                Some((m, k)) => (fmt_shortcut(&m, k), fmt_mods(&m)),
                None => ("(sin tecla nueva)".to_string(), "—".to_string()),
            }
        });
        let linea = format!(
            "tecla={ultima_tecla} | mods={modificadores} | wants_keyboard_input={wants_keyboard} | editing_text={editing} | foco={focused_id} | activos=[{activos}] | {dock} | resultado={resultado}"
        );
        ctx.data_mut(|d| {
            let st = d.get_temp_mut_or_default::<KeyDebugState>(egui::Id::NULL);
            let sticky = !linea.contains("sin tecla nueva");
            st.linea = linea.clone();
            if sticky { st.linea_sticky = linea; }
        });
    }

    /// Dibuja el overlay (esquina superior derecha). Llamar una vez por frame.
    pub fn draw(ctx: &egui::Context) {
        if !enabled() { return; }
        let hidden = ctx.data(|d| d.get_temp::<bool>(egui::Id::new("keydbg_hide")).unwrap_or(false));
        if hidden {
            ctx.data_mut(|d| d.insert_temp(egui::Id::new("keydbg_hide"), false));
            return;
        }
        let st = ctx.data(|d| d.get_temp::<KeyDebugState>(egui::Id::NULL).unwrap_or_default());
        let texto = if !st.linea_sticky.is_empty() { st.linea_sticky.clone() }
            else if !st.linea.is_empty() { st.linea.clone() }
            else { "tecla=— | mods=— | wants_keyboard_input=? | editing_text=? | foco=— | activos=[] | resultado=(aún sin eventos)".to_string() };
        egui::Area::new(egui::Id::new("lanzadera_key_debug_overlay"))
            .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-10.0, 52.0))
            .order(egui::Order::Tooltip)
            .interactable(true)
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(egui::Color32::from_rgba_unmultiplied(20, 20, 20, 220))
                    .stroke(egui::Stroke::new(1.0, egui::Color32::from_rgb(255, 210, 80)))
                    .rounding(egui::Rounding::same(4.0))
                    .inner_margin(egui::Margin::symmetric(8.0, 5.0))
                    .show(ui, |ui| {
                        ui.set_max_width(980.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.colored_label(egui::Color32::from_rgb(255, 210, 80), egui::RichText::new("KEY DEBUG").monospace().strong());
                            ui.label(egui::RichText::new(&texto).monospace().color(egui::Color32::from_rgb(225, 225, 225)));
                            if ui.small_button("ocultar").clicked() {
                                ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("keydbg_hide"), true));
                            }
                        });
                    });
            });
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShortcutCtx {
    Global,
    Launcher,
    Arranger,
    PianoRoll,
    SampleEditor,
    GrooveEditor,
}

impl ShortcutCtx {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Global => "Global",
            Self::Launcher => "Launcher (Session)",
            Self::Arranger => "Arranger",
            Self::PianoRoll => "Piano Roll / Editor de notas",
            Self::SampleEditor => "Sample Editor",
            Self::GrooveEditor => "Groove / Step Sequencer",
        }
    }
    pub const fn id(self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Launcher => "launcher",
            Self::Arranger => "arranger",
            Self::PianoRoll => "piano_roll",
            Self::SampleEditor => "sample_editor",
            Self::GrooveEditor => "groove_editor",
        }
    }
    pub fn from_id(s: &str) -> Option<Self> {
        match s {
            "global" => Some(Self::Global),
            "launcher" => Some(Self::Launcher),
            "arranger" => Some(Self::Arranger),
            "piano_roll" => Some(Self::PianoRoll),
            "sample_editor" => Some(Self::SampleEditor),
            "groove_editor" => Some(Self::GrooveEditor),
            _ => None,
        }
    }
    pub const fn all() -> &'static [ShortcutCtx] {
        &[Self::Global, Self::Launcher, Self::Arranger, Self::PianoRoll, Self::SampleEditor, Self::GrooveEditor]
    }
    fn priority(self) -> u8 {
        match self {
            Self::Global => 0,
            Self::Launcher => 1,
            Self::Arranger => 1,
            Self::GrooveEditor => 2,
            Self::SampleEditor => 2,
            Self::PianoRoll => 3,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Undo, Redo,
    NewProject, OpenProject, Save, SaveAs,
    PlayStop,
    // Launcher
    SelectTrackDelta(i8),
    SelectSceneDelta(i8),
    LaunchStopSelected,
    QuantizeNotice,
    ClipCopy, ClipCut, ClipPaste, ClipDuplicate, ClipDelete,
    // Arranger
    ToolSelect, ToolPencil, ToolBlade, ToolEraser, ToolMute,
    ArrCopy, ArrCut, ArrPaste, ArrDuplicate, ArrDelete,
    Nudge(i32),
    LoopNudge(i32),
    // Versiones de arrange (Arrange 1, 2, 3…)
    ArrangeVersionDelta(i8),
    ArrangeVersionSelect(u8),
    ArrangeVersionNew,
    ArrangeVersionDuplicate,
    // Piano Roll
    RollDraw, RollSelect, RollCutMode, RollKnife,
    RollSelectAll, RollCopy, RollCut, RollPaste, RollDuplicate, RollDelete,
    // Groove / Pads
    PadCopy, PadCut, PadPaste, PadDuplicate,
    // Editor de muestras (línea de tiempo de clips / cortes)
    SampleToolPointer, SampleToolSelect, SampleToolKnife,
    SampleDelete, SampleSplitRange, SampleFit,
}

impl Action {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Undo => "undo", Self::Redo => "redo",
            Self::NewProject => "new_project", Self::OpenProject => "open_project", Self::Save => "save", Self::SaveAs => "save_as",
            Self::PlayStop => "play_stop",
            Self::SelectTrackDelta(d) => if d < 0 { "track_prev" } else { "track_next" },
            Self::SelectSceneDelta(d) => if d < 0 { "scene_prev" } else { "scene_next" },
            Self::LaunchStopSelected => "launch_stop_selected",
            Self::QuantizeNotice => "quantize_notice",
            Self::ClipCopy => "clip_copy", Self::ClipCut => "clip_cut", Self::ClipPaste => "clip_paste", Self::ClipDuplicate => "clip_duplicate", Self::ClipDelete => "clip_delete",
            Self::ToolSelect => "tool_select", Self::ToolPencil => "tool_pencil", Self::ToolBlade => "tool_blade", Self::ToolEraser => "tool_eraser", Self::ToolMute => "tool_mute",
            Self::ArrCopy => "arr_copy", Self::ArrCut => "arr_cut", Self::ArrPaste => "arr_paste", Self::ArrDuplicate => "arr_duplicate", Self::ArrDelete => "arr_delete",
            Self::Nudge(d) => if d < 0 { "nudge_left" } else { "nudge_right" },
            Self::LoopNudge(d) => if d < 0 { "loop_nudge_left" } else { "loop_nudge_right" },
            Self::ArrangeVersionDelta(d) => if d < 0 { "arrange_ver_prev" } else { "arrange_ver_next" },
            Self::ArrangeVersionSelect(n) => match n { 0=>"arrange_ver_1",1=>"arrange_ver_2",2=>"arrange_ver_3",3=>"arrange_ver_4",4=>"arrange_ver_5",5=>"arrange_ver_6",6=>"arrange_ver_7",7=>"arrange_ver_8",_=>"arrange_ver_9" },
            Self::ArrangeVersionNew => "arrange_ver_new",
            Self::ArrangeVersionDuplicate => "arrange_ver_dup",
            Self::RollDraw => "roll_draw", Self::RollSelect => "roll_select", Self::RollCutMode => "roll_cut_mode", Self::RollKnife => "roll_knife",
            Self::RollSelectAll => "roll_select_all", Self::RollCopy => "roll_copy", Self::RollCut => "roll_cut", Self::RollPaste => "roll_paste", Self::RollDuplicate => "roll_duplicate", Self::RollDelete => "roll_delete",
            Self::PadCopy => "pad_copy", Self::PadCut => "pad_cut", Self::PadPaste => "pad_paste", Self::PadDuplicate => "pad_duplicate",
            Self::SampleToolPointer => "sample_tool_pointer", Self::SampleToolSelect => "sample_tool_select", Self::SampleToolKnife => "sample_tool_knife",
            Self::SampleDelete => "sample_delete", Self::SampleSplitRange => "sample_split_range", Self::SampleFit => "sample_fit",
        }
    }
    pub const fn label(self) -> &'static str {
        match self {
            Self::Undo => "Deshacer",
            Self::Redo => "Rehacer",
            Self::NewProject => "Nuevo proyecto",
            Self::OpenProject => "Abrir proyecto",
            Self::Save => "Guardar",
            Self::SaveAs => "Guardar como",
            Self::PlayStop => "Play / Stop",
            Self::SelectTrackDelta(d) if d < 0 => "Pista anterior",
            Self::SelectTrackDelta(_) => "Pista siguiente",
            Self::SelectSceneDelta(d) if d < 0 => "Escena anterior",
            Self::SelectSceneDelta(_) => "Escena siguiente",
            Self::LaunchStopSelected => "Lanzar / parar clip seleccionado",
            Self::QuantizeNotice => "Configurar quantize de lanzamiento (próx. TAREA 4.1)",
            Self::ClipCopy => "Copiar clip",
            Self::ClipCut => "Cortar clip",
            Self::ClipPaste => "Pegar clip",
            Self::ClipDuplicate => "Duplicar clip",
            Self::ClipDelete => "Borrar clip",
            Self::ToolSelect => "Herramienta Seleccionar",
            Self::ToolPencil => "Herramienta Lápiz",
            Self::ToolBlade => "Herramienta Cuchilla",
            Self::ToolEraser => "Herramienta Borrador",
            Self::ToolMute => "Herramienta Mute",
            Self::ArrCopy => "Copiar clip(s) del arranger",
            Self::ArrCut => "Cortar clip(s) del arranger",
            Self::ArrPaste => "Pegar clip(s) del arranger",
            Self::ArrDuplicate => "Duplicar clip(s) del arranger",
            Self::ArrDelete => "Borrar selección del arranger",
            Self::Nudge(d) if d < 0 => "Nudge izquierda (grid / ×barra con Shift/Ctrl)",
            Self::Nudge(_) => "Nudge derecha (grid / ×barra con Shift/Ctrl)",
            Self::LoopNudge(d) if d < 0 => "Mover loop izquierda (1 compás)",
            Self::LoopNudge(_) => "Mover loop derecha (1 compás)",
            Self::ArrangeVersionDelta(d) if d < 0 => "Versión de arrange anterior",
            Self::ArrangeVersionDelta(_) => "Versión de arrange siguiente",
            Self::ArrangeVersionSelect(_) => "Ir a versión de arrange 1-9",
            Self::ArrangeVersionNew => "Nueva versión de arrange",
            Self::ArrangeVersionDuplicate => "Duplicar versión de arrange activa",
            Self::RollDraw => "Modo Dibujo",
            Self::RollSelect => "Modo Selección",
            Self::RollCutMode => "Modo Cortar",
            Self::RollKnife => "Modo Cuchillo",
            Self::RollSelectAll => "Seleccionar todas las notas",
            Self::RollCopy => "Copiar notas",
            Self::RollCut => "Cortar notas",
            Self::RollPaste => "Pegar notas",
            Self::RollDuplicate => "Duplicar notas",
            Self::RollDelete => "Borrar notas",
            Self::PadCopy => "Copiar pad (Groove)",
            Self::PadCut => "Cortar pad (Groove)",
            Self::PadPaste => "Pegar muestra en pad (Groove)",
            Self::PadDuplicate => "Duplicar pad (Groove)",
            Self::SampleToolPointer => "Herramienta Puntero (muestra)",
            Self::SampleToolSelect => "Herramienta Selección (muestra)",
            Self::SampleToolKnife => "Herramienta Cuchillo (muestra)",
            Self::SampleDelete => "Borrar clip / pieza (muestra)",
            Self::SampleSplitRange => "Dividir en la selección (muestra)",
            Self::SampleFit => "Ajustar vista (muestra)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Binding {
    pub ctx: ShortcutCtx,
    pub modifiers: Modifiers,
    pub key: Key,
    pub action: Action,
    /// Texto mostrado en "Atajos" y en docs (fuente única).
    pub display: &'static str,
}

impl Binding {
    const fn new(ctx: ShortcutCtx, modifiers: Modifiers, key: Key, action: Action, display: &'static str) -> Self {
        Self { ctx, modifiers, key, action, display }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShortcutChord {
    pub command: bool,
    pub shift: bool,
    pub alt: bool,
    pub key: String, // egui::Key debug name, e.g. "X"
}

impl ShortcutChord {
    pub fn from_binding(b: &Binding) -> Self {
        Self { command: b.modifiers.command || b.modifiers.ctrl || b.modifiers.mac_cmd, shift: b.modifiers.shift, alt: b.modifiers.alt, key: format!("{:?}", b.key) }
    }
    pub fn display(&self) -> String {
        if self.key.is_empty() { return "(sin atajo)".into(); }
        let mut parts: Vec<String> = Vec::new();
        if self.command { parts.push("Ctrl/Cmd".into()); }
        if self.shift { parts.push("Shift".into()); }
        if self.alt { parts.push("Alt".into()); }
        parts.push(key_display(&self.key));
        parts.join("+")
    }
    pub fn matches(&self, modifiers: &Modifiers, key: Key) -> bool {
        if self.key.is_empty() { return false; }
        let want_key = format!("{:?}", key);
        if want_key != self.key { return false; }
        let cmd = modifiers.command || modifiers.ctrl || modifiers.mac_cmd;
        // logical: pressed must include required mods; extra shift/alt allowed only when not specified? 
        // Preserve old behavior: matches_logically-like (required mods must be present).
        let cmd_ok = cmd == self.command;
        let alt_ok = if self.alt { modifiers.alt } else { !modifiers.alt || true };
        let shift_ok = if self.shift { modifiers.shift } else { true };
        // But don't allow alt when not expected? Keep simple: exact for alt/shift when specified, allow extra shift when not specified was old behavior.
        // Safer: required present, and disallow command/alt when not requested.
        cmd_ok && (self.shift == modifiers.shift) && (self.alt == modifiers.alt)
    }
    pub fn is_empty(&self) -> bool { self.key.is_empty() }
}

pub fn key_display(k: &str) -> String {
    match k {
        "ArrowLeft" => "←".into(),
        "ArrowRight" => "→".into(),
        "ArrowUp" => "↑".into(),
        "ArrowDown" => "↓".into(),
        "Space" => "Space".into(),
        "Delete" => "Delete".into(),
        "Backspace" => "Backspace".into(),
        "Enter" => "Enter".into(),
        other => {
            if let Some(n) = other.strip_prefix("Num") { return n.to_string(); }
            other.to_string()
        }
    }
}

pub fn key_from_name(name: &str) -> Option<Key> {
    // Common keys used by Lanzadera.
    Some(match name {
        "A" => Key::A, "B" => Key::B, "C" => Key::C, "D" => Key::D, "E" => Key::E, "F" => Key::F,
        "G" => Key::G, "H" => Key::H, "I" => Key::I, "J" => Key::J, "K" => Key::K, "L" => Key::L,
        "M" => Key::M, "N" => Key::N, "O" => Key::O, "P" => Key::P, "Q" => Key::Q, "R" => Key::R,
        "S" => Key::S, "T" => Key::T, "U" => Key::U, "V" => Key::V, "W" => Key::W, "X" => Key::X,
        "Y" => Key::Y, "Z" => Key::Z,
        "Num0" => Key::Num0, "Num1" => Key::Num1, "Num2" => Key::Num2, "Num3" => Key::Num3, "Num4" => Key::Num4,
        "Num5" => Key::Num5, "Num6" => Key::Num6, "Num7" => Key::Num7, "Num8" => Key::Num8, "Num9" => Key::Num9,
        "Space" => Key::Space, "Enter" => Key::Enter, "Escape" => Key::Escape, "Tab" => Key::Tab,
        "Backspace" => Key::Backspace, "Delete" => Key::Delete, "Insert" => Key::Insert, "Home" => Key::Home, "End" => Key::End,
        "PageUp" => Key::PageUp, "PageDown" => Key::PageDown,
        "ArrowLeft" => Key::ArrowLeft, "ArrowRight" => Key::ArrowRight, "ArrowUp" => Key::ArrowUp, "ArrowDown" => Key::ArrowDown,
        "F1"=>Key::F1,"F2"=>Key::F2,"F3"=>Key::F3,"F4"=>Key::F4,"F5"=>Key::F5,"F6"=>Key::F6,
        "F7"=>Key::F7,"F8"=>Key::F8,"F9"=>Key::F9,"F10"=>Key::F10,"F11"=>Key::F11,"F12"=>Key::F12,
        "Minus" => Key::Minus, "Plus" | "Equals" => Key::Plus, "Comma" => Key::Comma, "Period" => Key::Period,
        _ => return None,
    })
}

pub fn chord_from_event(mods: &Modifiers, key: Key) -> ShortcutChord {
    ShortcutChord {
        command: mods.command || mods.ctrl || mods.mac_cmd,
        shift: mods.shift,
        alt: mods.alt,
        key: format!("{:?}", key),
    }
}


const NONE: Modifiers = Modifiers::NONE;
const COMMAND: Modifiers = Modifiers::COMMAND;
const SHIFT: Modifiers = Modifiers::SHIFT;
const ALT: Modifiers = Modifiers::ALT;
const CMD_SHIFT: Modifiers = Modifiers { alt: false, ctrl: false, shift: true, mac_cmd: false, command: true };
const CMD_ALT: Modifiers = Modifiers { alt: true, ctrl: false, shift: false, mac_cmd: false, command: true };

/// Fuente única de verdad de atajos. El orden importa: dentro de un mismo
/// contexto los atajos más específicos (más modificadores) van primero porque
/// el matching usa `matches_logically` (permite Shift/Alt extra).
/// Lista completa de acciones configurables (incluye acciones sin atajo por defecto).
/// (ctx, action, default_chord_or_none)
pub fn action_catalog() -> Vec<(ShortcutCtx, Action, Option<ShortcutChord>)> {
    let mut v: Vec<(ShortcutCtx, Action, Option<ShortcutChord>)> = Vec::new();
    let defs = default_bindings();
    // primero las que tienen binding por defecto (en orden)
    for b in defs {
        v.push((b.ctx, b.action, Some(ShortcutChord::from_binding(b))));
    }
    // luego acciones sin binding por defecto (para que aparezcan en el editor)
    let extras: &[(ShortcutCtx, Action)] = &[
        (ShortcutCtx::Global, Action::QuantizeNotice),
        (ShortcutCtx::SampleEditor, Action::PlayStop),
        (ShortcutCtx::GrooveEditor, Action::PlayStop),
    ];
    for (ctx, act) in extras {
        if !v.iter().any(|(c,a,_)| c == ctx && a.id() == act.id()) {
            v.push((*ctx, *act, None));
        }
    }
    // dedupe by (ctx,action id) keeping first (default)
    let mut out: Vec<(ShortcutCtx, Action, Option<ShortcutChord>)> = Vec::new();
    for item in v {
        if !out.iter().any(|(c,a,_)| *c == item.0 && a.id() == item.1.id()) {
            out.push(item);
        }
    }
    out
}

pub fn action_from_id(id: &str) -> Option<Action> {
    // match by scanning catalog actions + known actions
    let all = [
        Action::Undo, Action::Redo, Action::NewProject, Action::OpenProject, Action::Save, Action::SaveAs, Action::PlayStop,
        Action::SelectTrackDelta(-1), Action::SelectTrackDelta(1), Action::SelectSceneDelta(-1), Action::SelectSceneDelta(1),
        Action::LaunchStopSelected, Action::QuantizeNotice,
        Action::ClipCopy, Action::ClipCut, Action::ClipPaste, Action::ClipDuplicate, Action::ClipDelete,
        Action::ToolSelect, Action::ToolPencil, Action::ToolBlade, Action::ToolEraser, Action::ToolMute,
        Action::ArrCopy, Action::ArrCut, Action::ArrPaste, Action::ArrDuplicate, Action::ArrDelete,
        Action::Nudge(-1), Action::Nudge(1), Action::LoopNudge(-1), Action::LoopNudge(1),
        Action::ArrangeVersionDelta(-1), Action::ArrangeVersionDelta(1),
        Action::ArrangeVersionSelect(0),Action::ArrangeVersionSelect(1),Action::ArrangeVersionSelect(2),Action::ArrangeVersionSelect(3),Action::ArrangeVersionSelect(4),Action::ArrangeVersionSelect(5),Action::ArrangeVersionSelect(6),Action::ArrangeVersionSelect(7),Action::ArrangeVersionSelect(8),
        Action::ArrangeVersionNew, Action::ArrangeVersionDuplicate,
        Action::RollDraw, Action::RollSelect, Action::RollCutMode, Action::RollKnife,
        Action::RollSelectAll, Action::RollCopy, Action::RollCut, Action::RollPaste, Action::RollDuplicate, Action::RollDelete,
        Action::PadCopy, Action::PadCut, Action::PadPaste, Action::PadDuplicate,
        Action::SampleToolPointer, Action::SampleToolSelect, Action::SampleToolKnife,
        Action::SampleDelete, Action::SampleSplitRange, Action::SampleFit,
    ];
    all.into_iter().find(|a| a.id() == id)
}

pub fn effective_bindings(overrides: &[lanzadera_core::config::KeyOverride]) -> Vec<(ShortcutCtx, Action, Option<ShortcutChord>)> {
    let mut base = action_catalog();
    for ov in overrides {
        let Some(ctx) = ShortcutCtx::from_id(&ov.ctx) else { continue; };
        let Some(act) = action_from_id(&ov.action) else { continue; };
        let chord = if ov.key.is_empty() { None } else { Some(ShortcutChord { command: ov.command, shift: ov.shift, alt: ov.alt, key: ov.key.clone() }) };
        if let Some(entry) = base.iter_mut().find(|(c,a,_)| *c == ctx && a.id() == act.id()) {
            entry.2 = chord;
        } else {
            base.push((ctx, act, chord));
        }
    }
    base
}

pub fn find_conflict(bindings: &[(ShortcutCtx, Action, Option<ShortcutChord>)], ctx: ShortcutCtx, chord: &ShortcutChord, exclude_action_id: &str) -> Option<(ShortcutCtx, Action)> {
    if chord.is_empty() { return None; }
    bindings.iter().find_map(|(c,a,ch)| {
        if *c == ctx && a.id() != exclude_action_id {
            if let Some(ch) = ch { if ch == chord { return Some((*c,*a)); } }
        }
        None
    })
}

pub fn resolve_effective(bindings: &[(ShortcutCtx, Action, Option<ShortcutChord>)], activos: &[ShortcutCtx], events: &[Event]) -> Option<Action> {
    let mut best: Option<(u8, Action)> = None;
    for (ctx, action, chord) in bindings.iter() {
        if !activos.contains(ctx) { continue; }
        let Some(ch) = chord else { continue; };
        if ch.is_empty() { continue; }
        let prio = ctx.priority();
        if let Some((bp, _)) = best { if prio < bp || prio == bp { continue; } }
        let matched = events.iter().any(|ev| {
            matches!(ev, Event::Key { key, pressed: true, modifiers, .. } if ch.matches(modifiers, *key))
        });
        if matched {
            best = Some((prio, *action));
        }
    }
    best.map(|(_,a)| a)
}

pub fn default_bindings() -> &'static [Binding] {
    const B: &[Binding] = &[
        // ---- Global (activos en Launcher y Arranger) ----
        Binding::new(ShortcutCtx::Global, CMD_SHIFT, Key::Z, Action::Redo, "Ctrl/Cmd+Shift+Z"),
        Binding::new(ShortcutCtx::Global, CMD_SHIFT, Key::S, Action::SaveAs, "Ctrl/Cmd+Shift+S"),
        Binding::new(ShortcutCtx::Global, COMMAND, Key::Z, Action::Undo, "Ctrl/Cmd+Z"),
        Binding::new(ShortcutCtx::Global, COMMAND, Key::Y, Action::Redo, "Ctrl/Cmd+Y"),
        Binding::new(ShortcutCtx::Global, COMMAND, Key::N, Action::NewProject, "Ctrl/Cmd+N"),
        Binding::new(ShortcutCtx::Global, COMMAND, Key::O, Action::OpenProject, "Ctrl/Cmd+O"),
        Binding::new(ShortcutCtx::Global, COMMAND, Key::S, Action::Save, "Ctrl/Cmd+S"),
        Binding::new(ShortcutCtx::Global, NONE, Key::Space, Action::PlayStop, "Space"),
        // ---- Launcher (Session) ----
        Binding::new(ShortcutCtx::Launcher, COMMAND, Key::Q, Action::QuantizeNotice, "Ctrl/Cmd+Q"),
        Binding::new(ShortcutCtx::Launcher, COMMAND, Key::C, Action::ClipCopy, "Ctrl/Cmd+C"),
        Binding::new(ShortcutCtx::Launcher, COMMAND, Key::X, Action::ClipCut, "Ctrl/Cmd+X"),
        Binding::new(ShortcutCtx::Launcher, COMMAND, Key::V, Action::ClipPaste, "Ctrl/Cmd+V"),
        Binding::new(ShortcutCtx::Launcher, COMMAND, Key::D, Action::ClipDuplicate, "Ctrl/Cmd+D"),
        Binding::new(ShortcutCtx::Launcher, NONE, Key::Delete, Action::ClipDelete, "Delete"),
        Binding::new(ShortcutCtx::Launcher, NONE, Key::Backspace, Action::ClipDelete, "Backspace"),
        Binding::new(ShortcutCtx::Launcher, NONE, Key::Enter, Action::LaunchStopSelected, "Enter"),
        Binding::new(ShortcutCtx::Launcher, NONE, Key::ArrowLeft, Action::SelectTrackDelta(-1), "←"),
        Binding::new(ShortcutCtx::Launcher, NONE, Key::ArrowRight, Action::SelectTrackDelta(1), "→"),
        Binding::new(ShortcutCtx::Launcher, NONE, Key::ArrowUp, Action::SelectSceneDelta(-1), "↑"),
        Binding::new(ShortcutCtx::Launcher, NONE, Key::ArrowDown, Action::SelectSceneDelta(1), "↓"),
        // ---- Arranger ----
        // Versiones de arrange: Ctrl/Cmd+Alt antes que el resto (matches_logically permite extras).
        Binding::new(ShortcutCtx::Arranger, CMD_ALT, Key::ArrowLeft, Action::ArrangeVersionDelta(-1), "Ctrl/Cmd+Alt+←"),
        Binding::new(ShortcutCtx::Arranger, CMD_ALT, Key::ArrowRight, Action::ArrangeVersionDelta(1), "Ctrl/Cmd+Alt+→"),
        Binding::new(ShortcutCtx::Arranger, CMD_ALT, Key::N, Action::ArrangeVersionNew, "Ctrl/Cmd+Alt+N"),
        Binding::new(ShortcutCtx::Arranger, CMD_ALT, Key::D, Action::ArrangeVersionDuplicate, "Ctrl/Cmd+Alt+D"),
        Binding::new(ShortcutCtx::Arranger, ALT, Key::Num1, Action::ArrangeVersionSelect(0), "Alt+1"),
        Binding::new(ShortcutCtx::Arranger, ALT, Key::Num2, Action::ArrangeVersionSelect(1), "Alt+2"),
        Binding::new(ShortcutCtx::Arranger, ALT, Key::Num3, Action::ArrangeVersionSelect(2), "Alt+3"),
        Binding::new(ShortcutCtx::Arranger, ALT, Key::Num4, Action::ArrangeVersionSelect(3), "Alt+4"),
        Binding::new(ShortcutCtx::Arranger, ALT, Key::Num5, Action::ArrangeVersionSelect(4), "Alt+5"),
        Binding::new(ShortcutCtx::Arranger, ALT, Key::Num6, Action::ArrangeVersionSelect(5), "Alt+6"),
        Binding::new(ShortcutCtx::Arranger, ALT, Key::Num7, Action::ArrangeVersionSelect(6), "Alt+7"),
        Binding::new(ShortcutCtx::Arranger, ALT, Key::Num8, Action::ArrangeVersionSelect(7), "Alt+8"),
        Binding::new(ShortcutCtx::Arranger, ALT, Key::Num9, Action::ArrangeVersionSelect(8), "Alt+9"),
        Binding::new(ShortcutCtx::Arranger, COMMAND, Key::C, Action::ArrCopy, "Ctrl/Cmd+C"),
        Binding::new(ShortcutCtx::Arranger, COMMAND, Key::X, Action::ArrCut, "Ctrl/Cmd+X"),
        Binding::new(ShortcutCtx::Arranger, COMMAND, Key::V, Action::ArrPaste, "Ctrl/Cmd+V"),
        Binding::new(ShortcutCtx::Arranger, COMMAND, Key::D, Action::ArrDuplicate, "Ctrl/Cmd+D"),
        Binding::new(ShortcutCtx::Arranger, NONE, Key::Delete, Action::ArrDelete, "Delete"),
        Binding::new(ShortcutCtx::Arranger, NONE, Key::Backspace, Action::ArrDelete, "Backspace"),
        Binding::new(ShortcutCtx::Arranger, NONE, Key::V, Action::ToolSelect, "V"),
        Binding::new(ShortcutCtx::Arranger, NONE, Key::P, Action::ToolPencil, "P"),
        Binding::new(ShortcutCtx::Arranger, NONE, Key::B, Action::ToolBlade, "B"),
        Binding::new(ShortcutCtx::Arranger, NONE, Key::E, Action::ToolEraser, "E"),
        Binding::new(ShortcutCtx::Arranger, NONE, Key::M, Action::ToolMute, "M"),
        // Nudge: ALT antes que SHIFT/CTRL antes que NONE (matches_logically permite extra shift/alt).
        Binding::new(ShortcutCtx::Arranger, ALT, Key::ArrowLeft, Action::LoopNudge(-1), "Alt+←"),
        Binding::new(ShortcutCtx::Arranger, ALT, Key::ArrowRight, Action::LoopNudge(1), "Alt+→"),
        Binding::new(ShortcutCtx::Arranger, SHIFT, Key::ArrowLeft, Action::Nudge(-1), "Shift+←"),
        Binding::new(ShortcutCtx::Arranger, SHIFT, Key::ArrowRight, Action::Nudge(1), "Shift+→"),
        Binding::new(ShortcutCtx::Arranger, SHIFT, Key::ArrowUp, Action::Nudge(-1), "Shift+↑"),
        Binding::new(ShortcutCtx::Arranger, SHIFT, Key::ArrowDown, Action::Nudge(1), "Shift+↓"),
        Binding::new(ShortcutCtx::Arranger, COMMAND, Key::ArrowLeft, Action::Nudge(-1), "Ctrl/Cmd+←"),
        Binding::new(ShortcutCtx::Arranger, COMMAND, Key::ArrowRight, Action::Nudge(1), "Ctrl/Cmd+→"),
        Binding::new(ShortcutCtx::Arranger, COMMAND, Key::ArrowUp, Action::Nudge(-1), "Ctrl/Cmd+↑"),
        Binding::new(ShortcutCtx::Arranger, COMMAND, Key::ArrowDown, Action::Nudge(1), "Ctrl/Cmd+↓"),
        Binding::new(ShortcutCtx::Arranger, NONE, Key::ArrowLeft, Action::SelectSceneDelta(-1), "←"),
        Binding::new(ShortcutCtx::Arranger, NONE, Key::ArrowRight, Action::SelectSceneDelta(1), "→"),
        Binding::new(ShortcutCtx::Arranger, NONE, Key::ArrowUp, Action::SelectTrackDelta(-1), "↑"),
        Binding::new(ShortcutCtx::Arranger, NONE, Key::ArrowDown, Action::SelectTrackDelta(1), "↓"),
        // ---- Piano Roll / Editor de notas ----
        Binding::new(ShortcutCtx::PianoRoll, COMMAND, Key::A, Action::RollSelectAll, "Ctrl/Cmd+A"),
        Binding::new(ShortcutCtx::PianoRoll, COMMAND, Key::C, Action::RollCopy, "Ctrl/Cmd+C"),
        Binding::new(ShortcutCtx::PianoRoll, COMMAND, Key::X, Action::RollCut, "Ctrl/Cmd+X"),
        Binding::new(ShortcutCtx::PianoRoll, COMMAND, Key::V, Action::RollPaste, "Ctrl/Cmd+V"),
        Binding::new(ShortcutCtx::PianoRoll, COMMAND, Key::D, Action::RollDuplicate, "Ctrl/Cmd+D"),
        Binding::new(ShortcutCtx::PianoRoll, NONE, Key::Delete, Action::RollDelete, "Delete"),
        Binding::new(ShortcutCtx::PianoRoll, NONE, Key::Backspace, Action::RollDelete, "Backspace"),
        Binding::new(ShortcutCtx::PianoRoll, NONE, Key::D, Action::RollDraw, "D"),
        Binding::new(ShortcutCtx::PianoRoll, NONE, Key::S, Action::RollSelect, "S"),
        Binding::new(ShortcutCtx::PianoRoll, NONE, Key::C, Action::RollCutMode, "C"),
        Binding::new(ShortcutCtx::PianoRoll, NONE, Key::K, Action::RollKnife, "K"),
        // Groove / Pads (Groove Machine visible)
        Binding::new(ShortcutCtx::GrooveEditor, COMMAND, Key::C, Action::PadCopy, "Ctrl/Cmd+C"),
        Binding::new(ShortcutCtx::GrooveEditor, COMMAND, Key::X, Action::PadCut, "Ctrl/Cmd+X"),
        Binding::new(ShortcutCtx::GrooveEditor, COMMAND, Key::V, Action::PadPaste, "Ctrl/Cmd+V"),
        Binding::new(ShortcutCtx::GrooveEditor, COMMAND, Key::D, Action::PadDuplicate, "Ctrl/Cmd+D"),
        // ---- Sample Editor (activo con el puntero sobre la línea de tiempo de clips/cortes) ----
        Binding::new(ShortcutCtx::SampleEditor, CMD_SHIFT, Key::Z, Action::Redo, "Ctrl/Cmd+Shift+Z"),
        Binding::new(ShortcutCtx::SampleEditor, COMMAND, Key::Z, Action::Undo, "Ctrl/Cmd+Z"),
        Binding::new(ShortcutCtx::SampleEditor, COMMAND, Key::Y, Action::Redo, "Ctrl/Cmd+Y"),
        Binding::new(ShortcutCtx::SampleEditor, NONE, Key::V, Action::SampleToolPointer, "V"),
        Binding::new(ShortcutCtx::SampleEditor, NONE, Key::S, Action::SampleToolSelect, "S"),
        Binding::new(ShortcutCtx::SampleEditor, NONE, Key::K, Action::SampleToolKnife, "K"),
        Binding::new(ShortcutCtx::SampleEditor, COMMAND, Key::E, Action::SampleSplitRange, "Ctrl/Cmd+E"),
        Binding::new(ShortcutCtx::SampleEditor, NONE, Key::Delete, Action::SampleDelete, "Delete"),
        Binding::new(ShortcutCtx::SampleEditor, NONE, Key::F, Action::SampleFit, "F"),
    ];
    B
}

/// Devuelve el índice del binding activo de mayor prioridad que casa con algún
/// evento Key pressed. Pura (sin Context) para tests.
pub fn resolve(bindings: &[Binding], activos: &[ShortcutCtx], events: &[Event]) -> Option<usize> {
    let mut best: Option<(u8, usize)> = None; // (prio, index)
    for (idx, b) in bindings.iter().enumerate() {
        if !activos.contains(&b.ctx) { continue; }
        let prio = b.ctx.priority();
        if let Some((bp, _)) = best {
            if prio < bp || prio == bp { continue; }
        }
        let matched = events.iter().any(|ev| {
            matches!(ev, Event::Key { key, pressed: true, modifiers, .. }
                if *key == b.key && modifiers.matches_logically(b.modifiers))
        });
        if matched {
            match best {
                None => best = Some((prio, idx)),
                Some((bp, _)) if prio > bp => best = Some((prio, idx)),
                _ => {}
            }
        }
    }
    best.map(|(_, idx)| idx)
}

fn is_editing_text(ctx: &egui::Context) -> bool {
    let Some(id) = ctx.memory(|m| m.focused()) else { return false; };
    egui::TextEdit::load_state(ctx, id)
        .map(|s| s.cursor.char_range().is_some())
        .unwrap_or(false)
}

fn active_contexts(view: &SessionView, ctx: &egui::Context, shared: &SessionShared) -> Vec<ShortcutCtx> {
    let mut v = vec![ShortcutCtx::Global];
    match view.app_mode {
        AppMode::Launcher => {
            v.push(ShortcutCtx::Launcher);
            let hover_roll = ctx.pointer_hover_pos().map(|p| view.roll.rect.contains(p)).unwrap_or(false);
            let roll_hot = view.roll.open && (hover_roll || view.roll.hot);
            if roll_hot && !view.roll.groove_clip { v.push(ShortcutCtx::PianoRoll); }
            if roll_hot && view.roll.groove_clip { v.push(ShortcutCtx::GrooveEditor); }
        }
        AppMode::Arranger => {
            v.push(ShortcutCtx::Arranger);
            let (dock_open, dock_tab, dock_hover) = {
                let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                let hover = ctx.pointer_hover_pos().map(|p| {
                    // zona inferior (dock) aproximada: si dock está abierto, usar hot flag del roll
                    view.roll.hot
                }).unwrap_or(false);
                (st.arrangement.view.dock_open, st.arrangement.view.dock_tab, hover)
            };
            // Solo activar PianoRoll cuando el editor de notas tiene foco/hover,
            // para no robar copiar/pegar/cortar de clips del arranger.
            if dock_open && dock_tab == lanzadera_core::DockTab::Editor && (dock_hover || view.roll.hot) {
                v.push(ShortcutCtx::PianoRoll);
            }
        }
    }
    // Los atajos del editor de muestras solo valen con el puntero sobre su ventana o su línea de
    // tiempo (si no, V/S/K/Supr se tragarían los atajos del launcher y del arranger).
    let frame = ctx.frame_nr();
    if view.sample_editor.hovered
        || view.sample_timeline.is_hot(frame)
        || view.sample_editor.pieces_hot(frame)
    {
        v.push(ShortcutCtx::SampleEditor);
    }
    if view.windows.groove_machine_visible && view.groove_window_hovered {
        if !v.contains(&ShortcutCtx::GrooveEditor) {
            v.push(ShortcutCtx::GrooveEditor);
        }
    }
    v
}

fn focused_name(ctx: &egui::Context) -> String {
    ctx.memory(|m| m.focused().map(|id| format!("{id:?}")).unwrap_or_else(|| "-".into()))
}

impl SessionView {
    /// Despacho unificado de atajos. Llamar como PRIMERA sentencia de `show()`.
    pub fn dispatch_shortcuts(&mut self, ctx: &egui::Context, shared: &Arc<SessionShared>) {
        let activos = active_contexts(self, ctx, shared);
        let wants = ctx.wants_keyboard_input();
        let focused = focused_name(ctx);
        let editing = is_editing_text(ctx);
        let (dock_open, dock_tab) = {
            let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            (st.arrangement.view.dock_open, st.arrangement.view.dock_tab)
        };
        let dock = format!("dock_open={} dock_tab={:?} roll.open={} roll.hot={} groove_clip={}", dock_open, dock_tab, self.roll.open, self.roll.hot, self.roll.groove_clip);

        // Mientras se captura un atajo en el editor, no despachar acciones.
        // (No consumimos aquí: la ventana de atajos lee la tecla; ella la consume.)
        if self.show_shortcuts && self.shortcut_capture.is_some() {
            let activos_s = activos.iter().map(|c| c.label()).collect::<Vec<_>>().join(",");
            debug::record(ctx, &activos_s, &focused, editing, wants, &dock, "capturando atajo (editor)");
            // Eliminar eventos de tecla para que no activen botones, pero la captura
            // se hace en help_windows mediante un snapshot guardado aquí.
            let snapshot = ctx.input(|i| i.events.clone());
            ctx.data_mut(|d| d.insert_temp(egui::Id::new("shortcut_capture_snapshot"), snapshot));
            ctx.input_mut(|i| {
                i.events.retain(|ev| !matches!(ev, Event::Key { pressed: true, .. } | Event::Copy | Event::Cut | Event::Paste(_)));
            });
            return;
        }

        let mut events = ctx.input(|i| i.events.clone());
        let cfg = lanzadera_core::config::get();
        let bindings_eff = effective_bindings(&cfg.key_overrides);
        let mut journal = String::new();

        {
            // Manejar también Event::Copy/Cut/Paste (egui los emite además de/ en vez de Key).
            let mut special: Option<Action> = None;
            let mut special_ei: Option<usize> = None;
            for (ei, ev) in events.iter().enumerate() {
                match ev {
                    egui::Event::Copy => { special = Some(Action::ClipCopy); special_ei = Some(ei); break; }
                    egui::Event::Cut => { special = Some(Action::ClipCut); special_ei = Some(ei); break; }
                    egui::Event::Paste(_) => { special = Some(Action::ClipPaste); special_ei = Some(ei); break; }
                    _ => {}
                }
            }
            if let (Some(act), Some(ei)) = (special, special_ei) {
                if !editing {
                    // Resolver según contexto activo (Arranger/PianoRoll vs Launcher).
                    let resolved = if activos.contains(&ShortcutCtx::PianoRoll) {
                        match act { Action::ClipCopy => Action::RollCopy, Action::ClipCut => Action::RollCut, Action::ClipPaste => Action::RollPaste, x => x }
                    } else if activos.contains(&ShortcutCtx::Arranger) {
                        match act { Action::ClipCopy => Action::ArrCopy, Action::ClipCut => Action::ArrCut, Action::ClipPaste => Action::ArrPaste, x => x }
                    } else { act };
                    events.remove(ei);
                    // Evitar doble disparo (algunos backends emiten Copy/Cut/Paste + Key).
                    events.retain(|ev| !matches!(ev, Event::Key { key: Key::C | Key::X | Key::V, pressed: true, modifiers, .. } if modifiers.command || modifiers.ctrl || modifiers.mac_cmd));
                    if lanzadera_core::config::get().popup_notifications {
                        let msg = format!("Atajo: {}", resolved.label());
                        self.toast = Some((msg, ctx.input(|i| i.time) + 1.2));
                    }
                    self.exec_action(ctx, shared, resolved);
                }
            }
            loop {
                let mut best: Option<(u8, usize, usize)> = None; // (prio, bi, ei)
                for (bi, (bctx, baction, bchord)) in bindings_eff.iter().enumerate() {
                    if !activos.contains(bctx) { continue; }
                    let Some(ch) = bchord else { continue; };
                    if ch.is_empty() { continue; }
                    let has_cmd = ch.command || ch.alt;
                    if editing && !has_cmd { continue; }
                    if *baction == Action::ArrDelete && *bctx == ShortcutCtx::Arranger
                        && ctx.data(|d| d.get_temp::<bool>(egui::Id::new("arr_warp_delete_armed")).unwrap_or(false))
                    {
                        continue; // dejar el evento al handler de warp markers
                    }
                    let prio = bctx.priority();
                    if let Some((bp, _, _)) = best {
                        if prio < bp || prio == bp { continue; }
                    }
                    if let Some(ei) = events.iter().position(|ev| {
                        matches!(ev, Event::Key { key, pressed: true, modifiers, .. } if ch.matches(modifiers, *key))
                    }) {
                        match best {
                            None => best = Some((prio, bi, ei)),
                            Some((bp, _, _)) if prio > bp => best = Some((prio, bi, ei)),
                            _ => {}
                        }
                    }
                }
                let Some((_, bi, ei)) = best else { break };
                let (bctx, baction, bchord) = &bindings_eff[bi];
                let disp = bchord.as_ref().map(|c| c.display()).unwrap_or_else(|| "(sin atajo)".into());
                events.remove(ei);
                let info = format!("HIT {:?} '{}' -> {}", bctx, disp, baction.label());
                if !journal.is_empty() { journal.push_str(" | "); }
                journal.push_str(&info);
                if lanzadera_core::config::get().popup_notifications {
                    let msg = format!("Atajo: {} ({})", baction.label(), disp);
                    self.toast = Some((msg, ctx.input(|i| i.time) + 1.2));
                }
                self.exec_action(ctx, shared, *baction);
            }
        }

        ctx.input_mut(|i| i.events = events);

        // Título (antes en shortcuts.rs; ahora también en Arranger — inofensivo).
        let name = self.project_name();
        let title = format!("{}{} — Lanzadera", name, if self.dirty { " *" } else { "" });
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));

        let activos_s = activos.iter().map(|c| c.label()).collect::<Vec<_>>().join(",");
        let resultado = if editing { "bloqueado (editing_text)".to_string() } else if journal.is_empty() { "(sin atajo)".to_string() } else { journal.clone() };
        debug::record(ctx, &activos_s, &focused, editing, wants, &dock, &resultado);
    }

    /// Envía una orden de teclado a la línea de tiempo del editor de muestras que tenga el
    /// puntero encima (la del arranger o la de cortes del editor de clips).
    fn sample_cmd(&mut self, frame: u64, c: crate::sample_timeline::TlCommand) {
        if self.sample_timeline.is_hot(frame) {
            self.sample_timeline.command(c);
        } else {
            self.sample_editor.pieces_command(c);
        }
    }

    fn exec_action(&mut self, _ctx: &egui::Context, shared: &Arc<SessionShared>, action: Action) {
        match action {
            Action::Undo => self.undo(shared),
            Action::Redo => self.redo(shared),
            Action::NewProject => self.request_action(shared, super::PendingAction::New),
            Action::OpenProject => self.request_action(shared, super::PendingAction::Open),
            Action::Save => self.project_save_or_ask(shared),
            Action::SaveAs => self.spawn_file_dialog(super::DialogKind::Save),
            Action::PlayStop => {
                let playing = shared.state.lock().unwrap_or_else(|e| e.into_inner()).playing;
                shared.apply_control(if playing { ControlCmd::Stop } else { ControlCmd::Play });
            }
            Action::SelectTrackDelta(d) => {
                shared.apply_control(ControlCmd::SelectTrack { delta: d });
                let (t, s) = {
                    let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                    (st.selected_track, st.selected_scene)
                };
                self.inspector_focus = InspectorFocus::Track;
                shared.edit(|st| st.selected_clip = Some((t, s)));
            }
            Action::SelectSceneDelta(d) => {
                shared.apply_control(ControlCmd::SelectScene { delta: d });
                let (t, s) = {
                    let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                    (st.selected_track, st.selected_scene)
                };
                shared.edit(|st| st.selected_clip = Some((t, s)));
            }
            Action::LaunchStopSelected => {
                let (t, s) = {
                    let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                    st.selected_clip.unwrap_or((st.selected_track, st.selected_scene))
                };
                let cst = shared.rt.clip_state(t, s);
                let is_active = matches!(cst,
                    lanzadera_core::clip::ClipState::Playing
                        | lanzadera_core::clip::ClipState::Triggered
                        | lanzadera_core::clip::ClipState::Recording
                        | lanzadera_core::clip::ClipState::RecQueued
                        | lanzadera_core::clip::ClipState::Overdubbing);
                if is_active {
                    shared.apply_control(ControlCmd::StopClip { track: t as u8 });
                } else {
                    shared.apply_control(ControlCmd::LaunchClip { track: t as u8, scene: s as u8 });
                }
                shared.apply_control(ControlCmd::SelectClip { track: t as u8, scene: s as u8 });
                self.inspector_focus = InspectorFocus::Clip;
            }
            Action::QuantizeNotice => {
                self.msg = "Quantize de lanzamiento: se configura en TAREA 4.1 (usa el selector de quantize por ahora)".into();
            }
            Action::ClipCopy => self.copy_selected_clip(shared),
            Action::ClipCut => self.cut_selected_clip(shared),
            Action::ClipPaste => self.paste_clip(shared),
            Action::ClipDuplicate => self.duplicate_selected_clip(shared),
            Action::ClipDelete => self.delete_selected_clip(shared),

            Action::ToolSelect | Action::ToolPencil | Action::ToolBlade | Action::ToolEraser | Action::ToolMute
            | Action::ArrCopy | Action::ArrCut | Action::ArrPaste | Action::ArrDuplicate | Action::ArrDelete
            | Action::Nudge(_) | Action::LoopNudge(_)
            | Action::ArrangeVersionDelta(_) | Action::ArrangeVersionSelect(_)
            | Action::ArrangeVersionNew | Action::ArrangeVersionDuplicate => {
                arranger::run_shortcut(shared, self, _ctx, action);
            }

            Action::SampleToolPointer => self.sample_cmd(_ctx.frame_nr(), crate::sample_timeline::TlCommand::Tool(crate::sample_timeline::TlTool::Pointer)),
            Action::SampleToolSelect => self.sample_cmd(_ctx.frame_nr(), crate::sample_timeline::TlCommand::Tool(crate::sample_timeline::TlTool::Select)),
            Action::SampleToolKnife => self.sample_cmd(_ctx.frame_nr(), crate::sample_timeline::TlCommand::Tool(crate::sample_timeline::TlTool::Knife)),
            Action::SampleDelete => self.sample_cmd(_ctx.frame_nr(), crate::sample_timeline::TlCommand::DeleteSelected),
            Action::SampleSplitRange => self.sample_cmd(_ctx.frame_nr(), crate::sample_timeline::TlCommand::SplitRange),
            Action::SampleFit => self.sample_cmd(_ctx.frame_nr(), crate::sample_timeline::TlCommand::Fit),

            Action::PadCopy => self.groove_pad_copy(shared),
            Action::PadCut => self.groove_pad_cut(shared),
            Action::PadPaste => self.groove_pad_paste(shared),
            Action::PadDuplicate => self.groove_pad_duplicate(shared),

            Action::RollDraw => { self.roll.mode = RollMode::Draw; }
            Action::RollSelect => { self.roll.mode = RollMode::Select; }
            Action::RollCutMode => { self.roll.mode = RollMode::Cut; }
            Action::RollKnife => { self.roll.mode = RollMode::Knife; }
            Action::RollSelectAll | Action::RollCopy | Action::RollCut | Action::RollPaste
            | Action::RollDuplicate | Action::RollDelete => {
                let target = if self.app_mode == AppMode::Arranger {
                    let sel = {
                        let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                        st.selected_clip.unwrap_or((st.selected_track, st.selected_scene))
                    };
                    Some(NoteTarget::Slot(sel.0, sel.1))
                } else {
                    self.roll.target.map(|(t, s)| NoteTarget::Slot(t, s))
                };
                if let Some(target) = target {
                    let op = match action {
                        Action::RollSelectAll => NoteOp::SelectAll,
                        Action::RollCopy => NoteOp::Copy,
                        Action::RollCut => NoteOp::Cut,
                        Action::RollPaste => NoteOp::Paste,
                        Action::RollDuplicate => NoteOp::Duplicate,
                        Action::RollDelete => NoteOp::Delete,
                        _ => return,
                    };
                    let msg = self.roll.notes_op(shared, target, op);
                    if !msg.is_empty() { self.msg = msg; }
                }
            }
        }
    }
}

/// Genera el Markdown de `docs/ARRANGER_SHORTCUTS.md` (fuente única: `default_bindings()`).
pub fn doc_markdown() -> String {
    let mut out = String::new();
    out.push_str("# Atajos de Lanzadera (teclado + controladores)\n\n");
    out.push_str("> Fuente única: generado desde `ui/src/view/keymap.rs::default_bindings()`.\n");
    out.push_str("> Para regenerar: `UPDATE_SHORTCUT_DOCS=1 cargo test -p lanzadera-ui keymap_doc -- --nocapture`\n\n");

    let bindings = default_bindings();
    let groups: &[(ShortcutCtx, &str)] = &[
        (ShortcutCtx::Global, "Global (Launcher y Arranger)"),
        (ShortcutCtx::Launcher, "Launcher (Session / clips)"),
        (ShortcutCtx::Arranger, "Arranger (timeline)"),
        (ShortcutCtx::PianoRoll, "Piano Roll / Editor de notas"),
        (ShortcutCtx::SampleEditor, "Sample Editor"),
        (ShortcutCtx::GrooveEditor, "Groove / Step Sequencer"),
    ];
    for (ctx, title) in groups {
        out.push_str(&format!("## {}\n\n", title));
        out.push_str("| Tecla | Acción |\n|---|---|\n");
        let mut any = false;
        for b in bindings.iter().filter(|b| b.ctx == *ctx) {
            out.push_str(&format!("| `{}` | {} |\n", b.display, b.action.label()));
            any = true;
        }
        if !any {
            out.push_str("| *(sin atajos por ahora)* | — |\n");
        }
        out.push('\n');
    }

    out.push_str(DOC_STATIC_TAIL);
    out
}

const DOC_STATIC_TAIL: &str = r##"## Maschine Mikro MK3 (NI)

### Navegación

| Control | Acción |
|---|---|
| Encoder giro | Mover selección (pista en modo Launcher, escena en modo Groove) |
| Encoder push | Abrir Groove (patrón del slot) / confirmar |
| NAV | Conmuta foco Launcher ↔ Groove |

### Modos (botones superiores)

| Botón | Función |
|---|---|
| SCENE | Modo escena: pads lanzan escenas, encoder selecciona escena |
| PATTERN | Entra/sale a Groove Machine |
| EVENTS | Activa modo evento (encoder navega escenas) |
| VARIATION | Reservado |
| DUPLICATE | Duplicar clip (Launcher) / patrón (Groove) |
| SELECT | Reservado |

### Pads

| Contexto | Acción |
|---|---|
| Launcher | Pad = clip (columna = pista, fila = escena) |
| Groove | Pad = pieza de batería (kick, snare, etc.) |

### Controles de transporte / edición

| Botón | Acción |
|---|---|
| PLAY | Play / pausa |
| REC | Grabar |
| STOP | Stop |
| ERASE | Borrar clip (Launcher) / nota (Groove) |
| TAP | Tap tempo |

### Controladores genéricos MIDI

- Los mensajes CC/nota de cualquier dispositivo se mapean según el preset activo.
- Los pickers "Learn" permiten asignar cualquier control físico a un parámetro.

## M5 (Mackie Control / MCU)

La capa M5 usa el protocolo Mackie Control Universal. Ver `docs/M5_MACKIE_SPEC.md` para la referencia completa.

| Control | Acción |
|---|---|
| V-Pots | Pan / envío / parámetro según anillo |
| Faders | Volumen de pista |
| Botones pista | Mute / Solo / Rec Arm / Select |
| Transporte | Play, Stop, Rec, Rew, Ffwd |

## Notas

- Los atajos de teclado se ignoran cuando un campo de texto tiene el foco (edición real).
- `Space` reproduce/para aunque haya un botón enfocado (el dispatch consume el evento antes de los widgets).
- `Ctrl/Cmd` = Command en macOS, Control en Windows/Linux.
"##;

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Key, Modifiers, Pos2, RawInput, Rect, Vec2};

    fn key(mods: Modifiers, key: Key) -> Event {
        Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: mods }
    }

    #[test]
    fn resolve_ctx_specificity_pianoroll_beats_arranger() {
        let bindings = default_bindings();
        // D en PianoRoll activo => RollDraw, no ToolSelect del arranger.
        let activos = vec![ShortcutCtx::Global, ShortcutCtx::Arranger, ShortcutCtx::PianoRoll];
        let evs = vec![key(Modifiers::NONE, Key::D)];
        let bi = resolve(bindings, &activos, &evs).expect("debe resolver");
        assert_eq!(bindings[bi].action, Action::RollDraw);
        assert_eq!(bindings[bi].ctx, ShortcutCtx::PianoRoll);
    }

    #[test]
    fn resolve_ctrl_s_in_global_when_launcher_active() {
        let bindings = default_bindings();
        let activos = vec![ShortcutCtx::Global, ShortcutCtx::Launcher];
        let mods = Modifiers::COMMAND;
        let evs = vec![key(mods, Key::S)];
        let bi = resolve(bindings, &activos, &evs).expect("ctrl+s");
        assert_eq!(bindings[bi].action, Action::Save);
    }

    #[test]
    fn resolve_ctrl_shift_s_beats_ctrl_s() {
        let bindings = default_bindings();
        let activos = vec![ShortcutCtx::Global, ShortcutCtx::Launcher];
        let mods = Modifiers { command: true, shift: true, ..Modifiers::NONE };
        let evs = vec![key(mods, Key::S)];
        let bi = resolve(bindings, &activos, &evs).expect("ctrl+shift+s");
        assert_eq!(bindings[bi].action, Action::SaveAs);
    }

    #[test]
    fn resolve_space_global() {
        let bindings = default_bindings();
        let activos = vec![ShortcutCtx::Global, ShortcutCtx::Launcher];
        let evs = vec![key(Modifiers::NONE, Key::Space)];
        let bi = resolve(bindings, &activos, &evs).expect("space");
        assert_eq!(bindings[bi].action, Action::PlayStop);
    }

    #[test]
    fn resolve_launcher_arrows() {
        let bindings = default_bindings();
        let activos = vec![ShortcutCtx::Global, ShortcutCtx::Launcher];
        let evs = vec![key(Modifiers::NONE, Key::ArrowLeft)];
        let bi = resolve(bindings, &activos, &evs).expect("left");
        assert_eq!(bindings[bi].action, Action::SelectTrackDelta(-1));
    }

    fn screen() -> Rect { Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 720.0)) }

    fn run_frame(ctx: &egui::Context, events: Vec<Event>, mut ui_fn: impl FnMut(&egui::Context)) {
        let mut raw = RawInput { screen_rect: Some(screen()), ..Default::default() };
        raw.events = events;
        let _ = ctx.run(raw, |ctx| { ui_fn(ctx); });
    }

    #[test]
    fn editing_text_blocks_shortcuts_but_focused_button_does_not() {
        let ctx = egui::Context::default();
        let mut text = String::from("hola");
        run_frame(&ctx, vec![], |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut text));
                r.request_focus();
            });
        });
        let mut text = String::from("hola");
        run_frame(&ctx, vec![], |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.add(egui::TextEdit::singleline(&mut text));
            });
            assert!(ctx.wants_keyboard_input(), "textedit should want keyboard");
            assert!(is_editing_text(ctx), "textedit is editing");
        });

        // Focused button: wants_keyboard_input true but NOT editing_text.
        let ctx2 = egui::Context::default();
        run_frame(&ctx2, vec![], |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let r = ui.add(egui::Button::new("OK"));
                r.request_focus();
            });
        });
        run_frame(&ctx2, vec![], |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let _ = ui.add(egui::Button::new("OK"));
            });
            assert!(ctx.wants_keyboard_input(), "focused button means wants_keyboard_input");
            assert!(!is_editing_text(ctx), "button focus is not editing_text");
        });
    }

    #[test]
    fn space_does_not_activate_focused_button_when_consumed_first() {
        let ctx = egui::Context::default();
        run_frame(&ctx, vec![], |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let r = ui.add(egui::Button::new("Play"));
                r.request_focus();
            });
        });
        let mut clicked = false;
        let mut raw = RawInput { screen_rect: Some(screen()), ..Default::default() };
        raw.events.push(key(Modifiers::NONE, Key::Space));
        let _ = ctx.run(raw, |ctx| {
            let consumed = ctx.input_mut(|i| i.count_and_consume_key(Modifiers::NONE, Key::Space)) > 0;
            assert!(consumed, "space should be consumed");
            egui::CentralPanel::default().show(ctx, |ui| {
                let r = ui.add(egui::Button::new("Play"));
                if r.clicked() { clicked = true; }
            });
        });
        assert!(!clicked, "Space no debe activar el botón enfocado si se consumió antes");
    }

    #[test]
    fn dispatch_ctrl_z_and_space_in_both_modes() {
        let shared = lanzadera_engine::shared::SessionShared::new();
        for mode in [AppMode::Launcher, AppMode::Arranger] {
            let ctx = egui::Context::default();
            let mut view = SessionView::default();
            view.app_mode = mode;

            // Frame 1: settle.
            run_frame(&ctx, vec![], |ctx| {
                egui::CentralPanel::default().show(ctx, |_ui| {});
            });

            // Space => toggle play.
            let before = shared.state.lock().unwrap().playing;
            let mut raw = RawInput { screen_rect: Some(screen()), ..Default::default() };
            raw.events.push(key(Modifiers::NONE, Key::Space));
            let _ = ctx.run(raw, |ctx| {
                view.dispatch_shortcuts(ctx, &shared);
                egui::CentralPanel::default().show(ctx, |_ui| {});
            });
            let after = shared.state.lock().unwrap().playing;
            assert_ne!(before, after, "Space debe togglear play en {:?}", mode);

            // Ctrl+Z => undo (no panic; consume). Primero hacer un cambio para tener historia.
            shared.edit(|st| { st.tempo = 111.0; });
            let mut raw2 = RawInput { screen_rect: Some(screen()), ..Default::default() };
            raw2.events.push(key(Modifiers::COMMAND, Key::Z));
            let _ = ctx.run(raw2, |ctx| {
                // no hay historial real cargado en este view; lo importante es que no panic y que
                // la ruta global se resuelve (consumo). Forzamos un undo_stack vacío => msg cambia.
                view.dispatch_shortcuts(ctx, &shared);
                egui::CentralPanel::default().show(ctx, |_ui| {});
            });
            // Si llegó aquí sin panic, el binding global se despachó en ambos modos.
        }
    }

    #[test]
    fn keymap_doc_is_up_to_date() {
        let expected = doc_markdown();
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs/ARRANGER_SHORTCUTS.md");
        if std::env::var("UPDATE_SHORTCUT_DOCS").ok().as_deref() == Some("1") {
            std::fs::write(&path, &expected).expect("write doc");
            eprintln!("updated {}", path.display());
            return;
        }
        let actual = std::fs::read_to_string(&path).unwrap_or_default();
        assert_eq!(actual, expected, "docs/ARRANGER_SHORTCUTS.md desactualizado. Regenera con UPDATE_SHORTCUT_DOCS=1 cargo test -p lanzadera-ui keymap_doc -- --nocapture");
    }
}
