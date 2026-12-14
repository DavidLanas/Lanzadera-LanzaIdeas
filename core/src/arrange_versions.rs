// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Versiones de arrange al estilo FL Studio (Arrange 1, 2, 3…).
//!
//! Cada versión es un `Arrangement` completo (clips, sources, marcadores,
//! automatización, mapas de tempo/compás y vista). La versión ACTIVA vive en
//! `SessionState::arrangement` para que motor, UI y export sigan usándola sin
//! cambios; su slot en `arrangements` se sincroniza al cambiar de versión y al
//! cargar/migrar el proyecto. Así los proyectos antiguos (sin `arrangements`)
//! siguen abriendo igual y el undo global cubre también los cambios de versión.

use crate::arrangement::Arrangement;
use crate::session::SessionState;
use serde::{Deserialize, Serialize};

/// Máximo de versiones de arrange por proyecto.
pub const ARRANGE_VERSIONS_MAX: usize = 32;

/// Una versión con nombre de la línea de tiempo.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ArrangementSlot {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub arrangement: Arrangement,
}

impl ArrangementSlot {
    pub fn named(name: impl Into<String>, arrangement: Arrangement) -> Self {
        ArrangementSlot {
            name: name.into(),
            arrangement,
        }
    }
}

impl SessionState {
    /// Guarda el `arrangement` vivo en el slot activo (llamar antes de cargar otro).
    pub fn sync_active_arrangement(&mut self) {
        if let Some(slot) = self.arrangements.get_mut(self.active_arrangement) {
            slot.arrangement = self.arrangement.clone();
        }
    }

    /// Invariantes de las versiones: ≥1 slot, índice activo válido, nombres no
    /// vacíos y slot activo = `arrangement` vivo (fuente de verdad). Se llama al
    /// cargar/migrar proyectos; siembra "Arrange 1" en proyectos antiguos.
    pub fn ensure_arrangement_slots(&mut self) {
        if self.arrangements.is_empty() {
            self.arrangements
                .push(ArrangementSlot::named("Arrange 1", self.arrangement.clone()));
        }
        self.arrangements.truncate(ARRANGE_VERSIONS_MAX);
        if self.active_arrangement >= self.arrangements.len() {
            self.active_arrangement = self.arrangements.len() - 1;
        }
        for (i, slot) in self.arrangements.iter_mut().enumerate() {
            if slot.name.trim().is_empty() {
                slot.name = format!("Arrange {}", i + 1);
            }
            slot.arrangement.normalize();
        }
        self.sync_active_arrangement();
    }

    pub fn arrangement_count(&self) -> usize {
        self.arrangements.len().max(1)
    }

    pub fn arrangement_name(&self, idx: usize) -> &str {
        self.arrangements
            .get(idx)
            .map(|s| s.name.as_str())
            .unwrap_or("")
    }

    /// Primer "Arrange N" libre (los nombres sobreviven a borrados intermedios).
    fn next_arrange_name(&self) -> String {
        let mut n = self.arrangements.len() + 1;
        loop {
            let candidate = format!("Arrange {}", n);
            if !self.arrangements.iter().any(|v| v.name == candidate) {
                return candidate;
            }
            n += 1;
        }
    }

    /// Cambia la versión activa. Devuelve false si el índice no existe o ya es
    /// el activo. Corta una grabación de arranger en curso (no se graba sobre
    /// otra versión) y limpia la selección de clips (ids son por versión).
    pub fn switch_arrangement(&mut self, idx: usize) -> bool {
        if idx >= self.arrangements.len() || idx == self.active_arrangement {
            return false;
        }
        self.sync_active_arrangement();
        if self.arrangement.record_state.active {
            self.recording = false;
        }
        self.arrangement = self.arrangements[idx].arrangement.clone();
        self.arrangement.record_state = Default::default();
        self.arrangement.view.selected_clip = None;
        self.active_arrangement = idx;
        true
    }

    /// Añade una versión vacía (hereda zoom/herramientas/grid de la vista actual)
    /// y la hace activa. `None` si se alcanzó `ARRANGE_VERSIONS_MAX`.
    pub fn add_arrangement(&mut self) -> Option<usize> {
        if self.arrangements.len() >= ARRANGE_VERSIONS_MAX {
            return None;
        }
        self.sync_active_arrangement();
        if self.arrangement.record_state.active {
            self.recording = false;
        }
        let mut fresh = Arrangement::new();
        fresh.view = self.arrangement.view.clone();
        fresh.view.cursor_tick = 0;
        fresh.view.scroll_tick = 0;
        fresh.view.selected_clip = None;
        let name = self.next_arrange_name();
        self.arrangements
            .push(ArrangementSlot::named(name, fresh.clone()));
        let idx = self.arrangements.len() - 1;
        self.arrangement = fresh;
        self.active_arrangement = idx;
        Some(idx)
    }

    /// Duplica la versión `idx` (clips, sources, automatización, mapas…) en un
    /// slot nuevo justo detrás. No cambia la activa; devuelve el índice nuevo.
    pub fn duplicate_arrangement(&mut self, idx: usize) -> Option<usize> {
        if idx >= self.arrangements.len() || self.arrangements.len() >= ARRANGE_VERSIONS_MAX {
            return None;
        }
        if idx == self.active_arrangement {
            self.sync_active_arrangement();
        }
        let base = self.arrangements[idx].name.clone();
        let mut copy = self.arrangements[idx].arrangement.clone();
        copy.record_state = Default::default();
        copy.view.selected_clip = None;
        let mut name = format!("{} copia", base);
        let mut k = 2;
        while self.arrangements.iter().any(|v| v.name == name) {
            name = format!("{} copia {}", base, k);
            k += 1;
        }
        self.arrangements
            .insert(idx + 1, ArrangementSlot::named(name, copy));
        if idx < self.active_arrangement {
            self.active_arrangement += 1;
        }
        Some(idx + 1)
    }

    /// Elimina la versión `idx`. Si era la activa, carga la vecina (anterior si
    /// existe). Nunca deja el proyecto sin versiones. False si no se puede.
    pub fn remove_arrangement(&mut self, idx: usize) -> bool {
        if idx >= self.arrangements.len() || self.arrangements.len() <= 1 {
            return false;
        }
        if idx == self.active_arrangement {
            if self.arrangement.record_state.active {
                self.recording = false;
            }
            let neighbor = if idx > 0 { idx - 1 } else { 1 };
            self.arrangement = self.arrangements[neighbor].arrangement.clone();
            self.arrangement.record_state = Default::default();
            self.arrangement.view.selected_clip = None;
            self.arrangements.remove(idx);
            self.active_arrangement = if idx > 0 { idx - 1 } else { 0 };
        } else {
            self.arrangements.remove(idx);
            if idx < self.active_arrangement {
                self.active_arrangement -= 1;
            }
        }
        true
    }

    /// Renombra (trim, máx. 48 chars). Vacío tras trim → false, conserva el nombre.
    pub fn rename_arrangement(&mut self, idx: usize, name: &str) -> bool {
        let Some(slot) = self.arrangements.get_mut(idx) else {
            return false;
        };
        let n = name.trim();
        if n.is_empty() {
            return false;
        }
        slot.name = n.chars().take(48).collect();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn por_defecto_hay_una_version_activa() {
        let st = SessionState::default();
        assert_eq!(st.arrangements.len(), 1);
        assert_eq!(st.active_arrangement, 0);
        assert_eq!(st.arrangements[0].name, "Arrange 1");
    }

    #[test]
    fn cambiar_conserva_el_contenido_de_cada_version() {
        let mut st = SessionState::default();
        st.arrangement.view.cursor_tick = 111;
        let i = st.add_arrangement().unwrap();
        assert_eq!(i, 1);
        assert_eq!(st.arrangement.view.cursor_tick, 0);
        st.arrangement.view.cursor_tick = 222;
        assert!(st.switch_arrangement(0));
        assert_eq!(st.arrangement.view.cursor_tick, 111);
        assert!(st.switch_arrangement(1));
        assert_eq!(st.arrangement.view.cursor_tick, 222);
        assert!(!st.switch_arrangement(1)); // ya activa
        assert!(!st.switch_arrangement(9)); // no existe
    }

    #[test]
    fn duplicar_copia_clips_y_reindexa_la_activa() {
        let mut st = SessionState::default();
        st.add_arrangement(); // activa = 1
        st.arrangement.view.cursor_tick = 7;
        let n = st.duplicate_arrangement(1).unwrap();
        assert_eq!(n, 2);
        assert_eq!(st.active_arrangement, 1);
        assert_eq!(st.arrangements[2].arrangement.view.cursor_tick, 7);
        assert_eq!(st.arrangements[2].name, "Arrange 2 copia");
        // Duplicar una versión anterior a la activa desplaza el índice activo.
        let m = st.duplicate_arrangement(0).unwrap();
        assert_eq!(m, 1);
        assert_eq!(st.active_arrangement, 2);
        assert!(st.switch_arrangement(m));
        assert_eq!(st.arrangement.view.cursor_tick, 0);
    }

    #[test]
    fn eliminar_activa_carga_vecina_y_la_unica_no_se_borra() {
        let mut st = SessionState::default();
        assert!(!st.remove_arrangement(0));
        st.add_arrangement();
        st.add_arrangement(); // activa = 2
        st.arrangement.view.cursor_tick = 500;
        assert!(st.remove_arrangement(2));
        assert_eq!(st.active_arrangement, 1);
        assert_eq!(st.arrangements.len(), 2);
        assert_eq!(st.arrangement.view.cursor_tick, 0);
        // Borrar una versión anterior a la activa reajusta el índice.
        assert!(st.remove_arrangement(0));
        assert_eq!(st.active_arrangement, 0);
        assert_eq!(st.arrangements.len(), 1);
    }

    #[test]
    fn renombrar_trim_vacio_y_limite() {
        let mut st = SessionState::default();
        assert!(st.rename_arrangement(0, "  Verso B  "));
        assert_eq!(st.arrangements[0].name, "Verso B");
        assert!(!st.rename_arrangement(0, "   "));
        assert_eq!(st.arrangements[0].name, "Verso B");
        assert!(!st.rename_arrangement(5, "x"));
        let largo = "x".repeat(100);
        assert!(st.rename_arrangement(0, &largo));
        assert_eq!(st.arrangements[0].name.chars().count(), 48);
    }

    #[test]
    fn grabacion_de_arranger_se_corta_al_cambiar() {
        let mut st = SessionState::default();
        st.add_arrangement();
        st.recording = true;
        st.arrangement.record_state.active = true;
        assert!(st.switch_arrangement(0));
        assert!(!st.recording);
        assert!(!st.arrangement.record_state.active);
    }

    #[test]
    fn proyecto_antiguo_sin_versiones_migra_a_una() {
        let mut v: serde_json::Value =
            serde_json::from_str(&SessionState::default().to_json()).unwrap();
        let obj = v.as_object_mut().unwrap();
        obj.remove("arrangements");
        obj.remove("active_arrangement");
        let s = SessionState::from_json(&v.to_string()).unwrap();
        assert_eq!(s.arrangements.len(), 1);
        assert_eq!(s.active_arrangement, 0);
        assert_eq!(s.arrangements[0].name, "Arrange 1");
    }

    #[test]
    fn ida_y_vuelta_conserva_versiones_y_activa() {
        let mut st = SessionState::default();
        st.add_arrangement();
        st.arrangement.view.cursor_tick = 999;
        st.rename_arrangement(1, "Verso B");
        let back = SessionState::from_json(&st.to_json()).unwrap();
        assert_eq!(back.arrangements.len(), 2);
        assert_eq!(back.active_arrangement, 1);
        assert_eq!(back.arrangement.view.cursor_tick, 999);
        assert_eq!(back.arrangements[1].name, "Verso B");
        assert_eq!(back.arrangements[1].arrangement.view.cursor_tick, 999);
    }

    #[test]
    fn indice_activo_fuera_de_rango_se_clampa() {
        let mut st = SessionState::default();
        st.active_arrangement = 99;
        st.ensure_arrangement_slots();
        assert_eq!(st.active_arrangement, 0);
    }
}
