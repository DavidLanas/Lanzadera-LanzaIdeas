// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Groove Machine pattern model. Clean-room; no FL/Caja code copied.
//! `Pattern` here is `GroovePattern`, separate from `Caja::Pattern`.
use crate::arrangement::{
    AutomationLane, AutomationMode, AutomationPoint, AutomationTarget, Curve,
};
use crate::clip::MidiNote;
use crate::PPQ;
use serde::{Deserialize, Serialize};

pub type PatternId = u64;
pub const GROOVE_STEPS_PER_BAR: usize = 16;
pub const GROOVE_MAX_BARS: usize = 8;
pub const GROOVE_TICKS_PER_STEP: u64 = PPQ as u64 / 4; // 120

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GrooveCell {
    pub vel: u8,
    pub ghost: bool,
}
impl GrooveCell {
    pub fn on(self) -> bool {
        self.vel > 0
    }
}

/// Serialización dispersa del grid: solo se guardan las celdas que suenan. El
/// proyecto llevaba ~7 MB de JSON porque cada patrón escribía sus 3200 celdas
/// como objetos, incluso vacías; ahora un patrón vacío ocupa casi nada y el
/// guardado/huella del proyecto dejan de bloquear la interfaz. Acepta también
/// el formato antiguo (lista completa de celdas) al cargar.
mod groove_cells {
    use super::{GrooveCell, GROOVE_MAX_BARS, GROOVE_STEPS_PER_BAR};
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub const CELLS: usize = 25 * GROOVE_STEPS_PER_BAR * GROOVE_MAX_BARS;

    #[derive(Serialize, Deserialize)]
    #[serde(untagged)]
    enum Wire {
        Sparse(Vec<(u32, u8, bool)>),
        Full(Vec<GrooveCell>),
    }

    pub fn serialize<S: Serializer>(cells: &[GrooveCell], s: S) -> Result<S::Ok, S::Error> {
        let sparse: Vec<(u32, u8, bool)> = cells
            .iter()
            .enumerate()
            .filter(|(_, c)| c.vel != 0 || c.ghost)
            .map(|(i, c)| (i as u32, c.vel, c.ghost))
            .collect();
        Wire::Sparse(sparse).serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<GrooveCell>, D::Error> {
        match Wire::deserialize(d)? {
            Wire::Sparse(sparse) => {
                let mut cells = vec![GrooveCell::default(); CELLS];
                for (i, vel, ghost) in sparse {
                    if let Some(c) = cells.get_mut(i as usize) {
                        *c = GrooveCell { vel, ghost };
                    }
                }
                Ok(cells)
            }
            Wire::Full(mut full) => {
                full.resize(CELLS, GrooveCell::default());
                full.truncate(CELLS);
                Ok(full)
            }
        }
    }
}

pub fn default_groove_cells() -> Vec<GrooveCell> {
    vec![GrooveCell::default(); groove_cells::CELLS]
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GroovePattern {
    pub id: PatternId,
    pub name: String,
    pub color: [u8; 3],
    pub bars: usize,
    /// cells[pad][step], pads 0..24; `cell` includes velocity + ghost.
    #[serde(
        default = "default_groove_cells",
        serialize_with = "groove_cells::serialize",
        deserialize_with = "groove_cells::deserialize"
    )]
    pub cell: Vec<GrooveCell>,
    #[serde(default)]
    pub params: GroovePatternParams,
    #[serde(default)]
    pub automation: Vec<AutomationLane>,
}
impl Default for GroovePattern {
    fn default() -> Self {
        Self {
            id: 0,
            name: "Pattern".into(),
            color: [150, 150, 150],
            bars: 1,
            cell: vec![GrooveCell::default(); 25 * GROOVE_STEPS_PER_BAR * GROOVE_MAX_BARS],
            params: GroovePatternParams::default(),
            automation: vec![],
        }
    }
}
impl GroovePattern {
    pub fn steps(&self) -> usize {
        self.bars.clamp(1, GROOVE_MAX_BARS) * GROOVE_STEPS_PER_BAR
    }
    pub fn length_ticks(&self) -> u64 {
        self.steps() as u64 * GROOVE_TICKS_PER_STEP
    }
    pub fn cell_at(&self, pad: usize, step: usize) -> GrooveCell {
        let idx = pad * GROOVE_STEPS_PER_BAR * GROOVE_MAX_BARS + step;
        self.cell.get(idx).copied().unwrap_or_default()
    }
    pub fn set_cell(&mut self, pad: usize, step: usize, cell: GrooveCell) {
        let idx = pad * GROOVE_STEPS_PER_BAR * GROOVE_MAX_BARS + step;
        if let Some(c) = self.cell.get_mut(idx) {
            *c = cell;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroovePatternParams {
    pub genre: i32,
    pub bars_idx: i32,
    pub swing: i32,
    pub human: i32,
    pub density: i32,
    pub seed: i32,
    pub accent: i32,
}
impl Default for GroovePatternParams {
    fn default() -> Self {
        Self {
            genre: 1,
            bars_idx: 0,
            swing: 0,
            human: 14,
            density: 50,
            seed: 12345,
            accent: 50,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct GroovePatternBank {
    pub patterns: Vec<GroovePattern>,
    pub active: usize,
    pub next_id: PatternId,
    /// Stable mapping `Caja` rack slot → global `PatternId`.
    /// This is what makes edits shared by every clip/block that uses the pattern.
    #[serde(default)]
    pub caja_slots: Vec<PatternId>,
}
impl GroovePatternBank {
    /// Legacy banks saved before the slot mapping existed stored one pattern per
    /// `Caja` slot in order. Adopt that order once so blocks keep their pattern.
    pub fn adopt_legacy_order(&mut self) {
        if self.patterns.is_empty() || self.caja_slots.iter().any(|&id| id != 0) {
            return;
        }
        self.caja_slots = self.patterns.iter().map(|p| p.id).collect();
    }

    /// Reuse the pattern mapped to a `Caja` rack slot, or allocate it once.
    /// Old projects (no `caja_slots`) fall back to allocating the first time.
    pub fn pattern_for_caja_slot(&mut self, slot: usize, name: impl Into<String>) -> PatternId {
        let slot = slot.min(31);
        if self.caja_slots.len() <= slot {
            self.caja_slots.resize(slot + 1, 0);
        }
        let current = self.caja_slots[slot];
        if current != 0 && self.patterns.iter().any(|p| p.id == current) {
            return current;
        }
        let id = self.alloc_pattern(name);
        self.caja_slots[slot] = id;
        id
    }

    pub fn alloc_pattern(&mut self, name: impl Into<String>) -> PatternId {
        let id = self.next_id.max(1);
        self.next_id = id.saturating_add(1);
        self.patterns.push(GroovePattern {
            id,
            name: name.into(),
            ..Default::default()
        });
        id
    }
    pub fn duplicate(&mut self, id: PatternId) -> Option<PatternId> {
        let mut p = self.patterns.iter().find(|p| p.id == id)?.clone();
        let new_id = self.next_id.max(1);
        self.next_id = new_id.saturating_add(1);
        p.id = new_id;
        p.name = format!("{} copy", p.name);
        self.patterns.push(p);
        Some(new_id)
    }
    pub fn use_count(&self, id: PatternId) -> usize {
        self.patterns.iter().filter(|p| p.id == id).count()
    }

    pub fn pattern(&self, id: PatternId) -> Option<&GroovePattern> {
        self.patterns.iter().find(|p| p.id == id)
    }

    pub fn pattern_mut(&mut self, id: PatternId) -> Option<&mut GroovePattern> {
        self.patterns.iter_mut().find(|p| p.id == id)
    }

    /// Nombre editable; `PatternId` no cambia.
    pub fn rename(&mut self, id: PatternId, name: impl Into<String>) -> bool {
        let Some(p) = self.pattern_mut(id) else {
            return false;
        };
        p.name = name.into();
        true
    }

    /// Reorderable bank. `PatternId`, references in `PatternBlock`, stay stable.
    pub fn move_pattern(&mut self, from: usize, to: usize) -> bool {
        if from >= self.patterns.len() || self.patterns.is_empty() {
            return false;
        }
        let to = to.min(self.patterns.len() - 1);
        let p = self.patterns.remove(from);
        self.patterns.insert(to, p);
        true
    }

    /// Count `PatternId` uses across global patterns and clip mini-arranges.
    pub fn use_count_in(&self, id: PatternId, sequences: &[PatternSequenceClip]) -> usize {
        sequences
            .iter()
            .flat_map(|s| s.blocks.iter())
            .filter(|b| b.pattern_id == id)
            .count()
    }

    fn clone_unique(&mut self, id: PatternId) -> Option<PatternId> {
        let mut p = self.pattern(id)?.clone();
        let new_id = self.next_id.max(1);
        self.next_id = new_id.saturating_add(1);
        p.id = new_id;
        p.name = format!("{} unique", p.name);
        self.patterns.push(p);
        Some(new_id)
    }

    /// Make unique at **block** level: clone pattern and rewire only `block_index`.
    pub fn make_unique_block(
        &mut self,
        id: PatternId,
        sequence: &mut PatternSequenceClip,
        block_index: usize,
    ) -> Option<PatternId> {
        if sequence.blocks.get(block_index).map(|b| b.pattern_id) != Some(id) {
            return None;
        }
        let new_id = self.clone_unique(id)?;
        sequence.blocks[block_index].pattern_id = new_id;
        Some(new_id)
    }

    /// Make unique at **clip** level: clone once and rewire every matching block in this clip.
    pub fn make_unique_clip(
        &mut self,
        id: PatternId,
        sequence: &mut PatternSequenceClip,
    ) -> Option<PatternId> {
        let new_id = self.clone_unique(id)?;
        for block in &mut sequence.blocks {
            if block.pattern_id == id {
                block.pattern_id = new_id;
            }
        }
        Some(new_id)
    }

    /// FL-style shared pattern clone without rewiring anything.
    pub fn duplicate_shared(&mut self, id: PatternId) -> Option<PatternId> {
        self.duplicate(id)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PatternBlock {
    pub pattern_id: PatternId,
    pub start_tick: u64,
    pub length_ticks: u64,
    pub repeats: u32,
    #[serde(default)]
    pub transpose: i32,
    #[serde(default)]
    pub muted: bool,
    /// Offset inside the referenced pattern, in 480 PPQ ticks.
    #[serde(default)]
    pub content_offset_tick: u64,
}
impl PatternBlock {
    pub fn length_ticks_total(&self) -> u64 {
        self.length_ticks.saturating_mul(self.repeats.max(1) as u64)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum GrooveEvent {
    KitChange { kit: String, at_tick: u64 },
    BankChange { bank: u8, at_tick: u64 },
    MutePad { pad: u8, muted: bool, at_tick: u64 },
    Fill { at_tick: u64 },
    PatternBoundary { pattern_id: PatternId, at_tick: u64 },
    SeedRoll { pad: u8, at_tick: u64 },
    Kit { kit: String, at_tick: u64 },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PatternOrigin {
    #[default]
    Drawn,
    Recorded,
    FromScene,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PatternSequenceClip {
    pub id: u64,
    pub name: String,
    pub color: [u8; 3],
    pub length_ticks: u64,
    #[serde(default)]
    pub loop_: bool,
    /// Offset inside this sequence, in 480 PPQ ticks.
    #[serde(default)]
    pub content_offset_tick: u64,
    #[serde(default)]
    pub blocks: Vec<PatternBlock>,
    #[serde(default)]
    pub events: Vec<GrooveEvent>,
    #[serde(default)]
    pub automation: Vec<AutomationLane>,
    #[serde(default)]
    pub origin: PatternOrigin,
    /// Export/revert metadata.
    #[serde(default)]
    pub source_origin: Option<String>,
    /// Densidad de reproducción del clip (0..=100). 100 = todos los pasos.
    /// Afecta solo a este clip (no modifica el patrón compartido).
    #[serde(default = "PatternSequenceClip::default_density")]
    pub density: u8,
}
impl Default for PatternSequenceClip {
    fn default() -> Self {
        Self {
            id: 0,
            name: "Groove".into(),
            color: [150, 150, 150],
            length_ticks: crate::TICKS_PER_BAR,
            loop_: true,
            content_offset_tick: 0,
            blocks: vec![],
            events: vec![],
            automation: vec![],
            origin: PatternOrigin::Drawn,
            source_origin: None,
            density: 100,
        }
    }
}
fn groove_density_hash(seed: u64, pad: usize, step: usize, block_index: usize) -> u8 {
    let mut x = seed
        ^ ((pad as u64).wrapping_mul(0x9E37_79B1_85EB_6C2D))
        ^ ((step as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9))
        ^ ((block_index as u64).wrapping_mul(0x94D0_49BB_1331_11EB));
    x ^= x >> 33;
    x = x.wrapping_mul(0xff51_afd7_ed55_8ccd);
    x ^= x >> 33;
    x = x.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    x ^= x >> 33;
    (x % 100) as u8
}

/// Decide si una celda activa sobrevive al control de densidad del clip.
/// 100 = todo; <=10 solo kick/snare; <=5 solo kick; 0 solo kick principal en primer compás.
pub fn groove_density_keep(
    density: u8,
    pad: usize,
    step: usize,
    start_tick: u64,
    block_start: u64,
    clip_seed: u64,
    block_index: usize,
) -> bool {
    let d = density.min(100);
    if d >= 100 {
        return true;
    }
    let is_kick = pad == 0 || pad == 4; // Kick, Kick sec.
    let is_snare = pad == 1 || pad == 5; // Snare, Snare sec.
    let in_first_bar = start_tick < block_start.saturating_add(crate::TICKS_PER_BAR);

    if d == 0 {
        return pad == 0 && in_first_bar;
    }
    if d <= 5 {
        if !is_kick {
            return false;
        }
        // 1..5: solo kicks, adelgazando hacia 0 (5 conserva todos los kicks).
        let threshold = ((d as u32) * 100 / 5).clamp(1, 100) as u8;
        return groove_density_hash(clip_seed, pad, step, block_index) < threshold
            || (pad == 0 && in_first_bar); // ancla: kick del primer compás
    }
    if d <= 10 {
        if !(is_kick || is_snare) {
            return false;
        }
        // 6..10: solo kick+snare, adelgazando hacia 6.
        let threshold = (((d - 5) as u32) * 100 / 5).clamp(1, 100) as u8;
        return groove_density_hash(clip_seed, pad, step, block_index) < threshold;
    }

    // 11..99: todos los pads, pero se adelgazan progresivamente.
    // Kick/snare se conservan más; el resto desaparece antes.
    let h = groove_density_hash(clip_seed, pad, step, block_index);
    if is_kick || is_snare {
        // 11..99 -> 30..99
        let threshold = (30 + ((d as u32 - 11) * 69 / 88)).clamp(30, 99) as u8;
        h < threshold
    } else {
        // 11..99 -> 0..97 (los no-kick/snare empiezan a caer desde 11)
        let threshold = (((d as u32 - 11) * 97 / 88)).clamp(0, 97) as u8;
        h < threshold
    }
}

impl PatternSequenceClip {
    fn default_density() -> u8 { 100 }

    pub fn length_ticks_total(&self) -> u64 {
        self.length_ticks.max(1)
    }
    pub fn to_midi_notes(&self, bank: &GroovePatternBank, note_base: u8) -> Vec<MidiNote> {
        self.to_groove_notes(bank, note_base)
            .into_iter()
            .map(|n| n.midi)
            .collect()
    }

    /// Same expansion as [`PatternSequenceClip::to_midi_notes`] but keeps, for
    /// every note, which global `PatternId` / `PatternBlock` produced it. Used
    /// by the piano roll to color per pattern and edit shared patterns.
    pub fn to_groove_notes(&self, bank: &GroovePatternBank, note_base: u8) -> Vec<GrooveNote> {
        let mut out = Vec::new();
        let clip_len = self.length_ticks_total();
        for (block_index, block) in self.blocks.iter().enumerate() {
            if block.muted {
                continue;
            }
            let Some(pat) = bank.patterns.iter().find(|p| p.id == block.pattern_id) else {
                continue;
            };
            let pat_len = pat.length_ticks().max(1);
            // A block owns its span: the referenced pattern loops until the block
            // ends, so a 1-bar pattern inside a 4-bar block plays four times.
            let span = block.length_ticks_total();
            let block_end = block.start_tick.saturating_add(span);
            // Fase del patrón al entrar el bloque (ver `compile_groove_schedule`):
            // el bloque reproduce el patrón desde el mismo punto del grid en que
            // se grabó el cambio, no desde el paso 0.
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
                        let start_i = base + step as i64 * GROOVE_TICKS_PER_STEP as i64;
                        if start_i < block.start_tick as i64 {
                            continue;
                        }
                        let start = start_i as u64;
                        if start >= block_end || start >= clip_len {
                            continue;
                        }
                        if !groove_density_keep(
                            self.density,
                            pad,
                            step,
                            start,
                            block.start_tick,
                            self.id,
                            block_index,
                        ) {
                            continue;
                        }
                        let note = (note_base as i32 + pad as i32).clamp(0, 127) as u8;
                        let vel = if cell.ghost {
                            (cell.vel / 2).max(1)
                        } else {
                            cell.vel.max(1)
                        };
                        let pitch = if block.transpose != 0 {
                            ((note as i32 + block.transpose).clamp(0, 127)) as u8
                        } else {
                            note
                        };
                        out.push(GrooveNote {
                            midi: MidiNote {
                                tick_start: start.min(u32::MAX as u64) as u32,
                                tick_dur: GROOVE_TICKS_PER_STEP.max(1) as u32,
                                note: pitch,
                                vel,
                                channel: 9,
                                occurrence: 0,
                                probability: 1.0,
                                muted: false,
                                release_vel: 64,
                                gain: 1.0,
                                pan: 0.0,
                                pitch_cents: 0.0,
                                timbre: 0.0,
                                pressure: 0.0,
                            },
                            pattern_id: block.pattern_id,
                            block_index,
                            repeat: r as u32,
                            pad: pad as u8,
                            step: step as u8,
                            transpose: block.transpose,
                        });
                    }
                }
            }
        }
        out.sort_by(|a, b| {
            a.midi
                .tick_start
                .cmp(&b.midi.tick_start)
                .then(a.midi.note.cmp(&b.midi.note))
                .then(a.midi.channel.cmp(&b.midi.channel))
        });
        out
    }
}

/// One expanded note of a `PatternSequenceClip`, plus its provenance.
/// `midi` is identical to what `to_midi_notes` emits.
#[derive(Clone, Debug)]
pub struct GrooveNote {
    pub midi: MidiNote,
    pub pattern_id: PatternId,
    pub block_index: usize,
    pub repeat: u32,
    pub pad: u8,
    pub step: u8,
    pub transpose: i32,
}

/// Simple `AutomationLane` builder re-exported for Groove callers.
pub fn groove_automation(target: AutomationTarget) -> AutomationLane {
    AutomationLane::new(target)
}
pub fn groove_point(tick: u64, value: f32, curve: Curve) -> AutomationPoint {
    AutomationPoint { tick, value, curve }
}
pub fn groove_mode_read() -> AutomationMode {
    AutomationMode::Read
}

#[cfg(test)]
mod groove_note_tests {
    use super::*;

    #[test]
    fn to_groove_notes_matches_midi_and_tracks_pattern() {
        let mut bank = GroovePatternBank::default();
        let id1 = bank.alloc_pattern("A");
        let id2 = bank.alloc_pattern("B");
        bank.pattern_mut(id1).unwrap().set_cell(
            0,
            0,
            GrooveCell {
                vel: 100,
                ghost: false,
            },
        );
        bank.pattern_mut(id2).unwrap().set_cell(
            1,
            4,
            GrooveCell {
                vel: 90,
                ghost: false,
            },
        );
        let seq = PatternSequenceClip {
            length_ticks: 2 * crate::TICKS_PER_BAR,
            blocks: vec![
                PatternBlock {
                    pattern_id: id1,
                    start_tick: 0,
                    length_ticks: crate::TICKS_PER_BAR,
                    repeats: 1,
                    transpose: 0,
                    muted: false,
                    content_offset_tick: 0,
                },
                PatternBlock {
                    pattern_id: id2,
                    start_tick: crate::TICKS_PER_BAR,
                    length_ticks: crate::TICKS_PER_BAR,
                    repeats: 1,
                    transpose: 0,
                    muted: false,
                    content_offset_tick: 0,
                },
            ],
            ..Default::default()
        };
        let midi = seq.to_midi_notes(&bank, 36);
        let gn = seq.to_groove_notes(&bank, 36);
        assert_eq!(midi.len(), gn.len());
        let ids: std::collections::HashSet<u64> = gn.iter().map(|n| n.pattern_id).collect();
        assert!(
            ids.contains(&id1) && ids.contains(&id2),
            "per-pattern provenance: {ids:?}"
        );
        assert!(gn
            .iter()
            .any(|n| n.pattern_id == id1 && n.block_index == 0 && n.pad == 0 && n.step == 0));
        assert!(gn
            .iter()
            .any(|n| n.pattern_id == id2 && n.block_index == 1 && n.pad == 1 && n.step == 4));
        assert!(gn
            .iter()
            .any(|n| n.midi.tick_start
                == crate::TICKS_PER_BAR as u32 + 4 * GROOVE_TICKS_PER_STEP as u32));
    }
}

#[cfg(test)]
mod sparse_cells_tests {
    use super::*;

    /// El grid se guarda disperso (solo celdas con contenido) y sigue
    /// aceptando el formato antiguo de lista completa.
    #[test]
    fn groove_cells_roundtrip_is_sparse_and_backwards_compatible() {
        let mut p = GroovePattern::default();
        p.bars = 2;
        p.set_cell(
            3,
            5,
            GrooveCell {
                vel: 111,
                ghost: true,
            },
        );
        let json = serde_json::to_string(&p).unwrap();
        assert!(
            json.len() < 2000,
            "JSON disperso demasiado grande: {}",
            json.len()
        );
        let back: GroovePattern = serde_json::from_str(&json).unwrap();
        assert_eq!(back.bars, 2);
        assert_eq!(back.cell.len(), 25 * GROOVE_STEPS_PER_BAR * GROOVE_MAX_BARS);
        assert_eq!(
            back.cell_at(3, 5),
            GrooveCell {
                vel: 111,
                ghost: true
            }
        );
        assert_eq!(back.cell_at(0, 0), GrooveCell::default());

        // Formato antiguo: array completo de objetos.
        let legacy = format!(
            r#"{{"id":1,"name":"P","color":[1,2,3],"bars":1,"cell":[{},{{"vel":20,"ghost":false}}]}}"#,
            (0..1277)
                .map(|_| r#"{"vel":0,"ghost":false}"#)
                .collect::<Vec<_>>()
                .join(",")
        );
        let old: GroovePattern = serde_json::from_str(&legacy).unwrap();
        assert_eq!(
            old.cell_at(0, 1277),
            GrooveCell {
                vel: 20,
                ghost: false
            }
        );
        assert_eq!(old.cell.len(), 25 * GROOVE_STEPS_PER_BAR * GROOVE_MAX_BARS);
    }
}
