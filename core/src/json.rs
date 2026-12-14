// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Serialización JSON del estado (patrón de persist de Caja).
//! El archivo de proyecto .lanzadera es este JSON, con `format_version`.
use crate::session::{SessionState, FORMAT_VERSION};

impl SessionState {
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".to_string())
    }

    pub fn from_json(s: &str) -> Result<SessionState, String> {
        let mut st: SessionState = serde_json::from_str(s).map_err(|e| e.to_string())?;
        st.migrate()?;
        Ok(st)
    }

    /// Lleva un proyecto de una versión anterior al formato actual. Un proyecto de una
    /// versión MÁS NUEVA se rechaza (abrirlo y guardarlo perdería datos que no entendemos).
    pub fn migrate(&mut self) -> Result<(), String> {
        if self.format_version > FORMAT_VERSION {
            return Err(format!(
                "El proyecto es del formato {} y esta versión de Lanzadera solo entiende hasta el {}. Actualiza Lanzadera.",
                self.format_version, FORMAT_VERSION
            ));
        }
        // Normalización determinista legacy: Clip.probability ya no es semántica activa.
        // Si un proyecto antiguo traía probabilidad de clip < 1, la aplicamos a sus notas.
        for tr in &mut self.tracks {
            for slot in &mut tr.clips {
                let Some(c) = slot else { continue };
                if c.probability < 1.0 {
                    let p = c.probability.clamp(0.0, 1.0);
                    for n in &mut c.midi_notes {
                        n.probability = (n.probability * p).clamp(0.0, 1.0);
                    }
                    c.probability = 1.0;
                }
                // Clip muted legacy: si existía behavior por prob=0 en algún flujo futuro, mantener muted explícito.
                if c.muted {
                    // no-op, pero preserva semántica explícita
                }
            }
        }
        // Bus de retorno: los proyectos anteriores no tenían estas claves y serde
        // ya aplicó los defaults; aquí solo normalizamos valores fuera de rango.
        self.fx_return_mode = self.fx_return_mode.min(crate::session::FX_RETURN_DRIVE);
        self.fx_return_level = self.fx_return_level.clamp(0.0, 1.0);
        self.fx_return_time = self.fx_return_time.clamp(0.0, 1.0);
        self.fx_return_tone = self.fx_return_tone.clamp(0.0, 1.0);
        // ── Arranger v4: ids estables de pista; arrangement vacío por defecto. ──
        let mut next_track_id = self.next_track_id.max(1);
        for tr in &mut self.tracks {
            if tr.id == 0 {
                tr.id = next_track_id;
                next_track_id = next_track_id.saturating_add(1);
            } else {
                next_track_id = next_track_id.max(tr.id.saturating_add(1));
            }
            if tr.height < 0.0 {
                tr.height = 0.0;
            }
        }
        self.next_track_id = next_track_id;
        if self.arrangement.next_id == 0 {
            self.arrangement.next_id = 1;
        }
        self.arrangement.normalize();
        // Versiones de arrange: siembra "Arrange 1" en proyectos antiguos y
        // sincroniza el slot activo con el `arrangement` vivo (fuente de verdad).
        self.ensure_arrangement_slots();
        self.format_version = FORMAT_VERSION;
        self.sync_remote_controls();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn default_json_value() -> serde_json::Value {
        serde_json::from_str(&SessionState::default().to_json()).unwrap()
    }

    #[test]
    fn proyecto_sin_version_se_migra() {
        let mut v = default_json_value();
        v.as_object_mut().unwrap().remove("format_version");
        let s = SessionState::from_json(&v.to_string()).unwrap();
        assert_eq!(s.format_version, FORMAT_VERSION);
    }

    #[test]
    fn proyecto_de_version_futura_da_error() {
        let mut v = default_json_value();
        v["format_version"] = serde_json::json!(FORMAT_VERSION + 1);
        assert!(SessionState::from_json(&v.to_string()).is_err());
    }

    #[test]
    fn ida_y_vuelta_conserva_la_version() {
        let s = SessionState::from_json(&SessionState::default().to_json()).unwrap();
        assert_eq!(s.format_version, FORMAT_VERSION);
    }

    #[test]
    fn proyecto_antiguo_carga_parche_modulacion_vacio() {
        let mut v = default_json_value();
        if let Some(tracks) = v["tracks"].as_array_mut() {
            for tr in tracks {
                if let Some(obj) = tr.as_object_mut() {
                    obj.remove("modulation");
                }
            }
        }
        let s = SessionState::from_json(&v.to_string()).unwrap();
        assert!(s.tracks.iter().all(|tr| tr.modulation.sources.is_empty()));
        assert!(s.tracks.iter().all(|tr| tr.modulation.routings.is_empty()));
    }

    #[test]
    fn migra_clip_probability_a_notas() {
        let mut st = SessionState::default();
        st.tracks[0].clips[0] = Some(crate::Clip::default());
        if let Some(c) = st.tracks[0].clips[0].as_mut() {
            c.probability = 0.5;
            c.midi_notes.push(crate::MidiNote {
                tick_start: 0,
                tick_dur: 120,
                note: 60,
                vel: 100,
                channel: 0,
                occurrence: 0,
                probability: 0.8,
                muted: false,
                release_vel: 64,
                gain: 1.0,
                pan: 0.0,
                pitch_cents: 0.0,
                timbre: 0.0,
                pressure: 0.0,
            });
        }
        let j = st.to_json();
        let loaded = SessionState::from_json(&j).unwrap();
        let c = loaded.tracks[0].clips[0].as_ref().unwrap();
        assert_eq!(c.probability, 1.0);
        assert!((c.midi_notes[0].probability - 0.4).abs() < 0.0001);
    }

    #[test]
    fn proyectos_antiguos_obtienen_retorno_por_defecto() {
        let mut v = default_json_value();
        let obj = v.as_object_mut().unwrap();
        for key in [
            "fx_return_mode",
            "fx_return_level",
            "fx_return_time",
            "fx_return_tone",
        ] {
            obj.remove(key);
        }
        v["format_version"] = serde_json::json!(2);
        let s = SessionState::from_json(&v.to_string()).unwrap();
        assert_eq!(s.fx_return_mode, crate::session::FX_RETURN_REVERB);
        assert!(s.fx_return_level > 0.0);
        assert_eq!(s.format_version, FORMAT_VERSION);
    }

    #[test]
    fn migra_v3_a_v4_arranger_vacio_y_ids_estables() {
        let mut v = default_json_value();
        v["format_version"] = serde_json::json!(3);
        if let Some(obj) = v.as_object_mut() {
            obj.remove("arrangement");
            obj.remove("next_track_id");
        }
        if let Some(tracks) = v["tracks"].as_array_mut() {
            for tr in tracks {
                if let Some(o) = tr.as_object_mut() {
                    o.remove("id");
                    o.remove("height");
                    o.remove("folded");
                    o.remove("group_id");
                    o.remove("source_mode");
                    o.remove("automation");
                    o.remove("record");
                    o.remove("latency_offset_samples");
                    o.remove("output");
                }
            }
        }
        let s = SessionState::from_json(&v.to_string()).unwrap();
        assert_eq!(s.format_version, FORMAT_VERSION);
        assert!(s.arrangement.clips.is_empty());
        assert!(s.arrangement.sources.is_empty());
        assert!(s.tracks.iter().all(|t| t.id != 0));
        assert!(s.next_track_id > s.tracks.iter().map(|t| t.id).max().unwrap_or(0));
    }
}
