//! Editor de muestra (lote C3): onda grande con zoom, selección, operaciones
//! (gain / normalizar / reversa / silenciar / fades / recorte) y control del
//! loop (offset de inicio y longitud = loop parcial dentro del archivo).
//! Las operaciones viven en engine/src/sample_edit.rs y escriben un WAV nuevo:
//! el original no se toca.
//!
//! Diseño (estética Lynx Share): barra de título con nombre y datos de la
//! muestra, barra de iconos con tooltip «nombre (atajo)», regla en compases,
//! franja de marcadores (Inicio / llave de Loop), onda min/max con cuerpo RMS,
//! fades dibujados sobre la onda, mini-mapa de navegación y línea de estado.
//! Cada control publica una frase de ayuda: `take_hover_hint()`.
use crate::icons::{self, Icon};
use crate::theme::theme;
use egui::{pos2, vec2, Color32, Rect, Sense, Stroke};
use lanzadera_engine::sample_edit::SampleOp;
use lanzadera_engine::shared::SessionShared;
use std::sync::Arc;

const MAX_ZOOM: f32 = 512.0;
const TITLE_H: f32 = 20.0;
const RULER_H: f32 = 16.0;
const STRIP_H: f32 = 26.0;
const OVERVIEW_H: f32 = 14.0;
const STATUS_H: f32 = 18.0;
const HANDLE_PX: f32 = 7.0;
/// Zona de agarre de las banderas del loop (a cada lado, en píxeles): ocupa TODA la altura de la
/// franja, no un punto de 7 × 16 px como antes.
const LOOP_HIT_PX: f32 = 11.0;
/// Ancho/alto de los botones de longitud rápida (1 · 2 · 4 · 8 · 16 · ÷2 · ×2).
const PRESET_W: f32 = 22.0;

const WAVE_BODY: Color32 = Color32::from_rgb(104, 174, 238);
const START_COL: Color32 = Color32::from_rgb(110, 190, 255);
const FADE_IN_COL: Color32 = Color32::from_rgb(110, 215, 150);
const FADE_OUT_COL: Color32 = Color32::from_rgb(235, 150, 115);

#[derive(Clone, Copy, Debug, Default)]
pub struct SampleOverlay {
    /// Región audible del clip dentro del archivo (en segundos).
    pub content_offset_sec: f32,
    pub clip_len_sec: f32,
    /// Loop dentro del clip (en segundos, relativo al inicio del audio fuente mostrado).
    pub loop_start_sec: f32,
    pub loop_len_sec: f32,
    pub loop_enabled: bool,
    pub fade_in_sec: f32,
    pub fade_out_sec: f32,
    pub gain_db: f32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SampleOverlayEdit {
    pub content_offset_sec: Option<f32>,
    pub loop_start_sec: Option<f32>,
    pub loop_len_sec: Option<f32>,
    pub fade_in_sec: Option<f32>,
    pub fade_out_sec: Option<f32>,
    /// Activar/desactivar el loop del clip (botón de la barra de iconos).
    pub loop_enabled: Option<bool>,
}

/// Qué se está arrastrando sobre la onda.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Grab {
    ContentStart,
    LoopStart,
    LoopEnd,
    /// Cuerpo de la barra de loop: mueve el loop entero sin cambiar su longitud.
    LoopBody,
    FadeIn,
    FadeOut,
    SelStart,
    SelEnd,
}

#[derive(Clone, Copy, Debug)]
struct LoopDrag {
    press_x: f32,
    /// Inicio y fin del loop (segundos absolutos del archivo) al pulsar.
    ls: f64,
    le: f64,
    /// Compases del loop al pulsar (clips del lanzador).
    bars: u8,
}

/// Posiciones (fracción del archivo, 0..1) de las marcas sobre la onda.
#[derive(Clone, Copy, Debug)]
struct Marks {
    /// Solo modo arranger.
    arranger: bool,
    cs: f32,
    ce: f32,
    ls: f32,
    le: f32,
    fi: f32,
    fo: f32,
    loop_on: bool,
    gain_db: f32,
}

// ─── pirámide de picos: min / max / RMS por bloques, para zoom y paneo fluidos ───
const BLOCK: usize = 256;

#[derive(Default)]
struct Pyramid {
    key: (usize, usize),
    mn: Vec<f32>,
    mx: Vec<f32>,
    sq: Vec<f32>,
}

impl Pyramid {
    fn build(data: &[f32], ch: usize, key: (usize, usize)) -> Self {
        let ch = ch.max(1);
        let frames = data.len() / ch;
        let nb = frames.div_ceil(BLOCK);
        let (mut mn, mut mx, mut sq) = (vec![0.0; nb], vec![0.0; nb], vec![0.0; nb]);
        for b in 0..nb {
            let (a, e) = (b * BLOCK, ((b + 1) * BLOCK).min(frames));
            let (mut lo, mut hi, mut acc) = (f32::MAX, f32::MIN, 0.0f32);
            for f in a..e {
                for c in 0..ch {
                    let v = data[f * ch + c];
                    lo = lo.min(v);
                    hi = hi.max(v);
                    acc += v * v;
                }
            }
            mn[b] = lo;
            mx[b] = hi;
            sq[b] = acc;
        }
        Pyramid { key, mn, mx, sq }
    }

    /// (min, max, rms) de cada columna sobre los frames [f0, f1).
    fn columns(
        &self,
        data: &[f32],
        ch: usize,
        f0: usize,
        f1: usize,
        cols: usize,
    ) -> Vec<(f32, f32, f32)> {
        let ch = ch.max(1);
        let frames = data.len() / ch;
        let f1 = f1.min(frames).max(f0 + 1);
        let span = f1 - f0;
        let mut out = Vec::with_capacity(cols);
        for c in 0..cols {
            let fa = (f0 + c * span / cols).min(frames.saturating_sub(1));
            let fb = (f0 + (c + 1) * span / cols).max(fa + 1).min(frames);
            let (mut lo, mut hi, mut acc, mut n) = (f32::MAX, f32::MIN, 0.0f64, 0usize);
            let scan =
                |a: usize, e: usize, lo: &mut f32, hi: &mut f32, acc: &mut f64, n: &mut usize| {
                    for f in a..e {
                        for k in 0..ch {
                            let v = data[f * ch + k];
                            *lo = lo.min(v);
                            *hi = hi.max(v);
                            *acc += (v * v) as f64;
                        }
                        *n += 1;
                    }
                };
            if fb - fa >= BLOCK * 2 {
                let (ba, bb) = (fa.div_ceil(BLOCK), fb / BLOCK);
                scan(fa, ba * BLOCK, &mut lo, &mut hi, &mut acc, &mut n);
                for b in ba..bb {
                    lo = lo.min(self.mn[b]);
                    hi = hi.max(self.mx[b]);
                    acc += self.sq[b] as f64;
                    n += BLOCK;
                }
                scan(bb * BLOCK, fb, &mut lo, &mut hi, &mut acc, &mut n);
            } else {
                scan(fa, fb, &mut lo, &mut hi, &mut acc, &mut n);
            }
            if n == 0 || lo > hi {
                out.push((0.0, 0.0, 0.0));
            } else {
                out.push((lo, hi, (acc / (n * ch) as f64).sqrt() as f32));
            }
        }
        out
    }
}

pub struct SampleEditor {
    pub open: bool,
    pub target: Option<(usize, usize)>,
    pub path_target: Option<String>,
    pub path_data: Option<Arc<lanzadera_engine::shared::SampleData>>,
    pub zoom: f32,
    pub scroll: f32,
    /// (ancla, actual) en fraccion del archivo; sin ordenar.
    pub sel: Option<(f32, f32)>,
    pub gain_db: f32,
    pub msg: String,
    /// Overlay visual para modo arranger (offset/loop/fades del clip).
    pub overlay: Option<SampleOverlay>,
    /// Edición arrastrada sobre el overlay (arranger). Consumir con take_overlay_edit().
    pub overlay_edit: Option<SampleOverlayEdit>,
    grab: Option<Grab>,
    /// Arrastre del loop en curso: valores originales y dónde se pulsó (arrastre por DELTA:
    /// la asa ya no «salta» al puntero al agarrarla).
    loop_drag: Option<LoopDrag>,
    /// Cortes y piezas del clip del lanzador (cuchillo, bordes, mover).
    pieces: crate::sample_pieces::PieceEditor,
    /// El puntero está sobre la ventana flotante del editor (activa sus atajos).
    pub hovered: bool,
    /// Ayuda del control bajo el ratón: (texto, valor). Consumir con take_hover_hint().
    hint: Option<(String, Option<String>)>,
    pyr: Pyramid,
    wave_cache: ((usize, usize, usize, usize), Vec<(f32, f32, f32)>),
    over_cache: ((usize, usize), Vec<(f32, f32, f32)>),
}

impl Default for SampleEditor {
    fn default() -> Self {
        SampleEditor {
            open: false,
            target: None,
            path_target: None,
            path_data: None,
            zoom: 1.0,
            scroll: 0.0,
            sel: None,
            gain_db: 0.0,
            msg: String::new(),
            overlay: None,
            overlay_edit: None,
            grab: None,
            loop_drag: None,
            pieces: crate::sample_pieces::PieceEditor::default(),
            hovered: false,
            hint: None,
            pyr: Pyramid::default(),
            wave_cache: ((0, 0, 0, 0), Vec::new()),
            over_cache: ((0, 0), Vec::new()),
        }
    }
}

// ─── utilidades de tiempo ───

/// "compás.tiempo.semicorchea" (1-based) de un instante del audio, al tempo del proyecto.
fn bar_beat(t: f64, tempo: f64) -> String {
    let beat = 60.0 / tempo.max(20.0);
    let bar = beat * 4.0;
    let t = t.max(0.0);
    let b = (t / bar).floor();
    let rem = t - b * bar;
    let bt = (rem / beat).floor();
    let sx = ((rem - bt * beat) / (beat / 4.0)).floor();
    format!(
        "{}.{}.{}",
        b as i64 + 1,
        bt as i64 + 1,
        (sx as i64 + 1).min(4)
    )
}

/// Pasos de rejilla posibles (segundos), de fino a grueso.
fn grid_steps(tempo: f64) -> [f64; 11] {
    let beat = 60.0 / tempo.max(20.0);
    let bar = beat * 4.0;
    [
        beat / 4.0,
        beat / 2.0,
        beat,
        beat * 2.0,
        bar,
        bar * 2.0,
        bar * 4.0,
        bar * 8.0,
        bar * 16.0,
        bar * 32.0,
        bar * 64.0,
    ]
}

/// Regla en compases (arriba) + líneas de rejilla tenues sobre la onda.
fn paint_time_grid(
    p: &egui::Painter,
    ruler: Rect,
    wave: Rect,
    a: f32,
    b: f32,
    secs: f64,
    tempo: f64,
) {
    let (t0, t1) = (a as f64 * secs, b as f64 * secs);
    if t1 <= t0 {
        return;
    }
    let pps = ruler.width() as f64 / (t1 - t0);
    let steps = grid_steps(tempo);
    let minor = steps
        .iter()
        .copied()
        .find(|s| s * pps >= 14.0)
        .unwrap_or(steps[10]);
    let label = steps
        .iter()
        .copied()
        .find(|s| s * pps >= 70.0 && *s >= minor)
        .unwrap_or(steps[10]);
    let beat = 60.0 / tempo.max(20.0);
    let bar = beat * 4.0;
    let is_mult = |t: f64, step: f64| {
        let q = t / step;
        (q - q.round()).abs() < 1e-4
    };
    let k0 = (t0 / minor).floor() as i64;
    let k1 = (t1 / minor).ceil() as i64;
    for k in k0..=k1 {
        let t = k as f64 * minor;
        if t < 0.0 || t > secs + 1e-9 {
            continue;
        }
        let x = ruler.left() + ((t - t0) * pps) as f32;
        if x < ruler.left() - 1.0 || x > ruler.right() + 1.0 {
            continue;
        }
        let on_bar = is_mult(t, bar);
        let on_beat = is_mult(t, beat);
        let (tick, alpha) = if on_bar {
            (RULER_H - 2.0, 46)
        } else if on_beat {
            (7.0, 24)
        } else {
            (4.0, 11)
        };
        p.line_segment(
            [pos2(x, ruler.bottom() - tick), pos2(x, ruler.bottom())],
            Stroke::new(1.0, if on_bar { theme().text_secondary } else { theme().text_dim }),
        );
        // Los compases se marcan con una barra de otro color (ámbar) y más gruesa.
        let grid_stroke = if on_bar {
            Stroke::new(1.5, Color32::from_rgba_unmultiplied(214, 160, 70, 120))
        } else {
            Stroke::new(1.0, Color32::from_white_alpha(alpha))
        };
        p.line_segment([pos2(x, wave.top()), pos2(x, wave.bottom())], grid_stroke);
        if is_mult(t, label) {
            let bar_n = (t / bar + 1e-6).floor() as i64 + 1;
            let txt = if label < bar - 1e-9 {
                let bt = ((t - (bar_n - 1) as f64 * bar) / beat + 1e-6).floor() as i64 + 1;
                format!("{}.{}", bar_n, bt)
            } else {
                format!("{}", bar_n)
            };
            let txt = if label * pps >= 120.0 {
                format!("{}  {:.2}s", txt, t)
            } else {
                txt
            };
            p.text(
                pos2(x + 3.0, ruler.top() + 1.0),
                egui::Align2::LEFT_TOP,
                txt,
                egui::FontId::proportional(9.5),
                theme().text_secondary,
            );
        }
    }
}

/// Botón de la barra de iconos: tooltip «nombre (atajo)», frase de ayuda publicada y
/// estado desactivado (atenuado, con su explicación). Devuelve true si se pulsó.
#[allow(clippy::too_many_arguments)]
fn tbtn(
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

fn vsep(ui: &mut egui::Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(7.0, 18.0), Sense::hover());
    ui.painter().line_segment(
        [
            pos2(r.center().x, r.top() + 2.0),
            pos2(r.center().x, r.bottom() - 2.0),
        ],
        Stroke::new(1.0, theme().border),
    );
}

fn compute_peaks(data: &[f32], ch: usize, buckets: usize) -> Vec<f32> {
    let frames = data.len() / ch.max(1);
    let mut out = vec![0.0f32; buckets];
    if frames == 0 {
        return out;
    }
    for b in 0..buckets {
        let start = b * frames / buckets;
        let end = (((b + 1) * frames / buckets).max(start + 1)).min(frames);
        let mut m = 0.0f32;
        for f in start..end {
            for c in 0..ch.max(1) {
                m = m.max(data[f * ch.max(1) + c].abs());
            }
        }
        out[b] = m;
    }
    out
}
impl SampleEditor {
    pub fn open_for(&mut self, t: usize, s: usize) {
        self.open = true;
        self.target = Some((t, s));
        self.path_target = None;
        self.path_data = None;
        self.overlay = None;
        self.overlay_edit = None;
        self.grab = None;
        self.zoom = 1.0;
        self.scroll = 0.0;
        self.sel = None;
        self.msg.clear();
        self.hint = None;
    }

    pub fn open_for_path(&mut self, path: &str) {
        self.open = true;
        self.target = None;
        self.path_target = Some(path.to_string());
        self.path_data = None;
        self.overlay = None;
        self.overlay_edit = None;
        self.grab = None;
        self.zoom = 1.0;
        self.scroll = 0.0;
        self.sel = None;
        self.msg.clear();
        // carga WAV (UI thread, best-effort)
        match hound::WavReader::open(path) {
            Ok(mut r) => {
                let spec = r.spec();
                let channels = spec.channels.max(1);
                let sr = spec.sample_rate.max(1);
                let data: Vec<f32> = match spec.sample_format {
                    hound::SampleFormat::Float => {
                        r.samples::<f32>().filter_map(|s| s.ok()).collect()
                    }
                    hound::SampleFormat::Int => {
                        let bits = spec.bits_per_sample.max(1) as f32;
                        let scale = (2.0f32.powi(bits as i32 - 1)).max(1.0);
                        r.samples::<i32>()
                            .filter_map(|s| s.ok())
                            .map(|s| s as f32 / scale)
                            .collect()
                    }
                };
                if data.is_empty() {
                    self.msg = "WAV vacío".into();
                } else {
                    let peaks = compute_peaks(&data, channels as usize, 1024);
                    self.path_data = Some(Arc::new(lanzadera_engine::shared::SampleData {
                        data,
                        channels: channels as u8,
                        sample_rate: sr,
                        peaks,
                    }));
                }
            }
            Err(e) => {
                self.msg = format!("No se pudo abrir WAV: {e}");
            }
        }
    }

    pub fn take_overlay_edit(&mut self) -> Option<SampleOverlayEdit> {
        self.overlay_edit.take()
    }

    /// Frase de ayuda (y valor) del control bajo el ratón, para el panel de Info del dock.
    pub fn take_hover_hint(&mut self) -> Option<(String, Option<String>)> {
        self.hint.take()
    }

    pub fn sync_path(&mut self, path: &str) {
        if self.path_target.as_deref() == Some(path) {
            // Ya cargado o ya intentado (evita reintentar lectura de disco en cada frame).
            return;
        }
        // Carga para vista embebida (no fuerza ventana flotante).
        let was_open = self.open;
        self.open_for_path(path);
        self.open = was_open;
    }

    pub fn show_embedded(&mut self, ui: &mut egui::Ui, shared: &SessionShared) {
        self.render(ui, shared);
    }

    fn render(&mut self, ui: &mut egui::Ui, shared: &SessionShared) {
        // Se vuelve a encender en `PieceEditor::show` solo si la sección de cortes está visible.
        self.pieces.clear_hot();
        let is_launcher = self.target.is_some();
        if !is_launcher && self.path_target.is_none() {
            ui.label("Selecciona un clip de audio para ver su muestra.");
            return;
        }
        let mut op: Option<SampleOp> = None;
        // (offset en segundos, barras opcionales) pedidos por los botones / asas de loop.
        let mut loop_cmd: Option<(f32, Option<u8>)> = None;
        let (sd, t, s, tempo, lstart, lbars) = if let Some((t, s)) = self.target {
            let Some(sd) = shared.samples.load(t, s) else {
                ui.label("Este clip no tiene audio cargado. Carga un WAV o graba una toma.");
                return;
            };
            let (tempo, lstart, lbars) = {
                let st = shared.state.lock().unwrap_or_else(|e| e.into_inner());
                let tempo = st.tempo.max(20.0);
                let (ls, lb) = st
                    .tracks
                    .get(t)
                    .and_then(|tr| tr.clips.get(s))
                    .and_then(|c| c.as_ref())
                    .map(|c| (c.loop_start_sec, c.loop_bars.max(1)))
                    .unwrap_or((0.0, 1));
                (tempo, ls, lb)
            };
            (sd, t, s, tempo, lstart, lbars)
        } else {
            let Some(sd) = self.path_data.clone() else {
                ui.label(if self.msg.is_empty() {
                    "No hay muestra cargada."
                } else {
                    &self.msg
                });
                return;
            };
            let tempo = shared
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .tempo
                .max(20.0);
            (sd, usize::MAX, usize::MAX, tempo, 0.0f32, 1u8)
        };
        let ch = sd.channels.max(1) as usize;
        let frames = sd.data.len() / ch;
        if frames == 0 {
            ui.label("Muestra vacia.");
            return;
        }
        let secs = frames as f64 / sd.sample_rate.max(1) as f64;
        let secs_f = secs as f32;
        let bar_secs = 240.0 / tempo;
        let beat_secs = 60.0 / tempo;
        let loop_secs = lbars as f64 * bar_secs;
        let key = (Arc::as_ptr(&sd) as usize, sd.data.len());
        if self.pyr.key != key {
            self.pyr = Pyramid::build(&sd.data, ch, key);
            self.wave_cache.0 = (0, 0, 0, 0);
            self.over_cache.0 = (0, 0);
        }
        let fr = |sec: f32| (sec as f64 / secs).clamp(0.0, 1.0) as f32;
        let marks: Option<Marks> = if let Some(ov) = self.overlay {
            let off = ov.content_offset_sec;
            let len = ov.clip_len_sec.max(0.001);
            Some(Marks {
                arranger: true,
                cs: fr(off),
                ce: fr(off + len),
                ls: fr(off + ov.loop_start_sec),
                le: fr(off + ov.loop_start_sec + ov.loop_len_sec.max(0.001)),
                fi: fr(off + ov.fade_in_sec.max(0.0)),
                fo: fr((off + len - ov.fade_out_sec.max(0.0)).max(off)),
                loop_on: ov.loop_enabled,
                gain_db: ov.gain_db,
            })
        } else if is_launcher {
            Some(Marks {
                arranger: false,
                cs: 0.0,
                ce: 1.0,
                ls: fr(lstart),
                le: fr(lstart + loop_secs as f32),
                fi: 0.0,
                fo: 1.0,
                loop_on: true,
                gain_db: 0.0,
            })
        } else {
            None
        };
        let sel_range = self
            .sel
            .map(|(s0, s1)| (s0.min(s1), s0.max(s1)))
            .filter(|(lo, hi)| hi - lo > 0.001);
        let w = ui.available_width().max(80.0);

        // ── Barra de título ──
        let (title, _) = ui.allocate_exact_size(vec2(w, TITLE_H), Sense::hover());
        {
            let p = ui.painter_at(title);
            p.rect_filled(title, 3.0, theme().surface_2);
            p.line_segment(
                [title.left_bottom(), title.right_bottom()],
                Stroke::new(1.0, theme().border),
            );
            // marca de onda
            let g = Rect::from_center_size(
                pos2(title.left() + 14.0, title.center().y),
                vec2(14.0, 10.0),
            );
            p.rect_stroke(g, 1.5, Stroke::new(1.0, theme().text_secondary));
            for k in 0..4 {
                let x = g.left() + 3.0 + k as f32 * 2.6;
                let h = if k % 2 == 0 { 5.0 } else { 2.5 };
                p.line_segment(
                    [
                        pos2(x, g.center().y - h * 0.5),
                        pos2(x, g.center().y + h * 0.5),
                    ],
                    Stroke::new(1.2, theme().text_secondary),
                );
            }
            let name = if is_launcher {
                format!("Pista {} · Escena {}", t + 1, s + 1)
            } else if let Some(pth) = &self.path_target {
                pth.rsplit('/').next().unwrap_or(pth).to_string()
            } else {
                String::new()
            };
            let r = p.text(
                pos2(title.left() + 28.0, title.center().y),
                egui::Align2::LEFT_CENTER,
                name,
                egui::FontId::proportional(11.5),
                theme().accent_gold,
            );
            p.text(
                pos2(r.right() + 10.0, title.center().y),
                egui::Align2::LEFT_CENTER,
                format!(
                    "{:.2} s · {} ch · {:.1} kHz",
                    secs,
                    ch,
                    sd.sample_rate as f32 / 1000.0
                ),
                egui::FontId::proportional(10.0),
                theme().text_dim,
            );
            p.text(
                pos2(title.right() - 8.0, title.center().y),
                egui::Align2::RIGHT_CENTER,
                format!("{:.1} comp · {:.0} BPM", secs / bar_secs, tempo),
                egui::FontId::proportional(10.0),
                theme().text_dim,
            );
        }
        ui.add_space(3.0);

        // ── Cortes y piezas (solo clips del lanzador): puntero · selección · cuchillo ──
        if is_launcher {
            let piece_name = format!("Pista {} · Escena {}", t + 1, s + 1);
            egui::CollapsingHeader::new("Cortes y piezas")
                .default_open(true)
                .show(ui, |ui| {
                    if let Some(m) = self.pieces.show(ui, shared, t, s, &sd, tempo, &piece_name) {
                        self.msg = m;
                    }
                });
            ui.add_space(4.0);
        }

        // ── Barra de iconos ──
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            let z = self.zoom;
            if tbtn(
                ui,
                &mut self.hint,
                Icon::ZoomOut,
                false,
                true,
                "Alejar",
                Some("Ctrl+rueda"),
                "reduce el zoom de la onda",
                Some(format!("{:.1}×", z)),
            ) {
                self.zoom = (self.zoom / 1.25).clamp(1.0, MAX_ZOOM);
            }
            if tbtn(
                ui,
                &mut self.hint,
                Icon::ZoomIn,
                false,
                true,
                "Acercar",
                Some("Ctrl+rueda"),
                "aumenta el zoom de la onda",
                Some(format!("{:.1}×", z)),
            ) {
                self.zoom = (self.zoom * 1.25).clamp(1.0, MAX_ZOOM);
            }
            if tbtn(
                ui,
                &mut self.hint,
                Icon::Fit,
                false,
                true,
                "Ajustar",
                Some("F"),
                "encuadra la selección (o toda la muestra si no hay selección)",
                None,
            ) {
                self.fit_view();
            }
            ui.label(
                egui::RichText::new(format!("{:.1}×", self.zoom))
                    .size(10.0)
                    .color(theme().text_dim),
            );
            vsep(ui);
            if tbtn(
                ui,
                &mut self.hint,
                Icon::SelectAll,
                false,
                true,
                "Seleccionar todo",
                Some("Ctrl+A"),
                "selecciona toda la muestra",
                None,
            ) {
                self.sel = Some((0.0, 1.0));
            }
            if tbtn(
                ui,
                &mut self.hint,
                Icon::Close,
                false,
                sel_range.is_some(),
                "Limpiar selección",
                Some("Esc"),
                "quita la selección de la onda",
                None,
            ) {
                self.sel = None;
            }
            vsep(ui);
            if let Some(ov) = self.overlay {
                if tbtn(
                    ui,
                    &mut self.hint,
                    Icon::Loop,
                    ov.loop_enabled,
                    true,
                    "Loop del clip",
                    None,
                    "activa o desactiva la repetición del tramo de loop",
                    Some(if ov.loop_enabled {
                        "activado".into()
                    } else {
                        "desactivado".into()
                    }),
                ) {
                    let mut e = self.overlay_edit.unwrap_or_default();
                    e.loop_enabled = Some(!ov.loop_enabled);
                    self.overlay_edit = Some(e);
                }
            }
            if is_launcher || self.overlay.is_some() {
                if tbtn(
                    ui,
                    &mut self.hint,
                    Icon::SetLoop,
                    false,
                    sel_range.is_some(),
                    "Loop = selección",
                    None,
                    "el loop pasa a ocupar justo la selección",
                    None,
                ) {
                    if let Some((lo, hi)) = sel_range {
                        if let Some(ov) = self.overlay {
                            let mut e = self.overlay_edit.unwrap_or_default();
                            e.loop_start_sec =
                                Some(((lo as f64 * secs) as f32 - ov.content_offset_sec).max(0.0));
                            e.loop_len_sec = Some((((hi - lo) as f64 * secs) as f32).max(0.001));
                            e.loop_enabled = Some(true);
                            self.overlay_edit = Some(e);
                        } else {
                            let sel_secs = (hi - lo) as f64 * secs;
                            let bars =
                                ((sel_secs / bar_secs).round().max(1.0) as i64).clamp(1, 255) as u8;
                            loop_cmd = Some((lo * secs_f, Some(bars)));
                        }
                    }
                }
            }
            if is_launcher {
                vsep(ui);
                let has = sel_range.is_some();
                if tbtn(
                    ui,
                    &mut self.hint,
                    Icon::Trim,
                    false,
                    has,
                    "Recortar",
                    None,
                    "el archivo queda solo con la selección (escribe un WAV nuevo)",
                    None,
                ) {
                    if let Some((lo, hi)) = sel_range {
                        op = Some(SampleOp::Trim(lo, hi));
                        self.sel = None;
                    }
                }
                if tbtn(
                    ui,
                    &mut self.hint,
                    Icon::Silence,
                    false,
                    has,
                    "Silenciar",
                    None,
                    "deja en silencio la selección",
                    None,
                ) {
                    if let Some((lo, hi)) = sel_range {
                        op = Some(SampleOp::Silence(lo, hi));
                    }
                }
                if tbtn(
                    ui,
                    &mut self.hint,
                    Icon::FadeIn,
                    false,
                    has,
                    "Fade in",
                    None,
                    "fundido de entrada sobre la selección",
                    None,
                ) {
                    if let Some((lo, hi)) = sel_range {
                        op = Some(SampleOp::FadeIn(lo, hi));
                    }
                }
                if tbtn(
                    ui,
                    &mut self.hint,
                    Icon::FadeOut,
                    false,
                    has,
                    "Fade out",
                    None,
                    "fundido de salida sobre la selección",
                    None,
                ) {
                    if let Some((lo, hi)) = sel_range {
                        op = Some(SampleOp::FadeOut(lo, hi));
                    }
                }
                if tbtn(
                    ui,
                    &mut self.hint,
                    Icon::Reverse,
                    false,
                    true,
                    "Reversa",
                    None,
                    if has {
                        "invierte la selección"
                    } else {
                        "invierte toda la muestra"
                    },
                    None,
                ) {
                    op = Some(match sel_range {
                        Some((lo, hi)) => SampleOp::ReverseRange(lo, hi),
                        None => SampleOp::Reverse,
                    });
                }
                if tbtn(
                    ui,
                    &mut self.hint,
                    Icon::Normalize,
                    false,
                    true,
                    "Normalizar archivo",
                    None,
                    "reescribe el WAV con el pico a 0.99 (no cambia la ganancia del clip)",
                    None,
                ) {
                    op = Some(SampleOp::Normalize);
                }
                vsep(ui);
                let r = ui.add(
                    egui::DragValue::new(&mut self.gain_db)
                        .range(-24.0..=24.0)
                        .speed(0.1)
                        .suffix(" dB"),
                );
                if r.hovered() || r.dragged() {
                    self.hint = Some((
                        "Ganancia: valor que escribe «Aplicar» en el WAV".into(),
                        Some(format!("{:.1} dB", self.gain_db)),
                    ));
                }
                let r = ui.small_button("Aplicar");
                if r.hovered() {
                    self.hint = Some((
                        "Aplicar: escribe un WAV nuevo con esa ganancia y recarga el clip".into(),
                        None,
                    ));
                }
                if r.clicked() {
                    op = Some(SampleOp::Gain((10.0f32).powf(self.gain_db / 20.0)));
                }
            }
        });
        ui.add_space(3.0);

        // ── Regla + marcadores + onda ──
        let avail_h = ui.available_height();
        let wave_h = if avail_h.is_finite() && avail_h < 4000.0 {
            (avail_h - (RULER_H + STRIP_H + OVERVIEW_H + STATUS_H + 22.0)).clamp(130.0, 320.0)
        } else {
            200.0
        };
        let (full, resp) =
            ui.allocate_exact_size(vec2(w, RULER_H + STRIP_H + wave_h), Sense::click_and_drag());
        let ruler = Rect::from_min_size(full.min, vec2(w, RULER_H));
        let strip = Rect::from_min_size(pos2(full.left(), ruler.bottom()), vec2(w, STRIP_H));
        let wave = Rect::from_min_max(pos2(full.left(), strip.bottom()), full.max);

        // zoom / desplazamiento con la rueda
        let zoom0 = self.zoom.clamp(1.0, MAX_ZOOM);
        let span0 = 1.0 / zoom0;
        self.scroll = self.scroll.clamp(0.0, (1.0 - span0).max(0.0));
        if resp.hovered() {
            let (dy, dx, ctrl) = ui.input(|i| {
                (
                    i.raw_scroll_delta.y,
                    i.raw_scroll_delta.x,
                    i.modifiers.ctrl || i.modifiers.command,
                )
            });
            if ctrl && dy.abs() > 0.5 {
                let px = resp
                    .hover_pos()
                    .map(|p| ((p.x - full.left()) / full.width()).clamp(0.0, 1.0))
                    .unwrap_or(0.5);
                let focus = self.scroll + px * span0;
                let nz = (zoom0 * (1.0 + dy * 0.002)).clamp(1.0, MAX_ZOOM);
                let nspan = 1.0 / nz;
                self.zoom = nz;
                self.scroll = (focus - px * nspan).clamp(0.0, (1.0 - nspan).max(0.0));
            } else if !ctrl && zoom0 > 1.01 {
                // La rueda desplaza horizontalmente cuando hay zoom (no roba el scroll vertical del panel).
                let delta = if dx.abs() > 0.5 { dx } else { dy };
                if delta.abs() > 0.5 {
                    self.scroll =
                        (self.scroll - delta * 0.0015 * span0).clamp(0.0, (1.0 - span0).max(0.0));
                }
            }
        }
        // atajos de teclado (solo con el puntero sobre la onda y sin escribir en un campo)
        if resp.hovered() && !ui.ctx().wants_keyboard_input() {
            let (esc, all, fit) = ui.input_mut(|i| {
                (
                    i.consume_key(egui::Modifiers::NONE, egui::Key::Escape),
                    i.consume_key(egui::Modifiers::COMMAND, egui::Key::A),
                    i.consume_key(egui::Modifiers::NONE, egui::Key::F),
                )
            });
            if esc {
                self.sel = None;
            }
            if all {
                self.sel = Some((0.0, 1.0));
            }
            if fit {
                self.fit_view();
            }
        }
        let zoom = self.zoom.clamp(1.0, MAX_ZOOM);
        let span = 1.0 / zoom;
        self.scroll = self.scroll.clamp(0.0, (1.0 - span).max(0.0));
        let a = self.scroll;
        let b = (a + span).min(1.0);
        let frac = |x: f32| {
            (a + ((x - full.left()) / full.width()).clamp(0.0, 1.0) * span).clamp(0.0, 1.0)
        };
        let to_x = |f: f32| full.left() + ((f - a) / span) * full.width();
        let sel_range = self
            .sel
            .map(|(s0, s1)| (s0.min(s1), s0.max(s1)))
            .filter(|(lo, hi)| hi - lo > 0.001);

        // candidatos a «asa» (marca arrastrable)
        let mut cands: Vec<(Grab, f32, f32, f32)> = Vec::new();
        if let Some(m) = marks {
            if m.arranger {
                cands.push((Grab::ContentStart, to_x(m.cs), strip.top() + 4.0, 7.0));
            }
            if m.arranger {
                cands.push((Grab::FadeIn, to_x(m.fi), wave.top() + 8.0, 10.0));
                cands.push((Grab::FadeOut, to_x(m.fo), wave.top() + 8.0, 10.0));
            }
        }
        if let Some((lo, hi)) = sel_range {
            cands.push((
                Grab::SelStart,
                to_x(lo),
                wave.center().y,
                wave.height() * 0.5,
            ));
            cands.push((Grab::SelEnd, to_x(hi), wave.center().y, wave.height() * 0.5));
        }
        let pick = |pos: egui::Pos2| -> Option<Grab> {
            cands
                .iter()
                .filter(|(_, x, y, tol)| {
                    (pos.x - x).abs() <= HANDLE_PX && (pos.y - y).abs() <= *tol
                })
                .min_by(|p, q| {
                    let sp = (pos.x - p.1).abs()
                        + if matches!(p.0, Grab::SelStart | Grab::SelEnd) {
                            4.0
                        } else {
                            0.0
                        };
                    let sq = (pos.x - q.1).abs()
                        + if matches!(q.0, Grab::SelStart | Grab::SelEnd) {
                            4.0
                        } else {
                            0.0
                        };
                    sp.partial_cmp(&sq).unwrap_or(std::cmp::Ordering::Equal)
                })
                .map(|c| c.0)
        };
        // Barra de loop estilo Hikaru: las banderas agarran en toda la altura de la franja
        // (±LOOP_HIT_PX) y el cuerpo entre ellas mueve el loop completo.
        let loop_zone = |pos: egui::Pos2| -> Option<Grab> {
            let m = marks?;
            let top = strip.top() + if m.arranger { 10.0 } else { -2.0 };
            if pos.y < top || pos.y > strip.bottom() + 4.0 {
                return None;
            }
            let (x0, x1) = (to_x(m.ls), to_x(m.le));
            let (d0, d1) = ((pos.x - x0).abs(), (pos.x - x1).abs());
            if d0 <= LOOP_HIT_PX || d1 <= LOOP_HIT_PX {
                // si el loop es muy corto y se solapan, gana la bandera más cercana
                return Some(if d0 <= d1 { Grab::LoopStart } else { Grab::LoopEnd });
            }
            (pos.x > x0 && pos.x < x1).then_some(Grab::LoopBody)
        };
        // Botones de longitud rápida (1 · 2 · 4 · 8 · 16 · ÷2 · ×2), a la derecha de la franja.
        let presets: [(&str, i32); 7] = [
            ("1", 1),
            ("2", 2),
            ("4", 4),
            ("8", 8),
            ("16", 16),
            ("÷2", -2),
            ("×2", -3),
        ];
        let show_presets = marks.is_some() && full.width() > 460.0;
        let preset_rect = |i: usize| -> Rect {
            let right = strip.right() - 6.0;
            let n = presets.len() as f32;
            let x0 = right - n * (PRESET_W + 2.0) + 2.0 + i as f32 * (PRESET_W + 2.0);
            Rect::from_min_size(
                pos2(x0, strip.top() + 4.0),
                vec2(PRESET_W, STRIP_H - 8.0),
            )
        };
        let preset_at = |pos: egui::Pos2| -> Option<usize> {
            if !show_presets {
                return None;
            }
            (0..presets.len()).find(|&i| preset_rect(i).expand(1.0).contains(pos))
        };
        let pick_all = |pos: egui::Pos2| -> Option<Grab> {
            if preset_at(pos).is_some() {
                return None;
            }
            loop_zone(pos).or_else(|| pick(pos))
        };
        let hover_pos = resp.hover_pos();
        let hover_grab = if self.grab.is_none() {
            hover_pos.and_then(pick_all)
        } else {
            None
        };

        // arrastre: se decide con la posición donde se PULSÓ (egui avisa del arrastre
        // unos píxeles después; usar esa posición hacía fallar el agarre de las asas)
        if resp.drag_started_by(egui::PointerButton::Primary) {
            if let Some(o) = ui.input(|i| i.pointer.press_origin()) {
                self.grab = pick_all(o);
                if matches!(
                    self.grab,
                    Some(Grab::LoopStart | Grab::LoopEnd | Grab::LoopBody)
                ) {
                    if let Some(m) = marks {
                        self.loop_drag = Some(LoopDrag {
                            press_x: o.x,
                            ls: m.ls as f64 * secs,
                            le: m.le as f64 * secs,
                            bars: lbars,
                        });
                    }
                } else if self.grab.is_none() && preset_at(o).is_none() {
                    let f = frac(o.x);
                    self.sel = Some((f, f));
                }
            }
        }
        if resp.dragged_by(egui::PointerButton::Primary) {
            if let Some(p) = resp.interact_pointer_pos() {
                let f = frac(p.x);
                let sec_at = (f as f64 * secs) as f32;
                match self.grab {
                    Some(Grab::SelStart) => {
                        if let Some((_, hi)) = self.sel.map(|(x, y)| (x.min(y), x.max(y))) {
                            self.sel = Some((f, hi));
                        }
                    }
                    Some(Grab::SelEnd) => {
                        if let Some((lo, _)) = self.sel.map(|(x, y)| (x.min(y), x.max(y))) {
                            self.sel = Some((lo, f));
                        }
                    }
                    Some(Grab::LoopStart | Grab::LoopEnd | Grab::LoopBody) => {
                        if let (Some(ld), Some(g)) = (self.loop_drag, self.grab) {
                            // Desplazamiento desde donde se pulsó, ajustado a la rejilla:
                            // pulso si hay zoom suficiente, compás si no. Mayús = libre.
                            let d_sec = ((p.x - ld.press_x) / full.width()) as f64 * span as f64 * secs;
                            let px_per_beat =
                                full.width() as f64 / (span as f64 * secs) * beat_secs;
                            let step = if px_per_beat >= 14.0 { beat_secs } else { bar_secs };
                            let free = ui.input(|i| i.modifiers.shift);
                            let dd = if free { d_sec } else { (d_sec / step).round() * step };
                            let min_len = 0.05_f64;
                            if let Some(ov) = self.overlay {
                                let mut e = self.overlay_edit.unwrap_or_default();
                                let off = ov.content_offset_sec as f64;
                                let (ls, le) = (ld.ls, ld.le);
                                match g {
                                    Grab::LoopBody => {
                                        let ns = (ls + dd).max(off);
                                        e.loop_start_sec = Some((ns - off) as f32);
                                    }
                                    Grab::LoopStart => {
                                        // El final se queda quieto; cambia el inicio y la longitud.
                                        let ns = (ls + dd).clamp(off, le - min_len);
                                        e.loop_start_sec = Some((ns - off) as f32);
                                        e.loop_len_sec = Some((le - ns) as f32);
                                    }
                                    _ => {
                                        let ne = (le + dd).max(ls + min_len);
                                        e.loop_len_sec = Some((ne - ls) as f32);
                                    }
                                }
                                self.overlay_edit = Some(e);
                            } else if is_launcher {
                                // Clip del lanzador: la longitud va en compases enteros.
                                match g {
                                    Grab::LoopBody => {
                                        let ns = (ld.ls + dd).clamp(0.0, (secs - 0.05).max(0.0));
                                        loop_cmd = Some((ns as f32, None));
                                    }
                                    Grab::LoopStart => {
                                        // Final fijo: el inicio se mueve de compás en compás.
                                        let nb = (ld.bars as f64 - (d_sec / bar_secs).round())
                                            .clamp(1.0, 255.0);
                                        let ns = (ld.le - nb * bar_secs).max(0.0);
                                        let nb = (((ld.le - ns) / bar_secs).round()).clamp(1.0, 255.0);
                                        loop_cmd = Some((ns as f32, Some(nb as u8)));
                                    }
                                    _ => {
                                        let nb = (((ld.le + d_sec - ld.ls) / bar_secs)
                                            .round())
                                            .clamp(1.0, 255.0);
                                        loop_cmd = Some((ld.ls as f32, Some(nb as u8)));
                                    }
                                }
                            }
                        }
                    }
                    Some(g) => {
                        if let Some(ov) = self.overlay {
                            let mut e = self.overlay_edit.unwrap_or_default();
                            let len = ov.clip_len_sec.max(0.0);
                            match g {
                                Grab::ContentStart => {
                                    e.content_offset_sec = Some(sec_at.min(secs_f - 0.001).max(0.0))
                                }
                                Grab::LoopStart => {
                                    e.loop_start_sec =
                                        Some((sec_at - ov.content_offset_sec).max(0.0));
                                }
                                Grab::LoopEnd => {
                                    let rel_end = (sec_at - ov.content_offset_sec).max(0.0);
                                    e.loop_len_sec = Some((rel_end - ov.loop_start_sec).max(0.001));
                                }
                                Grab::FadeIn => {
                                    e.fade_in_sec =
                                        Some((sec_at - ov.content_offset_sec).max(0.0).min(len));
                                }
                                Grab::FadeOut => {
                                    let end = ov.content_offset_sec + len;
                                    e.fade_out_sec = Some((end - sec_at).max(0.0).min(len));
                                }
                                _ => {}
                            }
                            self.overlay_edit = Some(e);
                        } else if is_launcher {
                            match g {
                                Grab::LoopStart => {
                                    loop_cmd =
                                        Some((sec_at.clamp(0.0, (secs_f - 0.05).max(0.0)), None))
                                }
                                Grab::LoopEnd => {
                                    let bars =
                                        (((sec_at - lstart) as f64 / bar_secs).round().max(1.0)
                                            as i64)
                                            .clamp(1, 255)
                                            as u8;
                                    loop_cmd = Some((lstart, Some(bars)));
                                }
                                _ => {}
                            }
                        }
                    }
                    None => {
                        if let Some((s0, _)) = self.sel {
                            self.sel = Some((s0, f));
                        }
                    }
                }
            }
        }
        if resp.dragged_by(egui::PointerButton::Middle) {
            let dx = resp.drag_delta().x;
            self.scroll =
                (self.scroll - dx / full.width() * span).clamp(0.0, (1.0 - span).max(0.0));
        }
        if resp.drag_stopped() {
            self.grab = None;
            self.loop_drag = None;
        }
        // Botones de longitud rápida del loop.
        if resp.clicked_by(egui::PointerButton::Primary) {
            if let Some(i) = resp.interact_pointer_pos().and_then(preset_at) {
                let code = presets[i].1;
                let cur_bars: f64 = if let Some(ov) = self.overlay {
                    ov.loop_len_sec as f64 / bar_secs
                } else {
                    lbars as f64
                };
                let new_bars: f64 = match code {
                    -2 => (cur_bars / 2.0).max(0.25),
                    -3 => (cur_bars * 2.0).min(255.0),
                    n => n as f64,
                };
                if let Some(_ov) = self.overlay {
                    let mut e = self.overlay_edit.unwrap_or_default();
                    e.loop_len_sec = Some((new_bars * bar_secs) as f32);
                    self.overlay_edit = Some(e);
                } else if is_launcher {
                    loop_cmd = Some((lstart, Some(new_bars.round().clamp(1.0, 255.0) as u8)));
                }
            }
        }
        if resp.double_clicked() {
            self.sel = None;
        }
        let cur_grab = self.grab.or(hover_grab);
        let over_preset = hover_pos.and_then(preset_at).is_some();
        if over_preset {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        } else if cur_grab == Some(Grab::LoopBody) {
            ui.ctx().set_cursor_icon(if self.grab.is_some() {
                egui::CursorIcon::Grabbing
            } else {
                egui::CursorIcon::Grab
            });
        } else if self.grab.is_some() || hover_grab.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        } else if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        }

        // ayuda del control bajo el ratón
        if resp.hovered() || self.grab.is_some() {
            let g = self.grab.or(hover_grab);
            let ov = self.overlay;
            let hint = match g {
                Some(Grab::ContentStart) => Some((
                    "Inicio: arrastra para elegir dónde empieza el audio del clip".to_string(),
                    ov.map(|o| format!("{:.3} s", o.content_offset_sec)),
                )),
                Some(Grab::LoopStart) => Some((
                    "Inicio del loop: arrastra para mover dónde empieza el tramo que se repite".to_string(),
                    Some(match ov { Some(o) => format!("{:.2} comp", o.loop_start_sec as f64 / bar_secs), None => format!("{:.3} s", lstart) }),
                )),
                Some(Grab::LoopEnd) => Some((
                    "Fin del loop: arrastra para cambiar la longitud del loop".to_string(),
                    Some(match ov { Some(o) => format!("{:.2} comp", o.loop_len_sec as f64 / bar_secs), None => format!("{} comp", lbars) }),
                )),
                Some(Grab::LoopBody) => Some((
                    "Loop: arrastra para mover el loop entero sin cambiar su longitud (Mayús = sin ajuste a la rejilla)".to_string(),
                    Some(match ov { Some(o) => format!("{:.2} comp", o.loop_len_sec as f64 / bar_secs), None => format!("{} comp", lbars) }),
                )),
                Some(Grab::FadeIn) => Some((
                    "Fade in: arrastra para alargar o acortar el fundido de entrada".to_string(),
                    ov.map(|o| format!("{:.0} ms", o.fade_in_sec * 1000.0)),
                )),
                Some(Grab::FadeOut) => Some((
                    "Fade out: arrastra para alargar o acortar el fundido de salida".to_string(),
                    ov.map(|o| format!("{:.0} ms", o.fade_out_sec * 1000.0)),
                )),
                Some(Grab::SelStart) | Some(Grab::SelEnd) => Some((
                    "Borde de la selección: arrastra para ajustarlo".to_string(),
                    sel_range.map(|(lo, hi)| format!("{:.3} → {:.3} s", lo as f64 * secs, hi as f64 * secs)),
                )),
                None => hover_pos.map(|p| {
                    let t = frac(p.x) as f64 * secs;
                    (
                        "Onda: arrastra para seleccionar un rango · Ctrl+rueda zoom · rueda desplaza · botón central arrastra".to_string(),
                        Some(format!("{:.3} s · {}", t, bar_beat(t, tempo))),
                    )
                }),
            };
            if hint.is_some() {
                self.hint = hint;
            }
        }

        // columnas min / max / RMS de la vista (en caché: solo se recalculan al cambiar la vista)
        let f0 = ((a * frames as f32) as usize).min(frames - 1);
        let f1 = (((b * frames as f32) as usize).max(f0 + 1)).min(frames);
        let cols = (full.width() as usize).clamp(1, 4096);
        let ck = (key.0, f0, f1, cols);
        if self.wave_cache.0 != ck {
            self.wave_cache.1 = self.pyr.columns(&sd.data, ch, f0, f1, cols);
            self.wave_cache.0 = ck;
        }
        if self.over_cache.0 != (key.0, 1024) {
            self.over_cache.1 = self.pyr.columns(&sd.data, ch, 0, frames, 1024);
            self.over_cache.0 = (key.0, 1024);
        }

        let p = ui.painter_at(full);
        p.rect_filled(ruler, 0.0, theme().surface_1);
        p.rect_filled(strip, 0.0, theme().surface_1);
        p.rect_filled(wave, 0.0, theme().surface_0);
        p.line_segment(
            [strip.left_bottom(), strip.right_bottom()],
            Stroke::new(1.0, theme().border),
        );
        // líneas guía de amplitud: 0, ±50 %
        let mid = wave.center().y;
        let half = wave.height() * 0.5 - 3.0;
        p.line_segment(
            [pos2(wave.left(), mid), pos2(wave.right(), mid)],
            Stroke::new(1.0, Color32::from_white_alpha(34)),
        );
        for k in [-0.5f32, 0.5] {
            p.line_segment(
                [
                    pos2(wave.left(), mid - k * half),
                    pos2(wave.right(), mid - k * half),
                ],
                Stroke::new(1.0, Color32::from_white_alpha(12)),
            );
        }
        // onda: pico (min/max) translúcido + cuerpo RMS sólido, amplitud lineal.
        // Fuera de la parte audible del clip se atenúa.
        let gain = marks.map(|m| 10f32.powf(m.gain_db / 20.0)).unwrap_or(1.0);
        let mut mesh = egui::Mesh::default();
        let colw = wave.width() / cols as f32;
        for (i, &(mn, mx, rms)) in self.wave_cache.1.iter().enumerate() {
            let x0 = wave.left() + i as f32 * colw;
            let fpos = a + (i as f32 + 0.5) / cols as f32 * span;
            let inside = marks
                .map(|m| !m.arranger || (fpos >= m.cs && fpos <= m.ce))
                .unwrap_or(true);
            let k = if inside { 1.0 } else { 0.35 };
            let ytop = mid - (mx * gain).clamp(-1.0, 1.0) * half;
            let ybot = mid - (mn * gain).clamp(-1.0, 1.0) * half;
            let (ytop, ybot) = if ybot - ytop < 1.0 {
                (mid - 0.5, mid + 0.5)
            } else {
                (ytop, ybot)
            };
            let r = Rect::from_min_max(pos2(x0, ytop), pos2(x0 + colw.max(1.0), ybot));
            mesh.add_colored_rect(r, WAVE_BODY.gamma_multiply(0.38 * k));
            let rh = (rms * gain).clamp(0.0, 1.0) * half;
            let rr = Rect::from_min_max(
                pos2(x0, mid - rh.max(0.5)),
                pos2(x0 + colw.max(1.0), mid + rh.max(0.5)),
            );
            mesh.add_colored_rect(rr, WAVE_BODY.gamma_multiply(k));
        }
        p.add(egui::Shape::mesh(mesh));

        // lo que NO suena del clip, atenuado
        if let Some(m) = marks.filter(|m| m.arranger) {
            let dim = Color32::from_rgba_unmultiplied(8, 9, 12, 150);
            let (xs, xe) = (
                to_x(m.cs).clamp(wave.left(), wave.right()),
                to_x(m.ce).clamp(wave.left(), wave.right()),
            );
            if xs > wave.left() {
                p.rect_filled(
                    Rect::from_min_max(wave.min, pos2(xs, wave.bottom())),
                    0.0,
                    dim,
                );
            }
            if xe < wave.right() {
                p.rect_filled(Rect::from_min_max(pos2(xe, wave.top()), wave.max), 0.0, dim);
            }
        }
        paint_time_grid(&p, ruler, wave, a, b, secs, tempo);

        // región de loop
        if let Some(m) = marks {
            if m.loop_on && m.le > m.ls {
                let (x0, x1) = (
                    to_x(m.ls).clamp(wave.left(), wave.right()),
                    to_x(m.le).clamp(wave.left(), wave.right()),
                );
                if x1 > x0 {
                    p.rect_filled(
                        Rect::from_min_max(pos2(x0, wave.top()), pos2(x1, wave.bottom())),
                        0.0,
                        Color32::from_rgba_unmultiplied(230, 190, 80, 6),
                    );
                }
            }
            // fades: zona atenuada sobre la rampa + asa
            if m.arranger {
                let (xs, xe) = (to_x(m.cs), to_x(m.ce));
                let shade = Color32::from_rgba_unmultiplied(0, 0, 0, 110);
                let (xfi, xfo) = (to_x(m.fi), to_x(m.fo));
                if xfi > xs {
                    p.add(egui::Shape::convex_polygon(
                        vec![
                            pos2(xs, wave.top()),
                            pos2(xfi, wave.top()),
                            pos2(xs, wave.bottom()),
                        ],
                        shade,
                        Stroke::NONE,
                    ));
                    p.line_segment(
                        [pos2(xs, wave.bottom()), pos2(xfi, wave.top())],
                        Stroke::new(1.5, FADE_IN_COL),
                    );
                }
                if xe > xfo {
                    p.add(egui::Shape::convex_polygon(
                        vec![
                            pos2(xe, wave.top()),
                            pos2(xfo, wave.top()),
                            pos2(xe, wave.bottom()),
                        ],
                        shade,
                        Stroke::NONE,
                    ));
                    p.line_segment(
                        [pos2(xe, wave.bottom()), pos2(xfo, wave.top())],
                        Stroke::new(1.5, FADE_OUT_COL),
                    );
                }
                let hot = |g: Grab| self.grab == Some(g) || hover_grab == Some(g);
                for (g, x, col) in [
                    (Grab::FadeIn, xfi, FADE_IN_COL),
                    (Grab::FadeOut, xfo, FADE_OUT_COL),
                ] {
                    let sz = if hot(g) { 9.0 } else { 7.0 };
                    let hr = Rect::from_center_size(pos2(x, wave.top() + 8.0), vec2(sz, sz));
                    p.rect_filled(hr, 2.0, col);
                    p.rect_stroke(hr, 2.0, Stroke::new(1.0, Color32::from_black_alpha(160)));
                }
                // bordes del clip
                for (x, w1) in [(xs, 1.5), (xe, 1.0)] {
                    p.line_segment(
                        [pos2(x, wave.top()), pos2(x, wave.bottom())],
                        Stroke::new(w1, START_COL.gamma_multiply(0.8)),
                    );
                }
            }
        }

        // franja de marcadores: bandera de Inicio + llave de Loop
        if let Some(m) = marks {
            let hot = |g: Grab| self.grab == Some(g) || hover_grab == Some(g);
            if m.arranger {
                let x = to_x(m.cs);
                let col = if hot(Grab::ContentStart) {
                    Color32::WHITE
                } else {
                    START_COL
                };
                p.line_segment(
                    [pos2(x, strip.top() + 1.0), pos2(x, strip.bottom())],
                    Stroke::new(1.5, col),
                );
                p.add(egui::Shape::convex_polygon(
                    vec![
                        pos2(x, strip.top() + 1.0),
                        pos2(x + 9.0, strip.top() + 4.5),
                        pos2(x, strip.top() + 8.0),
                    ],
                    col,
                    Stroke::NONE,
                ));
                p.text(
                    pos2(x + 12.0, strip.top() + 1.0),
                    egui::Align2::LEFT_TOP,
                    "Inicio",
                    egui::FontId::proportional(8.5),
                    START_COL,
                );
            }
            let (x0, x1) = (to_x(m.ls), to_x(m.le));
            let base = if m.loop_on { theme().accent_gold } else { theme().text_dim };
            let hs = hot(Grab::LoopStart);
            let he = hot(Grab::LoopEnd);
            let hb = hot(Grab::LoopBody);
            let dragging_loop = self.loop_drag.is_some();
            // Región del loop: velo suave en toda la franja + barra inferior (blanca al agarrarla).
            let vis0 = x0.max(strip.left());
            let vis1 = x1.min(strip.right());
            if vis1 > vis0 {
                p.rect_filled(
                    Rect::from_min_max(pos2(vis0, strip.top()), pos2(vis1, strip.bottom())),
                    0.0,
                    base.gamma_multiply(if m.loop_on { 0.16 } else { 0.08 }),
                );
                let bar = Rect::from_min_max(
                    pos2(vis0, strip.bottom() - 5.0),
                    pos2(vis1, strip.bottom()),
                );
                p.rect_filled(bar, 0.0, if hb { Color32::WHITE } else { base });
            }
            // Banderas triangulares: inicio ▶ y fin ◀ (como el piano roll de Hikaru).
            let flag = |x: f32, dir: f32, on: bool| {
                if x < strip.left() - 12.0 || x > strip.right() + 12.0 {
                    return;
                }
                let col = if on { Color32::WHITE } else { base };
                p.line_segment(
                    [pos2(x, strip.top() + 2.0), pos2(x, strip.bottom())],
                    Stroke::new(if on { 2.0 } else { 1.5 }, col),
                );
                p.add(egui::Shape::convex_polygon(
                    vec![
                        pos2(x, strip.bottom() - 14.0),
                        pos2(x + dir * 10.0, strip.bottom() - 7.0),
                        pos2(x, strip.bottom()),
                    ],
                    col,
                    Stroke::NONE,
                ));
            };
            flag(x0, 1.0, hs || (dragging_loop && self.grab == Some(Grab::LoopStart)));
            flag(x1, -1.0, he || (dragging_loop && self.grab == Some(Grab::LoopEnd)));
            // Guías que cruzan la onda mientras se agarra una bandera (o el cuerpo).
            let guide = Color32::from_rgba_unmultiplied(255, 255, 255, 150);
            if hs || hb {
                p.line_segment(
                    [pos2(x0, wave.top()), pos2(x0, wave.bottom())],
                    Stroke::new(1.0, guide),
                );
            }
            if he || hb {
                p.line_segment(
                    [pos2(x1, wave.top()), pos2(x1, wave.bottom())],
                    Stroke::new(1.0, guide),
                );
            }
            // Insignia con la longitud (compases) junto a la bandera activa.
            if hs || he || hb || dragging_loop {
                let bars = (m.le - m.ls) as f64 * secs / bar_secs;
                let txt = if (bars - bars.round()).abs() < 0.05 {
                    format!("{} COMP", bars.round() as i64)
                } else {
                    format!("{:.2} COMP", bars)
                };
                let cx = (if he { x1 } else if hs { x0 } else { (x0 + x1) * 0.5 })
                    .clamp(strip.left() + 34.0, strip.right() - 34.0);
                let pill = Rect::from_center_size(pos2(cx, strip.top() + 7.0), vec2(58.0, 12.0));
                p.rect_filled(pill, 3.0, Color32::from_rgb(16, 17, 20));
                p.text(
                    pill.center(),
                    egui::Align2::CENTER_CENTER,
                    txt,
                    egui::FontId::proportional(8.5),
                    theme().accent_gold,
                );
            } else if x1 - x0 > 60.0 {
                p.text(
                    pos2(x0 + 14.0, strip.top() + 7.0),
                    egui::Align2::LEFT_CENTER,
                    if m.loop_on { "LOOP" } else { "loop off" },
                    egui::FontId::proportional(8.5),
                    base.gamma_multiply(0.9),
                );
            }
            // Botones de longitud rápida.
            if show_presets {
                let cur = if let Some(o) = self.overlay {
                    o.loop_len_sec as f64 / bar_secs
                } else {
                    lbars as f64
                };
                for (i, (label, code)) in presets.iter().enumerate() {
                    let r = preset_rect(i);
                    let hov = hover_pos.map(|hp| r.contains(hp)).unwrap_or(false);
                    let active = *code > 0 && (cur - *code as f64).abs() < 0.05;
                    let bg = if active {
                        theme().accent_gold
                    } else if hov {
                        theme().surface_3
                    } else {
                        theme().surface_2
                    };
                    p.rect_filled(r, 3.0, bg);
                    p.text(
                        r.center(),
                        egui::Align2::CENTER_CENTER,
                        *label,
                        egui::FontId::proportional(9.0),
                        if active {
                            Color32::BLACK
                        } else if hov {
                            Color32::WHITE
                        } else {
                            theme().text_secondary
                        },
                    );
                }
            }
        }

        // selección
        if let Some((lo, hi)) = sel_range {
            let (x0, x1) = (
                to_x(lo).clamp(wave.left(), wave.right()),
                to_x(hi).clamp(wave.left(), wave.right()),
            );
            if x1 > x0 {
                p.rect_filled(
                    Rect::from_min_max(pos2(x0, wave.top()), pos2(x1, wave.bottom())),
                    0.0,
                    Color32::from_rgba_unmultiplied(120, 190, 255, 28),
                );
                for (g, x) in [(Grab::SelStart, to_x(lo)), (Grab::SelEnd, to_x(hi))] {
                    let hot = self.grab == Some(g) || hover_grab == Some(g);
                    p.line_segment(
                        [pos2(x, wave.top()), pos2(x, wave.bottom())],
                        Stroke::new(
                            if hot { 2.0 } else { 1.0 },
                            Color32::from_rgb(160, 210, 255),
                        ),
                    );
                }
            }
        }

        // cursor de lectura bajo el ratón
        if self.grab.is_none() {
            if let Some(hp) = hover_pos.filter(|hp| wave.contains(*hp)) {
                p.line_segment(
                    [pos2(hp.x, wave.top()), pos2(hp.x, wave.bottom())],
                    Stroke::new(1.0, Color32::from_white_alpha(60)),
                );
            }
        }

        // playhead real, mapeado al offset del loop (solo clips de launcher)
        if is_launcher
            && t < lanzadera_core::MAX_TRACKS
            && shared.rt.active_scene(t) == Some(s as u8)
        {
            let lt = (lbars as u32 * lanzadera_core::TICKS_PER_BAR as u32).max(1);
            let pos = shared.rt.playhead(t) as f32 / lt as f32;
            let file_pos = lstart as f64 + pos as f64 * loop_secs;
            let fx = (file_pos / secs).clamp(0.0, 1.0) as f32;
            if fx >= a && fx <= b {
                let x = to_x(fx);
                p.line_segment(
                    [pos2(x, ruler.bottom()), pos2(x, wave.bottom())],
                    Stroke::new(1.5, Color32::WHITE),
                );
                p.add(egui::Shape::convex_polygon(
                    vec![
                        pos2(x - 4.0, ruler.bottom() - 6.0),
                        pos2(x + 4.0, ruler.bottom() - 6.0),
                        pos2(x, ruler.bottom()),
                    ],
                    Color32::WHITE,
                    Stroke::NONE,
                ));
            }
        }
        p.rect_stroke(full, 0.0, Stroke::new(1.0, theme().border));

        // ── Mini-mapa de navegación ──
        let (ovr, ovresp) = ui.allocate_exact_size(vec2(w, OVERVIEW_H), Sense::click_and_drag());
        if ovresp.dragged() || ovresp.clicked() {
            if let Some(pp) = ovresp.interact_pointer_pos() {
                let f = ((pp.x - ovr.left()) / ovr.width()).clamp(0.0, 1.0);
                self.scroll = (f - span * 0.5).clamp(0.0, (1.0 - span).max(0.0));
            }
        }
        if ovresp.hovered() || ovresp.dragged() {
            self.hint = Some((
                "Mini-mapa: arrastra para desplazar la vista; clic para centrarla".to_string(),
                Some(format!("{:.1}×", self.zoom)),
            ));
        }
        {
            let po = ui.painter_at(ovr);
            po.rect_filled(ovr, 2.0, theme().surface_1);
            let ocols = self.over_cache.1.len().max(1);
            let oh = ovr.height() * 0.5 - 1.0;
            let ow = ovr.width() / ocols as f32;
            let mut m = egui::Mesh::default();
            for (i, &(mn, mx, _)) in self.over_cache.1.iter().enumerate() {
                let pk = mn.abs().max(mx.abs()).clamp(0.0, 1.0) * oh;
                let x0 = ovr.left() + i as f32 * ow;
                m.add_colored_rect(
                    Rect::from_min_max(
                        pos2(x0, ovr.center().y - pk.max(0.5)),
                        pos2(x0 + ow.max(1.0), ovr.center().y + pk.max(0.5)),
                    ),
                    WAVE_BODY.gamma_multiply(0.55),
                );
            }
            po.add(egui::Shape::mesh(m));
            let vx0 = ovr.left() + a * ovr.width();
            let vx1 = ovr.left() + b * ovr.width();
            let vr =
                Rect::from_min_max(pos2(vx0, ovr.top()), pos2(vx1.max(vx0 + 3.0), ovr.bottom()));
            po.rect_filled(vr, 2.0, Color32::from_rgba_unmultiplied(255, 255, 255, 22));
            po.rect_stroke(vr, 2.0, Stroke::new(1.0, theme().text_secondary));
            po.rect_stroke(ovr, 2.0, Stroke::new(1.0, theme().border));
        }

        // ── Línea de estado (altura reservada: no mueve el layout) ──
        let (st, _) = ui.allocate_exact_size(vec2(w, STATUS_H), Sense::hover());
        {
            let ps = ui.painter_at(st);
            let left = if let Some((lo, hi)) = sel_range {
                let (l, h) = (lo as f64 * secs, hi as f64 * secs);
                Some((
                    format!(
                        "Selección {:.3} → {:.3} s · {:.3} s · {:.2} tiempos",
                        l,
                        h,
                        h - l,
                        (h - l) / beat_secs
                    ),
                    theme().text_secondary,
                ))
            } else if !self.msg.is_empty() {
                Some((self.msg.clone(), theme().accent))
            } else {
                Some((
                    "Arrastra sobre la onda para seleccionar un rango".to_string(),
                    theme().text_dim,
                ))
            };
            if let Some((txt, col)) = left {
                ps.text(
                    pos2(st.left() + 2.0, st.center().y),
                    egui::Align2::LEFT_CENTER,
                    txt,
                    egui::FontId::proportional(10.0),
                    col,
                );
            }
            ps.text(
                pos2(st.right() - 2.0, st.center().y),
                egui::Align2::RIGHT_CENTER,
                "Esc limpia · Ctrl+A todo · F ajusta · Ctrl+rueda zoom",
                egui::FontId::proportional(9.0),
                theme().text_dim,
            );
        }

        // ── Aplicar lo pedido ──
        if is_launcher {
            let (t, s) = self.target.unwrap_or((usize::MAX, usize::MAX));
            if let Some((start, bars)) = loop_cmd {
                shared.edit(|st| {
                    if let Some(Some(c)) = st.tracks.get_mut(t).and_then(|tr| tr.clips.get_mut(s)) {
                        c.loop_start_sec = start;
                        if let Some(b) = bars {
                            c.loop_bars = b;
                        }
                    }
                });
                self.msg = match bars {
                    Some(b) => format!("Loop: empieza en {:.2} s · {} compases", start, b),
                    None => format!("Inicio del loop: {:.2} s", start),
                };
            }
            if let Some(o) = op {
                self.msg = match lanzadera_engine::sample_edit::apply(shared, t, s, o) {
                    Ok(m) => format!("Aplicado: {}", m),
                    Err(e) => format!("⚠ {}", e),
                };
            }
        }
    }

    /// Encuadra la selección (o toda la muestra si no hay selección).
    fn fit_view(&mut self) {
        let sel = self
            .sel
            .map(|(s0, s1)| (s0.min(s1), s0.max(s1)))
            .filter(|(lo, hi)| hi - lo > 0.001);
        if let Some((lo, hi)) = sel {
            let span = (hi - lo).max(0.001);
            self.zoom = (1.0 / (span * 1.1)).clamp(1.0, MAX_ZOOM);
            let nspan = 1.0 / self.zoom;
            self.scroll = (lo - (nspan - span) * 0.5).clamp(0.0, (1.0 - nspan).max(0.0));
        } else {
            self.zoom = 1.0;
            self.scroll = 0.0;
        }
    }

    /// Deshace un cambio local de cortes/piezas sin aplicar (`false` si no hay).
    pub fn pieces_undo(&mut self) -> bool {
        self.pieces.undo()
    }

    /// Rehace un cambio local de cortes/piezas (`false` si no hay).
    pub fn pieces_redo(&mut self) -> bool {
        self.pieces.redo()
    }

    pub fn pieces_can_undo(&self) -> bool {
        self.pieces.can_undo()
    }

    pub fn pieces_can_redo(&self) -> bool {
        self.pieces.can_redo()
    }

    /// El puntero está sobre la línea de tiempo de cortes del editor de clips.
    pub fn pieces_hot(&self, frame: u64) -> bool {
        self.pieces.hot(frame)
    }

    /// Orden de teclado para la línea de tiempo de cortes del editor de clips.
    pub fn pieces_command(&mut self, c: crate::sample_timeline::TlCommand) {
        self.pieces.command(c);
    }

    pub fn show(&mut self, ctx: &egui::Context, shared: &SessionShared) {
        if !self.open {
            self.hovered = false;
            self.pieces.clear_hot();
            return;
        }
        let is_launcher = self.target.is_some();
        if !is_launcher && self.path_target.is_none() {
            return;
        }
        let mut open = true;
        let title = if let Some(p) = &self.path_target {
            format!("Editor de muestra — {}", p.rsplit('/').next().unwrap_or(p))
        } else {
            "Editor de muestra".to_string()
        };
        let win = egui::Window::new(title)
            .open(&mut open)
            .default_size([920.0, 480.0])
            .min_size([540.0, 300.0])
            .resizable(true)
            .show(ctx, |ui| {
                self.render(ui, shared);
            });
        self.hovered = win
            .and_then(|w| {
                ctx.pointer_hover_pos()
                    .map(|p| w.response.rect.contains(p))
            })
            .unwrap_or(false);
        self.open = open;
    }
}
