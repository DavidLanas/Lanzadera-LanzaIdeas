// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Fase F5a: tabla de parametros CLAP para control desde UI/controlador.
//!
//! El hilo de audio no puede hacer locks ni asignaciones. Guardamos en tablas
//! fijas de atomos, indexadas por (track, param_idx):
//!   - el `param_id` real de CLAP
//!   - min_value / max_value (plain), para desnormalizar el 0..1 de la UI
//!
//! CLAP trabaja con valores "plain", no normalizados: hay que convertir
//! `plain = min + norm * (max - min)` antes de enviar ParamValueEvent.
//!
//! API verificada en docs.rs: clack-extensions::params (MIT/Apache).
//! Referencia conceptual de control de parametros desde el host: MAGDA (GPL-3).
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::OnceLock;

use lanzadera_core::MAX_TRACKS;

use crate::clap_host::PluginParamInfo;

pub const MAX_PLUGIN_PARAMS: usize = 256;
pub const CHAIN_MAX: usize = 8;
const SLOTS: usize = MAX_TRACKS * MAX_PLUGIN_PARAMS;
const CHAIN_SLOTS: usize = MAX_TRACKS * CHAIN_MAX * MAX_PLUGIN_PARAMS;

static PARAM_IDS: OnceLock<Box<[AtomicU32]>> = OnceLock::new();
static PARAM_MIN: OnceLock<Box<[AtomicU32]>> = OnceLock::new();
static PARAM_MAX: OnceLock<Box<[AtomicU32]>> = OnceLock::new();

static NFX_IDS: OnceLock<Box<[AtomicU32]>> = OnceLock::new();
static NFX_MIN: OnceLock<Box<[AtomicU32]>> = OnceLock::new();
static NFX_MAX: OnceLock<Box<[AtomicU32]>> = OnceLock::new();

static FX_IDS: OnceLock<Box<[AtomicU32]>> = OnceLock::new();
static FX_MIN: OnceLock<Box<[AtomicU32]>> = OnceLock::new();
static FX_MAX: OnceLock<Box<[AtomicU32]>> = OnceLock::new();

fn table(lock: &OnceLock<Box<[AtomicU32]>>, n: usize) -> &[AtomicU32] {
    lock.get_or_init(|| (0..n).map(|_| AtomicU32::new(0)).collect())
}

fn chain_tables<'a>(kind: u8) -> Option<(&'a [AtomicU32], &'a [AtomicU32], &'a [AtomicU32])> {
    match kind {
        1 => Some((
            table(&NFX_IDS, CHAIN_SLOTS),
            table(&NFX_MIN, CHAIN_SLOTS),
            table(&NFX_MAX, CHAIN_SLOTS),
        )),
        2 => Some((
            table(&FX_IDS, CHAIN_SLOTS),
            table(&FX_MIN, CHAIN_SLOTS),
            table(&FX_MAX, CHAIN_SLOTS),
        )),
        _ => None,
    }
}

fn chain_base(track: usize, slot: usize) -> Option<usize> {
    if track >= MAX_TRACKS || slot >= CHAIN_MAX {
        return None;
    }
    Some((track * CHAIN_MAX + slot) * MAX_PLUGIN_PARAMS)
}

/// Publica la tabla de una pista. Solo desde el hilo principal, nunca RT.
pub fn set_track_params(track: usize, params: &[PluginParamInfo]) {
    if track >= MAX_TRACKS {
        return;
    }
    let ids = table(&PARAM_IDS, SLOTS);
    let mins = table(&PARAM_MIN, SLOTS);
    let maxs = table(&PARAM_MAX, SLOTS);
    let base = track * MAX_PLUGIN_PARAMS;
    let n = params.len().min(MAX_PLUGIN_PARAMS);

    for (i, p) in params.iter().take(n).enumerate() {
        ids[base + i].store(p.id, Ordering::Relaxed);
        mins[base + i].store((p.min as f32).to_bits(), Ordering::Relaxed);
        maxs[base + i].store((p.max as f32).to_bits(), Ordering::Release);
    }
    for i in n..MAX_PLUGIN_PARAMS {
        ids[base + i].store(0, Ordering::Release);
    }
}

pub fn clear_track_params(track: usize) {
    set_track_params(track, &[]);
}

/// Publica params de un slot de cadena CLAP. kind: 1=NoteFX, 2=FX.
pub fn set_chain_params(track: usize, kind: u8, slot: usize, params: &[PluginParamInfo]) {
    let Some(base) = chain_base(track, slot) else {
        return;
    };
    let Some((ids, mins, maxs)) = chain_tables(kind) else {
        return;
    };
    let n = params.len().min(MAX_PLUGIN_PARAMS);
    for (i, p) in params.iter().take(n).enumerate() {
        ids[base + i].store(p.id, Ordering::Relaxed);
        mins[base + i].store((p.min as f32).to_bits(), Ordering::Relaxed);
        maxs[base + i].store((p.max as f32).to_bits(), Ordering::Release);
    }
    for i in n..MAX_PLUGIN_PARAMS {
        ids[base + i].store(0, Ordering::Release);
    }
}

pub fn clear_chain_params(track: usize, kind: u8, slot: usize) {
    set_chain_params(track, kind, slot, &[]);
}

fn plain_from_tables(
    ids: &[AtomicU32],
    mins: &[AtomicU32],
    maxs: &[AtomicU32],
    i: usize,
    norm: f32,
) -> Option<(u32, f64)> {
    let id = ids[i].load(Ordering::Acquire);
    if id == 0 {
        return None;
    }
    let min = f32::from_bits(mins[i].load(Ordering::Relaxed)) as f64;
    let max = f32::from_bits(maxs[i].load(Ordering::Relaxed)) as f64;
    let v = norm.clamp(0.0, 1.0) as f64;
    let plain = if max > min { min + v * (max - min) } else { v };
    Some((id, plain))
}

/// Traduce (track, param_idx, valor 0..1 de la UI) a (clap_param_id, valor plain).
/// Solo loads atomicos: seguro en el callback RT, sin alloc ni locks.
pub fn param_plain(track: usize, param_idx: usize, norm: f32) -> Option<(u32, f64)> {
    if track >= MAX_TRACKS || param_idx >= MAX_PLUGIN_PARAMS {
        return None;
    }
    let i = track * MAX_PLUGIN_PARAMS + param_idx;
    plain_from_tables(
        table(&PARAM_IDS, SLOTS),
        table(&PARAM_MIN, SLOTS),
        table(&PARAM_MAX, SLOTS),
        i,
        norm,
    )
}

/// Traduce (track, param_id, valor 0..1) a (clap_param_id, plain). Búsqueda lineal acotada.
pub fn param_plain_by_id(track: usize, param_id: u32, norm: f32) -> Option<(u32, f64)> {
    if track >= MAX_TRACKS || param_id == 0 {
        return None;
    }
    let base = track * MAX_PLUGIN_PARAMS;
    let ids = table(&PARAM_IDS, SLOTS);
    let mins = table(&PARAM_MIN, SLOTS);
    let maxs = table(&PARAM_MAX, SLOTS);
    for i in 0..MAX_PLUGIN_PARAMS {
        let idx = base + i;
        let id = ids[idx].load(Ordering::Acquire);
        if id == 0 {
            break;
        }
        if id == param_id {
            return plain_from_tables(ids, mins, maxs, idx, norm);
        }
    }
    None
}

/// Traduce (track, kind, slot, param_id, norm) a (id, plain) para cadenas CLAP.
pub fn param_plain_by_id_chain(
    track: usize,
    kind: u8,
    slot: usize,
    param_id: u32,
    norm: f32,
) -> Option<(u32, f64)> {
    if param_id == 0 {
        return None;
    }
    let base = chain_base(track, slot)?;
    let (ids, mins, maxs) = chain_tables(kind)?;
    for i in 0..MAX_PLUGIN_PARAMS {
        let idx = base + i;
        let id = ids[idx].load(Ordering::Acquire);
        if id == 0 {
            break;
        }
        if id == param_id {
            return plain_from_tables(ids, mins, maxs, idx, norm);
        }
    }
    None
}

/// Compatibilidad con llamadas antiguas.
pub fn read_params() -> Vec<(String, String, f32)> {
    Vec::new()
}
