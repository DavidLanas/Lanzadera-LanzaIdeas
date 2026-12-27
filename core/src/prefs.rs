// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Preferencias de flujo que el reductor y la GUI consultan en caliente.
//! La GUI las carga desde `config` al arrancar y las actualiza al cambiarlas.
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// Crear un clip vacío arma la pista.
pub static ARM_ON_CREATE: AtomicBool = AtomicBool::new(true);
/// Lanzar una escena graba en la pista armada con la ranura vacía.
pub static RECORD_ON_SCENE: AtomicBool = AtomicBool::new(true);
/// Los clips MIDI se dibujan como piano roll (si no, como onda).
pub static MIDI_CLIP_ROLL: AtomicBool = AtomicBool::new(false);

pub fn get(flag: &AtomicBool) -> bool {
    flag.load(Relaxed)
}
pub fn set(flag: &AtomicBool, value: bool) {
    flag.store(value, Relaxed);
}
