//! Editor de muestras · línea de tiempo del clip de audio (lógica Bitwig).
//!
//! Muestra, sobre la rejilla de compases, los clips de audio de la pista que usan la misma
//! muestra (los trozos que quedan al cortar). Permite, igual que el piano roll con las notas:
//!   · Puntero: seleccionar, mover (ajustado a la rejilla) y estirar/reducir desde los bordes
//!     (el cursor cambia a ↔ al acercarse a un borde).
//!   · Selección: arrastrar un rango de tiempo; «Dividir en selección» lo separa en un clip.
//!   · Cuchillo: clic sobre un clip lo corta en ese punto (ajustado a la rejilla).
//! Cabecera con el diseño del piano roll: título dorado, botones de herramienta con tooltip
//! «nombre (atajo)», franja de ayuda y separador.
//!
//! El módulo no toca el modelo: devuelve `TlAction` y quien lo aloja (arranger) las aplica con
//! `ArrangeEdit`, de modo que entran en el historial como cualquier otra edición del arranger.
use crate::icons::Icon;
use crate::roll_ui;
use crate::theme::theme;
use egui::{pos2, vec2, Align2, Color32, FontId, Rect, Sense, Stroke};
use lanzadera_core::{PPQ, TICKS_PER_BAR};
use lanzadera_engine::shared::SampleData;

const RULER_H: f32 = 18.0;
const LANE_H: f32 = 132.0;
const EDGE_PX: f32 = 6.0;
const MIN_PPT: f32 = 0.01;
const MAX_PPT: f32 = 8.0;

const WAVE: Color32 = Color32::from_rgb(104, 174, 238);
const WAVE_MUTED: Color32 = Color32::from_rgb(86, 100, 116);
/// Barra de compás: otro color (ámbar) y más gruesa que las líneas de pulso.
const BAR_LINE: Color32 = Color32::from_rgb(214, 160, 70);
const KNIFE_COL: Color32 = Color32::from_rgb(255, 120, 100);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TlTool {
    Pointer,
    Select,
    Knife,
}

/// Un clip de audio de la pista, en coordenadas de la línea de tiempo (ticks).
#[derive(Clone, Debug)]
pub struct TlClip {
    pub id: u64,
    pub track_id: u64,
    pub name: String,
    pub start_tick: u64,
    pub length_tick: u64,
    pub content_offset_tick: u64,
    pub rate: f32,
    pub muted: bool,
}

/// Cambios que el módulo pide al arranger.
#[derive(Clone, Debug, PartialEq)]
pub enum TlAction {
    Select(u64),
    Split {
        id: u64,
        at_tick: u64,
    },
    Resize {
        id: u64,
        start_tick: u64,
        length_tick: u64,
        content_offset_tick: u64,
    },
    Move {
        id: u64,
        track_id: u64,
        start_tick: u64,
    },
    Remove(u64),
}

pub struct TlCtx<'a> {
    pub title: String,
    pub clips: &'a [TlClip],
    pub selected: Option<u64>,
    pub data: Option<&'a SampleData>,
    /// Frames de la muestra que equivalen a un tick (a rate 1.0).
    pub frames_per_tick: f64,
    /// Ajuste a la rejilla del arranger.
    pub snap: &'a dyn Fn(u64) -> u64,
    /// Cambia cuando se abre otra muestra: reencuadra la vista una vez.
    pub fit_key: u64,
}

/// Órdenes que llegan desde atajos de teclado (se aplican en el siguiente `show`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TlCommand {
    Tool(TlTool),
    DeleteSelected,
    SplitRange,
    Fit,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Zone {
    Left,
    Right,
    Body,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DragKind {
    Move,
    ResizeLeft,
    ResizeRight,
    Range,
}

#[derive(Clone, Copy)]
struct Drag {
    kind: DragKind,
    id: u64,
    track_id: u64,
    o_start: u64,
    o_len: u64,
    o_off: u64,
    press_tick: f64,
    cur_tick: f64,
    /// Longitud máxima útil (hasta el final de la muestra), solo para estirar por la derecha.
    max_len: u64,
}

pub struct SampleTimeline {
    pub tool: TlTool,
    /// El puntero está sobre la línea de tiempo (o se está arrastrando): activa el contexto de
    /// atajos «Sample Editor». Se actualiza en cada `show`.
    pub hot: bool,
    hot_frame: u64,
    pending: Vec<TlCommand>,
    ppt: f32,
    scroll_tick: f32,
    drag: Option<Drag>,
    range: Option<(u64, u64)>,
    hint: Option<(String, Option<String>)>,
    hint_last: Option<(String, Option<String>)>,
    fit_key: Option<u64>,
    pending_fit: bool,
}

impl Default for SampleTimeline {
    fn default() -> Self {
        SampleTimeline {
            tool: TlTool::Pointer,
            hot: false,
            hot_frame: 0,
            pending: Vec::new(),
            ppt: 0.1,
            scroll_tick: 0.0,
            drag: None,
            range: None,
            hint: None,
            hint_last: None,
            fit_key: None,
            pending_fit: true,
        }
    }
}

fn bar_beat(tick: u64) -> String {
    format!(
        "{}.{}",
        tick / TICKS_PER_BAR + 1,
        (tick % TICKS_PER_BAR) / PPQ as u64 + 1
    )
}

/// Geometría (inicio, longitud, offset de contenido) de un clip con el arrastre aplicado.
fn drag_geom(d: &Drag, snap: &dyn Fn(u64) -> u64) -> (u64, u64, u64) {
    let dx = d.cur_tick - d.press_tick;
    match d.kind {
        DragKind::Move => {
            let ns = snap(((d.o_start as f64 + dx).round().max(0.0)) as u64);
            (ns, d.o_len, d.o_off)
        }
        DragKind::ResizeRight => {
            let end = snap((((d.o_start + d.o_len) as f64 + dx).round().max(0.0)) as u64);
            let len = end.saturating_sub(d.o_start).max(1).min(d.max_len.max(d.o_len));
            (d.o_start, len, d.o_off)
        }
        DragKind::ResizeLeft => {
            let o_end = d.o_start + d.o_len;
            // No se puede estirar hacia la izquierda más allá del inicio de la muestra.
            let min_start = d.o_start.saturating_sub(d.o_off);
            let raw = snap(((d.o_start as f64 + dx).round().max(0.0)) as u64);
            let ns = raw.clamp(min_start, o_end.saturating_sub(1).max(min_start));
            let len = o_end.saturating_sub(ns).max(1);
            let off = (d.o_off as i64 + ns as i64 - d.o_start as i64).max(0) as u64;
            (ns, len, off)
        }
        DragKind::Range => (d.o_start, d.o_len, d.o_off),
    }
}

impl SampleTimeline {
    fn x_of(&self, rect: Rect, tick: f64) -> f32 {
        rect.left() + ((tick - self.scroll_tick as f64) * self.ppt as f64) as f32
    }

    fn tick_of(&self, rect: Rect, x: f32) -> f64 {
        (x - rect.left()) as f64 / self.ppt as f64 + self.scroll_tick as f64
    }

    fn fit(&mut self, width: f32, cx: &TlCtx) {
        let span_bar = TICKS_PER_BAR as f64;
        if cx.clips.is_empty() {
            self.scroll_tick = 0.0;
            self.ppt = (width as f64 / (span_bar * 4.0)) as f32;
        } else {
            let lo = cx.clips.iter().map(|c| c.start_tick).min().unwrap_or(0) as f64;
            let hi = cx
                .clips
                .iter()
                .map(|c| c.start_tick + c.length_tick)
                .max()
                .unwrap_or(0) as f64;
            let span = (hi - lo).max(span_bar) + span_bar;
            self.scroll_tick = (lo - span_bar * 0.5).max(0.0) as f32;
            self.ppt = (width as f64 / span) as f32;
        }
        self.ppt = self.ppt.clamp(MIN_PPT, MAX_PPT);
    }

    fn hit(&self, lane: Rect, cx: &TlCtx, pos: egui::Pos2) -> Option<(usize, Zone)> {
        if !lane.contains(pos) {
            return None;
        }
        for (i, c) in cx.clips.iter().enumerate().rev() {
            let x0 = self.x_of(lane, c.start_tick as f64);
            let x1 = self.x_of(lane, (c.start_tick + c.length_tick) as f64);
            if pos.x < x0 || pos.x > x1 {
                continue;
            }
            let wide = (x1 - x0) > EDGE_PX * 3.0;
            let zone = if wide && pos.x - x0 <= EDGE_PX {
                Zone::Left
            } else if wide && x1 - pos.x <= EDGE_PX {
                Zone::Right
            } else {
                Zone::Body
            };
            return Some((i, zone));
        }
        None
    }

    /// Corta los clips en el inicio y el final del rango marcado.
    fn split_range(&mut self, cx: &TlCtx, out: &mut Vec<TlAction>) {
        if let Some((lo, hi)) = self.range {
            // El final primero: así los dos cortes apuntan al mismo clip original.
            for c in cx.clips {
                let end = c.start_tick + c.length_tick;
                if hi > c.start_tick && hi < end {
                    out.push(TlAction::Split {
                        id: c.id,
                        at_tick: hi,
                    });
                }
                if lo > c.start_tick && lo < end {
                    out.push(TlAction::Split {
                        id: c.id,
                        at_tick: lo,
                    });
                }
            }
            self.range = None;
        }
    }

    /// ¿Estaba el puntero sobre la línea de tiempo en el fotograma anterior? (si no se dibujó
    /// hace poco, no cuenta: evita atajos pegados cuando el editor se oculta).
    pub fn is_hot(&self, frame: u64) -> bool {
        self.hot && frame.saturating_sub(self.hot_frame) <= 1
    }

    /// Encola una orden (atajo de teclado) para el siguiente `show`.
    pub fn command(&mut self, c: TlCommand) {
        self.pending.push(c);
    }

    /// Cabecera con el diseño del piano roll: título dorado · herramientas · acciones · ayuda.
    fn header(&mut self, ui: &mut egui::Ui, cx: &TlCtx, out: &mut Vec<TlAction>) {
        let sel_clip = cx
            .selected
            .and_then(|id| cx.clips.iter().find(|c| c.id == id));
        let has_range = self.range.is_some();
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing = vec2(3.0, 4.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    egui::RichText::new(&cx.title)
                        .strong()
                        .color(theme().accent_gold),
                );
                roll_ui::vsep(ui);
                for (tool, icon, name, key, help) in [
                    (
                        TlTool::Pointer,
                        Icon::Pointer,
                        "Puntero",
                        "V",
                        "selecciona, mueve el clip y estira o reduce desde los bordes (el cursor cambia a ↔)",
                    ),
                    (
                        TlTool::Select,
                        Icon::TimeSelect,
                        "Selección",
                        "S",
                        "arrastra para marcar un rango de tiempo; «Dividir en selección» lo separa",
                    ),
                    (
                        TlTool::Knife,
                        Icon::Knife,
                        "Cuchillo",
                        "K",
                        "clic sobre un clip lo corta en ese punto (ajustado a la rejilla)",
                    ),
                ] {
                    if roll_ui::tool_button(
                        ui,
                        &mut self.hint,
                        icon,
                        self.tool == tool,
                        true,
                        name,
                        Some(key),
                        help,
                        None,
                    ) {
                        self.tool = tool;
                    }
                }
                roll_ui::vsep(ui);
                if roll_ui::tool_button(
                    ui,
                    &mut self.hint,
                    Icon::Scissors,
                    false,
                    has_range,
                    "Dividir en selección",
                    Some("Ctrl+E"),
                    "corta los clips en el inicio y el final del rango marcado",
                    None,
                ) {
                    self.split_range(cx, out);
                }
                if roll_ui::tool_button(
                    ui,
                    &mut self.hint,
                    Icon::Eraser,
                    false,
                    sel_clip.is_some(),
                    "Borrar clip",
                    Some("Supr"),
                    "elimina el clip seleccionado de la línea de tiempo",
                    None,
                ) {
                    if let Some(c) = sel_clip {
                        out.push(TlAction::Remove(c.id));
                    }
                }
                roll_ui::vsep(ui);
                if roll_ui::tool_button(
                    ui,
                    &mut self.hint,
                    Icon::ZoomOut,
                    false,
                    true,
                    "Alejar",
                    Some("Ctrl+rueda"),
                    "reduce el zoom horizontal",
                    None,
                ) {
                    self.ppt = (self.ppt / 1.25).clamp(MIN_PPT, MAX_PPT);
                }
                if roll_ui::tool_button(
                    ui,
                    &mut self.hint,
                    Icon::ZoomIn,
                    false,
                    true,
                    "Acercar",
                    Some("Ctrl+rueda"),
                    "aumenta el zoom horizontal",
                    None,
                ) {
                    self.ppt = (self.ppt * 1.25).clamp(MIN_PPT, MAX_PPT);
                }
                if roll_ui::tool_button(
                    ui,
                    &mut self.hint,
                    Icon::Fit,
                    false,
                    true,
                    "Ajustar",
                    Some("F"),
                    "encuadra todos los clips de esta muestra",
                    None,
                ) {
                    self.pending_fit = true;
                }
            });
        });
        roll_ui::hint_strip(ui, &self.hint_last);
        ui.separator();
        ui.add_space(2.0);
    }

    /// Dibuja la línea de tiempo y devuelve los cambios pedidos por el usuario.
    pub fn show(&mut self, ui: &mut egui::Ui, cx: &TlCtx) -> Vec<TlAction> {
        let mut out: Vec<TlAction> = Vec::new();
        self.hint = None;
        if self.fit_key != Some(cx.fit_key) {
            self.fit_key = Some(cx.fit_key);
            self.pending_fit = true;
            self.range = None;
            self.drag = None;
        }
        self.header(ui, cx, &mut out);
        for c in std::mem::take(&mut self.pending) {
            match c {
                TlCommand::Tool(t) => self.tool = t,
                TlCommand::Fit => self.pending_fit = true,
                TlCommand::DeleteSelected => {
                    if let Some(id) = cx.selected {
                        out.push(TlAction::Remove(id));
                    }
                }
                TlCommand::SplitRange => self.split_range(cx, &mut out),
            }
        }

        let w = ui.available_width().max(160.0);
        let (rect, resp) =
            ui.allocate_exact_size(vec2(w, RULER_H + LANE_H), Sense::click_and_drag());
        let ruler = Rect::from_min_size(rect.min, vec2(w, RULER_H));
        let lane = Rect::from_min_max(pos2(rect.left(), rect.top() + RULER_H), rect.max);
        if self.pending_fit {
            self.pending_fit = false;
            self.fit(w, cx);
        }

        // ── rueda: desplazar; Ctrl+rueda: zoom alrededor del puntero ──
        if resp.hovered() {
            let (raw, ctrl) = ui.input(|i| (i.raw_scroll_delta, i.modifiers.ctrl));
            if ctrl && raw.y != 0.0 {
                let ax = resp.hover_pos().map(|p| p.x).unwrap_or(rect.center().x);
                let anchor = self.tick_of(rect, ax);
                self.ppt = (self.ppt * (1.0 + raw.y * 0.004)).clamp(MIN_PPT, MAX_PPT);
                self.scroll_tick =
                    (anchor - (ax - rect.left()) as f64 / self.ppt as f64).max(0.0) as f32;
            } else if raw.x != 0.0 || raw.y != 0.0 {
                self.scroll_tick = (self.scroll_tick - (raw.x + raw.y) / self.ppt).max(0.0);
            }
            if raw.x != 0.0 || raw.y != 0.0 {
                ui.input_mut(|i| {
                    i.smooth_scroll_delta = egui::Vec2::ZERO;
                    i.raw_scroll_delta = egui::Vec2::ZERO;
                });
            }
        }

        let p = ui.painter_at(rect);
        let pl = ui.painter_at(lane);
        p.rect_filled(ruler, 2.0, theme().surface_2);
        p.rect_filled(lane, 2.0, theme().surface_1);
        p.rect_stroke(rect, 2.0, Stroke::new(1.0, theme().border));
        self.paint_grid(&p, &pl, ruler, lane);

        // ── entrada ──
        let snap = cx.snap;
        let hover = resp.hover_pos();
        self.hot = resp.hovered() || self.drag.is_some();
        self.hot_frame = ui.ctx().frame_nr();
        let hovered_hit = hover.and_then(|h| self.hit(lane, cx, h));
        let mut cursor = egui::CursorIcon::Default;

        if resp.drag_started() {
            let origin = ui.input(|i| i.pointer.press_origin());
            if let Some(o) = origin {
                let press_tick = self.tick_of(lane, o.x);
                match self.tool {
                    TlTool::Pointer => {
                        if let Some((i, zone)) = self.hit(lane, cx, o) {
                            let c = &cx.clips[i];
                            if cx.selected != Some(c.id) {
                                out.push(TlAction::Select(c.id));
                            }
                            let rate = (c.rate as f64).max(0.0001);
                            let total_ticks = cx
                                .data
                                .map(|d| {
                                    let ch = d.channels.max(1) as usize;
                                    (d.data.len() / ch) as f64 / cx.frames_per_tick.max(1e-9)
                                })
                                .unwrap_or(f64::MAX);
                            let max_len = if total_ticks >= f64::MAX / 2.0 {
                                u64::MAX / 4
                            } else {
                                (((total_ticks - c.content_offset_tick as f64) / rate)
                                    .floor()
                                    .max(1.0)) as u64
                            };
                            self.drag = Some(Drag {
                                kind: match zone {
                                    Zone::Left => DragKind::ResizeLeft,
                                    Zone::Right => DragKind::ResizeRight,
                                    Zone::Body => DragKind::Move,
                                },
                                id: c.id,
                                track_id: c.track_id,
                                o_start: c.start_tick,
                                o_len: c.length_tick,
                                o_off: c.content_offset_tick,
                                press_tick,
                                cur_tick: press_tick,
                                max_len,
                            });
                        }
                    }
                    TlTool::Select => {
                        let a = snap(press_tick.round().max(0.0) as u64);
                        self.range = Some((a, a));
                        self.drag = Some(Drag {
                            kind: DragKind::Range,
                            id: 0,
                            track_id: 0,
                            o_start: a,
                            o_len: 0,
                            o_off: 0,
                            press_tick,
                            cur_tick: press_tick,
                            max_len: 0,
                        });
                    }
                    TlTool::Knife => {}
                }
            }
        }
        if let Some(mut d) = self.drag {
            if resp.dragged() {
                if let Some(pos) = resp.interact_pointer_pos() {
                    d.cur_tick = self.tick_of(lane, pos.x);
                    if d.kind == DragKind::Range {
                        let b = snap(d.cur_tick.round().max(0.0) as u64);
                        self.range = Some((d.o_start.min(b), d.o_start.max(b)));
                    }
                }
                self.drag = Some(d);
            }
            if resp.drag_stopped() {
                let (ns, nl, no) = drag_geom(&d, snap);
                match d.kind {
                    DragKind::Move => {
                        if ns != d.o_start {
                            out.push(TlAction::Move {
                                id: d.id,
                                track_id: d.track_id,
                                start_tick: ns,
                            });
                        }
                    }
                    DragKind::ResizeLeft | DragKind::ResizeRight => {
                        if ns != d.o_start || nl != d.o_len || no != d.o_off {
                            out.push(TlAction::Resize {
                                id: d.id,
                                start_tick: ns,
                                length_tick: nl,
                                content_offset_tick: no,
                            });
                        }
                    }
                    DragKind::Range => {
                        if let Some((lo, hi)) = self.range {
                            if hi <= lo {
                                self.range = None;
                            }
                        }
                    }
                }
                self.drag = None;
            }
        }
        if resp.clicked() {
            if let Some(pos) = resp.interact_pointer_pos() {
                match self.tool {
                    TlTool::Knife => {
                        let at = snap(self.tick_of(lane, pos.x).round().max(0.0) as u64);
                        if let Some(c) = cx
                            .clips
                            .iter()
                            .rev()
                            .find(|c| at > c.start_tick && at < c.start_tick + c.length_tick)
                        {
                            out.push(TlAction::Split {
                                id: c.id,
                                at_tick: at,
                            });
                        }
                    }
                    TlTool::Pointer | TlTool::Select => {
                        if let Some((i, _)) = self.hit(lane, cx, pos) {
                            let id = cx.clips[i].id;
                            if cx.selected != Some(id) {
                                out.push(TlAction::Select(id));
                            }
                        } else if self.tool == TlTool::Select {
                            self.range = None;
                        }
                    }
                }
            }
        }

        // ── clips (con la vista previa del arrastre) ──
        for c in cx.clips {
            let (start, len, off) = match self.drag {
                Some(d) if d.id == c.id && d.kind != DragKind::Range => drag_geom(&d, snap),
                _ => (c.start_tick, c.length_tick, c.content_offset_tick),
            };
            self.paint_clip(&pl, lane, cx, c, start, len, off);
        }

        // ── rango de selección ──
        if let Some((lo, hi)) = self.range {
            let (xa, xb) = (
                self.x_of(lane, lo as f64).max(lane.left()),
                self.x_of(lane, hi as f64).min(lane.right()),
            );
            if xb > xa {
                let band = Rect::from_min_max(pos2(xa, lane.top()), pos2(xb, lane.bottom()));
                pl.rect_filled(band, 0.0, Color32::from_rgba_unmultiplied(110, 190, 255, 38));
                for x in [xa, xb] {
                    pl.line_segment(
                        [pos2(x, lane.top()), pos2(x, lane.bottom())],
                        Stroke::new(1.0, Color32::from_rgb(110, 190, 255)),
                    );
                }
            }
        }

        // ── guía del cuchillo, cursor y ayuda ──
        let dragging = self.drag.is_some();
        match self.tool {
            TlTool::Knife => {
                if let Some(h) = hover.filter(|h| lane.contains(*h)) {
                    cursor = egui::CursorIcon::Crosshair;
                    let at = snap(self.tick_of(lane, h.x).round().max(0.0) as u64);
                    let x = self.x_of(lane, at as f64);
                    pl.line_segment(
                        [pos2(x, lane.top()), pos2(x, lane.bottom())],
                        Stroke::new(1.5, KNIFE_COL),
                    );
                    pl.text(
                        pos2(x + 4.0, lane.top() + 2.0),
                        Align2::LEFT_TOP,
                        bar_beat(at),
                        FontId::proportional(9.5),
                        KNIFE_COL,
                    );
                    self.hint = Some((
                        "Cuchillo: clic corta el clip en este punto".into(),
                        Some(bar_beat(at)),
                    ));
                }
            }
            TlTool::Select => {
                if hover.map(|h| lane.contains(h)).unwrap_or(false) || dragging {
                    cursor = egui::CursorIcon::Text;
                    self.hint = Some((
                        "Selección: arrastra para marcar un rango de tiempo".into(),
                        self.range.map(|(a, b)| format!("{} → {}", bar_beat(a), bar_beat(b))),
                    ));
                }
            }
            TlTool::Pointer => {
                let zone = self.drag.map(|d| match d.kind {
                    DragKind::ResizeLeft => Zone::Left,
                    DragKind::ResizeRight => Zone::Right,
                    _ => Zone::Body,
                });
                let zone = zone.or(hovered_hit.map(|(_, z)| z));
                match zone {
                    Some(Zone::Left) | Some(Zone::Right) => {
                        cursor = egui::CursorIcon::ResizeHorizontal;
                        self.hint = Some((
                            "Borde del clip: arrastra para estirar o reducir (ajustado a la rejilla)".into(),
                            None,
                        ));
                    }
                    Some(Zone::Body) => {
                        cursor = if dragging {
                            egui::CursorIcon::Grabbing
                        } else {
                            egui::CursorIcon::Grab
                        };
                        self.hint = Some((
                            "Clip: arrastra para moverlo y ajustarlo al compás (ajustado a la rejilla)".into(),
                            None,
                        ));
                    }
                    None => {}
                }
            }
        }
        if resp.hovered() || dragging {
            ui.ctx().set_cursor_icon(cursor);
        }

        // ── pie: datos del clip seleccionado ──
        if let Some(c) = cx
            .selected
            .and_then(|id| cx.clips.iter().find(|c| c.id == id))
        {
            ui.label(
                egui::RichText::new(format!(
                    "{} clips · seleccionado: {} → {} ({:.2} compases)",
                    cx.clips.len(),
                    bar_beat(c.start_tick),
                    bar_beat(c.start_tick + c.length_tick),
                    c.length_tick as f32 / TICKS_PER_BAR as f32
                ))
                .size(10.0)
                .color(theme().text_dim),
            );
        }

        self.hint_last = self.hint.take();
        out
    }

    /// Rejilla de fondo: los compases se marcan con una barra vertical de otro color (ámbar)
    /// más gruesa, además de un sombreado alterno por compás; pulsos y subdivisiones tenues.
    fn paint_grid(&self, p: &egui::Painter, pl: &egui::Painter, ruler: Rect, lane: Rect) {
        let t0 = self.scroll_tick as f64;
        let t1 = t0 + lane.width() as f64 / self.ppt as f64;
        let bar = TICKS_PER_BAR as f64;
        let beat = PPQ as f64;
        let six = beat / 4.0;
        let ppt = self.ppt as f64;

        // sombreado alterno por compás
        let b0 = (t0 / bar).floor().max(0.0) as i64;
        let b1 = (t1 / bar).ceil() as i64;
        for b in b0..=b1 {
            if b % 2 == 1 {
                let xa = self.x_of(lane, b as f64 * bar).max(lane.left());
                let xb = self.x_of(lane, (b + 1) as f64 * bar).min(lane.right());
                if xb > xa {
                    pl.rect_filled(
                        Rect::from_min_max(pos2(xa, lane.top()), pos2(xb, lane.bottom())),
                        0.0,
                        Color32::from_white_alpha(6),
                    );
                }
            }
        }

        // subdivisión visible según el zoom
        let mut mult = 1.0f64;
        while bar * mult * ppt < 26.0 && mult < 4096.0 {
            mult *= 2.0;
        }
        let sub = if six * ppt >= 10.0 {
            six
        } else if beat * ppt >= 8.0 {
            beat
        } else {
            bar * mult
        };
        let k0 = (t0 / sub).floor().max(0.0) as i64;
        let k1 = (t1 / sub).ceil() as i64;
        for k in k0..=k1 {
            let t = k as f64 * sub;
            let x = self.x_of(lane, t);
            if x < lane.left() - 1.0 || x > lane.right() + 1.0 {
                continue;
            }
            let q_bar = t / bar;
            let on_bar = (q_bar - q_bar.round()).abs() < 1e-6
                && ((q_bar.round() as i64) % (mult as i64).max(1) == 0);
            let q_beat = t / beat;
            let on_beat = (q_beat - q_beat.round()).abs() < 1e-6;
            if on_bar {
                pl.line_segment(
                    [pos2(x, lane.top()), pos2(x, lane.bottom())],
                    Stroke::new(1.5, BAR_LINE),
                );
                p.line_segment(
                    [pos2(x, ruler.top() + 4.0), pos2(x, ruler.bottom())],
                    Stroke::new(1.5, BAR_LINE),
                );
                p.text(
                    pos2(x + 3.0, ruler.top() + 2.0),
                    Align2::LEFT_TOP,
                    format!("{}", q_bar.round() as i64 + 1),
                    FontId::proportional(9.5),
                    theme().text_secondary,
                );
            } else {
                let alpha = if on_beat { 28 } else { 12 };
                pl.line_segment(
                    [pos2(x, lane.top()), pos2(x, lane.bottom())],
                    Stroke::new(1.0, Color32::from_white_alpha(alpha)),
                );
                if on_beat {
                    p.line_segment(
                        [pos2(x, ruler.bottom() - 5.0), pos2(x, ruler.bottom())],
                        Stroke::new(1.0, theme().text_dim),
                    );
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_clip(
        &self,
        pl: &egui::Painter,
        lane: Rect,
        cx: &TlCtx,
        c: &TlClip,
        start: u64,
        len: u64,
        off: u64,
    ) {
        let x0 = self.x_of(lane, start as f64);
        let x1 = self.x_of(lane, (start + len) as f64);
        if x1 < lane.left() || x0 > lane.right() {
            return;
        }
        let r = Rect::from_min_max(
            pos2(x0, lane.top() + 3.0),
            pos2(x1.max(x0 + 1.0), lane.bottom() - 3.0),
        );
        let selected = cx.selected == Some(c.id);
        let fill = if c.muted {
            Color32::from_rgb(30, 34, 40)
        } else if selected {
            Color32::from_rgb(38, 64, 94)
        } else {
            Color32::from_rgb(28, 46, 68)
        };
        pl.rect_filled(r, 3.0, fill);

        if let Some(d) = cx.data {
            let ch = d.channels.max(1) as usize;
            let frames = d.data.len() / ch;
            let fpt = cx.frames_per_tick.max(1e-9);
            let rate = (c.rate as f64).max(0.0001);
            let vis = r.intersect(lane);
            let mid = r.center().y + 5.0;
            let half = ((r.height() - 16.0) * 0.5).max(4.0);
            let col = if c.muted { WAVE_MUTED } else { WAVE };
            let xs = vis.left().floor() as i32;
            let xe = vis.right().ceil() as i32;
            for xi in xs..xe {
                let ta = self.tick_of(lane, xi as f32);
                let tb = self.tick_of(lane, xi as f32 + 1.0);
                let ra = (ta - start as f64).max(0.0);
                let rb = (tb - start as f64).min(len as f64);
                if rb <= ra {
                    continue;
                }
                let fa = off as f64 * fpt + ra * fpt * rate;
                let fb = off as f64 * fpt + rb * fpt * rate;
                let f0 = fa.max(0.0) as usize;
                if f0 >= frames {
                    continue;
                }
                let f1 = (fb.ceil() as usize).max(f0 + 1).min(frames);
                let step = ((f1 - f0) / 32).max(1);
                let (mut lo, mut hi) = (f32::MAX, f32::MIN);
                let mut f = f0;
                while f < f1 {
                    for k in 0..ch {
                        let v = d.data[f * ch + k];
                        lo = lo.min(v);
                        hi = hi.max(v);
                    }
                    f += step;
                }
                if lo > hi {
                    continue;
                }
                let (ya, yb) = (mid - hi.clamp(-1.0, 1.0) * half, mid - lo.clamp(-1.0, 1.0) * half);
                let x = xi as f32 + 0.5;
                pl.line_segment(
                    [pos2(x, ya.min(yb - 1.0)), pos2(x, yb.max(ya + 1.0))],
                    Stroke::new(1.0, col),
                );
            }
        }

        pl.rect_stroke(
            r,
            3.0,
            Stroke::new(
                if selected { 1.5 } else { 1.0 },
                if selected { theme().accent } else { theme().border_strong },
            ),
        );
        // asas de borde (siempre visibles, se resaltan en el puntero)
        let h = 3.0;
        for (x, dir) in [(r.left(), 1.0f32), (r.right(), -1.0f32)] {
            pl.rect_filled(
                Rect::from_min_max(
                    pos2(x.min(x + dir * h), r.top() + 1.0),
                    pos2(x.max(x + dir * h), r.bottom() - 1.0),
                ),
                1.0,
                Color32::from_white_alpha(if selected { 70 } else { 34 }),
            );
        }
        if r.width() > 46.0 {
            let name_clip = pl.with_clip_rect(r.intersect(lane));
            name_clip.text(
                pos2(r.left() + 6.0, r.top() + 2.0),
                Align2::LEFT_TOP,
                &c.name,
                FontId::proportional(9.5),
                theme().text_secondary,
            );
        }
    }
}
