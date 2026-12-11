// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Patrón de repetición por pasos (1..=8) para clips de Clip Launch.
//!
//! Cada paso representa una pasada completa del loop del clip. El bit activo
//! indica si el clip suena en esa pasada; el patrón cicla.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoopSteps {
    /// Cantidad de pasos (1..=8).
    pub len: u8,
    /// Bit i (LSB=paso 0) => la pasada i suena.
    pub mask: u8,
}

impl Default for LoopSteps {
    fn default() -> Self {
        Self { len: 1, mask: 0b1 }
    }
}

impl LoopSteps {
    pub fn new(len: u8, mask: u8) -> Self {
        let mut s = Self { len, mask };
        s.normalize();
        s
    }

    fn normalize(&mut self) {
        self.len = self.len.clamp(1, 8);
        let used = if self.len == 8 { 0xFF } else { (1u8 << self.len) - 1 };
        self.mask &= used;
        if self.mask == 0 {
            // Nunca dejar todos apagados: conserva al menos el paso 0.
            self.mask = 0b1;
        }
    }

    /// ¿Suena en la pasada `pass` (0 = primera)?
    #[inline]
    pub fn plays(&self, pass: u32) -> bool {
        let len = self.len.clamp(1, 8) as u32;
        let step = (pass % len) as u8;
        (self.mask >> step) & 1 == 1
    }

    /// True si equivale al comportamiento por defecto (loop constante).
    pub fn is_default(&self) -> bool {
        if self.len <= 1 {
            return self.mask & 1 == 1;
        }
        let used = if self.len == 8 { 0xFF } else { (1u8 << self.len) - 1 };
        self.mask & used == used
    }

    /// Cambia la cantidad de pasos. Al crecer, los pasos nuevos nacen activos;
    /// al reducir, se recorta la máscara.
    pub fn set_len(&mut self, n: u8) {
        let old_len = self.len.clamp(1, 8);
        let new_len = n.clamp(1, 8);
        let old_used = if old_len == 8 { 0xFF } else { (1u8 << old_len) - 1 };
        let new_used = if new_len == 8 { 0xFF } else { (1u8 << new_len) - 1 };
        let mut mask = self.mask & old_used;
        if new_len > old_len {
            // activar los bits nuevos
            mask |= new_used & !old_used;
        }
        self.len = new_len;
        self.mask = mask & new_used;
        if self.mask == 0 {
            self.mask = 0b1;
        }
    }

    /// Alterna un paso. No permite apagar el último paso activo.
    /// Devuelve true si cambió.
    pub fn toggle(&mut self, i: u8) -> bool {
        let len = self.len.clamp(1, 8);
        if i >= len {
            return false;
        }
        let bit = 1u8 << i;
        if (self.mask & bit) != 0 {
            // apagar: solo si queda otro activo
            if (self.mask & !bit) == 0 {
                return false;
            }
            self.mask &= !bit;
        } else {
            self.mask |= bit;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_constant_loop() {
        let s = LoopSteps::default();
        assert_eq!(s.len, 1);
        assert!(s.plays(0));
        assert!(s.plays(7));
        assert!(s.is_default());
    }

    #[test]
    fn pattern_cycles() {
        let s = LoopSteps::new(2, 0b01); // [x][ ]
        assert!(s.plays(0));
        assert!(!s.plays(1));
        assert!(s.plays(2));
        assert!(!s.plays(3));

        let s = LoopSteps::new(3, 0b010); // [ ][x][ ]
        assert!(!s.plays(0));
        assert!(s.plays(1));
        assert!(!s.plays(2));
        assert!(!s.plays(3));

        let s = LoopSteps::new(4, 0b1001); // [x][ ][ ][x]
        assert!(s.plays(0));
        assert!(!s.plays(1));
        assert!(!s.plays(2));
        assert!(s.plays(3));
        assert!(s.plays(4));
    }

    #[test]
    fn set_len_grows_active_and_shrinks() {
        let mut s = LoopSteps::default(); // len1 [x]
        s.set_len(3);
        assert_eq!(s.len, 3);
        assert_eq!(s.mask & 0b111, 0b111); // nuevos activos
        s.toggle(1);
        s.set_len(2);
        assert_eq!(s.len, 2);
        assert_eq!(s.mask & 0b11, 0b01);
    }

    #[test]
    fn toggle_keeps_last_active() {
        let mut s = LoopSteps::new(2, 0b01);
        assert!(!s.toggle(0)); // no apagar el último
        assert!(s.plays(0));
        assert!(s.toggle(1));
        assert_eq!(s.mask & 0b11, 0b11);
        assert!(s.toggle(0));
        assert_eq!(s.mask & 0b11, 0b10);
    }

    #[test]
    fn old_clip_without_loop_steps_gets_default() {
        // Clip serializado sin loop_steps (proyecto antiguo) debe abrir con default.
        let json = r#"{
            "state":"Empty","launch_mode":"Trigger","follow_action":"None","follow_bars":0,
            "quantize":"One","loop_bars":1,"loop_count":0,"name":"Old","color":[1,2,3],
            "audio_path":null,"midi_notes":[]
        }"#;
        let c: crate::clip::Clip = serde_json::from_str(json).unwrap();
        assert_eq!(c.loop_steps, crate::loop_steps::LoopSteps::default());
        assert!(c.loop_steps.plays(0));
    }
}
