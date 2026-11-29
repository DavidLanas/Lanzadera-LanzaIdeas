// SPDX-License-Identifier: AGPL-3.0-or-later
//! Validación focalizada Fase 1: clip muted/seed/migración y semántica note operators.

use lanzadera_core::*;

#[test]
fn clip_muted_no_lanza_en_ui_state() {
    let mut s = SessionState::default();
    s.set_clip(0, 0, Clip { muted: true, quantize: Quantize::Immediate, ..Default::default() });
    s.launch_clip(0, 0);
    let c = s.tracks[0].clips[0].as_ref().unwrap();
    assert_ne!(c.state, ClipState::Playing);
    assert_ne!(c.state, ClipState::Triggered);
}

#[test]
fn clip_muted_en_snapshot_y_audio_state() {
    let mut s = SessionState::default();
    s.set_clip(1, 2, Clip { muted: true, seed: 1234, ..Default::default() });
    let a = SessionAudio::from_state(&s);
    let m = a.clip_meta(1, 2);
    // Muted clip is present in snapshot metadata but marked non-launchable (exists=false) for engine.
    assert!(!m.exists);
    assert!(m.muted);
    assert_eq!(m.seed, 1234);
}

#[test]
fn migracion_clip_probability_a_notas_es_determinista() {
    let mut st = SessionState::default();
    st.tracks[0].clips[0] = Some(Clip {
        probability: 0.5,
        midi_notes: vec![MidiNote {
            tick_start: 0, tick_dur: 120, note: 60, vel: 100, channel: 0, occurrence: 0, probability: 0.8, muted: false,
            release_vel: 64, gain: 1.0, pan: 0.0, pitch_cents: 0.0, timbre: 0.0, pressure: 0.0,
        }],
        ..Default::default()
    });
    let j = st.to_json();
    let a = SessionState::from_json(&j).unwrap();
    let b = SessionState::from_json(&j).unwrap();
    let ca = a.tracks[0].clips[0].as_ref().unwrap();
    let cb = b.tracks[0].clips[0].as_ref().unwrap();
    assert_eq!(ca.probability, 1.0);
    assert_eq!(cb.probability, 1.0);
    assert!((ca.midi_notes[0].probability - 0.4).abs() < 0.0001);
    assert_eq!(ca.midi_notes[0].probability, cb.midi_notes[0].probability);
}
