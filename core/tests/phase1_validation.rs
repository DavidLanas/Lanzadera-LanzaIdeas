// SPDX-License-Identifier: AGPL-3.0-or-later
//! Validación focalizada Fase 1: clip muted/seed/migración y semántica note operators.

use lanzadera_core::*;

#[test]
fn clip_muted_no_lanza_en_ui_state() {
    let mut s = SessionState::default();
    s.set_clip(
        0,
        0,
        Clip {
            muted: true,
            quantize: Quantize::Immediate,
            ..Default::default()
        },
    );
    s.launch_clip(0, 0);
    let c = s.tracks[0].clips[0].as_ref().unwrap();
    assert_ne!(c.state, ClipState::Playing);
    assert_ne!(c.state, ClipState::Triggered);
}

#[test]
fn clip_muted_en_snapshot_y_audio_state() {
    let mut s = SessionState::default();
    s.set_clip(
        1,
        2,
        Clip {
            muted: true,
            seed: 1234,
            ..Default::default()
        },
    );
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

#[test]
fn midi_note_expresiones_serde_roundtrip_y_defaults() {
    let n = MidiNote {
        tick_start: 10,
        tick_dur: 240,
        note: 61,
        vel: 90,
        channel: 1,
        occurrence: 0,
        probability: 1.0,
        muted: false,
        release_vel: 96,
        gain: 0.8,
        pan: -0.25,
        pitch_cents: 33.0,
        timbre: 0.4,
        pressure: 0.7,
    };
    let j = serde_json::to_string(&n).unwrap();
    let back: MidiNote = serde_json::from_str(&j).unwrap();
    assert_eq!(back.release_vel, 96);
    assert!((back.gain - 0.8).abs() < 0.0001);
    assert!((back.pan + 0.25).abs() < 0.0001);
    assert!((back.pitch_cents - 33.0).abs() < 0.0001);
    assert!((back.timbre - 0.4).abs() < 0.0001);
    assert!((back.pressure - 0.7).abs() < 0.0001);

    // Compat: notas antiguas sin campos nuevos cargan defaults neutrales.
    let old = r#"{"tick_start":0,"tick_dur":120,"note":60,"vel":100,"channel":0}"#;
    let old_n: MidiNote = serde_json::from_str(old).unwrap();
    assert_eq!(old_n.release_vel, 64);
    assert!((old_n.gain - 1.0).abs() < 0.0001);
    assert_eq!(old_n.pan, 0.0);
    assert_eq!(old_n.pitch_cents, 0.0);
    assert_eq!(old_n.timbre, 0.0);
    assert_eq!(old_n.pressure, 0.0);
}

#[test]
fn retorno_compartido_viaja_al_snapshot_y_sobrevive_al_json() {
    let mut s = SessionState::default();
    s.fx_return_mode = FX_RETURN_DELAY;
    s.fx_return_level = 0.42;
    s.fx_return_time = 0.7;
    s.fx_return_tone = 0.3;
    s.tracks[0].sends[0] = 0.6;

    let a = SessionAudio::from_state(&s);
    assert_eq!(a.fx_return_mode, FX_RETURN_DELAY);
    assert!((a.fx_return_level - 0.42).abs() < 1e-5);
    assert!((a.fx_return_time - 0.7).abs() < 1e-5);
    assert!((a.fx_return_tone - 0.3).abs() < 1e-5);
    assert!((a.tracks[0].sends[0] - 0.6).abs() < 1e-5);

    let back = SessionState::from_json(&s.to_json()).unwrap();
    assert_eq!(back.fx_return_mode, FX_RETURN_DELAY);
    assert!((back.fx_return_level - 0.42).abs() < 1e-5);
}

#[test]
fn fuente_midi_viaja_al_snapshot_y_sobrevive_al_json() {
    let mut s = SessionState::default();
    s.apply_mod_cmd(ModCmd::AddSource {
        track: 0,
        kind: ModSourceKind::Midi,
    });
    let id = s.tracks[0].modulation.sources[0].id;
    let mut p = ModSourceParams::default();
    p.midi_cc = 74;
    p.midi_channel = 3;
    p.bipolar = false;
    p.depth = 0.8;
    s.apply_mod_cmd(ModCmd::SetSourceParams {
        track: 0,
        id,
        params: p,
    });

    let a = SessionAudio::from_state(&s);
    let rt = &a.mod_snapshot.patches[0].sources[0];
    assert_eq!(rt.kind, lanzadera_core::modulation::MOD_SOURCE_MIDI);
    assert_eq!(rt.midi_cc, 74);
    assert_eq!(rt.midi_channel, 3);
    assert!(!rt.bipolar);
    assert!((rt.depth - 0.8).abs() < 1e-5);

    let back = SessionState::from_json(&s.to_json()).unwrap();
    let src = &back.tracks[0].modulation.sources[0];
    assert_eq!(src.kind, ModSourceKind::Midi);
    assert_eq!(src.params.midi_cc, 74);
    assert_eq!(src.params.midi_channel, 3);
    assert!(!src.params.bipolar);
}
