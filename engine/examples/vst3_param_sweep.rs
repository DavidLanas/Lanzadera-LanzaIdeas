// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Barrido headless de un parámetro VST3 real, usando el mismo camino de eventos
//! que el callback de audio (el que consume la modulación).
//!
//!   cargo run -p lanzadera-engine --features vst3 --example vst3_param_sweep -- /ruta/Filter.vst3 [param_id]
//!
//! Imprime la energía de altas frecuencias con el parámetro abajo y arriba.
//! No necesita dispositivo de audio ni GUI.

use lanzadera_engine::{plugin_events::PluginEvents, vst3_slot};

const FRAMES: usize = 256;

fn noise(seed: &mut u32, n: usize) -> Vec<f32> {
    let mut v = Vec::with_capacity(n);
    for _ in 0..n {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 17;
        *seed ^= *seed << 5;
        v.push(((*seed as i32) as f32 / i32::MAX as f32) * 0.4);
    }
    v
}

/// Cociente entre diferencia successive y energía: aproxima contenido agudo.
fn brightness(slot: &vst3_slot::Vst3Slot) -> f32 {
    let Some(bus) = slot.buffers.outputs.first() else {
        return 0.0;
    };
    let mut hi = 0.0f32;
    let mut tot = 0.0f32;
    for ch in &bus.channels {
        for w in ch.windows(2) {
            hi += (w[1] - w[0]).abs();
        }
        for s in ch.iter() {
            tot += s.abs();
        }
    }
    if tot > 1e-9 {
        hi / tot
    } else {
        0.0
    }
}

fn peak(slot: &vst3_slot::Vst3Slot) -> f32 {
    slot.buffers
        .outputs
        .first()
        .map(|b| {
            b.channels
                .iter()
                .flat_map(|c| c.iter())
                .fold(0.0f32, |m, &s| m.max(s.abs()))
        })
        .unwrap_or(0.0)
}

fn run(slot: &mut vst3_slot::Vst3Slot, id: u32, norm: f32, seed: &mut u32) -> (f32, f32) {
    let mut q = PluginEvents::new();
    let mut last = (0.0f32, 0.0f32);
    for block in 0..24 {
        q.clear();
        if block == 0 {
            q.param(0, id, norm as f64);
        }
        let l = noise(seed, FRAMES);
        let r = noise(seed, FRAMES);
        if !vst3_slot::process(slot, q.as_slice(), FRAMES, &l, &r) {
            continue;
        }
        last = (brightness(slot), peak(slot));
    }
    last
}

fn main() {
    let path = std::env::args().nth(1).expect("ruta .vst3");
    let mut slot = vst3_slot::load(&path, 48000, FRAMES as u32).expect("load");
    println!(
        "cargado: {} (instrumento={}) params={}",
        slot.name,
        slot.is_instrument,
        slot.params.len()
    );

    let explicit = std::env::args().nth(2).and_then(|s| s.parse::<u32>().ok());
    let id = explicit.unwrap_or_else(|| {
        slot.params
            .iter()
            .find(|p| {
                let n = p.name.to_ascii_lowercase();
                n.contains("cutoff") || n.contains("freq") || n.contains("filter")
            })
            .or_else(|| {
                slot.params
                    .iter()
                    .find(|p| p.name.to_ascii_lowercase().contains("drive"))
            })
            .or_else(|| slot.params.first())
            .map(|p| p.id)
            .expect("el plugin debe tener parámetros")
    });
    let info = slot.params.iter().find(|p| p.id == id).unwrap();
    println!(
        "parámetro: id={id} '{}' rango={}..{}",
        info.name, info.min, info.max
    );

    let mut seed = 0x1234_5678u32;
    let (lo_bright, lo_peak) = run(&mut slot, id, 0.05, &mut seed);
    let (hi_bright, hi_peak) = run(&mut slot, id, 0.95, &mut seed);
    println!("norm 0.05 -> brightness={lo_bright:.5} peak={lo_peak:.5}");
    println!("norm 0.95 -> brightness={hi_bright:.5} peak={hi_peak:.5}");

    let ok = lo_peak.is_finite()
        && hi_peak.is_finite()
        && ((lo_bright - hi_bright).abs() > 1e-4 || (lo_peak - hi_peak).abs() > 1e-4);
    println!(
        "{}",
        if ok {
            "RESULTADO: OK (el barrido cambia el audio del plugin)"
        } else {
            "RESULTADO: SIN CAMBIO OBSERVABLE"
        }
    );
}
