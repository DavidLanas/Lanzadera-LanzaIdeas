// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Columnas laterales del editor de muestra en la vista Arrange (estética Lynx Share):
//!
//! * `info_panel`: inspector de información. Ficha del clip, caja de ayuda de altura fija
//!   (título + explicación + valor en vivo del control bajo el ratón) y lista de atajos.
//! * `params_panel`: parámetros del clip con knobs agrupados por secciones
//!   (CLIP, LOOP, VELOCIDAD Y TONO, SONIDO). Cada knob muestra su nombre, su valor con
//!   unidad y publica su frase de ayuda al inspector.
//!
//! Este módulo solo dibuja y devuelve qué cambió (`ParamsEdit`); aplicar los cambios al
//! proyecto (ArrangeEdit) lo hace el Arranger, igual que antes.
use crate::theme::T;
use crate::view::HoverHint;
use egui::{pos2, vec2, Align, Align2, Color32, FontId, Layout, Rect, RichText, Sense, Stroke};

/// Alto común de las tres columnas (Info | Parámetros | Editor): así quedan alineadas.
pub const COL_H: f32 = 336.0;
pub const INFO_W: f32 = 212.0;
pub const PARAMS_W: f32 = 312.0;
const HEADER_H: f32 = 20.0;
const KNOB_W: f32 = 52.0;
const KNOB_H: f32 = 70.0;
const SECTION_H: f32 = 94.0;
const KNOB_R: f32 = 16.0;
const READOUT_BLUE: Color32 = Color32::from_rgb(140, 210, 255);

// ───────────────────────── marco y cabecera comunes ─────────────────────────

/// Marco de las tres columnas (mismo relleno, borde y margen).
pub fn panel_frame() -> egui::Frame {
    egui::Frame::none()
        .fill(T.surface_1)
        .stroke(Stroke::new(1.0, T.border))
        .rounding(4.0)
        .inner_margin(egui::Margin::same(8.0))
}

/// Columna del dock: marco común + alto común (`COL_H`) + layout vertical.
/// `width = None` deja que la columna ocupe el ancho restante (la del editor de onda).
pub fn column<R>(
    ui: &mut egui::Ui,
    width: Option<f32>,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    panel_frame()
        .show(ui, |ui| {
            if let Some(w) = width {
                ui.set_width(w);
            }
            // Alto mínimo: las columnas se alinean, pero el contenido manda para
            // no forzar un tamaño que compita con el redimensionado del dock.
            ui.set_min_height(COL_H);
            ui.vertical(add).inner
        })
        .inner
}

/// Cabecera de columna: misma altura y estilo que la barra de título del editor de onda,
/// para que las tres columnas arranquen alineadas.
pub fn column_header(ui: &mut egui::Ui, title: &str, right: Option<&str>) {
    let w = ui.available_width().max(40.0);
    let (r, _) = ui.allocate_exact_size(vec2(w, HEADER_H), Sense::hover());
    let p = ui.painter_at(r);
    p.rect_filled(r, 3.0, T.surface_2);
    p.line_segment([r.left_bottom(), r.right_bottom()], Stroke::new(1.0, T.border));
    p.text(
        pos2(r.left() + 8.0, r.center().y),
        Align2::LEFT_CENTER,
        title,
        FontId::proportional(10.5),
        T.text_secondary,
    );
    if let Some(txt) = right {
        p.text(
            pos2(r.right() - 8.0, r.center().y),
            Align2::RIGHT_CENTER,
            txt,
            FontId::proportional(10.0),
            T.text_dim,
        );
    }
}

// ───────────────────────────────── knobs ─────────────────────────────────

/// Cómo se reparte el recorrido del knob entre `vis_min` y `vis_max`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Taper {
    Linear,
    /// Logarítmico (solo valores > 0): p. ej. velocidad, el 100 % queda a las 12.
    Log,
    /// Raíz cuadrada: más resolución en los valores pequeños (compases, milisegundos).
    Sqrt,
}

impl Taper {
    fn to_unit(self, v: f32, lo: f32, hi: f32) -> f32 {
        let span = (hi - lo).max(1e-9);
        match self {
            Taper::Linear => (v - lo) / span,
            Taper::Log => {
                let (l, h) = (lo.max(1e-6).ln(), hi.max(1e-6).ln());
                (v.max(1e-6).ln() - l) / (h - l).max(1e-9)
            }
            Taper::Sqrt => ((v - lo).max(0.0) / span).sqrt(),
        }
    }
    fn from_unit(self, u: f32, lo: f32, hi: f32) -> f32 {
        match self {
            Taper::Linear => lo + u * (hi - lo),
            Taper::Log => {
                let (l, h) = (lo.max(1e-6).ln(), hi.max(1e-6).ln());
                (l + u * (h - l)).exp()
            }
            Taper::Sqrt => lo + u.max(0.0) * u.max(0.0) * (hi - lo),
        }
    }
}

/// Descripción de un knob.
pub struct KnobSpec<'a> {
    /// Nombre corto sobre el knob (cabe en ~50 px).
    pub label: &'a str,
    /// Nombre completo, sin ambigüedad: es el título que ve el inspector.
    pub name: &'a str,
    /// Límites duros del valor.
    pub min: f32,
    pub max: f32,
    /// Rango que recorre el arco del knob (puede ser menor que el duro).
    pub vis_min: f32,
    pub vis_max: f32,
    pub taper: Taper,
    pub default: Option<f32>,
    /// Paso de ajuste (0 = continuo). Shift desactiva el paso y afina.
    pub step: f32,
    pub unit: &'a str,
    pub decimals: usize,
    /// El arco se dibuja desde el valor por defecto (p. ej. ganancia en dB).
    pub bipolar: bool,
    /// Qué hace, en una frase: se muestra en el inspector.
    pub help: &'a str,
}

fn fmt_value(v: f32, decimals: usize, unit: &str) -> String {
    format!("{:.*}{}", decimals, v, unit)
}

/// Knob con nombre y lectura. Devuelve true si el valor cambió.
/// Arrastrar ↑↓ ajusta · Shift = fino y sin paso · doble clic = valor por defecto.
pub fn param_knob(
    ui: &mut egui::Ui,
    spec: &KnobSpec,
    value: &mut f32,
    hint: &mut Option<HoverHint>,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(KNOB_W, KNOB_H), Sense::click_and_drag());
    let mut changed = false;
    let shift = ui.input(|i| i.modifiers.shift);
    let raw_id = resp.id.with("raw");
    if resp.drag_started() {
        ui.data_mut(|d| d.insert_temp(raw_id, *value));
    }
    if resp.dragged() {
        let raw = ui.data(|d| d.get_temp::<f32>(raw_id)).unwrap_or(*value);
        let u = spec.taper.to_unit(raw, spec.vis_min, spec.vis_max);
        let sens = if shift { 0.1 } else { 1.0 };
        let nu = u - resp.drag_delta().y / 150.0 * sens;
        let nraw = spec.taper.from_unit(nu, spec.vis_min, spec.vis_max).clamp(spec.min, spec.max);
        ui.data_mut(|d| d.insert_temp(raw_id, nraw));
        let mut nv = nraw;
        if spec.step > 0.0 && !shift {
            nv = ((nv / spec.step).round() * spec.step).clamp(spec.min, spec.max);
        }
        if (nv - *value).abs() > 1e-6 {
            *value = nv;
            changed = true;
        }
    }
    if resp.drag_stopped() {
        ui.data_mut(|d| d.remove::<f32>(raw_id));
    }
    if resp.double_clicked() {
        if let Some(def) = spec.default {
            if (def - *value).abs() > 1e-6 {
                *value = def;
                changed = true;
            }
        }
    }
    let readout = fmt_value(*value, spec.decimals, spec.unit);
    if resp.hovered() || resp.dragged() {
        let uso = if spec.default.is_some() {
            "Arrastra ↑↓ · Shift = fino · doble clic = valor por defecto"
        } else {
            "Arrastra ↑↓ · Shift = fino"
        };
        *hint = Some(HoverHint::with_value(
            format!("{}: {}. {}", spec.name, spec.help, uso),
            readout.clone(),
            resp.dragged(),
        ));
    }
    // Sin tooltip de egui: la explicación (y cómo se maneja) la da el inspector de la izquierda.
    // ── dibujo ──
    let hot = resp.hovered() || resp.dragged();
    let p = ui.painter_at(rect);
    p.text(
        pos2(rect.center().x, rect.top() + 1.0),
        Align2::CENTER_TOP,
        spec.label,
        FontId::proportional(9.5),
        if hot { T.text_secondary } else { T.text_dim },
    );
    let c = pos2(rect.center().x, rect.top() + 14.0 + KNOB_R + 2.0);
    let t = spec.taper.to_unit(*value, spec.vis_min, spec.vis_max).clamp(0.0, 1.0);
    let t0 = if spec.bipolar {
        spec.default
            .map(|d| spec.taper.to_unit(d, spec.vis_min, spec.vis_max).clamp(0.0, 1.0))
            .unwrap_or(0.0)
    } else {
        0.0
    };
    let arc = |a: f32, b: f32, r: f32, stroke: Stroke| {
        let (a, b) = if a <= b { (a, b) } else { (b, a) };
        let steps = (((b - a) * 36.0).ceil() as usize).max(2);
        let pts: Vec<egui::Pos2> = (0..=steps)
            .map(|k| {
                let u = a + (b - a) * k as f32 / steps as f32;
                let ang = (-225.0f32 + 270.0 * u).to_radians();
                c + vec2(ang.cos(), ang.sin()) * r
            })
            .collect();
        egui::Shape::line(pts, stroke)
    };
    p.add(arc(0.0, 1.0, KNOB_R - 1.5, Stroke::new(3.0, T.border_strong)));
    if (t - t0).abs() > 0.003 {
        let col = if hot { T.accent } else { T.accent.gamma_multiply(0.85) };
        p.add(arc(t0, t, KNOB_R - 1.5, Stroke::new(3.0, col)));
    }
    p.circle_filled(c, KNOB_R - 5.0, T.knob_bg);
    p.circle_stroke(c, KNOB_R - 5.0, Stroke::new(1.0, T.border));
    let ang = (-225.0f32 + 270.0 * t).to_radians();
    let dir = vec2(ang.cos(), ang.sin());
    p.line_segment([c + dir * 2.0, c + dir * (KNOB_R - 6.0)], Stroke::new(2.0, Color32::WHITE));
    p.text(
        pos2(rect.center().x, rect.bottom() - 1.0),
        Align2::CENTER_BOTTOM,
        readout,
        FontId::proportional(10.0),
        if resp.dragged() { READOUT_BLUE } else { T.text_primary },
    );
    changed
}

/// Botón de estado (chip): ½×, 1×, 2×, Tono fijo, Reversa…
fn chip(
    ui: &mut egui::Ui,
    label: &str,
    selected: bool,
    size: egui::Vec2,
    hint: &mut Option<HoverHint>,
    name: &str,
    help: &str,
    value: Option<String>,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.hovered() {
        *hint = Some(HoverHint {
            text: format!("{name}: {help}"),
            value,
            active: false,
        });
    }
    let p = ui.painter_at(rect);
    let bg = if selected {
        T.accent.gamma_multiply(0.45)
    } else if resp.hovered() {
        T.surface_3
    } else {
        T.surface_2
    };
    p.rect_filled(rect, 3.0, bg);
    p.rect_stroke(
        rect,
        3.0,
        Stroke::new(1.0, if selected { T.accent } else { T.border }),
    );
    p.text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(9.5),
        if selected { T.text_primary } else { T.text_secondary },
    );
    resp.clicked()
}

/// Sección con título en versalitas y línea; ancho y alto fijos (filas alineadas).
fn section<R>(ui: &mut egui::Ui, title: &str, w: f32, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.allocate_ui_with_layout(vec2(w, SECTION_H), Layout::top_down(Align::Min), |ui| {
        ui.set_min_size(vec2(w, SECTION_H));
        ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
        let (hr, _) = ui.allocate_exact_size(vec2(w, 12.0), Sense::hover());
        let p = ui.painter_at(hr);
        let r = p.text(
            pos2(hr.left(), hr.center().y),
            Align2::LEFT_CENTER,
            title,
            FontId::proportional(9.0),
            T.text_dim,
        );
        p.line_segment(
            [pos2(r.right() + 5.0, hr.center().y), pos2(hr.right(), hr.center().y)],
            Stroke::new(1.0, T.border),
        );
        add(ui)
    })
    .inner
}

// ───────────────────────────── panel de parámetros ─────────────────────────────

/// Valores actuales del clip, en unidades de usuario (compases, %, dB, ms).
#[derive(Clone, Copy, Debug, Default)]
pub struct ParamsIn {
    pub length_bars: f32,
    pub offset_bars: f32,
    pub loop_start_bars: f32,
    pub loop_len_bars: f32,
    pub loop_count: u32,
    pub rate_pct: f32,
    pub gain_db: f32,
    pub fade_in_ms: f32,
    pub fade_out_ms: f32,
    pub preserve_pitch: bool,
    pub reverse: bool,
}

/// Qué parámetros cambió el usuario en este frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ParamsEdit {
    pub length_bars: Option<f32>,
    pub offset_bars: Option<f32>,
    pub loop_start_bars: Option<f32>,
    pub loop_len_bars: Option<f32>,
    pub loop_count: Option<u32>,
    pub rate_pct: Option<f32>,
    pub gain_db: Option<f32>,
    pub fade_in_ms: Option<f32>,
    pub fade_out_ms: Option<f32>,
    pub preserve_pitch: Option<bool>,
    pub reverse: Option<bool>,
}

fn bars_spec<'a>(
    label: &'a str,
    name: &'a str,
    min: f32,
    default: Option<f32>,
    help: &'a str,
) -> KnobSpec<'a> {
    KnobSpec {
        label,
        name,
        min,
        max: 10000.0,
        vis_min: 0.0,
        vis_max: 64.0,
        taper: Taper::Sqrt,
        default,
        step: 0.25,
        unit: " comp",
        decimals: 2,
        bipolar: false,
        help,
    }
}

/// Dibuja los parámetros y devuelve lo que cambió. `hint` recibe la ayuda del control
/// bajo el ratón (el Arranger la publica en el inspector de información).
pub fn params_panel(ui: &mut egui::Ui, p: &ParamsIn, hint: &mut Option<HoverHint>) -> ParamsEdit {
    let mut e = ParamsEdit::default();
    ui.spacing_mut().item_spacing = vec2(4.0, 6.0);
    let kw2 = 2.0 * KNOB_W + 4.0;
    let kw3 = 3.0 * KNOB_W + 8.0;

    // fila 1: CLIP | LOOP
    ui.horizontal_top(|ui| {
        section(ui, "CLIP", kw2, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let mut v = p.length_bars;
                if param_knob(
                    ui,
                    &bars_spec(
                        "Duración",
                        "Duración del clip",
                        0.01,
                        None,
                        "cuánto dura el clip en la línea de tiempo, en compases",
                    ),
                    &mut v,
                    hint,
                ) {
                    e.length_bars = Some(v);
                }
                let mut v = p.offset_bars;
                if param_knob(
                    ui,
                    &bars_spec(
                        "Inicio",
                        "Inicio del audio",
                        0.0,
                        Some(0.0),
                        "punto de la muestra donde empieza a sonar el clip (offset), en compases",
                    ),
                    &mut v,
                    hint,
                ) {
                    e.offset_bars = Some(v);
                }
            });
        });
        ui.add_space(10.0);
        section(ui, "LOOP", kw3, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let mut v = p.loop_start_bars;
                if param_knob(
                    ui,
                    &bars_spec(
                        "Inicio",
                        "Inicio del loop",
                        0.0,
                        Some(0.0),
                        "dónde empieza el tramo que se repite, contado desde el inicio del clip",
                    ),
                    &mut v,
                    hint,
                ) {
                    e.loop_start_bars = Some(v);
                }
                let mut v = p.loop_len_bars;
                if param_knob(
                    ui,
                    &bars_spec(
                        "Largo",
                        "Largo del loop",
                        0.01,
                        None,
                        "longitud del tramo que se repite, en compases",
                    ),
                    &mut v,
                    hint,
                ) {
                    e.loop_len_bars = Some(v);
                }
                let mut v = p.loop_count as f32;
                let spec = KnobSpec {
                    label: "Repet.",
                    name: "Repeticiones del loop",
                    min: 0.0,
                    max: 64.0,
                    vis_min: 0.0,
                    vis_max: 16.0,
                    taper: Taper::Linear,
                    default: Some(0.0),
                    step: 1.0,
                    unit: "×",
                    decimals: 0,
                    bipolar: false,
                    help: "veces extra que se repite el loop (0 = no repite)",
                };
                if param_knob(ui, &spec, &mut v, hint) {
                    e.loop_count = Some(v.round().max(0.0) as u32);
                }
            });
        });
    });

    // fila 2: VELOCIDAD Y TONO | SONIDO
    ui.horizontal_top(|ui| {
        section(ui, "VELOCIDAD Y TONO", KNOB_W + 6.0 + 64.0, |ui| {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
                let mut v = p.rate_pct;
                let spec = KnobSpec {
                    label: "Velocidad",
                    name: "Velocidad",
                    min: 25.0,
                    max: 400.0,
                    vis_min: 25.0,
                    vis_max: 400.0,
                    taper: Taper::Log,
                    default: Some(100.0),
                    step: 1.0,
                    unit: " %",
                    decimals: 0,
                    bipolar: true,
                    help: "cuánto más rápido o lento suena; 100 % es normal y 50 % la mitad",
                };
                if param_knob(ui, &spec, &mut v, hint) {
                    e.rate_pct = Some(v);
                }
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing = vec2(3.0, 4.0);
                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 3.0;
                        for (lab, pct, help) in [
                            ("½×", 50.0f32, "Velocidad a la mitad (50 %)"),
                            ("1×", 100.0, "Velocidad normal (100 %)"),
                            ("2×", 200.0, "Velocidad al doble (200 %)"),
                        ] {
                            let sel = (p.rate_pct - pct).abs() < 0.5;
                            if chip(ui, lab, sel, vec2(19.0, 17.0), hint, lab, help, None) {
                                e.rate_pct = Some(pct);
                            }
                        }
                    });
                    if chip(
                        ui,
                        "Tono fijo",
                        p.preserve_pitch,
                        vec2(64.0, 17.0),
                        hint,
                        "Tono fijo",
                        "Mantiene el tono al cambiar la velocidad (time-stretch)",
                        Some(if p.preserve_pitch { "activado".into() } else { "desactivado".into() }),
                    ) {
                        e.preserve_pitch = Some(!p.preserve_pitch);
                    }
                    if chip(
                        ui,
                        "Reversa",
                        p.reverse,
                        vec2(64.0, 17.0),
                        hint,
                        "Reversa",
                        "Reproduce el audio al revés",
                        Some(if p.reverse { "activado".into() } else { "desactivado".into() }),
                    ) {
                        e.reverse = Some(!p.reverse);
                    }
                });
            });
        });
        ui.add_space(10.0);
        section(ui, "SONIDO", kw3, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let mut v = p.gain_db;
                let spec = KnobSpec {
                    label: "Ganancia",
                    name: "Ganancia",
                    min: -60.0,
                    max: 12.0,
                    vis_min: -24.0,
                    vis_max: 12.0,
                    taper: Taper::Linear,
                    default: Some(0.0),
                    step: 0.1,
                    unit: " dB",
                    decimals: 1,
                    bipolar: true,
                    help: "volumen del clip sin tocar el archivo (no destructivo)",
                };
                if param_knob(ui, &spec, &mut v, hint) {
                    e.gain_db = Some(v);
                }
                for (label, cur, help, which) in [
                    ("Fade in", p.fade_in_ms, "fundido de entrada del clip, en milisegundos", 0),
                    ("Fade out", p.fade_out_ms, "fundido de salida del clip, en milisegundos", 1),
                ] {
                    let mut v = cur;
                    let spec = KnobSpec {
                        label,
                        name: label,
                        min: 0.0,
                        max: 60000.0,
                        vis_min: 0.0,
                        vis_max: 2000.0,
                        taper: Taper::Sqrt,
                        default: Some(0.0),
                        step: 5.0,
                        unit: " ms",
                        decimals: 0,
                        bipolar: false,
                        help,
                    };
                    if param_knob(ui, &spec, &mut v, hint) {
                        if which == 0 {
                            e.fade_in_ms = Some(v);
                        } else {
                            e.fade_out_ms = Some(v);
                        }
                    }
                }
            });
        });
    });
    e
}

// ───────────────────────────── inspector de información ─────────────────────────────

/// Datos de la ficha del clip.
pub struct InfoIn<'a> {
    pub name: &'a str,
    pub secs: f64,
    pub channels: u32,
    pub sample_rate: u32,
    pub bpm: f64,
    pub length_bars: f64,
    pub rate_pct: f32,
}

/// Separa «Título: explicación» (como el Info View de Lynx: título = lo anterior al primer
/// «: »). Sin «: » no hay título.
fn split_hint(text: &str) -> (&str, &str) {
    match text.find(": ") {
        Some(i) if i <= 30 => (&text[..i], text[i + 2..].trim()),
        _ => ("", text.trim()),
    }
}

const SHORTCUTS: [(&str, &str); 7] = [
    ("Ctrl + rueda", "zoom de la onda"),
    ("Rueda", "mover la vista"),
    ("Arrastrar marca", "Inicio · Loop · Fade"),
    ("Doble clic", "limpiar selección"),
    ("F", "ajustar la vista"),
    ("Esc", "limpiar selección"),
    ("Ctrl + A", "seleccionar todo"),
];

pub(crate) fn help_box(ui: &mut egui::Ui, hint: &HoverHint) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(w, 112.0), Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 3.0, T.surface_0);
    p.rect_stroke(rect, 3.0, Stroke::new(1.0, T.border));
    let inner = rect.shrink2(vec2(8.0, 6.0));
    let (title, body) = if hint.is_empty() {
        (
            "Ayuda",
            "Pasa el ratón por un control, un marcador o la onda para ver qué hace y cómo se usa.",
        )
    } else {
        let (t, b) = split_hint(&hint.text);
        (if t.is_empty() { "Ayuda" } else { t }, b)
    };
    let title_col = if hint.active { T.accent_gold } else { T.text_primary };
    let tg = ui.painter().layout(
        title.to_string(),
        crate::theme::semibold_font(11.5),
        title_col,
        inner.width(),
    );
    let th = tg.size().y;
    p.galley(inner.min, tg, title_col);
    let body_rect = Rect::from_min_max(
        pos2(inner.left(), inner.top() + th + 3.0),
        pos2(inner.right(), inner.bottom() - 20.0),
    );
    let bg = ui.painter().layout(
        body.to_string(),
        FontId::proportional(10.0),
        T.text_secondary,
        body_rect.width(),
    );
    ui.painter_at(body_rect).galley(body_rect.min, bg, T.text_secondary);
    // valor en vivo, siempre en la misma posición
    let vy = inner.bottom() - 10.0;
    p.line_segment(
        [pos2(inner.left(), vy - 9.0), pos2(inner.right(), vy - 9.0)],
        Stroke::new(1.0, T.border),
    );
    if let Some(v) = &hint.value {
        p.text(
            pos2(inner.left(), vy + 1.0),
            Align2::LEFT_CENTER,
            "Valor",
            FontId::proportional(9.0),
            T.text_dim,
        );
        p.text(
            pos2(inner.right(), vy + 1.0),
            Align2::RIGHT_CENTER,
            v,
            crate::theme::semibold_font(11.0),
            READOUT_BLUE,
        );
    }
}

pub(crate) fn shortcut_row(ui: &mut egui::Ui, keys: &str, desc: &str) {
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(vec2(w, 15.0), Sense::hover());
    let p = ui.painter_at(r);
    let g = ui
        .painter()
        .layout_no_wrap(keys.to_string(), FontId::proportional(9.0), T.text_secondary);
    let chip = Rect::from_min_size(
        pos2(r.left(), r.top() + 1.0),
        vec2(g.size().x + 10.0, 13.0),
    );
    p.rect_filled(chip, 3.0, T.surface_2);
    p.rect_stroke(chip, 3.0, Stroke::new(1.0, T.border_strong));
    p.galley(
        pos2(chip.left() + 5.0, chip.center().y - g.size().y * 0.5),
        g,
        T.text_secondary,
    );
    p.text(
        pos2(r.left() + 92.0, r.center().y),
        Align2::LEFT_CENTER,
        desc,
        FontId::proportional(9.5),
        T.text_dim,
    );
}

/// Columna 1: ficha del clip + ayuda del control bajo el ratón + atajos.
pub fn info_panel(ui: &mut egui::Ui, i: &InfoIn, hint: &HoverHint) {
    column(ui, Some(INFO_W), |ui| {
        ui.spacing_mut().item_spacing.y = 3.0;
        column_header(ui, "INFO / AYUDA", None);
        ui.add_space(3.0);
        ui.add(
            egui::Label::new(RichText::new(i.name).size(12.0).strong().color(T.text_primary))
                .truncate(),
        );
        ui.label(
            RichText::new(format!(
                "{:.2} s · {} ch · {:.1} kHz",
                i.secs,
                i.channels,
                i.sample_rate as f32 / 1000.0
            ))
            .size(10.0)
            .color(T.text_dim),
        );
        ui.label(
            RichText::new(format!(
                "{:.0} BPM · {:.2} comp · {:.0} %",
                i.bpm, i.length_bars, i.rate_pct
            ))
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
        for (k, d) in SHORTCUTS {
            shortcut_row(ui, k, d);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn taper_ida_y_vuelta() {
        for (t, lo, hi, v) in [
            (Taper::Linear, -24.0, 12.0, -6.0),
            (Taper::Log, 25.0, 400.0, 100.0),
            (Taper::Sqrt, 0.0, 64.0, 4.0),
        ] {
            let u = t.to_unit(v, lo, hi);
            let back = t.from_unit(u, lo, hi);
            assert!((back - v).abs() < 1e-3, "{t:?}: {v} -> {u} -> {back}");
        }
    }

    #[test]
    fn velocidad_100_queda_a_las_12() {
        let u = Taper::Log.to_unit(100.0, 25.0, 400.0);
        assert!((u - 0.5).abs() < 1e-4, "u={u}");
    }

    #[test]
    fn split_hint_como_lynx() {
        assert_eq!(split_hint("Onda: arrastra para seleccionar"), ("Onda", "arrastra para seleccionar"));
        assert_eq!(split_hint("Sin titulo"), ("", "Sin titulo"));
        // un «: » muy lejos no es título
        let largo = "Esto es una frase larguísima sin título: y luego algo";
        assert_eq!(split_hint(largo).0, "");
    }
}
