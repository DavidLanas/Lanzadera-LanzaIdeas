// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Lógica Bitwig launcher ↔ arranger y automatización de clip.
use lanzadera_core::arrangement::Curve;
use lanzadera_core::*;

fn arranger_everywhere() -> SessionState {
    let mut s = SessionState::default();
    s.set_clip(0, 0, Clip::default());
    for t in s.tracks.iter_mut() {
        t.source_mode = TrackSourceMode::Arranger;
    }
    s
}

#[test]
fn lanzar_clip_toma_el_control_solo_de_su_pista() {
    let mut s = arranger_everywhere();
    s.launch_clip(0, 0);
    assert_eq!(s.tracks[0].source_mode, TrackSourceMode::Launcher);
    assert_eq!(s.tracks[1].source_mode, TrackSourceMode::Arranger);
}

#[test]
fn lanzar_escena_toma_el_control_de_todas_las_pistas() {
    let mut s = arranger_everywhere();
    s.launch_scene(0);
    assert!(s
        .tracks
        .iter()
        .all(|t| t.source_mode == TrackSourceMode::Launcher));
}

#[test]
fn stop_clip_entrega_la_pista_al_launcher_pero_stop_all_no() {
    let mut s = arranger_everywhere();
    s.apply_control(ControlCmd::StopClip { track: 1 });
    assert_eq!(s.tracks[1].source_mode, TrackSourceMode::Launcher);
    assert_eq!(s.tracks[2].source_mode, TrackSourceMode::Arranger);
    let mut s = arranger_everywhere();
    s.apply_control(ControlCmd::StopAll);
    assert!(s
        .tracks
        .iter()
        .all(|t| t.source_mode == TrackSourceMode::Arranger));
}

#[test]
fn automatizacion_de_clip_ordena_reemplaza_y_es_retrocompatible() {
    let mut c = Clip::default();
    c.set_automation_point(AutomationTarget::Volume, 960, 0.9, Curve::Linear);
    c.set_automation_point(AutomationTarget::Volume, 0, 0.2, Curve::Linear);
    c.set_automation_point(AutomationTarget::Volume, 960, 0.5, Curve::Hold);
    c.set_automation_point(AutomationTarget::Pan, 0, 0.0, Curve::Linear);
    assert_eq!(c.automation.len(), 2);
    let pts = &c.automation[0].points;
    assert_eq!((pts[0].tick, pts[1].tick, pts[1].value), (0, 960, 0.5));
    // Un proyecto guardado antes de este campo sigue abriéndose.
    let mut v = serde_json::to_value(&c).unwrap();
    v.as_object_mut().unwrap().remove("automation");
    let old: Clip = serde_json::from_value(v).unwrap();
    assert!(old.automation.is_empty());
    // Y con el campo, round-trip.
    let back: Clip = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
    assert_eq!(back.automation.len(), 2);
}
