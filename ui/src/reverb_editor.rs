// SPDX-License-Identifier: AGPL-3.0-or-later
use egui::{self, pos2, vec2, Align2, Color32, FontId, Pos2, Rect, RichText, Rounding, Sense, Stroke, Vec2};
use lanzadera_core::reverb::{EqBand, EqShape};
use lanzadera_core::{PredelaySync, ReverbStyle};
use lanzadera_engine::shared::SessionShared;

const BG: Color32 = Color32::from_rgb(20, 18, 16);
const PLATE: Color32 = Color32::from_rgb(38, 35, 32);
const PLATE_EDGE: Color32 = Color32::from_rgb(78, 70, 60);
const CREAM: Color32 = Color32::from_rgb(228, 216, 188);
const DIM: Color32 = Color32::from_rgb(132, 123, 106);
const AMBER: Color32 = Color32::from_rgb(242, 160, 38);
const BLUE: Color32 = Color32::from_rgb(110, 180, 255);
const YELLOW: Color32 = Color32::from_rgb(255, 210, 90);

fn knob(ui: &mut egui::Ui, label: &str, value: &mut f32, min: f32, max: f32, default: f32, fmt: impl Fn(f32)->String) -> bool {
    let size = Vec2::new(64.0, 76.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let p = ui.painter_at(rect);
    let center = Pos2::new(rect.center().x, rect.min.y + 26.0);
    let r = 19.0;
    p.circle_filled(center, r, Color32::from_rgb(52, 48, 43));
    p.circle_stroke(center, r, Stroke::new(1.0, PLATE_EDGE));
    let t = ((*value - min) / (max - min).max(0.0001)).clamp(0.0, 1.0);
    let ang = (-135.0f32 + 270.0 * t).to_radians();
    let tip = center + Vec2::new(ang.sin() * (r-5.0), -ang.cos() * (r-5.0));
    p.line_segment([center, tip], Stroke::new(2.0, AMBER));
    p.text(Pos2::new(rect.center().x, rect.max.y - 18.0), egui::Align2::CENTER_CENTER, label, FontId::proportional(10.0), CREAM);
    p.text(Pos2::new(rect.center().x, rect.max.y - 6.0), egui::Align2::CENTER_CENTER, fmt(*value), FontId::monospace(9.0), DIM);
    let mut changed = false;
    if resp.dragged() { *value = (*value - resp.drag_delta().y * (max-min) * 0.005).clamp(min,max); changed=true; }
    if resp.double_clicked() { *value = default; changed=true; }
    if resp.hovered() { let scroll = ui.input(|i| i.raw_scroll_delta.y); if scroll.abs()>0.0 { *value = (*value + scroll.signum()*(max-min)*0.02).clamp(min,max); changed=true; } }
    changed
}

fn x_of(f: f32, r: Rect) -> f32 { r.left() + r.width() * ((f / 20.0).ln() / (20000.0f32 / 20.0).ln()) }
fn y_db(db: f32, r: Rect, db_range: f32) -> f32 { r.center().y - (db / db_range) * (r.height() * 0.5 - 6.0) }

fn biquad_mag_db(shape: EqShape, freq: f32, gain_db: f32, q: f32, f: f32, sr: f32) -> f32 {
    let freq=freq.clamp(20.0, sr*0.45); let q=q.clamp(0.1,40.0); let w0=2.0*std::f32::consts::PI*freq/sr; let (sw,cw)=w0.sin_cos(); let a=10f32.powf(gain_db/40.0); let alpha=sw/(2.0*q);
    let (b0,b1,b2,a0,a1,a2)=match shape {
        EqShape::Bell => { let aa=alpha*a; let ia=alpha/a; (1.0+aa,-2.0*cw,1.0-aa,1.0+ia,-2.0*cw,1.0-ia) }
        EqShape::LowShelf => { let s=2.0*a.sqrt()*alpha; ((a*((a+1.0)-(a-1.0)*cw+s)),2.0*a*((a-1.0)-(a+1.0)*cw),(a*((a+1.0)-(a-1.0)*cw-s)),((a+1.0)+(a-1.0)*cw+s),-2.0*((a-1.0)+(a+1.0)*cw),((a+1.0)+(a-1.0)*cw-s)) }
        EqShape::HighShelf => { let s=2.0*a.sqrt()*alpha; ((a*((a+1.0)+(a-1.0)*cw+s)),-2.0*a*((a-1.0)+(a+1.0)*cw),(a*((a+1.0)+(a-1.0)*cw-s)),((a+1.0)-(a-1.0)*cw+s),2.0*((a-1.0)-(a+1.0)*cw),((a+1.0)-(a-1.0)*cw-s)) }
        EqShape::Notch => (1.0,-2.0*cw,1.0,1.0+alpha,-2.0*cw,1.0-alpha),
        EqShape::LowCut => { let b0=(1.0+cw)/2.0; (b0,-(1.0+cw),b0,1.0+alpha,-2.0*cw,1.0-alpha) }
        EqShape::HighCut => { let b0=(1.0-cw)/2.0; (b0,1.0-cw,b0,1.0+alpha,-2.0*cw,1.0-alpha) }
    };
    let w=2.0*std::f32::consts::PI*f/sr; let (sw2,cw2)=w.sin_cos(); let (s2w,c2w)=(2.0*sw2*cw2, cw2*cw2-sw2*sw2);
    let num = (b0*b0 + b1*b1 + b2*b2 + 2.0*(b0*b1 + b1*b2)*cw2 + 2.0*b0*b2*c2w).max(1e-20);
    let den = (a0*a0 + a1*a1 + a2*a2 + 2.0*(a0*a1 + a1*a2)*cw2 + 2.0*a0*a2*c2w).max(1e-20);
    10.0*(num/den).log10()
}

fn rate_to_db(rate_pct: f32) -> f32 { 20.0 * (rate_pct/100.0).max(0.01).log10() }
fn db_to_rate(db: f32) -> f32 { (100.0 * 10f32.powf(db/20.0)).clamp(25.0, 400.0) }

fn draw_display(ui: &mut egui::Ui, shared: &SessionShared, s: &mut lanzadera_core::NativeReverbState, track: usize) -> bool {
    let mut changed = false;
    let w = ui.available_width().max(260.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 190.0), Sense::click_and_drag());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, Rounding::same(4.0), Color32::from_rgb(14, 16, 20));
    p.rect_stroke(rect, Rounding::same(4.0), Stroke::new(1.0, PLATE_EDGE));

    // Spectrum (mismo estilo que EQ nativo)
    crate::eq_view::paint_live_spectrum(ui, rect, &shared.rt, ui.id().with(("rv_spectrum", track)));

    // Grid
    for f in [50.0,100.0,200.0,500.0,1000.0,2000.0,5000.0,10000.0] {
        let x=x_of(f,rect);
        p.line_segment([pos2(x,rect.top()),pos2(x,rect.bottom())], Stroke::new(1.0, Color32::from_rgba_unmultiplied(255,255,255,18)));
    }
    for db in [-18.0,-12.0,-6.0,0.0,6.0,12.0,18.0] {
        let y=y_db(db,rect,24.0);
        p.line_segment([pos2(rect.left(),y),pos2(rect.right(),y)], Stroke::new(if (db as i32)==0 {1.0} else {0.5}, Color32::from_rgba_unmultiplied(255,255,255, if db==0.0{45}else{18})));
    }
    for f in [100.0,1000.0,10000.0] {
        let x=x_of(f,rect);
        p.text(pos2(x, rect.bottom()-2.0), Align2::CENTER_BOTTOM, if f>=1000.0{format!("{}k",f as i32/1000)} else {format!("{}",f as i32)}, FontId::proportional(9.0), DIM);
    }

    let sr = 48000.0f32;
    let mut decay_pts = Vec::with_capacity(160);
    let mut post_pts = Vec::with_capacity(160);
    for i in 0..160 {
        let f = 20.0f32 * (1000.0f32).powf(i as f32 / 159.0);
        let mut rate = s.decay_rate_pct;
        for b in &s.decay_eq {
            if !b.enabled { continue; }
            let mag = biquad_mag_db(b.shape, b.freq_hz, ((b.rate_pct/100.0).log2()*6.0).clamp(-24.0,24.0), b.q, f, sr);
            rate *= 2f32.powf(mag/6.0);
        }
        let db = 20.0 * (rate/100.0).max(0.01).log10();
        decay_pts.push(pos2(x_of(f,rect), y_db(db.clamp(-24.0,24.0), rect, 24.0)));
        let mut g = 0.0f32;
        for b in &s.post_eq { if b.enabled { g += biquad_mag_db(b.shape,b.freq_hz,b.gain_db,b.q,f,sr); } }
        post_pts.push(pos2(x_of(f,rect), y_db(g.clamp(-24.0,24.0), rect, 24.0)));
    }
    p.add(egui::Shape::line(decay_pts, Stroke::new(1.8, BLUE)));
    p.add(egui::Shape::line(post_pts, Stroke::new(1.8, YELLOW)));

    // Handles interactivos (Post EQ = amarillo, Decay EQ = azul)
    let mut nearest: Option<(f32, bool, usize)> = None; // dist2, is_post, idx
    let pointer = resp.hover_pos().or(resp.interact_pointer_pos());
    let mut handles: Vec<(Pos2, Color32, bool, usize, String)> = Vec::new();
    for (i,b) in s.post_eq.iter().enumerate() {
        if !b.enabled { continue; }
        let y = y_db(b.gain_db.clamp(-24.0,24.0), rect, 24.0);
        let pt = pos2(x_of(b.freq_hz, rect), y);
        handles.push((pt, YELLOW, true, i, format!("Post {}\n{:.0} Hz  {:+.1} dB  Q {:.2}", i+1, b.freq_hz, b.gain_db, b.q)));
        if let Some(pos)=pointer { let d=pt.distance_sq(pos); if nearest.map(|n| d<n.0).unwrap_or(true) { nearest=Some((d,true,i)); } }
    }
    for (i,b) in s.decay_eq.iter().enumerate() {
        if !b.enabled { continue; }
        let y = y_db(rate_to_db(b.rate_pct).clamp(-24.0,24.0), rect, 24.0);
        let pt = pos2(x_of(b.freq_hz, rect), y);
        handles.push((pt, BLUE, false, i, format!("Decay {}\n{:.0} Hz  {:.0}%  Q {:.2}", i+1, b.freq_hz, b.rate_pct, b.q)));
        if let Some(pos)=pointer { let d=pt.distance_sq(pos); if nearest.map(|n| d<n.0).unwrap_or(true) { nearest=Some((d,false,i)); } }
    }

    let active = nearest.filter(|(d,_,_)| *d < 18.0*18.0).map(|(_,is_post,idx)|(is_post,idx));
    if let Some((is_post, idx)) = active {
        if resp.dragged() {
            let delta = resp.drag_delta();
            if is_post {
                let b = &mut s.post_eq[idx];
                let fx = ((b.freq_hz/20.0).ln()/(1000.0f32.ln())) + (delta.x / rect.width());
                b.freq_hz = (20.0 * (1000.0f32.powf(fx.clamp(0.0,1.0)))).clamp(20.0,20000.0);
                b.gain_db = (b.gain_db - delta.y / rect.height() * 48.0).clamp(-30.0,30.0);
            } else {
                let b = &mut s.decay_eq[idx];
                let fx = ((b.freq_hz/20.0).ln()/(1000.0f32.ln())) + (delta.x / rect.width());
                b.freq_hz = (20.0 * (1000.0f32.powf(fx.clamp(0.0,1.0)))).clamp(20.0,20000.0);
                let db = (rate_to_db(b.rate_pct) - delta.y / rect.height() * 48.0).clamp(-24.0,24.0);
                b.rate_pct = db_to_rate(db);
            }
            changed = true;
        }
        if resp.double_clicked() {
            if is_post { let b=&mut s.post_eq[idx]; b.gain_db=0.0; b.q=1.0; }
            else { let b=&mut s.decay_eq[idx]; b.rate_pct=100.0; b.q=1.0; }
            changed = true;
        }
        if resp.secondary_clicked() {
            if is_post { s.post_eq[idx].enabled = !s.post_eq[idx].enabled; }
            else { s.decay_eq[idx].enabled = !s.decay_eq[idx].enabled; }
            changed = true;
        }
        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll.abs() > 0.0 {
            let q = if is_post { &mut s.post_eq[idx].q } else { &mut s.decay_eq[idx].q };
            *q = (*q * (1.0 + scroll * 0.02)).clamp(0.1, 10.0);
            changed = true;
        }
        if let Some(pos)=pointer {
            let txt = if is_post { format!("Post {} · {:.0} Hz · {:+.1} dB · Q {:.2}", idx+1, s.post_eq[idx].freq_hz, s.post_eq[idx].gain_db, s.post_eq[idx].q) }
                      else { format!("Decay {} · {:.0} Hz · {:.0}% · Q {:.2}", idx+1, s.decay_eq[idx].freq_hz, s.decay_eq[idx].rate_pct, s.decay_eq[idx].q) };
            p.text(pos + vec2(10.0,-10.0), Align2::LEFT_BOTTOM, txt, FontId::proportional(10.0), CREAM);
        }
    }

    for (pt,col,_is_post,_idx,tip) in &handles {
        p.circle_filled(*pt, 4.5, *col);
        p.circle_stroke(*pt, 4.5, Stroke::new(1.0, Color32::from_black_alpha(180)));
        let _ = tip;
    }
    if let Some((is_post,idx)) = active {
        let (pt,col) = if is_post { (pos2(x_of(s.post_eq[idx].freq_hz,rect), y_db(s.post_eq[idx].gain_db.clamp(-24.0,24.0),rect,24.0)), YELLOW) } else { (pos2(x_of(s.decay_eq[idx].freq_hz,rect), y_db(rate_to_db(s.decay_eq[idx].rate_pct).clamp(-24.0,24.0),rect,24.0)), BLUE) };
        p.circle_stroke(pt, 7.0, Stroke::new(1.5, col));
    }

    p.text(pos2(rect.left()+8.0, rect.top()+6.0), Align2::LEFT_TOP, "Decay Rate EQ (arrastrar, rueda=Q, doble click=reset, click der=on/off)", FontId::proportional(10.0), BLUE);
    p.text(pos2(rect.left()+8.0, rect.top()+20.0), Align2::LEFT_TOP, "Post EQ", FontId::proportional(10.0), YELLOW);
    p.text(pos2(rect.right()-8.0, rect.top()+6.0), Align2::RIGHT_TOP, "Espectro en vivo (estilo EQ nativo)", FontId::proportional(10.0), Color32::from_rgba_unmultiplied(160,215,250,180));
    changed
}

fn band_editor(ui: &mut egui::Ui, label: &str, track: usize, bands: &mut [EqBand;6], is_decay: bool, changed: &mut bool) {
    egui::Frame::none().fill(PLATE).stroke(Stroke::new(1.0, PLATE_EDGE)).inner_margin(8.0).rounding(8.0).show(ui, |ui| {
        ui.label(RichText::new(label).color(DIM).size(10.0).strong());
        egui::Grid::new((label, track)).striped(true).show(ui, |ui| {
            ui.label(RichText::new("On").color(DIM)); ui.label(RichText::new("Forma").color(DIM)); ui.label(RichText::new("Freq").color(DIM)); ui.label(RichText::new(if is_decay {"Rate %"} else {"Gain dB"}).color(DIM)); ui.label(RichText::new("Q").color(DIM)); ui.end_row();
            for i in 0..6 { let b=&mut bands[i]; let mut en=b.enabled; if ui.checkbox(&mut en, "").changed(){ b.enabled=en; *changed=true; }
                egui::ComboBox::from_id_source((label,track,i,"shape")).selected_text(format!("{:?}",b.shape)).show_ui(ui, |ui| {
                    let shapes: &[EqShape] = if is_decay { &[EqShape::LowShelf,EqShape::Bell,EqShape::HighShelf,EqShape::Notch] } else { &[EqShape::LowCut,EqShape::LowShelf,EqShape::Bell,EqShape::HighShelf,EqShape::HighCut,EqShape::Notch] };
                    for sh in shapes { if ui.selectable_label(b.shape==*sh, format!("{:?}",sh)).clicked(){ b.shape=*sh; *changed=true; } }
                });
                *changed |= ui.add(egui::DragValue::new(&mut b.freq_hz).clamp_range(20.0..=20000.0).speed(10.0).suffix(" Hz")).changed();
                if is_decay { *changed |= ui.add(egui::DragValue::new(&mut b.rate_pct).clamp_range(25.0..=400.0).speed(1.0).suffix("%")).changed(); }
                else { *changed |= ui.add(egui::DragValue::new(&mut b.gain_db).clamp_range(-30.0..=30.0).speed(0.1).suffix(" dB")).changed(); }
                *changed |= ui.add(egui::DragValue::new(&mut b.q).clamp_range(0.1..=10.0).speed(0.05)).changed();
                ui.end_row();
            }
        });
    });
}

pub fn show(ctx: &egui::Context, shared: &SessionShared, track: usize) {
    let key = egui::Id::new(("fxwin_reverb", track));
    let mut open = ctx.data(|d| d.get_temp::<bool>(key).unwrap_or(false));
    if !open { return; }
    egui::Window::new(format!("Reverb nativa · P{}", track+1))
        .id(egui::Id::new(("native_reverb_window", track)))
        .open(&mut open)
        .default_size([980.0, 700.0])
        .show(ctx, |ui| {
            let st = match shared.state.lock() { Ok(g)=>g.clone(), Err(_)=>return };
            let Some(tr) = st.tracks.get(track).cloned() else { return; };
            let mut s = tr.reverb.clone();
            let mut changed = false;
            egui::Frame::none().fill(BG).inner_margin(10.0).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("REVERB").color(CREAM).size(24.0).strong());
                    ui.label(RichText::new("NATIVE SPACE").color(AMBER).size(12.0));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let mut on = s.on; if ui.checkbox(&mut on, RichText::new("ON").color(CREAM)).changed() { s.on = on; changed = true; }
                        let mut fr = s.freeze; if ui.checkbox(&mut fr, RichText::new("Freeze").color(CREAM)).changed() { s.freeze = fr; changed = true; }
                    });
                });
                ui.separator();
                changed |= draw_display(ui, shared, &mut s, track);
                ui.add_space(6.0);
                egui::Frame::none().fill(PLATE).stroke(Stroke::new(1.0, PLATE_EDGE)).inner_margin(8.0).rounding(8.0).show(ui, |ui| {
                    ui.label(RichText::new("MAIN").color(DIM).size(10.0).strong());
                    ui.horizontal_wrapped(|ui| {
                        changed |= knob(ui, "SPACE", &mut s.space_s, 0.2, 10.0, 1.8, |v| format!("{v:.2}s"));
                        changed |= knob(ui, "DECAY %", &mut s.decay_rate_pct, 25.0, 400.0, 100.0, |v| format!("{v:.0}%"));
                        changed |= knob(ui, "PRE ms", &mut s.predelay_ms, 0.0, 500.0, 10.0, |v| format!("{v:.0} ms"));
                        changed |= knob(ui, "MIX", &mut s.mix_pct, 0.0, 100.0, 30.0, |v| format!("{v:.0}%"));
                        changed |= knob(ui, "BRIGHT", &mut s.brightness_pct, 0.0, 100.0, 50.0, |v| format!("{v:.0}%"));
                        changed |= knob(ui, "WIDTH", &mut s.stereo_width_pct, 0.0, 120.0, 100.0, |v| format!("{v:.0}%"));
                        changed |= knob(ui, "DIST", &mut s.distance_pct, 0.0, 100.0, 40.0, |v| format!("{v:.0}%"));
                        changed |= knob(ui, "CHAR", &mut s.character_pct, 0.0, 100.0, 25.0, |v| format!("{v:.0}%"));
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Style").color(DIM));
                        for (name,val) in [("Modern",ReverbStyle::Modern),("Vintage",ReverbStyle::Vintage),("Plate",ReverbStyle::Plate)] {
                            if ui.selectable_label(s.style==val, name).clicked() { s.style=val; changed=true; }
                        }
                        ui.separator();
                        ui.label(RichText::new("Predelay sync").color(DIM));
                        for (name,val) in [("Off",PredelaySync::Off),("1/4",PredelaySync::Q1_4),("1/8",PredelaySync::Q1_8),("1/16",PredelaySync::Q1_16),("1/32",PredelaySync::Q1_32)] {
                            if ui.selectable_label(s.predelay_sync==val, name).clicked() { s.predelay_sync=val; changed=true; }
                        }
                        changed |= knob(ui, "PRE OFF%", &mut s.predelay_offset_pct, 50.0, 200.0, 100.0, |v| format!("{v:.0}%"));
                    });
                });
                ui.add_space(6.0);
                band_editor(ui, "DECAY RATE EQ (6 bandas) · afecta duración por frecuencia", track, &mut s.decay_eq, true, &mut changed);
                ui.add_space(6.0);
                band_editor(ui, "POST EQ (6 bandas) · ecualiza solo la señal wet", track, &mut s.post_eq, false, &mut changed);
                ui.add_space(6.0);
                egui::Frame::none().fill(PLATE).stroke(Stroke::new(1.0, PLATE_EDGE)).inner_margin(8.0).rounding(8.0).show(ui, |ui| {
                    ui.label(RichText::new("DYNAMICS / OUTPUT").color(DIM).size(10.0).strong());
                    ui.horizontal_wrapped(|ui| {
                        changed |= knob(ui, "DUCK", &mut s.ducking_pct, 0.0, 100.0, 0.0, |v| format!("{v:.0}%"));
                        changed |= knob(ui, "THICK", &mut s.thickness_pct, 0.0, 100.0, 50.0, |v| format!("{v:.0}%"));
                        changed |= knob(ui, "GATE HOLD", &mut s.gate_hold_ms, 10.0, 2000.0, 250.0, |v| format!("{v:.0} ms"));
                        changed |= knob(ui, "OUT dB", &mut s.output_gain_db, -24.0, 12.0, 0.0, |v| format!("{v:+.1} dB"));
                        let mut gate = s.auto_gate; if ui.checkbox(&mut gate, RichText::new("Auto Gate").color(CREAM)).changed() { s.auto_gate=gate; changed=true; }
                    });
                    let pred_ms = if let Some(beats)=s.predelay_sync.beats() { beats * (60_000.0 / 120.0) * (s.predelay_offset_pct/100.0) } else { s.predelay_ms };
                    let pred_note = if s.predelay_sync == lanzadera_core::PredelaySync::Off { format!("Predelay: {:.0} ms", s.predelay_ms) } else { format!("Predelay sync: {:.1} ms @120BPM ref (real sigue tempo host)", pred_ms) };
                    ui.label(RichText::new(format!("Decay efectivo: {:.2} s (Space {:.2}s × {:.0}%)  ·  {}", s.effective_decay_s(), s.space_s, s.decay_rate_pct, pred_note)).color(Color32::from_rgb(170,210,140)).size(10.0));
                });
                if changed {
                    s.sanitize();
                    let s2 = s.clone();
                    shared.edit(|st2| { if let Some(tr2) = st2.tracks.get_mut(track) { tr2.reverb = s2.clone(); tr2.reverb_on=s2.on; tr2.reverb_mix=(s2.mix_pct/100.0).clamp(0.0,1.0); tr2.reverb_size=((s2.space_s-0.2)/9.8).clamp(0.0,1.0); tr2.reverb_damp=(1.0 - s2.brightness_pct/100.0).clamp(0.0,1.0); } });
                }
            });
        });
    ctx.data_mut(|d| d.insert_temp(key, open));
}
