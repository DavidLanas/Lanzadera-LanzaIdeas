//! Editor de clips de audio del lanzador · cortes y piezas (lógica Bitwig).
//!
//! Un clip del lanzador es un único archivo, así que los cortes no pueden vivir como clips
//! separados (como en el arranger). Aquí la muestra original se divide en *piezas*
//! (`src_lo..src_hi` del original colocada en `pos`) que se editan sin tocar el audio:
//! cuchillo, estirar/reducir desde los bordes y mover, con la misma línea de tiempo y
//! herramientas que el editor del arranger (`sample_timeline`). Al pulsar «Aplicar cortes» se
//! compone un WAV nuevo (`<nombre>_cortes.wav`) y el clip lo recarga; el original no se toca.
//! «Descartar» vuelve a la muestra cargada. Todo en frames del original; la línea de tiempo
//! trabaja en ticks (480 PPQ) al tempo del proyecto.
use crate::sample_timeline::{SampleTimeline, TlAction, TlClip, TlCtx};
use egui::RichText;
use lanzadera_core::PPQ;
use lanzadera_engine::sample_edit::{render_pieces, PieceSpec};
use lanzadera_engine::shared::{SampleData, SessionShared};
use std::sync::Arc;

#[derive(Clone, Copy, Debug)]
struct Piece {
    id: u64,
    src_lo: i64,
    src_hi: i64,
    pos: i64,
}

#[derive(Default)]
pub struct PieceEditor {
    tl: SampleTimeline,
    /// Identidad de la muestra cargada con la que se inició la sesión de cortes.
    key: usize,
    orig: Option<Arc<SampleData>>,
    pieces: Vec<Piece>,
    next_id: u64,
    selected: Option<u64>,
    dirty: bool,
}

/// Rejilla de los cortes: semicorchea.
const SNAP_TICKS: f64 = PPQ as f64 / 4.0;

impl PieceEditor {
    fn reset(&mut self, sd: &Arc<SampleData>) {
        let ch = sd.channels.max(1) as usize;
        let frames = (sd.data.len() / ch) as i64;
        self.key = Arc::as_ptr(sd) as usize;
        self.orig = Some(sd.clone());
        self.next_id = 2;
        self.pieces = vec![Piece {
            id: 1,
            src_lo: 0,
            src_hi: frames,
            pos: 0,
        }];
        self.selected = Some(1);
        self.dirty = false;
    }

    /// Dibuja el editor de piezas. Devuelve un mensaje de estado si se aplicó algo.
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        shared: &SessionShared,
        t: usize,
        s: usize,
        sd: &Arc<SampleData>,
        tempo: f64,
        name: &str,
    ) -> Option<String> {
        if self.key != Arc::as_ptr(sd) as usize || self.orig.is_none() {
            self.reset(sd);
        }
        let orig = self.orig.clone()?;
        let ch = orig.channels.max(1) as usize;
        let frames = (orig.data.len() / ch) as i64;
        // frames de la muestra por tick
        let fpt = (orig.sample_rate.max(1) as f64) / ((tempo.max(20.0) / 60.0) * PPQ as f64);
        let to_tick = |f: i64| -> u64 { (f as f64 / fpt).round().max(0.0) as u64 };
        let to_frame = |tk: u64| -> i64 { (tk as f64 * fpt).round() as i64 };

        let clips: Vec<TlClip> = self
            .pieces
            .iter()
            .enumerate()
            .map(|(i, p)| TlClip {
                id: p.id,
                track_id: 0,
                name: format!("pieza {}", i + 1),
                start_tick: to_tick(p.pos),
                length_tick: to_tick(p.src_hi - p.src_lo).max(1),
                content_offset_tick: to_tick(p.src_lo),
                rate: 1.0,
                muted: false,
            })
            .collect();
        let snap_fn = |tk: u64| ((tk as f64 / SNAP_TICKS).round() * SNAP_TICKS) as u64;
        let actions = {
            let cx = TlCtx {
                title: format!("{} · Cortes", name),
                clips: &clips,
                selected: self.selected,
                data: Some(&*orig),
                frames_per_tick: fpt,
                snap: &snap_fn,
                fit_key: self.key as u64,
            };
            self.tl.show(ui, &cx)
        };

        for a in actions {
            match a {
                TlAction::Select(id) => self.selected = Some(id),
                TlAction::Split { id, at_tick } => {
                    let at = to_frame(at_tick);
                    if let Some(i) = self.pieces.iter().position(|p| p.id == id) {
                        let p = self.pieces[i];
                        let len = p.src_hi - p.src_lo;
                        let k = at - p.pos;
                        if k > 0 && k < len {
                            let id2 = self.next_id;
                            self.next_id += 1;
                            self.pieces[i].src_hi = p.src_lo + k;
                            self.pieces.push(Piece {
                                id: id2,
                                src_lo: p.src_lo + k,
                                src_hi: p.src_hi,
                                pos: at,
                            });
                            self.selected = Some(id);
                            self.dirty = true;
                        }
                    }
                }
                TlAction::Resize {
                    id,
                    start_tick,
                    length_tick,
                    content_offset_tick,
                } => {
                    if let Some(p) = self.pieces.iter_mut().find(|p| p.id == id) {
                        let cur_start = to_tick(p.pos);
                        let cur_len = to_tick(p.src_hi - p.src_lo).max(1);
                        let cur_off = to_tick(p.src_lo);
                        // Solo se reconvierte lo que cambió: sin deriva en el borde intacto.
                        let new_pos = if start_tick == cur_start {
                            p.pos
                        } else {
                            to_frame(start_tick)
                        };
                        let new_lo = if content_offset_tick == cur_off {
                            p.src_lo
                        } else {
                            to_frame(content_offset_tick)
                        };
                        let new_hi = if start_tick + length_tick == cur_start + cur_len {
                            p.src_hi
                        } else {
                            new_lo + to_frame(length_tick)
                        };
                        let new_lo = new_lo.clamp(0, frames);
                        let new_hi = new_hi.clamp(0, frames);
                        if new_hi > new_lo {
                            p.pos = new_pos;
                            p.src_lo = new_lo;
                            p.src_hi = new_hi;
                            self.dirty = true;
                        }
                    }
                }
                TlAction::Move {
                    id, start_tick, ..
                } => {
                    if let Some(i) = self.pieces.iter().position(|p| p.id == id) {
                        let mut p = self.pieces.remove(i);
                        p.pos = to_frame(start_tick);
                        // la pieza movida queda encima de las demás
                        self.pieces.push(p);
                        self.dirty = true;
                    }
                }
                TlAction::Remove(id) => {
                    self.pieces.retain(|p| p.id != id);
                    if self.selected == Some(id) {
                        self.selected = self.pieces.last().map(|p| p.id);
                    }
                    self.dirty = true;
                }
            }
        }

        let mut msg = None;
        ui.horizontal(|ui| {
            if self.dirty {
                ui.label(
                    RichText::new("Cambios sin aplicar")
                        .size(10.0)
                        .color(crate::theme::theme().accent_gold),
                );
            } else {
                ui.label(
                    RichText::new("Corta con el cuchillo, ajusta los bordes y mueve las piezas; luego aplica")
                        .size(10.0)
                        .color(crate::theme::theme().text_dim),
                );
            }
            if ui
                .add_enabled(self.dirty, egui::Button::new("✔ Aplicar cortes"))
                .on_hover_text("compone las piezas en un WAV nuevo y recarga el clip (el original no se toca)")
                .clicked()
            {
                let specs: Vec<PieceSpec> = self
                    .pieces
                    .iter()
                    .map(|p| PieceSpec {
                        src_lo: p.src_lo.max(0) as usize,
                        src_hi: p.src_hi.max(0) as usize,
                        pos: p.pos,
                    })
                    .collect();
                msg = Some(match render_pieces(shared, t, s, &orig, &specs) {
                    Ok(m) => {
                        self.dirty = false;
                        format!("Cortes aplicados: {}", m)
                    }
                    Err(e) => format!("⚠ {}", e),
                });
            }
            if ui
                .add_enabled(self.dirty, egui::Button::new("↺ Descartar"))
                .on_hover_text("vuelve a la muestra cargada y deshace los cortes sin aplicar")
                .clicked()
            {
                self.reset(&orig);
            }
        });
        msg
    }
}
