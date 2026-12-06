// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Wrapper del Scheduler de caja-core para Lanzadera.
//! Convierte el calendario de golpes en triggers de pads sincronizados al
//! transporte del launcher.

use arc_swap::{ArcSwap, ArcSwapOption};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};
use std::sync::Arc;

use caja_core::schedule::Schedule;
use caja_core::scheduler::{RunSettings, Scheduler, Transport};
use lanzadera_core::{SessionState, MAX_SCENES, MAX_TRACKS};

/// Estado compartido del scheduler de Caja (vive en SessionShared).
pub struct CajaSchedulerShared {
    /// Calendario de golpes. La UI escribe; el audio lee (clona el Arc).
    pub schedule: ArcSwap<Schedule>,
    /// Configuración de ejecución.
    pub settings: ArcSwap<RunSettings>,
    /// Activo o inactivo (toggle global).
    pub enabled: AtomicBool,
    /// Step actual (0..15) publicado por el audio, leído por la UI/LEDs.
    /// 255 = parado.
    pub current_step: AtomicU8,
    /// Paso absoluto dentro del bucle completo; u32::MAX = parado.
    pub current_abs_step: AtomicU32,
    /// Tempo fijo para el reloj libre (run_mode=1). Se copia desde el launcher.
    pub free_bpm: AtomicU8,
    /// Ciclo de Groove en ticks, publicado para el motor de clips.
    /// Se lee sin lock en el callback RT.
    pub groove_loop_ticks: AtomicU32,
    /// Calendarios por ranura Groove Machine (`Clip`/`ClipMeta` per-slot).
    /// Solo la UI publica `Arc`; el callback hace `load_full`, sin lock/alloc.
    pub slot_schedules: Box<[ArcSwapOption<Schedule>; MAX_TRACKS * MAX_SCENES]>,
    /// `Schedule` vacío compartido para silenciar una ranura Groove sin
    /// calendario sin construir nada en el hilo RT.
    pub empty_slot: Arc<Schedule>,
}

impl Default for CajaSchedulerShared {
    fn default() -> Self {
        // Por defecto: un patrón vacío de 1 compás, 16 pasos, tempo 120.
        let mut sch = Schedule::default();
        sch.loop_ticks = 1920; // 1 compás = 1920 ticks
                               // hits y step_vel ya están inicializados por Schedule::default()
        CajaSchedulerShared {
            schedule: ArcSwap::new(Arc::new(sch)),
            settings: ArcSwap::new(Arc::new(RunSettings {
                free_bpm: 120,
                run_mode: 1,
                ..Default::default()
            })),
            enabled: AtomicBool::new(false),
            current_step: AtomicU8::new(255),
            current_abs_step: AtomicU32::new(u32::MAX),
            free_bpm: AtomicU8::new(120),
            groove_loop_ticks: AtomicU32::new(1920),
            slot_schedules: Box::new(std::array::from_fn(|_| ArcSwapOption::empty())),
            empty_slot: Arc::new(Schedule::default()),
        }
    }
}

impl CajaSchedulerShared {
    /// Publica un nuevo calendario (llamado desde la UI).
    pub fn set_schedule(&self, sch: Schedule) {
        self.groove_loop_ticks
            .store(sch.loop_ticks.max(1), Ordering::Relaxed);
        self.schedule.store(Arc::new(sch));
    }

    /// Publica un calendario para una ranura Groove (UI; `Arc::new` fuera de RT).
    pub fn set_slot_schedule(&self, track: usize, scene: usize, sch: Schedule) {
        if track >= MAX_TRACKS || scene >= MAX_SCENES {
            return;
        }
        self.slot_schedules[track * MAX_SCENES + scene].store(Some(Arc::new(sch)));
    }

    pub fn clear_slot_schedule(&self, track: usize, scene: usize) {
        if track >= MAX_TRACKS || scene >= MAX_SCENES {
            return;
        }
        self.slot_schedules[track * MAX_SCENES + scene].store(None);
    }

    /// `Schedule` vacío (silencio) para una ranura Groove activa sin calendario.
    /// Devuelve `Arc` preasignado; nunca se construye en RT.
    pub fn empty_slot_schedule(&self) -> Arc<Schedule> {
        self.empty_slot.clone()
    }

    /// Snapshot `Arc` por ranura; RT no toma locks ni reserva.
    pub fn slot_schedule(&self, track: usize, scene: usize) -> Option<Arc<Schedule>> {
        if track >= MAX_TRACKS || scene >= MAX_SCENES {
            return None;
        }
        self.slot_schedules[track * MAX_SCENES + scene].load_full()
    }

    pub fn clear_all_slot_schedules(&self) {
        for slot in self.slot_schedules.iter() {
            slot.store(None);
        }
    }

    /// Reconstruye calendarios por ranura desde `SessionState` (UI-side only).
    /// Groove Machine es el único usuario de `PatternSequenceClip`; otras pistas no publican.
    pub fn publish_slot_schedules(&self, st: &SessionState) {
        self.clear_all_slot_schedules();
        for (track, tr) in st.tracks.iter().enumerate().take(MAX_TRACKS) {
            for (scene, slot) in tr.clips.iter().enumerate().take(MAX_SCENES) {
                let Some(clip) = slot else {
                    continue;
                };
                let Some(seq) = clip.groove_sequence.as_ref() else {
                    continue;
                };
                if !lanzadera_core::track::is_groove_track(tr) {
                    continue;
                }
                let sch = crate::groove_compile::compile_groove_schedule(
                    seq,
                    &st.groove_pattern_bank,
                    36,
                );
                self.set_slot_schedule(track, scene, sch);
            }
        }
    }

    /// Publica el tempo del launcher (run_mode=1).
    pub fn set_bpm(&self, bpm: u8) {
        self.free_bpm.store(bpm, Ordering::Relaxed);
        let mut s = *self.settings.load_full();
        s.free_bpm = bpm as i32;
        self.settings.store(Arc::new(s));
    }

    /// Toggle global.
    pub fn toggle(&self) -> bool {
        let new = !self.enabled.load(Ordering::Relaxed);
        self.enabled.store(new, Ordering::Relaxed);
        new
    }
}

/// Wrapper del Scheduler. Vive en el Renderer (hilo de audio).
pub struct CajaScheduler {
    inner: Scheduler,
    shared: Arc<CajaSchedulerShared>,
}

impl CajaScheduler {
    pub fn new(shared: Arc<CajaSchedulerShared>, sample_rate: f64) -> Self {
        let mut inner = Scheduler::new();
        inner.activate(sample_rate);
        CajaScheduler { inner, shared }
    }

    /// Procesa un bloque y devuelve los triggers de pads como array fijo.
    /// Cada elemento es (frame_offset, pad_index, velocity).
    /// Los elementos con vel=0.0 deben ignorarse.
    pub fn process(
        &mut self,
        frames: usize,
        transport_playing: bool,
        tempo: f64,
        song_beats: f64,
    ) -> [(u32, u8, f32); 64] {
        self.process_with_slot(frames, transport_playing, tempo, song_beats, None)
    }

    /// `process` con selección por ranura Groove (`track`, `scene`).
    /// `process` se mantiene intacto para Groove Machine global y compatibilidad.
    pub fn process_with_slot(
        &mut self,
        frames: usize,
        transport_playing: bool,
        tempo: f64,
        song_beats: f64,
        slot: Option<(usize, usize)>,
    ) -> [(u32, u8, f32); 64] {
        let mut out_buf = [(0u32, 0u8, 0.0f32); 64];

        // `settings` se ajusta debajo sin reservar memoria ni Mutex::lock en RT.
        let slot_schedule = match slot {
            Some((track, scene)) => self.shared.slot_schedule(track, scene),
            None => None,
        };
        // Un clip Groove activo NUNCA cae al Groove Machine global: si tiene
        // ranura pero no `Schedule`, el clip manda en silencio. El global
        // solo suena sin clip Groove lanzado (`slot == None`).
        let enabled = self.shared.enabled.load(Ordering::Relaxed) || slot.is_some();
        if !enabled || !transport_playing {
            self.shared.current_step.store(255, Ordering::Relaxed);
            self.shared
                .current_abs_step
                .store(u32::MAX, Ordering::Relaxed);
            return out_buf;
        }

        let schedule = match slot_schedule {
            Some(sch) => sch,
            None => match slot {
                // Groove clip sin calendario publicado: silencio, no global.
                Some(_) => self.shared.empty_slot_schedule(),
                None => self.shared.schedule.load_full(),
            },
        };
        let mut settings = *self.shared.settings.load_full();
        settings.free_bpm = tempo.max(20.0).round() as i32;
        settings.run_mode = 1;
        // Reloj único: el scheduler deriva su posición del transporte del
        // launcher, no de su contador interno. Así el 1.1 de la batería
        // coincide con el 1.1 de los clips y la frontera de rec_gate.
        let transport = Transport {
            playing: true,
            song_pos_beats: Some(song_beats),
            tempo: Some(tempo),
        };

        let (info, events) =
            self.inner
                .process(frames as u32, &transport, &settings, &schedule, &[], &[]);

        if info.running && info.step >= 0 {
            self.shared
                .current_step
                .store((info.step % 16) as u8, Ordering::Relaxed);
            self.shared
                .current_abs_step
                .store(info.step as u32, Ordering::Relaxed);
        } else {
            self.shared.current_step.store(255, Ordering::Relaxed);
            self.shared
                .current_abs_step
                .store(u32::MAX, Ordering::Relaxed);
        }

        let mut count = 0;
        for ev in events {
            if let caja_core::scheduler::OutKind::NoteOn { note, vel, .. } = ev.kind {
                if note >= 36 && note < 52 && count < 64 {
                    out_buf[count] = (ev.time, note - 36, vel);
                    count += 1;
                }
            }
        }

        out_buf
    }

    /// Ciclo de Groove en ticks, para alinear lanzamientos de clips.
    pub fn groove_loop_ticks(&self) -> u32 {
        self.shared.groove_loop_ticks.load(Ordering::Relaxed)
    }

    pub fn reset(&mut self) {
        self.inner.reset();
        self.shared.current_step.store(255, Ordering::Relaxed);
        self.shared
            .current_abs_step
            .store(u32::MAX, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod gm4_slot_tests {
    use super::*;

    #[test]
    fn calendario_por_ranura_es_snapshot_arc_sin_lock() {
        let shared = CajaSchedulerShared::default();
        assert!(shared.slot_schedule(0, 0).is_none());
        let mut sch = Schedule::default();
        sch.loop_ticks = 480;
        shared.set_slot_schedule(0, 3, sch);
        assert_eq!(shared.slot_schedule(0, 3).unwrap().loop_ticks, 480);
        assert!(shared.slot_schedule(0, 4).is_none());
        shared.clear_slot_schedule(0, 3);
        assert!(shared.slot_schedule(0, 3).is_none());
    }
}
