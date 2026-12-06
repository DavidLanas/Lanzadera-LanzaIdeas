// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Cola SPSC de cambios de parámetros de plugin por ID nativo (para macros/remotes).
//! Transporta mensajes POD desde UI/control hacia el callback de audio sin locks.

use std::sync::atomic::{AtomicUsize, Ordering};

pub const PARAM_Q_CAP: usize = 512;

/// Destino de parámetro en el motor de audio.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum ParamDevKind {
    #[default]
    Instrument = 0,
    NoteFx = 1,
    Fx = 2,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ParamMsg {
    pub track: u8,
    pub dev_kind: u8, // ParamDevKind
    pub slot: u8,     // índice dentro de la cadena; 0 para instrumento
    pub _pad: u8,
    pub slot_uid: u64,   // identidad estable del slot (0 para instrumento)
    pub param_id: u32,   // ID nativo del plugin
    pub value_bits: u32, // f32 normalizado 0..1 bits
}

pub struct ParamQueue {
    buf: [std::cell::UnsafeCell<ParamMsg>; PARAM_Q_CAP],
    head: AtomicUsize,
    tail: AtomicUsize,
}

unsafe impl Send for ParamQueue {}
unsafe impl Sync for ParamQueue {}

impl Default for ParamQueue {
    fn default() -> Self {
        Self {
            buf: std::array::from_fn(|_| std::cell::UnsafeCell::new(ParamMsg::default())),
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
        }
    }
}

impl ParamQueue {
    pub fn push(&self, v: ParamMsg) -> bool {
        let h = self.head.load(Ordering::Relaxed);
        if h.wrapping_sub(self.tail.load(Ordering::Acquire)) >= PARAM_Q_CAP {
            return false;
        }
        unsafe {
            *self.buf[h % PARAM_Q_CAP].get() = v;
        }
        self.head.store(h.wrapping_add(1), Ordering::Release);
        true
    }

    pub fn pop(&self) -> Option<ParamMsg> {
        let t = self.tail.load(Ordering::Relaxed);
        if t == self.head.load(Ordering::Acquire) {
            return None;
        }
        let v = unsafe { *self.buf[t % PARAM_Q_CAP].get() };
        self.tail.store(t.wrapping_add(1), Ordering::Release);
        Some(v)
    }
}
