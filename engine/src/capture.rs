// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Launcher → arranger real-time capture ring. Lock-free, POD.
use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicUsize, Ordering};

const CAP: usize = 1024;

pub const CAPTURE_START: u8 = 1;
pub const CAPTURE_STOP: u8 = 2;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CaptureEvent {
    pub track: u8,
    pub scene: u8,
    pub at_tick: u64,
    pub kind: u8,
}

pub const CAPTURE_EMPTY: CaptureEvent = CaptureEvent {
    track: 0,
    scene: 0,
    at_tick: 0,
    kind: 0,
};

pub struct CaptureRing {
    buf: [UnsafeCell<CaptureEvent>; CAP],
    head: AtomicUsize,
    tail: AtomicUsize,
}

unsafe impl Sync for CaptureRing {}
unsafe impl Send for CaptureRing {}

impl CaptureRing {
    pub fn new() -> Self {
        CaptureRing {
            buf: std::array::from_fn(|_| UnsafeCell::new(CAPTURE_EMPTY)),
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
        }
    }
    pub fn push(&self, ev: CaptureEvent) -> bool {
        let h = self.head.load(Ordering::Relaxed);
        if h.wrapping_sub(self.tail.load(Ordering::Acquire)) >= CAP {
            return false;
        }
        unsafe {
            *self.buf[h % CAP].get() = ev;
        }
        self.head.store(h.wrapping_add(1), Ordering::Release);
        true
    }
    pub fn pop(&self) -> Option<CaptureEvent> {
        let t = self.tail.load(Ordering::Relaxed);
        if t == self.head.load(Ordering::Acquire) {
            return None;
        }
        let ev = unsafe { *self.buf[t % CAP].get() };
        self.tail.store(t.wrapping_add(1), Ordering::Release);
        Some(ev)
    }
}
