// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Compile `PatternSequenceClip` into `Caja::Schedule` (no RT work).
use caja_core::schedule::Schedule;
use caja_core::timing::Hit;
use lanzadera_core::groove::{GroovePatternBank, PatternSequenceClip, GROOVE_TICKS_PER_STEP};

pub fn compile_groove_schedule(
    seq: &PatternSequenceClip,
    bank: &GroovePatternBank,
    note_base: u8,
) -> Schedule {
    let mut hits = Vec::new();
    let clip_len = seq.length_ticks.max(1);
    for (block_index, block) in seq.blocks.iter().enumerate() {
        if block.muted {
            continue;
        }
        let Some(pat) = bank.patterns.iter().find(|p| p.id == block.pattern_id) else {
            continue;
        };
        let pat_len = pat.length_ticks().max(1);
        // Loop the pattern inside the block span (mini-arrange), not only `repeats`.
        let span = block.length_ticks_total();
        let block_end = block.start_tick.saturating_add(span);
        // Fase del patrón al empezar el bloque. `content_offset_tick` guarda en
        // qué punto del patrón entró el cambio (su posición absoluta módulo la
        // longitud del patrón), así al reproducir cae en el mismo sitio del
        // grid que cuando se grabó en directo, aunque el cambio no estuviera
        // alineado con el inicio del patrón. Sin esto, cada cambio de patrón
        // arrancaba en el paso 0 y el ritmo se desplazaba dentro del bloque.
        let offset = block.content_offset_tick % pat_len;
        let first_base = block.start_tick as i64 - offset as i64;
        let plays = span.div_ceil(pat_len).max(1) + 1;
        for r in 0..plays {
            let base = first_base + pat_len as i64 * r as i64;
            for pad in 0..25 {
                for step in 0..pat.steps() {
                    let cell = pat.cell_at(pad, step);
                    if !cell.on() {
                        continue;
                    }
                    let tick = base + step as i64 * GROOVE_TICKS_PER_STEP as i64;
                    // La repetición desplazada puede empezar antes del bloque:
                    // esos pasos pertenecen a la fase anterior y no suenan.
                    if tick < block.start_tick as i64 {
                        continue;
                    }
                    let tick = tick as u64;
                    if tick >= block_end || tick >= clip_len {
                        continue;
                    }
                    if !lanzadera_core::groove::groove_density_keep(
                        seq.density,
                        pad,
                        step,
                        tick,
                        block.start_tick,
                        seq.id,
                        block_index,
                    ) {
                        continue;
                    }
                    let vel = if cell.ghost {
                        (cell.vel / 2).max(1)
                    } else {
                        cell.vel.max(1)
                    };
                    hits.push(Hit {
                        tick: tick.min(u16::MAX as u64) as u16,
                        dur: GROOVE_TICKS_PER_STEP.max(1) as u16,
                        note: (note_base as i32 + pad as i32 + block.transpose).clamp(0, 127) as u8,
                        vel,
                        piece: pad as u8,
                        step: step as u8,
                    });
                }
            }
        }
    }
    hits.sort_by_key(|h| (h.tick, h.note, h.piece));
    let mut sch = Schedule::default();
    sch.fill(seq.length_ticks.max(1).min(u32::MAX as u64) as u32, &hits);
    sch
}

/// Flatten `Caja`/`PatternSequenceClip` automation into local Arranger ticks.
/// UI-side `Arc` construction only; no `GrooveKit` serialization and no RT alloc.
pub fn compile_groove_automation(
    seq: &PatternSequenceClip,
    bank: &GroovePatternBank,
) -> Vec<lanzadera_core::AutomationLane> {
    let mut out = seq.automation.clone();
    for block in &seq.blocks {
        if block.muted {
            continue;
        }
        let Some(pat) = bank.patterns.iter().find(|p| p.id == block.pattern_id) else {
            continue;
        };
        if pat.automation.is_empty() {
            continue;
        }
        let pat_len = pat.length_ticks().max(1);
        let span = block.length_ticks_total();
        let plays = span.div_ceil(pat_len).max(1) + 1;
        let block_end = block.start_tick.saturating_add(span);
        // Same pattern phase as the notes/schedule. A point of the pattern is
        // shifted to the repetition start; points that fall outside the block
        // (the skipped phase before a mid-pattern entry) are dropped.
        let offset = block.content_offset_tick % pat_len;
        let first_base = block.start_tick as i64 - offset as i64;
        for repeat in 0..plays {
            let base = first_base + pat_len as i64 * repeat as i64;
            if base >= block_end as i64 {
                continue;
            }
            for lane in &pat.automation {
                let points: Vec<_> = lane
                    .points
                    .iter()
                    .filter_map(|p| {
                        let tick = base + p.tick as i64;
                        if tick < block.start_tick as i64 || tick >= block_end as i64 {
                            return None;
                        }
                        Some(lanzadera_core::arrangement::AutomationPoint {
                            tick: tick as u64,
                            value: p.value,
                            curve: p.curve,
                        })
                    })
                    .collect();
                if points.is_empty() {
                    continue;
                }
                let mut shifted = lane.clone();
                shifted.points = points;
                out.push(shifted);
            }
        }
    }
    out
}

#[cfg(test)]
mod gm5_tests {
    use super::*;
    use lanzadera_core::arrangement::{AutomationPoint, Curve};
    use lanzadera_core::{AutomationLane, AutomationTarget};

    #[test]
    fn automation_groove_se_compila_por_bloque_y_patron() {
        let mut bank = GroovePatternBank::default();
        let id = bank.alloc_pattern("A");
        bank.patterns[0].automation.push(AutomationLane {
            target: AutomationTarget::GrooveMaster,
            points: vec![AutomationPoint {
                tick: 10,
                value: 0.25,
                curve: Curve::Linear,
            }],
            ..AutomationLane::new(AutomationTarget::GrooveMaster)
        });
        let seq = PatternSequenceClip {
            length_ticks: 4 * 1920,
            blocks: vec![lanzadera_core::groove::PatternBlock {
                pattern_id: id,
                start_tick: 1920,
                length_ticks: 1920,
                repeats: 1,
                transpose: 0,
                muted: false,
                content_offset_tick: 0,
            }],
            automation: vec![AutomationLane {
                target: AutomationTarget::Pan,
                points: vec![AutomationPoint {
                    tick: 5,
                    value: -1.0,
                    curve: Curve::Hold,
                }],
                ..AutomationLane::new(AutomationTarget::Pan)
            }],
            ..Default::default()
        };
        let lanes = compile_groove_automation(&seq, &bank);
        assert!(lanes
            .iter()
            .any(|l| l.target == AutomationTarget::Pan && l.points[0].tick == 5));
        assert!(lanes
            .iter()
            .any(|l| l.target == AutomationTarget::GrooveMaster && l.points[0].tick == 1930));
    }
}

#[cfg(test)]
mod gm6_phase_tests {
    use super::*;
    use lanzadera_core::groove::{GrooveCell, PatternBlock};

    /// Un cambio de patrón grabado a mitad del patrón (offsets no alineados con
    /// el inicio del patrón) debe reproducirse en la misma fase que tenía el
    /// Groove Machine global al grabar. Antes cada bloque arrancaba en el paso 0
    /// y el ritmo se desplazaba tras el cambio.
    #[test]
    fn block_content_offset_keeps_the_recorded_pattern_phase() {
        let mut bank = GroovePatternBank::default();
        let a = bank.alloc_pattern("A");
        let b = bank.alloc_pattern("B");
        let pa = bank.pattern_mut(a).unwrap();
        pa.bars = 2; // 2 compases = 3840 ticks
        pa.set_cell(
            0,
            0,
            GrooveCell {
                vel: 100,
                ghost: false,
            },
        );
        let pb = bank.pattern_mut(b).unwrap();
        pb.bars = 2;
        pb.set_cell(
            1,
            0,
            GrooveCell {
                vel: 90,
                ghost: false,
            },
        );
        pb.set_cell(
            1,
            16,
            GrooveCell {
                vel: 90,
                ghost: false,
            },
        );

        // Origen de captura en el compás 2 (3840). Cambio a B en el compás 3
        // (local 1920), así B entra en la segunda mitad de su patrón de 2 compases.
        let seq = PatternSequenceClip {
            length_ticks: 4 * 1920,
            blocks: vec![
                PatternBlock {
                    pattern_id: a,
                    start_tick: 0,
                    length_ticks: 1920,
                    repeats: 1,
                    transpose: 0,
                    muted: false,
                    content_offset_tick: 3840 % 3840,
                },
                PatternBlock {
                    pattern_id: b,
                    start_tick: 1920,
                    length_ticks: 5760,
                    repeats: 1,
                    transpose: 0,
                    muted: false,
                    content_offset_tick: (3840 + 1920) % 3840,
                },
            ],
            ..Default::default()
        };
        let sch = compile_groove_schedule(&seq, &bank, 36);
        let pads_at = |tick: u16| -> Vec<u8> {
            sch.hits()
                .iter()
                .filter(|h| h.tick == tick)
                .map(|h| h.piece)
                .collect()
        };
        // B en fase 1920 al empezar el bloque: el paso 16 cae justo en local 1920.
        assert!(
            pads_at(1920).contains(&1),
            "paso 16 de B en el cambio: {:?}",
            pads_at(1920)
        );
        // El paso 0 de B cae en la siguiente vuelta del patrón (local 3840).
        assert!(
            pads_at(3840).contains(&1),
            "paso 0 de B una vuelta después: {:?}",
            pads_at(3840)
        );
        // A suena al inicio del clip (local 0) en su paso 0.
        assert!(pads_at(0).contains(&0), "A en el inicio: {:?}", pads_at(0));
    }
}
