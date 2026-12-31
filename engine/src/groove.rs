// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! GrooveModel — equivalente al `Model` de Caja, pero sin nih-plug.
//!
//! Contiene la `Session` completa de caja-core (patrón, géneros, rack de 32
//! patrones, historial, mapas de notas) y publica el `Schedule` resultante
//! en el `CajaSchedulerShared` que ya consume el hilo de audio.
//!
//! Regla de oro: este módulo vive en el hilo de UI / controlador.
//! El hilo de audio NUNCA lo toca: solo lee el triple buffer del scheduler.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use caja_core::pattern::Pattern;
use caja_core::pieces::NUM_PIECES;
use caja_core::schedule::Schedule;
use caja_core::session::{ParamSnap, Session, StepClip};

use lanzadera_core::arrangement::{AutomationPoint, Curve};
use lanzadera_core::groove::{
    GrooveCell, GrooveEvent, GroovePattern, GroovePatternBank, GroovePatternParams, PatternBlock,
    PatternId, PatternOrigin, PatternSequenceClip, GROOVE_STEPS_PER_BAR,
};
use lanzadera_core::{AutomationLane, AutomationMode, AutomationTarget};

use crate::caja_drums::CajaSchedulerShared;

/// Copia ligera de lo que la GUI necesita en un fotograma.
/// Se refresca solo cuando `rev()` cambia, no en cada frame.
pub struct GrooveSnapshot {
    pub pattern: Pattern,
    pub notes: [u8; NUM_PIECES],
    pub p: ParamSnap,
    pub reading: String,
    pub genre_name: String,
    /// Nombres de todos los géneros (para el combo del inspector).
    pub genre_names: Vec<String>,
    /// Familia de cada género, en el mismo orden que `genre_names`.
    /// Sirve para agrupar el selector sin alterar los índices.
    pub genre_families: Vec<String>,
    /// Slot activo del rack (0..31).
    pub active: usize,
    /// Slots con contenido.
    pub filled: [bool; 32],
    /// Nombres cortos de cada slot.
    pub names: [String; 32],
    pub message: String,
}

/// Groove-arm recording output. UI/control thread only; RT still consumes `CajaSchedulerShared`.
#[derive(Clone, Debug)]
pub struct GrooveRecording {
    pub clip: PatternSequenceClip,
    pub bank: GroovePatternBank,
}

/// Internal recording state. `PatternId` is stable and independent of Caja slot index.
#[derive(Clone, Debug)]
struct GrooveRecordingState {
    /// `Groove` track and scene that own the clip being recorded.
    clip_target: (usize, usize),
    length_ticks: u64,
    start_tick: u64,
    current_tick: u64,
    active_pattern_id: PatternId,
    caja_pattern_ids: Vec<PatternId>,
    blocks: Vec<PatternBlock>,
    events: Vec<GrooveEvent>,
    automation: Vec<AutomationLane>,
    bank: GroovePatternBank,
}

pub struct GrooveModel {
    session: Mutex<Session>,
    /// `Some` while the special `Groove` track is armed and recording.
    recording: Mutex<Option<GrooveRecordingState>>,
    /// Contador de revisiones: la GUI lo compara para saber si refrescar.
    rev: AtomicU64,
    /// Destino de cada patrón recalculado.
    sched: Arc<CajaSchedulerShared>,
}

impl GrooveModel {
    pub fn new(sched: Arc<CajaSchedulerShared>) -> Self {
        // Géneros y mapas: respetar el override del usuario
        // (CAJA_GENRES / <config>/genres.json, CAJA_DRUM_MAPS / maps/).
        // Session::builtin() ignoraba esos archivos por completo.
        let genres = caja_core::paths::load_genres();
        let maps = caja_core::paths::load_maps();
        for e in &genres.errors {
            eprintln!("[groove] géneros: {}", e);
        }
        for e in &maps.errors {
            eprintln!("[groove] mapas: {}", e);
        }
        let n_genres = genres.value.len();
        let g_origin = genres.origin.clone();
        let mut session = Session::new(genres, maps);
        println!("[groove] {} géneros · {}", n_genres, g_origin);
        // Patrón inicial: así Groove Machine suena nada más abrir la ventana.
        let cur = session.snap();
        let _ = session.reroll(cur, false);

        let m = GrooveModel {
            session: Mutex::new(session),
            recording: Mutex::new(None),
            rev: AtomicU64::new(1),
            sched,
        };
        m.publish_locked();
        m
    }

    pub fn rev(&self) -> u64 {
        self.rev.load(Ordering::Relaxed)
    }

    // ── Interno ────────────────────────────────────────────────────────

    /// Recalcula el Schedule desde la sesión y lo publica. Sube la revisión.
    fn publish(&self, s: &Session) {
        self.record_caja_change(s);
        let (loop_ticks, hits) = s.hits();
        let density = s.snap().density.clamp(0, 100) as u8;
        let mut sch = Schedule::default();
        if density >= 100 {
            sch.fill(loop_ticks, &hits);
        } else {
            let filtered: Vec<_> = hits
                .into_iter()
                .filter(|h| {
                    lanzadera_core::groove::groove_density_keep(
                        density,
                        h.piece as usize,
                        h.step as usize,
                        h.tick as u64,
                        0, // patrón global: inicio en 0
                        0, // seed estable
                        0, // bloque único
                    )
                })
                .collect();
            sch.fill(loop_ticks, &filtered);
        }
        self.sched.set_schedule(sch);
        self.rev.fetch_add(1, Ordering::Relaxed);
    }

    /// Start `Groove`-arm recording using the existing `Clip` length and the
    /// global bank. Existing `PatternId`s mapped to a `Caja` slot are reused, so
    /// every clip referencing that pattern keeps sharing edits and renames.
    pub fn start_recording(
        &self,
        track: usize,
        scene: usize,
        length_ticks: u64,
        start_tick: u64,
        mut bank: GroovePatternBank,
    ) {
        let session = self.session.lock().unwrap_or_else(|e| e.into_inner());
        // Build/reuse the global `GroovePatternBank`; `PatternId` is not Caja's slot index.
        sync_bank(&session, &mut bank);
        let caja_pattern_ids: Vec<PatternId> = (0..session.rack.entries.len())
            .map(|slot| bank.caja_slots.get(slot).copied().unwrap_or(0))
            .collect();
        let active_pattern_id = caja_pattern_ids
            .get(session.rack.active)
            .copied()
            .unwrap_or(0);
        let mut rec = GrooveRecordingState {
            clip_target: (track, scene),
            length_ticks: length_ticks.max(1),
            start_tick,
            current_tick: start_tick,
            active_pattern_id,
            caja_pattern_ids,
            blocks: Vec::new(),
            events: Vec::new(),
            automation: Vec::new(),
            bank,
        };
        sync_caja_pattern(&session, &mut rec);
        rec.blocks.push(PatternBlock {
            pattern_id: active_pattern_id,
            start_tick: 0,
            length_ticks: rec.length_ticks,
            repeats: 1,
            transpose: 0,
            muted: false,
            content_offset_tick: 0,
        });
        stamp_block_offsets(&mut rec);
        *self.recording.lock().unwrap_or_else(|e| e.into_inner()) = Some(rec);
    }

    /// `(track, scene)` of the clip currently being recorded, if any.
    pub fn recording_target(&self) -> Option<(usize, usize)> {
        self.recording
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|r| r.clip_target)
    }

    /// Mirror the current `Caja` rack into the global bank. Reuses the
    /// `PatternId` mapped to each slot, so every clip/block that references a
    /// pattern sees later edits (shared pattern, FL-style).
    pub fn sync_bank(&self, bank: &mut GroovePatternBank) {
        let session = self.session.lock().unwrap_or_else(|e| e.into_inner());
        sync_bank(&session, bank);
    }

    pub fn set_recording_tick(&self, tick: u64) {
        if let Some(rec) = self
            .recording
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_mut()
        {
            rec.current_tick = tick;
        }
    }

    pub fn is_recording(&self) -> bool {
        self.recording
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
    }

    /// Record Groove FX inside `PatternSequenceClip.automation` (local clip ticks).
    pub fn record_fx(&self, target: AutomationTarget, value: f32, tick: u64) {
        let mut guard = self.recording.lock().unwrap_or_else(|e| e.into_inner());
        let Some(rec) = guard.as_mut() else {
            return;
        };
        let local = tick.saturating_sub(rec.start_tick).min(rec.length_ticks);
        let point = AutomationPoint {
            tick: local,
            value: value.clamp(0.0, 1.0),
            curve: Curve::Linear,
        };
        if let Some(lane) = rec.automation.iter_mut().find(|l| l.target == target) {
            lane.mode = AutomationMode::Write;
            lane.points.retain(|p| p.tick != local);
            lane.points.push(point);
            lane.points.sort_by_key(|p| p.tick);
        } else {
            rec.automation.push(AutomationLane {
                target,
                mode: AutomationMode::Write,
                points: vec![point],
                visible: true,
                height: 40.0,
                touching: false,
                latch_active: false,
            });
        }
    }

    pub fn record_event(&self, event: GrooveEvent) {
        if let Some(rec) = self
            .recording
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_mut()
        {
            rec.events.push(event);
        }
    }

    pub fn stop_recording(&self) -> Option<GrooveRecording> {
        let mut rec = self
            .recording
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()?;
        let length = rec.length_ticks;
        if rec.blocks.is_empty() {
            rec.blocks.push(PatternBlock {
                pattern_id: rec.active_pattern_id,
                start_tick: 0,
                length_ticks: length,
                repeats: 1,
                transpose: 0,
                muted: false,
                content_offset_tick: 0,
            });
        }
        stamp_block_offsets(&mut rec);
        let blocks = rec.blocks;
        let clip = PatternSequenceClip {
            id: 0,
            name: "Recorded Groove".into(),
            color: [240, 170, 60],
            length_ticks: length,
            loop_: true,
            content_offset_tick: 0,
            blocks,
            events: rec.events,
            automation: rec.automation,
            origin: PatternOrigin::Recorded,
            source_origin: Some("Caja".into()),
            density: 100,
        };
        Some(GrooveRecording {
            clip,
            bank: rec.bank,
        })
    }

    fn record_caja_change(&self, s: &Session) {
        let Some(mut rec_guard) = self.recording.lock().ok() else {
            return;
        };
        let Some(rec) = rec_guard.as_mut() else {
            return;
        };
        let prev = rec.active_pattern_id;
        let active = s.rack.active.min(s.rack.entries.len().saturating_sub(1));
        let next = rec.caja_pattern_ids.get(active).copied().unwrap_or(prev);
        let local_tick = rec
            .current_tick
            .saturating_sub(rec.start_tick)
            .min(rec.length_ticks);
        // Content edits must not create block boundaries; only an actual pattern
        // switch closes the current block and opens a new one.
        if next != prev {
            let last_start = rec.blocks.last().map(|b| b.start_tick).unwrap_or(0);
            rec.events.push(GrooveEvent::PatternBoundary {
                pattern_id: next,
                at_tick: local_tick,
            });
            if local_tick <= last_start {
                // Cambio durante la cuenta atrás (antes de que abra la puerta de
                // captura) o dos cambios en el mismo tick: el bloque inicial
                // arranca ya con el patrón nuevo, sin crear uno de longitud cero.
                if let Some(last) = rec.blocks.last_mut() {
                    last.pattern_id = next;
                }
                rec.active_pattern_id = next;
            } else {
                if let Some(last) = rec.blocks.last_mut() {
                    let end = local_tick.min(rec.length_ticks);
                    last.length_ticks = end.saturating_sub(last.start_tick).max(1);
                }
                rec.active_pattern_id = next;
                if local_tick < rec.length_ticks {
                    rec.blocks.push(PatternBlock {
                        pattern_id: next,
                        start_tick: local_tick,
                        length_ticks: rec.length_ticks - local_tick,
                        repeats: 1,
                        transpose: 0,
                        muted: false,
                        content_offset_tick: 0,
                    });
                }
            }
        }
        sync_caja_pattern(s, rec);
        // Cada bloque guarda su fase real dentro del patrón (posición absoluta
        // del cambio módulo la longitud del patrón). Así el directo y el clip
        // reproducido caen en el mismo punto del grid aunque el cambio no
        // estuviera alineado con el inicio del patrón.
        stamp_block_offsets(rec);
    }

    fn publish_locked(&self) {
        let s = self.session.lock().unwrap_or_else(|e| e.into_inner());
        self.publish(&s);
    }

    /// Aplica una mutación de `ParamSnap` y sincroniza la sesión.
    fn edit_snap(&self, f: impl FnOnce(&mut ParamSnap)) {
        let mut s = self.session.lock().unwrap_or_else(|e| e.into_inner());
        let mut p = s.snap();
        f(&mut p);
        s.sync(p);
        self.publish(&s);
    }

    // ── Lectura ────────────────────────────────────────────────────────

    pub fn snapshot(&self) -> GrooveSnapshot {
        let s = self.session.lock().unwrap_or_else(|e| e.into_inner());
        let p = s.snap();
        let gi = s.genre_index(&p);
        GrooveSnapshot {
            pattern: s.pattern.clone(),
            notes: s.notes,
            p,
            reading: s.reading(),
            genre_name: s.genre_name(&p).to_string(),
            genre_names: s.genres.genres.iter().map(|g| g.name.clone()).collect(),
            genre_families: s.genres.genres.iter().map(|g| g.family.clone()).collect(),
            active: s.rack.active,
            filled: std::array::from_fn(|i| !s.rack.entries[i].is_empty()),
            names: std::array::from_fn(|i| s.rack.entries[i].name.clone()),
            message: s.message.clone(),
        }
        .with_genre_index(gi)
    }

    // ── Generación (RESTART / ERASE / FOLLOW) ──────────────────────────

    /// RESTART: regenerar con la semilla actual (history=true guarda tarjeta).
    pub fn reroll(&self, history: bool) {
        let mut s = self.session.lock().unwrap_or_else(|e| e.into_inner());
        let cur = s.snap();
        let _ = s.reroll(cur, history);
        self.publish(&s);
    }

    /// ERASE: generar desde una frase en lenguaje natural.
    pub fn generate(&self, phrase: &str) {
        let mut s = self.session.lock().unwrap_or_else(|e| e.into_inner());
        let cur = s.snap();
        let _ = s.generate(phrase, cur);
        self.publish(&s);
    }

    /// FOLLOW: seleccionar género por índice absoluto.
    pub fn set_genre(&self, idx: usize) {
        let mut s = self.session.lock().unwrap_or_else(|e| e.into_inner());
        let cur = s.snap();
        let _ = s.set_genre(idx, cur);
        self.publish(&s);
    }

    /// FOLLOW: género siguiente / anterior (con wrap).
    pub fn cycle_genre(&self, delta: i8) {
        let mut s = self.session.lock().unwrap_or_else(|e| e.into_inner());
        let n = s.genres.genres.len().max(1) as i32;
        let cur = s.snap();
        let next = (cur.genre + delta as i32).rem_euclid(n) as usize;
        let _ = s.set_genre(next, cur);
        self.publish(&s);
    }

    /// Dado: semilla nueva al azar.
    pub fn randomize_seed(&self) {
        let mut s = self.session.lock().unwrap_or_else(|e| e.into_inner());
        let cur = s.snap();
        let n = caja_core::session::random_seed();
        let mut p = cur;
        p.seed = n;
        s.sync(p);
        let _ = s.reroll(p, false);
        self.publish(&s);
    }

    // ── Parámetros del patrón (inspector / encoder / SWING) ────────────

    pub fn set_swing(&self, v: i32) {
        self.edit_snap(|p| p.swing = v.clamp(0, 100));
    }
    pub fn set_accent(&self, v: i32) {
        self.edit_snap(|p| p.accent = v.clamp(0, 100));
    }
    pub fn set_human(&self, v: i32) {
        self.edit_snap(|p| p.human = v.clamp(0, 100));
    }
    pub fn set_density(&self, v: i32) {
        self.edit_snap(|p| p.density = v.clamp(0, 100));
    }
    pub fn set_seed(&self, v: i32) {
        self.edit_snap(|p| p.seed = v.max(0));
    }

    /// VARIATION: fijar la extensión del patrón (índice en BARS_CHOICES).
    pub fn set_bars_idx(&self, idx: i32) {
        let n = caja_core::session::BARS_CHOICES.len() as i32;
        self.edit_snap(|p| p.bars_idx = idx.clamp(0, n - 1));
    }

    /// Recorre 1 → 2 → 4 → 8 (los largos intermedios saltan al vecino).
    pub fn cycle_bars(&self, delta: i8) {
        use caja_core::session::{bars_from_idx, idx_from_bars};
        self.edit_snap(|p| {
            let cur = bars_from_idx(p.bars_idx);
            let next = if delta >= 0 {
                [1, 2, 4, 8].into_iter().find(|&b| b > cur).unwrap_or(1)
            } else {
                [8, 4, 2, 1].into_iter().find(|&b| b < cur).unwrap_or(8)
            };
            p.bars_idx = idx_from_bars(next as i32);
        });
    }

    /// Delta genérico para el encoder del MK3 (modo SWING).
    /// 1=swing 2=accent 3=human 4=density
    pub fn bump(&self, which: u8, delta: i32) {
        self.edit_snap(|p| match which {
            1 => p.swing = (p.swing + delta).clamp(0, 100),
            2 => p.accent = (p.accent + delta).clamp(0, 100),
            3 => p.human = (p.human + delta).clamp(0, 100),
            4 => p.density = (p.density + delta).clamp(0, 100),
            _ => {}
        });
    }

    // ── Edición de celdas (step sequencer) ─────────────────────────────

    pub fn toggle_cell(&self, piece: usize, step: usize) {
        let mut s = self.session.lock().unwrap_or_else(|e| e.into_inner());
        if step < s.pattern.steps() {
            s.toggle_cell(piece, step, false);
            self.publish(&s);
        }
    }

    pub fn toggle_ghost(&self, piece: usize, step: usize) {
        let mut s = self.session.lock().unwrap_or_else(|e| e.into_inner());
        if step < s.pattern.steps() {
            s.toggle_ghost(piece, step);
            self.publish(&s);
        }
    }

    pub fn set_cell_vel(&self, piece: usize, step: usize, vel: i32) {
        let mut s = self.session.lock().unwrap_or_else(|e| e.into_inner());
        if step < s.pattern.steps() {
            s.set_cell_vel(piece, step, vel);
            self.publish(&s);
        }
    }

    pub fn set_note(&self, piece: usize, note: u8) {
        let mut s = self.session.lock().unwrap_or_else(|e| e.into_inner());
        s.set_note(piece, note.min(127));
        self.publish(&s);
    }

    // ── Herramientas de edición de la vista STEP ───────────────────────

    fn edit_session<R>(&self, f: impl FnOnce(&mut Session) -> R) -> R {
        let mut s = self.session.lock().unwrap_or_else(|e| e.into_inner());
        let r = f(&mut s);
        self.publish(&s);
        r
    }

    pub fn move_row(&self, src: usize, dst: usize, first: usize, len: usize, copy: bool) -> usize {
        self.edit_session(|s| s.move_row(src, dst, first, len, copy))
    }

    pub fn copy_region(&self, pieces: &[usize], first: usize, len: usize) -> StepClip {
        let s = self.session.lock().unwrap_or_else(|e| e.into_inner());
        s.copy_region(pieces, first, len)
    }

    pub fn clear_region(&self, pieces: &[usize], first: usize, len: usize) {
        self.edit_session(|s| s.clear_region(pieces, first, len));
    }

    pub fn paste_region(&self, clip: &StepClip, first: usize, target: Option<usize>) {
        self.edit_session(|s| s.paste_region(clip, first, target));
    }

    pub fn duplicate_bars(&self, src: Option<usize>) -> Result<(usize, usize), String> {
        self.edit_session(|s| s.duplicate_bars(src))
    }

    pub fn restore_pattern(&self, slot: usize, pattern: caja_core::pattern::Pattern) {
        self.edit_session(|s| s.restore_pattern(slot, pattern));
    }

    pub fn empty_new_bars(&self) -> bool {
        self.session.lock().unwrap_or_else(|e| e.into_inner()).empty_new_bars
    }

    pub fn set_empty_new_bars(&self, on: bool) {
        self.edit_session(|s| s.empty_new_bars = on);
    }

    // ── Rack de patrones (botón PATTERN) ───────────────────────────────

    pub fn select_pattern(&self, idx: usize) {
        let mut s = self.session.lock().unwrap_or_else(|e| e.into_inner());
        let _ = s.select_pattern(idx.min(31));
        // `publish` → `record_caja_change` captures the block boundary exactly
        // once when the active rack slot changes.
        self.publish(&s);
    }

    /// Edita una celda de un `Caja` rack slot concreto y republica. Usado por
    /// el piano roll de clips Groove para mantener el patrón compartido
    /// (`PatternId`) en sincronía con la vista step/rack global. No es RT.
    pub fn edit_caja_cell(&self, slot: usize, pad: usize, step: usize, vel: u8, ghost: bool) {
        self.edit_session(|s| {
            s.set_slot_cell(slot, pad, step, caja_core::pattern::Cell { vel, ghost });
        });
    }

    pub fn set_pattern_name(&self, name: &str) {
        let mut s = self.session.lock().unwrap_or_else(|e| e.into_inner());
        s.set_active_name(name);
        self.rev.fetch_add(1, Ordering::Relaxed);
    }

    pub fn clear_pattern(&self, idx: usize) {
        let mut s = self.session.lock().unwrap_or_else(|e| e.into_inner());
        s.clear_pattern_slot(idx.min(31));
        self.publish(&s);
    }

    // ── Export / persistencia ──────────────────────────────────────────

    /// STAR: exportar .mid
    pub fn export_midi(&self, separate: bool, use_gm: bool) -> Result<std::path::PathBuf, String> {
        let mut s = self.session.lock().unwrap_or_else(|e| e.into_inner());
        s.export(separate, use_gm)
    }

    pub fn to_json(&self) -> String {
        let s = self.session.lock().unwrap_or_else(|e| e.into_inner());
        s.to_state_json()
    }

    pub fn load_json(&self, src: &str) -> Result<(), String> {
        let mut s = self.session.lock().unwrap_or_else(|e| e.into_inner());
        let cur = s.snap();
        s.load_state_json(src, cur)?;
        self.publish(&s);
        Ok(())
    }
}

impl GrooveSnapshot {
    /// Guarda el índice de género resuelto (helper interno).
    fn with_genre_index(mut self, _gi: usize) -> Self {
        self.p.genre = self.p.genre.max(0);
        self
    }
}

fn sync_bank(s: &Session, bank: &mut GroovePatternBank) {
    bank.adopt_legacy_order();
    for (slot, entry) in s.rack.entries.iter().enumerate() {
        let name = if entry.name.is_empty() {
            format!("Pattern {}", slot + 1)
        } else {
            entry.name.clone()
        };
        let id = bank.pattern_for_caja_slot(slot, name);
        sync_caja_entry(entry, s, id, bank);
    }
}

fn sync_caja_pattern(s: &Session, rec: &mut GrooveRecordingState) {
    let active = s.rack.active.min(s.rack.entries.len().saturating_sub(1));
    let id = rec
        .caja_pattern_ids
        .get(active)
        .copied()
        .unwrap_or(rec.active_pattern_id);
    rec.active_pattern_id = id;
    if let Some(entry) = s.rack.entries.get(active) {
        sync_caja_entry(entry, s, id, &mut rec.bank);
    }
}

/// Fija `content_offset_tick` de cada bloque a su fase real dentro del patrón:
/// la posición absoluta (origen de captura + inicio local) módulo la longitud
/// del patrón. Es la misma fase que tenía el Groove Machine global al grabar,
/// porque el scheduler Caja interpreta los golpes contra la posición absoluta.
fn stamp_block_offsets(rec: &mut GrooveRecordingState) {
    for block in rec.blocks.iter_mut() {
        let abs = rec.start_tick.saturating_add(block.start_tick);
        let pat_len = rec
            .bank
            .patterns
            .iter()
            .find(|p| p.id == block.pattern_id)
            .map(|p| p.length_ticks())
            .unwrap_or(1)
            .max(1);
        block.content_offset_tick = abs % pat_len;
    }
}

fn sync_caja_entry(
    entry: &caja_core::pattern_rack::PatternEntry,
    _s: &Session,
    id: PatternId,
    bank: &mut GroovePatternBank,
) {
    let p = &entry.pattern;
    let params = entry.params;
    let name = if entry.name.is_empty() {
        format!("Pattern {}", id)
    } else {
        entry.name.clone()
    };
    let mut cells = vec![
        GrooveCell::default();
        25 * GROOVE_STEPS_PER_BAR * lanzadera_core::groove::GROOVE_MAX_BARS
    ];
    let steps = p
        .steps()
        .min(lanzadera_core::groove::GROOVE_MAX_BARS * GROOVE_STEPS_PER_BAR);
    for pad in 0..25 {
        for step in 0..steps {
            let c = p.cell[pad][step];
            cells[pad * GROOVE_STEPS_PER_BAR * lanzadera_core::groove::GROOVE_MAX_BARS + step] =
                GrooveCell {
                    vel: c.vel,
                    ghost: c.ghost,
                };
        }
    }
    let pattern = GroovePattern {
        id,
        name,
        color: [240, 170, 60],
        bars: p.bars.clamp(1, lanzadera_core::groove::GROOVE_MAX_BARS),
        cell: cells,
        params: GroovePatternParams {
            genre: params.genre,
            bars_idx: params.bars_idx,
            swing: params.swing,
            human: params.human,
            density: params.density,
            seed: params.seed,
            accent: params.accent,
        },
        automation: Vec::new(),
    };
    if let Some(existing) = bank.patterns.iter_mut().find(|p| p.id == id) {
        let automation = existing.automation.clone();
        *existing = pattern;
        existing.automation = automation;
    } else {
        bank.patterns.push(pattern);
    }
    bank.next_id = bank
        .patterns
        .iter()
        .map(|p| p.id)
        .max()
        .unwrap_or(0)
        .saturating_add(1);
}

#[cfg(test)]
mod gm6_recording_tests {
    use super::*;

    #[test]
    fn groove_arm_capture_pattern_variations_and_fx() {
        let sched = Arc::new(CajaSchedulerShared::default());
        let gm = GrooveModel::new(sched);
        gm.start_recording(
            0,
            0,
            8 * lanzadera_core::TICKS_PER_BAR,
            0,
            GroovePatternBank::default(),
        );
        assert_eq!(gm.recording_target(), Some((0, 0)));
        gm.set_recording_tick(4 * lanzadera_core::TICKS_PER_BAR);
        gm.select_pattern(2); // `Pattern 3`, Caja slot 2 but `PatternId` != slot index
        gm.record_fx(
            AutomationTarget::GrooveFxPitch,
            0.75,
            4 * lanzadera_core::TICKS_PER_BAR,
        );
        let rec = gm.stop_recording().unwrap();
        assert_eq!(rec.clip.origin, PatternOrigin::Recorded);
        assert_eq!(rec.clip.length_ticks, 8 * lanzadera_core::TICKS_PER_BAR);
        assert!(
            rec.clip.blocks.len() >= 2,
            "Pattern 1 + Pattern 3 blocks: {:?}",
            rec.clip.blocks
        );
        assert!(rec
            .clip
            .blocks
            .iter()
            .any(|b| b.start_tick == 4 * lanzadera_core::TICKS_PER_BAR));
        assert!(rec.clip.events.iter().any(|e| matches!(e, GrooveEvent::PatternBoundary { at_tick, .. } if *at_tick == 4 * lanzadera_core::TICKS_PER_BAR)));
        assert!(rec
            .clip
            .automation
            .iter()
            .any(|l| l.target == AutomationTarget::GrooveFxPitch && l.points[0].value == 0.75));
        assert!(rec.bank.patterns.iter().any(|p| p.name == "Pattern 3"));
        let selected = rec
            .clip
            .blocks
            .iter()
            .map(|b| b.pattern_id)
            .collect::<Vec<_>>();
        assert!(
            selected.windows(2).any(|w| w[0] != w[1]),
            "pattern variation recorded: {selected:?}"
        );
        assert!(
            !rec.bank
                .patterns
                .iter()
                .any(|p| p.id == 2 && p.name == "Pattern 3"),
            "PatternId is not Caja slot index"
        );
    }

    #[test]
    fn recording_reuses_global_pattern_ids() {
        let sched = Arc::new(CajaSchedulerShared::default());
        let gm = GrooveModel::new(sched);
        gm.start_recording(
            0,
            0,
            4 * lanzadera_core::TICKS_PER_BAR,
            0,
            GroovePatternBank::default(),
        );
        let first = gm.stop_recording().unwrap();
        let count = first.bank.patterns.len();
        // A second take on the same project must share the bank, not duplicate it.
        gm.start_recording(
            0,
            1,
            4 * lanzadera_core::TICKS_PER_BAR,
            0,
            first.bank.clone(),
        );
        let second = gm.stop_recording().unwrap();
        assert_eq!(
            second.bank.patterns.len(),
            count,
            "no pattern duplication across takes"
        );
        let ids =
            |c: &PatternSequenceClip| c.blocks.iter().map(|b| b.pattern_id).collect::<Vec<_>>();
        assert_eq!(
            ids(&first.clip),
            ids(&second.clip),
            "same global PatternId per Caja slot"
        );
    }
}
