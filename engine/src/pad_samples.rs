// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Muestras puestas a mano en los pads: se guardan en el proyecto (`SessionState`)
//! y se reflejan en la biblioteca, para que el cargador no las pise al re-escanear.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;

use caja_core::kit::NUM_PADS;
use lanzadera_core::session::GroovePadSamples;

use crate::caja_drums::library_state;
use crate::caja_drums::loader::decode_sample_path;
use crate::caja_drums::store::CajaStore;
use crate::shared::SessionShared;

/// Proyecto cargado, nuevo o deshacer: aplica su lista y recarga si cambió.
pub fn apply(store: &CajaStore, list: &[GroovePadSamples]) {
    let lib = library_state::shared();
    let mut g = lib.lock().unwrap_or_else(|e| e.into_inner());
    if g.manual == list {
        return;
    }
    for old in &g.manual {
        // Vaciar para que no quede el banco manual anterior.
        if !list.contains(old) && old.pad < NUM_PADS {
            store.set_bank_len(old.pad, 0);
        }
    }
    g.manual = list.to_vec();
    g.pins_dirty = true;
    g.dirty = true;
}

/// Guardar: mismas muestras en otra ruta; no hace falta recargar.
pub(crate) fn adopt(list: &[GroovePadSamples]) {
    let lib = library_state::shared();
    let mut g = lib.lock().unwrap_or_else(|e| e.into_inner());
    let old = std::mem::replace(&mut g.manual, list.to_vec());
    for (before, after) in old.iter().zip(list) {
        let renamed: Vec<(&String, &String)> = before
            .paths
            .iter()
            .zip(&after.paths)
            .chain(before.edits.iter().map(|e| &e.1).zip(after.edits.iter().map(|e| &e.1)))
            .collect();
        let pad = before.pad.min(NUM_PADS - 1);
        for p in g.bank_paths[pad].iter_mut() {
            if let Some((_, new)) = renamed.iter().find(|(o, _)| *o == p) {
                *p = (*new).clone();
            }
        }
    }
}

fn for_each_path(m: &mut GroovePadSamples, mut f: impl FnMut(&mut String)) {
    m.paths.iter_mut().for_each(&mut f);
    for (original, edited) in m.edits.iter_mut() {
        f(original);
        f(edited);
    }
    m.pin.iter_mut().for_each(f);
}

/// Rutas relativas al proyecto → absolutas. Las de la carpeta de samples no se tocan.
pub(crate) fn absolutize(list: &mut [GroovePadSamples], base: &Path) {
    for m in list {
        for_each_path(m, |p| {
            let full = base.join(p.as_str());
            if Path::new(p.as_str()).is_relative() && full.is_file() {
                *p = full.to_string_lossy().into_owned();
            }
        });
    }
}

/// Copia a `<proyecto>_audio/pads/` las muestras manuales y deja rutas relativas.
pub(crate) fn collect(
    list: &mut [GroovePadSamples],
    dir: &Path,
    audio_dir_name: &str,
) -> Result<(), String> {
    let rel_dir = PathBuf::from(audio_dir_name).join("pads");
    let dest_dir = dir.join(&rel_dir);
    for m in list {
        // El original de una edición solo se copia si además se añadió a mano.
        let wanted: Vec<String> = m
            .paths
            .iter()
            .chain(m.edits.iter().map(|e| &e.1))
            .cloned()
            .collect();
        let mut renames: Vec<(String, String)> = Vec::new();
        for p in wanted {
            let src = dir.join(&p);
            if let Ok(rel) = src.strip_prefix(dir) {
                if rel.starts_with(audio_dir_name) {
                    renames.push((p, rel.to_string_lossy().into_owned()));
                    continue;
                }
            }
            if !src.is_file() {
                eprintln!("[proyecto] muestra de pad no encontrada: {p}");
                continue;
            }
            std::fs::create_dir_all(&dest_dir).map_err(|e| e.to_string())?;
            let data = std::fs::read(&src).map_err(|e| format!("{p}: {e}"))?;
            let name = src.file_name().and_then(|n| n.to_str()).unwrap_or("muestra.wav");
            let mut n = 0;
            let file = loop {
                let prefix = if n == 0 { String::new() } else { format!("{n}_") };
                let file = format!("pad{}_{prefix}{name}", m.pad + 1);
                match std::fs::read(dest_dir.join(&file)) {
                    Ok(old) if old == data => break file,
                    Ok(_) => n += 1,
                    Err(_) => {
                        std::fs::write(dest_dir.join(&file), &data).map_err(|e| e.to_string())?;
                        break file;
                    }
                }
            };
            renames.push((p, rel_dir.join(file).to_string_lossy().into_owned()));
        }
        for_each_path(m, |p| {
            if let Some((_, new)) = renames.iter().find(|(old, _)| old == p) {
                *p = new.clone();
            }
        });
    }
    Ok(())
}

impl SessionShared {
    /// Cambia la entrada manual de un pad en el proyecto y en la biblioteca.
    fn edit_pad(&self, pad: usize, f: impl FnOnce(&mut GroovePadSamples)) {
        let mut list = Vec::new();
        self.edit(|st| {
            let i = match st.groove_pad_samples.iter().position(|m| m.pad == pad) {
                Some(i) => i,
                None => {
                    st.groove_pad_samples.push(GroovePadSamples {
                        pad,
                        ..Default::default()
                    });
                    st.groove_pad_samples.len() - 1
                }
            };
            f(&mut st.groove_pad_samples[i]);
            list = st.groove_pad_samples.clone();
        });
        let lib = library_state::shared();
        let mut g = lib.lock().unwrap_or_else(|e| e.into_inner());
        g.manual = list;
        g.pins_dirty = true;
        // Si el cargador está a medias, que repita con los datos nuevos.
        if g.loading {
            g.dirty = true;
        }
    }

    /// Anota en la biblioteca qué hay en la posición `at` (la última) del banco.
    fn set_bank_entry(&self, pad: usize, at: usize, path: Option<&str>) {
        let lib = library_state::shared();
        let mut g = lib.lock().unwrap_or_else(|e| e.into_inner());
        if g.lib.cells.len() < NUM_PADS {
            g.lib.cells.resize(NUM_PADS, Vec::new());
        }
        g.bank_paths[pad].truncate(at);
        g.lib.cells[pad].truncate(at);
        if let Some(p) = path {
            g.bank_paths[pad].push(p.to_string());
            g.lib.cells[pad].push(p.to_string());
        }
    }

    /// La muestra pasa a ser la única del pad (arrastrar al pad, pegar, duplicar).
    /// `None` deja el pad vacío (cortar).
    pub fn set_pad_sample(&self, pad: usize, path: Option<String>) {
        if pad >= NUM_PADS {
            return;
        }
        self.edit_pad(pad, |m| {
            m.replace = true;
            m.paths = path.iter().cloned().collect();
            m.edits.clear();
            m.pin = None;
        });
        self.set_bank_entry(pad, 0, path.as_deref());
        self.caja_store.pin_idx[pad].store(-1, Ordering::Relaxed);
        self.caja_store.pin_missing[pad].store(false, Ordering::Relaxed);
    }

    /// Suma una muestra al banco del pad. Devuelve cuántas quedan.
    pub fn add_pad_sample(&self, pad: usize, path: &str) -> Result<usize, String> {
        if pad >= NUM_PADS {
            return Err("pad no válido".into());
        }
        let sample = decode_sample_path(Path::new(path))
            .ok_or_else(|| format!("no se pudo leer {path}"))?;
        let cap = {
            let lib = library_state::shared();
            let g = lib.lock().unwrap_or_else(|e| e.into_inner());
            if g.bank_paths[pad].iter().any(|p| p == path) {
                return Err("esa muestra ya está en el banco".into());
            }
            g.bank_cap
        };
        let manual = {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.groove_pad_samples
                .iter()
                .find(|m| m.pad == pad)
                .map_or(0, |m| m.paths.len())
        };
        if manual >= cap {
            return Err(format!("el banco del pad está lleno ({cap})"));
        }
        // Banco lleno de la carpeta: la nueva ocupa el último hueco, como al re-escanear.
        let at = (self.caja_store.bank_len[pad].load(Ordering::Relaxed) as usize).min(cap - 1);
        self.caja_store.store_sample(pad, at, Arc::new(sample));
        self.caja_store.set_bank_len(pad, at + 1);
        self.edit_pad(pad, |m| m.paths.push(path.to_string()));
        self.set_bank_entry(pad, at, Some(path));
        Ok(at + 1)
    }

    /// Ruta de la muestra que ocupa una posición del banco.
    pub fn pad_sample_path(&self, pad: usize, idx: usize) -> Option<String> {
        let lib = library_state::shared();
        let g = lib.lock().unwrap_or_else(|e| e.into_inner());
        g.bank_paths.get(pad)?.get(idx).cloned()
    }

    /// El editor del pad escribió `edited` sobre la posición `idx` del banco.
    pub fn record_pad_edit(&self, pad: usize, idx: usize, edited: &str) {
        let Some(current) = self.pad_sample_path(pad, idx) else {
            return;
        };
        self.edit_pad(pad, |m| match m.edits.iter_mut().find(|e| e.1 == current) {
            Some(e) => e.1 = edited.to_string(),
            None => m.edits.push((current.clone(), edited.to_string())),
        });
        let lib = library_state::shared();
        let mut g = lib.lock().unwrap_or_else(|e| e.into_inner());
        g.bank_paths[pad][idx] = edited.to_string();
    }

    /// Fijar desde el Inspector en un pad con muestras manuales.
    pub fn set_manual_pin(&self, pad: usize, pin: Option<String>) {
        let has = {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.groove_pad_samples.iter().any(|m| m.pad == pad)
        };
        if has {
            self.edit_pad(pad, |m| m.pin = pin);
        }
    }

    /// Quita lo manual de un pad y vuelve al banco de la carpeta.
    pub fn reset_pad_samples(&self, pad: usize) {
        let mut list = Vec::new();
        self.edit(|st| {
            st.groove_pad_samples.retain(|m| m.pad != pad);
            list = st.groove_pad_samples.clone();
        });
        apply(&self.caja_store, &list);
    }
}
