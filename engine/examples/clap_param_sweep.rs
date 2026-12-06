// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Barrido headless de un parámetro CLAP real usando la misma cola de eventos
//! que el callback de audio (la que consume la modulación).
//!
//!   cargo run -p lanzadera-engine --features clap --example clap_param_sweep -- /ruta/Filter.clap [param_id]

use clack_host::events::io::EventBuffer;
use clack_host::prelude::*;
use lanzadera_engine::{clap_host, plugin_events::PluginEvents};

const FRAMES: usize = 256;
const MAX_EVENTS: usize = 256;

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

fn peak(l: &[f32], r: &[f32]) -> f32 {
    l.iter()
        .chain(r.iter())
        .fold(0.0f32, |m, &s| m.max(s.abs()))
}

fn main() {
    let path = std::env::args().nth(1).expect("ruta .clap");
    let (mut inst, mut proc, name, params) =
        clap_host::load(&path, None, 48000, FRAMES as u32, 0).expect("load");
    println!("cargado: {name} params={}", params.len());

    let explicit = std::env::args().nth(2).and_then(|s| s.parse::<u32>().ok());
    let info = explicit
        .and_then(|id| params.iter().find(|p| p.id == id))
        .or_else(|| {
            params.iter().find(|p| {
                let n = p.name.to_ascii_lowercase();
                n.contains("cutoff") || n.contains("freq") || n.contains("filter")
            })
        })
        .or_else(|| {
            params
                .iter()
                .find(|p| p.name.to_ascii_lowercase().contains("drive"))
        })
        .or_else(|| params.first())
        .expect("el plugin debe tener parámetros");
    println!(
        "parámetro: id={} '{}' rango={}..{}",
        info.id, info.name, info.min, info.max
    );

    let mut il = vec![0.0f32; FRAMES];
    let mut ir = vec![0.0f32; FRAMES];
    let mut ol = vec![0.0f32; FRAMES];
    let mut or = vec![0.0f32; FRAMES];
    let mut events = EventBuffer::with_capacity(MAX_EVENTS);
    let mut in_ports = AudioPorts::with_capacity(2, 1);
    let mut out_ports = AudioPorts::with_capacity(2, 1);
    let mut ev = PluginEvents::new();
    let mut seed = 0x1234_5678u32;

    let sweep = |norm: f32,
                 proc: &mut clap_host::Processor,
                 il: &mut Vec<f32>,
                 ir: &mut Vec<f32>,
                 ol: &mut Vec<f32>,
                 or: &mut Vec<f32>,
                 events: &mut EventBuffer,
                 in_ports: &mut AudioPorts,
                 out_ports: &mut AudioPorts,
                 ev: &mut PluginEvents,
                 seed: &mut u32|
     -> f32 {
        let plain = info.min + (info.max - info.min) * norm as f64;
        let mut last = 0.0f32;
        for block in 0..24 {
            ev.clear();
            if block == 0 {
                ev.param(0, info.id, plain);
            }
            let l = noise(seed, FRAMES);
            let r = noise(seed, FRAMES);
            il.copy_from_slice(&l);
            ir.copy_from_slice(&r);
            ol.fill(0.0);
            or.fill(0.0);
            let Ok(started) = proc.ensure_processing_started() else {
                return 0.0;
            };
            let inputs = in_ports.with_input_buffers([AudioPortBuffer {
                latency: 0,
                channels: AudioPortBufferType::f32_input_only(
                    [
                        InputChannel::variable(&mut il[..]),
                        InputChannel::variable(&mut ir[..]),
                    ]
                    .into_iter(),
                ),
            }]);
            let mut outputs = out_ports.with_output_buffers([AudioPortBuffer {
                latency: 0,
                channels: AudioPortBufferType::f32_output_only(
                    [&mut ol[..], &mut or[..]].into_iter(),
                ),
            }]);
            lanzadera_engine::plugin_events::flush_clap(ev, events);
            let input_events = events.as_input();
            let mut out_events = OutputEvents::void();
            let _ = started.process(
                &inputs,
                &mut outputs,
                &input_events,
                &mut out_events,
                Some(block as u64 * FRAMES as u64),
                None,
            );
            last = peak(ol, or);
        }
        last
    };

    let lo = sweep(
        0.05,
        &mut proc,
        &mut il,
        &mut ir,
        &mut ol,
        &mut or,
        &mut events,
        &mut in_ports,
        &mut out_ports,
        &mut ev,
        &mut seed,
    );
    let hi = sweep(
        0.95,
        &mut proc,
        &mut il,
        &mut ir,
        &mut ol,
        &mut or,
        &mut events,
        &mut in_ports,
        &mut out_ports,
        &mut ev,
        &mut seed,
    );
    println!("norm 0.05 -> peak={lo:.5}");
    println!("norm 0.95 -> peak={hi:.5}");
    let ok = lo.is_finite() && hi.is_finite() && (lo - hi).abs() > 1e-4;
    println!(
        "{}",
        if ok {
            "RESULTADO: OK (el barrido cambia el audio del plugin)"
        } else {
            "RESULTADO: SIN CAMBIO OBSERVABLE"
        }
    );
    inst.deactivate(proc.into_stopped());
}
