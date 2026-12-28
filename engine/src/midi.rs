// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Notas MIDI para el hilo de audio: datos POD tras Arc (sin locks ni alloc)
//! y scheduling por tick con playhead del ClipEngine (480 PPQ).
use lanzadera_core::MidiNote;
use std::sync::Arc;

/// Notas de un clip, ordenadas por tick_start (las prepara el hilo de UI).
pub struct MidiNoteData {
    pub notes: Vec<MidiNote>,
}

#[derive(Clone, Copy, Debug)]
pub enum MidiMsg {
    On {
        note: u8,
        vel: u8,
        ch: u8,
        gain: f32,
        pan: f32,
        pitch_cents: f32,
        timbre: f32,
        pressure: f32,
    },
    Off {
        note: u8,
        vel: u8,
        ch: u8,
    },
}

/// Buffer fijo de mensajes por frame (nunca crece).
pub struct MidiOut {
    pub msgs: [MidiMsg; 64],
    pub len: usize,
}
impl MidiOut {
    pub fn new() -> Self {
        MidiOut {
            msgs: [MidiMsg::Off {
                note: 0,
                vel: 64,
                ch: 0,
            }; 64],
            len: 0,
        }
    }
    pub fn clear(&mut self) {
        self.len = 0;
    }
    pub fn push(&mut self, m: MidiMsg) {
        if self.len < 64 {
            self.msgs[self.len] = m;
            self.len += 1;
        }
    }
}

/// Reproductor de notas de una pista. `held` = notas sonando (nota 255 = libre).
/// held: (note, channel, remaining_ticks, release_vel)
pub struct MidiVoice {
    data: Arc<MidiNoteData>,
    last_tick: u32,
    loops_done: u32,
    started: bool,
    held: [(u8, u8, u32, u8); 32],
    rng: u64,
    steps_len: u8,
    steps_mask: u8,
    /// Tick absoluto del inicio de la barra de loop (0 = ventana completa).
    window_offset: i64,
}

impl MidiVoice {
    /// `start_tick` = playhead inicial (Legato entra a mitad de loop).
    pub fn new(data: Arc<MidiNoteData>, loop_ticks: u32, start_tick: u32) -> Self {
        Self::new_with_seed(data, loop_ticks, start_tick, 0x2545_F491_4F6C_DD1D)
    }

    pub fn new_with_seed(
        data: Arc<MidiNoteData>,
        loop_ticks: u32,
        start_tick: u32,
        seed: u64,
    ) -> Self {
        Self::new_with_seed_pass(data, loop_ticks, start_tick, seed, 0, 1, 0b1)
    }

    pub fn new_with_seed_pass(
        data: Arc<MidiNoteData>,
        loop_ticks: u32,
        start_tick: u32,
        seed: u64,
        loops_done: u32,
        steps_len: u8,
        steps_mask: u8,
    ) -> Self {
        let lt = loop_ticks.max(1);
        let mut rng = seed ^ ((loop_ticks as u64) << 32) ^ start_tick as u64 ^ (loops_done as u64 * 131);
        if rng == 0 {
            rng = 0x2545_F491_4F6C_DD1D;
        }
        MidiVoice {
            data,
            last_tick: (start_tick + lt - 1) % lt,
            loops_done,
            started: false,
            held: [(255, 0, 0, 64); 32],
            rng,
            steps_len: steps_len.clamp(1, 8),
            steps_mask: if steps_mask == 0 { 0b1 } else { steps_mask },
            window_offset: 0,
        }
    }

    /// Para Legato: hereda la pasada de loop del clip anterior.
    pub fn new_with_pass(
        data: Arc<MidiNoteData>,
        loop_ticks: u32,
        start_tick: u32,
        seed: u64,
        pass: u32,
        steps_len: u8,
        steps_mask: u8,
    ) -> Self {
        Self::new_with_seed_pass(data, loop_ticks, start_tick, seed, pass, steps_len, steps_mask)
    }

    /// Cambia las notas del clip en vivo (overdub, edición en el piano roll) sin tocar el
    /// estado de reproducción: solo si el `Arc` es otro, así que es barato llamarla cada bloque.
    pub fn refresh_data(&mut self, data: Arc<MidiNoteData>) {
        if !Arc::ptr_eq(&self.data, &data) {
            self.data = data;
        }
    }

    pub fn set_loop_steps(&mut self, len: u8, mask: u8) {
        self.steps_len = len.clamp(1, 8);
        self.steps_mask = if mask == 0 { 0b1 } else { mask };
    }

    /// Ventana de reproducción: las notas se matchean en coordenadas absolutas
    /// del clip (playhead + offset), así solo suena lo que cae dentro de la barra.
    pub fn set_loop_offset(&mut self, offset: i64) {
        self.window_offset = offset;
    }

    /// Avanza hasta `tick` emitiendo on/off. Normalmente 1 tick por frame.
    pub fn advance(&mut self, tick: u32, loop_ticks: u32, out: &mut MidiOut) {
        let lt = loop_ticks.max(1);
        // Si el loop se acortó en vivo (reduciste los compases), last_tick puede
        // quedar >= lt. Re-anclamos justo antes del tick actual para evitar el
        // desborde de (lt - last_tick) y la ráfaga de notas que cuelga el plugin.
        if self.last_tick >= lt {
            self.last_tick = (tick + lt - 1) % lt;
        }

        if tick == self.last_tick {
            return;
        }
        let steps = if tick > self.last_tick {
            tick - self.last_tick
        } else {
            (lt - self.last_tick) + tick
        };
        let mut t = self.last_tick;
        for _ in 0..steps.min(lt) {
            t = (t + 1) % lt;
            // La primera pasada por el tick 0 es la repetición 1: solo se
            // cuentan los wraps POSTERIORES (si no, occurrence=2 sonaría ya
            // en la primera vuelta).
            if t == 0 && self.started {
                self.loops_done = self.loops_done.wrapping_add(1);
            }
            self.tick_once(t, out);
            self.started = true;
        }
        self.last_tick = tick;
    }

    fn loop_step_plays(&self) -> bool {
        let len = self.steps_len.clamp(1, 8) as u32;
        let step = (self.loops_done % len) as u8;
        let used = if len == 8 { 0xFFu8 } else { ((1u16 << len) - 1) as u8 };
        let mask = self.steps_mask & used;
        let mask = if mask == 0 { 0b1 } else { mask };
        (mask >> step) & 1 == 1
    }

    fn tick_once(&mut self, t: u32, out: &mut MidiOut) {
        // 1) Note-offs de las notas sostenidas.
        for h in self.held.iter_mut() {
            if h.0 != 255 {
                if h.2 <= 1 {
                    out.push(MidiMsg::Off {
                        note: h.0,
                        vel: h.3,
                        ch: h.1,
                    });
                    h.0 = 255;
                } else {
                    h.2 -= 1;
                }
            }
        }
        // Pasada silenciada por loop-steps: avanza estado/offs pero no dispara Note-Ons.
        let pass_gate = self.loop_step_plays();
        // 2) Note-ons de este tick.
        // Clonamos el Arc (solo refcount atómico, SIN alloc) para iterar las
        // notas sin prestar `self`: así podemos mutar self.held y self.rng
        // dentro del bucle (evita E0502 y mantiene el camino RT sin reservas).
        let data = Arc::clone(&self.data);
        let abs = t as i64 + self.window_offset;
        for n in data.notes.iter() {
            if n.tick_start as i64 != abs {
                continue;
            }
            if n.muted {
                continue;
            }
            // Occurrence (0 = siempre; N = suena en la repetición N del ciclo de 4).
            if n.occurrence > 0 && (self.loops_done % 4) + 1 != n.occurrence as u32 {
                continue;
            }
            // Loop-step gate (AND con occurrence).
            if !pass_gate {
                continue;
            }
            if n.probability < 1.0 && self.rand() > n.probability {
                continue;
            }
            // Retrigger de la misma nota: corta la anterior antes de la nueva.
            let rel = n.release_vel.min(127);
            if let Some(h) = self
                .held
                .iter_mut()
                .find(|h| h.0 == n.note && h.1 == n.channel)
            {
                out.push(MidiMsg::Off {
                    note: h.0,
                    vel: h.3,
                    ch: h.1,
                });
                *h = (n.note, n.channel, n.tick_dur.max(1), rel);
            } else if let Some(h) = self.held.iter_mut().find(|h| h.0 == 255) {
                *h = (n.note, n.channel, n.tick_dur.max(1), rel);
            }
            out.push(MidiMsg::On {
                note: n.note,
                vel: n.vel,
                ch: n.channel,
                gain: n.gain,
                pan: n.pan,
                pitch_cents: n.pitch_cents,
                timbre: n.timbre,
                pressure: n.pressure,
            });
        }
    }

    pub fn all_off(&mut self, out: &mut MidiOut) {
        for h in self.held.iter_mut() {
            if h.0 != 255 {
                out.push(MidiMsg::Off {
                    note: h.0,
                    vel: h.3,
                    ch: h.1,
                });
                h.0 = 255;
            }
        }
    }

    fn rand(&mut self) -> f32 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng = x;
        ((x >> 40) as f32) / ((1u32 << 24) as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn note(tick_start: u32, note: u8, vel: u8, prob: f32, occ: u8, muted: bool) -> MidiNote {
        MidiNote {
            tick_start,
            tick_dur: 120,
            note,
            vel,
            channel: 0,
            occurrence: occ,
            probability: prob,
            muted,
            release_vel: 64,
            gain: 1.0,
            pan: 0.0,
            pitch_cents: 0.0,
            timbre: 0.0,
            pressure: 0.0,
        }
    }

    #[test]
    fn muted_note_no_suena() {
        let data = Arc::new(MidiNoteData {
            notes: vec![note(0, 60, 100, 1.0, 0, true)],
        });
        let mut v = MidiVoice::new_with_seed(data, 480, 0, 1);
        let mut out = MidiOut::new();
        v.advance(0, 480, &mut out);
        assert_eq!(out.len, 0);
    }

    #[test]
    fn occurrence_ciclo_de_4() {
        let data = Arc::new(MidiNoteData {
            notes: vec![note(0, 60, 100, 1.0, 2, false)],
        });
        let mut v = MidiVoice::new_with_seed(data, 480, 0, 1);
        let mut ons = Vec::new();
        let mut out = MidiOut::new();
        let mut last = 479u32;
        // avanza por 4 loops completos
        for step in 0..(480 * 4) {
            let t = (step % 480) as u32;
            if t == last {
                continue;
            }
            out.clear();
            v.advance(t, 480, &mut out);
            for i in 0..out.len {
                if let MidiMsg::On { .. } = out.msgs[i] {
                    ons.push(v.loops_done);
                }
            }
            last = t;
        }
        // occurrence=2 debe sonar solo cuando loops_done % 4 + 1 == 2 => loops_done==1
        assert_eq!(ons, vec![1]);
    }

    #[test]
    fn chance_con_seed_es_determinista() {
        let mk = |seed| {
            let data = Arc::new(MidiNoteData {
                notes: vec![note(0, 60, 100, 0.5, 0, false)],
            });
            let mut v = MidiVoice::new_with_seed(data, 480, 0, seed);
            let mut hit = 0u32;
            let mut out = MidiOut::new();
            let mut last = 479u32;
            for _ in 0..8 {
                for t in 0..480u32 {
                    if t == last {
                        continue;
                    }
                    out.clear();
                    v.advance(t, 480, &mut out);
                    for i in 0..out.len {
                        if matches!(out.msgs[i], MidiMsg::On { .. }) {
                            hit += 1;
                        }
                    }
                    last = t;
                }
            }
            hit
        };
        let a = mk(42);
        let b = mk(42);
        let c = mk(99);
        assert_eq!(a, b);
        assert_ne!(a, c); // distinta seed debería cambiar resultado (probabilístico pero muy probable)
    }

    #[test]
    fn note_on_lleva_expresiones_y_off_lleva_release_vel() {
        let mut n = note(0, 60, 100, 1.0, 0, false);
        n.release_vel = 96;
        n.gain = 0.75;
        n.pan = -0.25;
        n.pitch_cents = 33.0;
        n.timbre = 0.5;
        n.pressure = 0.8;
        let data = Arc::new(MidiNoteData { notes: vec![n] });
        let mut v = MidiVoice::new_with_seed(data, 480, 0, 1);
        let mut out = MidiOut::new();
        v.advance(0, 480, &mut out);
        let on = (0..out.len)
            .find_map(|i| match out.msgs[i] {
                MidiMsg::On {
                    note,
                    vel,
                    ch,
                    gain,
                    pan,
                    pitch_cents,
                    timbre,
                    pressure,
                } => Some((note, vel, ch, gain, pan, pitch_cents, timbre, pressure)),
                _ => None,
            })
            .expect("note on");
        assert_eq!((on.0, on.1, on.2), (60, 100, 0));
        assert!((on.3 - 0.75).abs() < 0.0001);
        assert!((on.4 + 0.25).abs() < 0.0001);
        assert!((on.5 - 33.0).abs() < 0.0001);
        assert!((on.6 - 0.5).abs() < 0.0001);
        assert!((on.7 - 0.8).abs() < 0.0001);

        let mut off_out = MidiOut::new();
        v.advance(120, 480, &mut off_out);
        let off = (0..off_out.len)
            .find_map(|i| match off_out.msgs[i] {
                MidiMsg::Off { note, vel, ch } => Some((note, vel, ch)),
                _ => None,
            })
            .expect("note off");
        assert_eq!(off, (60, 96, 0));
    }
}
