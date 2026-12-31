// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Herramientas de edición de la vista STEP: copiar, cortar, pegar, borrar,
//! duplicar compases, mover filas y deshacer.

use std::sync::Arc;

use caja_core::pattern::STEPS_PER_BAR;
use caja_core::pieces::{NUM_PIECES, PAD_ORDER};
use lanzadera_engine::shared::SessionShared;

use super::super::*;

const UNDO_MAX: usize = 50;

impl SessionView {
    /// Guarda el patrón activo antes de una herramienta.
    fn step_push_undo(&mut self) {
        if let Some(s) = &self.groove_snap {
            if self.groove_step_undo.len() >= UNDO_MAX {
                self.groove_step_undo.remove(0);
            }
            self.groove_step_undo.push((s.active, s.pattern.clone()));
        }
    }

    pub(in crate::view) fn step_move_row(
        &mut self,
        shared: &Arc<SessionShared>,
        (src, dst): (usize, usize),
        (first, len): (usize, usize),
        copy: bool,
    ) {
        self.step_push_undo();
        let n = shared.groove.move_row(src, dst, first, len, copy);
        if n == 0 {
            self.groove_step_undo.pop();
            return;
        }
        self.dirty = true;
        self.msg = format!("{n} golpes {}", if copy { "copiados" } else { "movidos" });
    }

    /// Botones de la fila de compases. `(first, len)` son los pasos visibles.
    pub(in crate::view) fn groove_step_toolbar(
        &mut self,
        ui: &mut egui::Ui,
        shared: &Arc<SessionShared>,
        (first, len): (usize, usize),
    ) {
        let bars = self.groove_snap.as_ref().map_or(1, |s| s.pattern.bars.max(1));
        let sel = self.groove_sel_pad.min(PAD_ORDER.len() - 1);
        let target = PAD_ORDER[sel];
        let pieces: Vec<usize> = if self.groove_step_all_rows {
            (0..NUM_PIECES).collect()
        } else {
            vec![target]
        };

        if ui
            .selectable_label(!self.groove_step_all_rows, format!("Fila: {}", groove_pad_name(sel)))
            .on_hover_text("Las herramientas actúan sobre la fila seleccionada (compases visibles)")
            .clicked()
        {
            self.groove_step_all_rows = false;
        }
        if ui
            .selectable_label(self.groove_step_all_rows, "Todo")
            .on_hover_text("Las herramientas actúan sobre todas las filas (compases visibles)")
            .clicked()
        {
            self.groove_step_all_rows = true;
        }
        if ui.button("Copiar").clicked() {
            self.groove_step_clipboard = Some(shared.groove.copy_region(&pieces, first, len));
            self.msg = "Copiado".into();
        }
        if ui.button("Cortar").clicked() {
            self.step_push_undo();
            self.groove_step_clipboard = Some(shared.groove.copy_region(&pieces, first, len));
            shared.groove.clear_region(&pieces, first, len);
            self.dirty = true;
        }
        if ui
            .add_enabled(self.groove_step_clipboard.is_some(), egui::Button::new("Pegar"))
            .on_hover_text("Pega desde el primer compás visible")
            .clicked()
        {
            if let Some(clip) = self.groove_step_clipboard.clone() {
                self.step_push_undo();
                shared.groove.paste_region(&clip, first, Some(target));
                self.dirty = true;
            }
        }
        if ui.button("Borrar").clicked() {
            self.step_push_undo();
            shared.groove.clear_region(&pieces, first, len);
            self.dirty = true;
        }

        // None = cerrado · Some(None) = todos · Some(Some(b)) = el compás b
        let mut duplicate: Option<Option<usize>> = None;
        ui.menu_button("Duplicar compás ▾", |ui| {
            for b in 0..bars {
                if ui.button(format!("Compás {}", b + 1)).clicked() {
                    duplicate = Some(Some(b));
                    ui.close_menu();
                }
            }
            ui.separator();
            if ui.button("Todos").clicked() {
                duplicate = Some(None);
                ui.close_menu();
            }
        });
        if let Some(src) = duplicate {
            self.step_push_undo();
            match shared.groove.duplicate_bars(src) {
                Ok((dst, n)) => {
                    self.groove_follow_playhead = false;
                    self.groove_bar = dst;
                    self.groove_page = dst / 2;
                    self.dirty = true;
                    self.msg = if n == 1 {
                        format!("Compás duplicado en el {}", dst + 1)
                    } else {
                        format!("Compases duplicados en {}-{}", dst + 1, dst + n)
                    };
                }
                Err(e) => {
                    self.groove_step_undo.pop();
                    self.msg = format!("No se puede duplicar: {e}");
                }
            }
        }

        if ui
            .add_enabled(!self.groove_step_undo.is_empty(), egui::Button::new("↶"))
            .on_hover_text("Deshacer la última herramienta STEP")
            .clicked()
        {
            if let Some((slot, pattern)) = self.groove_step_undo.pop() {
                shared.groove.restore_pattern(slot, pattern);
                self.dirty = true;
            }
        }
    }

    /// Menú del Browser: suma la muestra al banco del pad seleccionado.
    pub(in crate::view) fn groove_add_to_bank_menu(
        &mut self,
        resp: &egui::Response,
        shared: &Arc<SessionShared>,
        path: &str,
    ) {
        resp.context_menu(|ui| {
            if ui.button("Agregar muestra al banco de celdas del pad seleccionado").clicked() {
                let pad = self.groove_sel_pad.min(PAD_ORDER.len() - 1);
                self.history_push_now(shared);
                self.msg = match shared.add_pad_sample(pad, path) {
                    Ok(n) => {
                        self.groove_wave_cache_pad[pad] = usize::MAX;
                        self.groove_wave_cache[pad] = None;
                        self.dirty = true;
                        format!("Pad {}: muestra agregada al banco ({n} en total)", pad + 1)
                    }
                    Err(e) => format!("⚠ {e}"),
                };
                ui.close_menu();
            }
        });
    }
}

/// Pasos del patrón que corresponden a las columnas visibles (con clip vinculado
/// la vista puede ir más allá del largo del patrón).
pub(in crate::view) fn visible_pattern_steps(first: usize, cols: usize, steps: usize) -> (usize, usize) {
    let steps = steps.max(STEPS_PER_BAR);
    let start = first % steps;
    (start, cols.min(steps - start))
}
