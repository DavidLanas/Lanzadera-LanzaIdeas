//! Humo del host LV2 contra los plugins instalados en el sistema.
//! Si no están (paquete `mda-lv2`), la prueba se omite.
#![cfg(feature = "lv2")]

use lanzadera_engine::{audio_io::MAX_BLOCK, lv2_host, plugin_events::PluginEvents};

const EPIANO: &str = "lv2:http://drobilla.net/plugins/mda/EPiano";
const OVERDRIVE: &str = "lv2:http://drobilla.net/plugins/mda/Overdrive";

fn peak(b: &[[f32; MAX_BLOCK]; 2], n: usize) -> f32 {
    b.iter().flat_map(|c| &c[..n]).fold(0.0, |m, v| m.max(v.abs()))
}

#[test]
fn instrumento_efecto_y_estado() {
    if !lv2_host::scan().iter().any(|(r, _)| r.0 == EPIANO) {
        eprintln!("mda-lv2 no instalado: se omite");
        return;
    }
    let mut out = Box::new([[0.0f32; MAX_BLOCK]; 2]);
    let mut piano = lv2_host::load(EPIANO, 48000, MAX_BLOCK as u32).unwrap();
    let mut q = PluginEvents::new();
    q.note_on(0, 60, 100, 0);
    assert!(piano.process(Some(&q), None, 512, &mut out));
    assert!(peak(&out, 512) > 0.001, "el instrumento no suena");

    let mut fx = lv2_host::load(OVERDRIVE, 48000, MAX_BLOCK as u32).unwrap();
    let dry = vec![0.5f32; 512];
    assert!(fx.process(None, Some((&dry, &dry)), 512, &mut out));
    assert!(peak(&out, 512) > 0.0, "el efecto no deja pasar audio");

    let id = fx.controls.params[0].id;
    fx.set_param_normalized(id, 1.0);
    let saved = fx.controls.save_state().unwrap();
    fx.set_param_normalized(id, 0.0);
    assert!(fx.controls.load_state(&saved));
    assert_eq!(fx.controls.ui_params()[0].2, 1.0);
}

#[test]
fn note_fx_transforma_las_notas() {
    const FIFTHS: &str = "lv2:http://lv2plug.in/plugins/eg-fifths";
    if !lv2_host::scan().iter().any(|(r, _)| r.0 == FIFTHS) {
        eprintln!("lv2-examples no instalado: se omite");
        return;
    }
    let mut fx = lv2_host::load(FIFTHS, 48000, MAX_BLOCK as u32).unwrap();
    let mut q = PluginEvents::new();
    q.note_on(3, 60, 100, 0);
    fx.process_midi(&mut q, 512);
    let notes: Vec<u8> = q.as_slice().iter().map(|e| e.a).collect();
    assert_eq!(notes, [60, 67]);
}
