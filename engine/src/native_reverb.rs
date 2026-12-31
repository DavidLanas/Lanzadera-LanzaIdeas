// SPDX-License-Identifier: AGPL-3.0-or-later
//! Reverb nativa (fase 1+2): predelay + difusión + FDN 8 líneas + damping.
//! RT-safe: sin alloc en process_block (buffers prealocados en new).
use lanzadera_core::ReverbAudio;

const N: usize = 8;
// retardos base (muestras @ 48k), coprimos-ish, escalados por Space
const BASE_DELAYS: [usize; N] = [1557, 1617, 1491, 1422, 1277, 1356, 1188, 1116];
const DIFF_DELAYS_L: [usize; 4] = [225, 556, 441, 341];
const DIFF_DELAYS_R: [usize; 4] = [269, 582, 467, 369];

#[derive(Clone)]
struct DelayLine { buf: Vec<f32>, pos: usize }
impl DelayLine {
    fn new(len: usize) -> Self { Self { buf: vec![0.0; len.max(2)], pos: 0 } }
    #[inline] fn read(&self, delay: usize) -> f32 {
        let len = self.buf.len();
        let d = delay.min(len-1);
        let idx = (self.pos + len - d) % len;
        self.buf[idx]
    }
    #[inline] fn read_frac(&self, delay_samps: f32) -> f32 {
        let len = self.buf.len();
        let d = delay_samps.clamp(1.0, (len-2) as f32);
        let i = d.floor() as usize;
        let frac = d - i as f32;
        let a = self.read(i);
        let b = self.read(i+1);
        a + (b-a)*frac
    }
    #[inline] fn write(&mut self, v: f32) { self.buf[self.pos]=v; self.pos+=1; if self.pos>=self.buf.len(){self.pos=0;} }
    fn clear(&mut self) { for v in &mut self.buf { *v=0.0; } self.pos=0; }
}

#[derive(Clone, Copy, Default)]
struct Bq { b0:f32,b1:f32,b2:f32,a1:f32,a2:f32,z1:f32,z2:f32 }
impl Bq {
    fn reset(&mut self){ self.z1=0.0; self.z2=0.0; }
    #[inline] fn process(&mut self, x:f32)->f32 { let y=self.b0*x + self.z1; self.z1=self.b1*x - self.a1*y + self.z2; self.z2=self.b2*x - self.a2*y; y }
    fn set(&mut self, sr:f32, shape:lanzadera_core::reverb::EqShape, freq:f32, gain_db:f32, q:f32) {
        let freq=freq.clamp(20.0, sr*0.45); let q=q.clamp(0.1,40.0); let w0=2.0*std::f32::consts::PI*freq/sr; let (sw,cw)=w0.sin_cos(); let a=10f32.powf(gain_db/40.0); let alpha=sw/(2.0*q);
        let (b0,b1,b2,a0,a1,a2)=match shape {
            lanzadera_core::reverb::EqShape::Bell => { let aa=alpha*a; let ia=alpha/a; (1.0+aa,-2.0*cw,1.0-aa,1.0+ia,-2.0*cw,1.0-ia) }
            lanzadera_core::reverb::EqShape::LowShelf => { let s=2.0*(a).sqrt()*alpha; ((a*((a+1.0)-(a-1.0)*cw+s)),2.0*a*((a-1.0)-(a+1.0)*cw),(a*((a+1.0)-(a-1.0)*cw-s)),((a+1.0)+(a-1.0)*cw+s),-2.0*((a-1.0)+(a+1.0)*cw),((a+1.0)+(a-1.0)*cw-s)) }
            lanzadera_core::reverb::EqShape::HighShelf => { let s=2.0*(a).sqrt()*alpha; ((a*((a+1.0)+(a-1.0)*cw+s)),-2.0*a*((a-1.0)+(a+1.0)*cw),(a*((a+1.0)+(a-1.0)*cw-s)),((a+1.0)-(a-1.0)*cw+s),2.0*((a-1.0)-(a+1.0)*cw),((a+1.0)-(a-1.0)*cw-s)) }
            lanzadera_core::reverb::EqShape::Notch => (1.0,-2.0*cw,1.0,1.0+alpha,-2.0*cw,1.0-alpha),
            lanzadera_core::reverb::EqShape::LowCut => { let b0=(1.0+cw)/2.0; let b1=-(1.0+cw); let b2=b0; (b0,b1,b2,1.0+alpha,-2.0*cw,1.0-alpha) }
            lanzadera_core::reverb::EqShape::HighCut => { let b0=(1.0-cw)/2.0; let b1=1.0-cw; let b2=b0; (b0,b1,b2,1.0+alpha,-2.0*cw,1.0-alpha) }
        };
        self.b0=b0/a0; self.b1=b1/a0; self.b2=b2/a0; self.a1=a1/a0; self.a2=a2/a0;
    }
}

pub struct NativeReverbProcessor {
    sr: f32,
    predelay_l: DelayLine,
    predelay_r: DelayLine,
    diff_l: [DelayLine;4],
    diff_r: [DelayLine;4],
    lines_l: [DelayLine;N],
    lines_r: [DelayLine;N],
    damp_l: [f32;N],
    damp_r: [f32;N],
    damp2_l: [f32;N],
    damp2_r: [f32;N],
    fb_l: [f32;N],
    fb_r: [f32;N],
    duck_env: f32,
    gate_env: f32,
    gate_gain: f32,
    gate_hold_left: usize,
    lfo_phase: f32,
    post_l: [Bq;6],
    post_r: [Bq;6],
}

impl NativeReverbProcessor {
    pub fn new(sr: u32) -> Self {
        let sr = sr.max(1) as f32;
        let max_pre = (sr * 0.6) as usize + 8;
        let max_line = (sr * 2.5) as usize + 8;
        Self {
            sr,
            predelay_l: DelayLine::new(max_pre),
            predelay_r: DelayLine::new(max_pre),
            diff_l: std::array::from_fn(|i| DelayLine::new(DIFF_DELAYS_L[i]+8)),
            diff_r: std::array::from_fn(|i| DelayLine::new(DIFF_DELAYS_R[i]+8)),
            lines_l: std::array::from_fn(|_| DelayLine::new(max_line)),
            lines_r: std::array::from_fn(|_| DelayLine::new(max_line)),
            damp_l: [0.0;N], damp_r: [0.0;N],
            damp2_l: [0.0;N], damp2_r: [0.0;N],
            fb_l: [0.0;N], fb_r: [0.0;N],
            duck_env: 0.0,
            gate_env: 0.0,
            gate_gain: 1.0,
            gate_hold_left: 0,
            lfo_phase: 0.0,
            post_l: [Bq::default();6],
            post_r: [Bq::default();6],
        }
    }
    pub fn reset(&mut self) {
        self.predelay_l.clear(); self.predelay_r.clear();
        for d in &mut self.diff_l { d.clear(); } for d in &mut self.diff_r { d.clear(); }
        for d in &mut self.lines_l { d.clear(); } for d in &mut self.lines_r { d.clear(); }
        self.damp_l=[0.0;N]; self.damp_r=[0.0;N]; self.damp2_l=[0.0;N]; self.damp2_r=[0.0;N]; self.duck_env=0.0;
        self.gate_env=0.0; self.gate_gain=1.0; self.gate_hold_left=0; self.lfo_phase=0.0;
        for b in &mut self.post_l { b.reset(); } for b in &mut self.post_r { b.reset(); }
    }

    #[inline]
    fn allpass(line: &mut DelayLine, delay: usize, fb: f32, x: f32) -> f32 {
        let dly = delay.min(line.buf.len()-2).max(1);
        let buf = line.read(dly);
        let y = -fb * x + buf;
        line.write(x + fb * y);
        y
    }

    #[inline]
    fn biquad_mag_db(shape: lanzadera_core::reverb::EqShape, freq:f32, gain_db:f32, q:f32, f:f32, sr:f32) -> f32 {
        let freq=freq.clamp(20.0, sr*0.45); let q=q.clamp(0.1,40.0); let w0=2.0*std::f32::consts::PI*freq/sr; let (sw,cw)=w0.sin_cos(); let a=10f32.powf(gain_db/40.0); let alpha=sw/(2.0*q);
        let (b0,b1,b2,a0,a1,a2)=match shape {
            lanzadera_core::reverb::EqShape::Bell => { let aa=alpha*a; let ia=alpha/a; (1.0+aa,-2.0*cw,1.0-aa,1.0+ia,-2.0*cw,1.0-ia) }
            lanzadera_core::reverb::EqShape::LowShelf => { let s=2.0*a.sqrt()*alpha; ((a*((a+1.0)-(a-1.0)*cw+s)),2.0*a*((a-1.0)-(a+1.0)*cw),(a*((a+1.0)-(a-1.0)*cw-s)),((a+1.0)+(a-1.0)*cw+s),-2.0*((a-1.0)+(a+1.0)*cw),((a+1.0)+(a-1.0)*cw-s)) }
            lanzadera_core::reverb::EqShape::HighShelf => { let s=2.0*a.sqrt()*alpha; ((a*((a+1.0)+(a-1.0)*cw+s)),-2.0*a*((a-1.0)+(a+1.0)*cw),(a*((a+1.0)+(a-1.0)*cw-s)),((a+1.0)-(a-1.0)*cw+s),2.0*((a-1.0)-(a+1.0)*cw),((a+1.0)-(a-1.0)*cw-s)) }
            lanzadera_core::reverb::EqShape::Notch => (1.0,-2.0*cw,1.0,1.0+alpha,-2.0*cw,1.0-alpha),
            lanzadera_core::reverb::EqShape::LowCut => { let b0=(1.0+cw)/2.0; (b0,-(1.0+cw),b0,1.0+alpha,-2.0*cw,1.0-alpha) }
            lanzadera_core::reverb::EqShape::HighCut => { let b0=(1.0-cw)/2.0; (b0,1.0-cw,b0,1.0+alpha,-2.0*cw,1.0-alpha) }
        };
        let w=2.0*std::f32::consts::PI*f/sr; let (sw2,cw2)=w.sin_cos(); let (s2w,c2w)=(2.0*sw2*cw2, cw2*cw2-sw2*sw2);
        let num = (b0*b0 + b1*b1 + b2*b2 + 2.0*(b0*b1 + b1*b2)*cw2 + 2.0*b0*b2*c2w).max(1e-20);
        let den = (a0*a0 + a1*a1 + a2*a2 + 2.0*(a0*a1 + a1*a2)*cw2 + 2.0*a0*a2*c2w).max(1e-20);
        10.0*(num/den).log10()
    }

    fn decay_mul_at(&self, p: &ReverbAudio, f: f32) -> f32 {
        let sr = self.sr;
        let mut mul = 1.0f32;
        for b in &p.decay_eq {
            if !b.enabled { continue; }
            // map rate% to dB-like curve for magnitude sampling, then back to multiplier
            let gain_like = ((b.rate_pct/100.0).max(0.01).log2() * 6.0).clamp(-24.0,24.0);
            let mag_db = Self::biquad_mag_db(b.shape, b.freq_hz, gain_like, b.q, f, sr);
            mul *= 2f32.powf(mag_db/6.0);
        }
        mul.clamp(0.25, 4.0)
    }

    pub fn process_block(&mut self, p: &ReverbAudio, l: &mut [f32], r: &mut [f32], frames: usize, bpm: f32) {
        if !p.on || p.mix_pct <= 0.01 { return; }
        let sr = self.sr;
        let mix = (p.mix_pct / 100.0).clamp(0.0,1.0);
        let wet_gain = 10f32.powf(p.output_gain_db / 20.0);
        let space = p.space_s.clamp(0.2,10.0);
        let decay_s = (space * p.decay_rate_pct / 100.0).clamp(0.2,40.0);
        let size_scale = (space / 1.8).clamp(0.35, 2.5);
        let bright = (p.brightness_pct/100.0).clamp(0.0,1.0);
        let damp_hf = (0.2 + (1.0-bright) * 0.75).clamp(0.05,0.98);
        let (diff_fb, style_damp_bias, style_mod) = match p.style {
            lanzadera_core::ReverbStyle::Modern => (0.62f32, 1.0f32, 1.0f32),
            lanzadera_core::ReverbStyle::Vintage => (0.55f32, 1.15f32, 0.8f32),
            lanzadera_core::ReverbStyle::Plate => (0.72f32, 0.9f32, 1.2f32),
        };
        let thickness = (p.thickness_pct/100.0).clamp(0.0,1.0);
        let duck = (p.ducking_pct/100.0).clamp(0.0,1.0);
        let width = (p.stereo_width_pct/100.0).clamp(0.0,1.2);
        let predelay_ms = if let Some(beats)=p.predelay_sync.beats() {
            let bpm = bpm.max(20.0); beats * (60_000.0 / bpm) * (p.predelay_offset_pct/100.0)
        } else { p.predelay_ms };
        let predelay_samps = (predelay_ms * 0.001 * sr).clamp(0.0, (self.predelay_l.buf.len()-2) as f32);

        // Decay EQ por zonas (muestreo de respuesta completa de bandas)
        let low_mul = self.decay_mul_at(p, 125.0);
        let mid_mul = self.decay_mul_at(p, 1000.0);
        let high_mul = self.decay_mul_at(p, 6000.0);
        for i in 0..N {
            let mut d = ((BASE_DELAYS[i] as f32) * size_scale) as usize;
            d = d.clamp(64, self.lines_l[i].buf.len()-2);
            let tmul = match i % 3 { 0 => low_mul, 1 => mid_mul, _ => high_mul };
            let ds = (decay_s * tmul).clamp(0.1, 60.0);
            self.fb_l[i] = if p.freeze { 1.0 } else { (10f32.powf(-3.0 * (d as f32 / sr) / ds)).clamp(0.1, 0.9995) };
            let mut dr = ((BASE_DELAYS[(i+3)%N] as f32) * (size_scale*1.03)) as usize;
            dr = dr.clamp(64, self.lines_r[i].buf.len()-2);
            let dsr = (decay_s * tmul).clamp(0.1, 60.0);
            self.fb_r[i] = if p.freeze { 1.0 } else { (10f32.powf(-3.0 * (dr as f32 / sr) / dsr)).clamp(0.1, 0.9995) };
        }
        let damp_lf = (0.02 + (1.0 - (low_mul / 2.0).clamp(0.0,1.0)) * 0.06).clamp(0.005, 0.2) * style_damp_bias;
        // Post EQ (wet)
        for i in 0..6 { let b=p.post_eq[i]; if b.enabled { self.post_l[i].set(sr,b.shape,b.freq_hz,b.gain_db,b.q); self.post_r[i].set(sr,b.shape,b.freq_hz,b.gain_db,b.q); } }

        let character = (p.character_pct/100.0).clamp(0.0,1.0);
        let distance = (p.distance_pct/100.0).clamp(0.0,1.0);
        let early_mix = (1.0 - distance).clamp(0.0,1.0);
        let late_mix = (0.4 + distance * 0.8).clamp(0.0,1.2);
        let mod_depth = (character * 8.0) * (sr/48000.0) * style_mod; // samples
        let lfo_inc = (0.25 * (0.7 + character * 0.8)) / sr.max(1.0);
        let gate_hold_samps = ((p.gate_hold_ms/1000.0) * sr) as usize;
        let gate_enabled = p.auto_gate;

        for i in 0..frames {
            let in_l = l[i];
            let in_r = r[i];
            let in_mono = (in_l + in_r) * 0.5;
            let in_level = in_mono.abs();

            // ducking
            let duck_coeff = if in_level > self.duck_env { 0.01 } else { 0.0008 };
            self.duck_env += duck_coeff * (in_level - self.duck_env);
            let duck_gain = (1.0 - duck * (self.duck_env * 4.0).clamp(0.0,1.0)).clamp(0.0,1.0);

            // auto gate (automatic threshold/attack/release; hold configurable)
            let gate_coeff = if in_level > self.gate_env { 0.02 } else { 0.0005 };
            self.gate_env += gate_coeff * (in_level - self.gate_env);
            let gate_open = self.gate_env > 0.0035; // auto threshold
            if gate_open { self.gate_hold_left = gate_hold_samps; self.gate_gain += (1.0 - self.gate_gain) * 0.01; }
            else if self.gate_hold_left > 0 { self.gate_hold_left -= 1; self.gate_gain += (1.0 - self.gate_gain) * 0.002; }
            else { self.gate_gain += (0.0 - self.gate_gain) * 0.0008; }
            let gate_gain = if gate_enabled { self.gate_gain.clamp(0.0,1.0) } else { 1.0 };

            let pd_l = if predelay_samps >= 1.0 { self.predelay_l.read_frac(predelay_samps) } else { in_l };
            let pd_r = if predelay_samps >= 1.0 { self.predelay_r.read_frac(predelay_samps) } else { in_r };
            self.predelay_l.write(in_l);
            self.predelay_r.write(in_r);
            let src_l = if p.freeze { 0.0 } else { pd_l * duck_gain };
            let src_r = if p.freeze { 0.0 } else { pd_r * duck_gain };

            // diffusion
            let mut x_l = src_l;
            let mut x_r = src_r;
            for k in 0..4 {
                x_l = Self::allpass(&mut self.diff_l[k], DIFF_DELAYS_L[k], diff_fb, x_l);
                x_r = Self::allpass(&mut self.diff_r[k], DIFF_DELAYS_R[k], diff_fb, x_r);
            }
            let early_l = x_l;
            let early_r = x_r;

            // modulation LFO
            self.lfo_phase += lfo_inc;
            if self.lfo_phase >= 1.0 { self.lfo_phase -= 1.0; }

            // read FDN lines
            let mut vl = [0.0f32;N];
            let mut vr = [0.0f32;N];
            for k in 0..N {
                let base = ((BASE_DELAYS[k] as f32) * size_scale).clamp(64.0, (self.lines_l[k].buf.len()-2) as f32);
                let base_r = ((BASE_DELAYS[(k+3)%N] as f32) * (size_scale*1.03)).clamp(64.0, (self.lines_r[k].buf.len()-2) as f32);
                let phase = self.lfo_phase + (k as f32 / N as f32);
                let modu = (phase * std::f32::consts::TAU).sin() * mod_depth;
                vl[k] = self.lines_l[k].read_frac(base + modu);
                vr[k] = self.lines_r[k].read_frac(base_r - modu * 0.7);
            }
            // Hadamard mix (8)
            let mut ml = hadamard8(vl);
            let mut mr = hadamard8(vr);

            let mut late_l = 0.0f32;
            let mut late_r = 0.0f32;
            for k in 0..N {
                // damping 2-bandas (HF + leve control LF)
                let hf_l = ml[k] * (1.0 - damp_hf) + self.damp_l[k] * damp_hf;
                let hf_r = mr[k] * (1.0 - damp_hf) + self.damp_r[k] * damp_hf;
                self.damp_l[k] = hf_l; self.damp_r[k] = hf_r;
                self.damp2_l[k] += damp_lf * (hf_l - self.damp2_l[k]);
                self.damp2_r[k] += damp_lf * (hf_r - self.damp2_r[k]);
                let low_l = self.damp2_l[k];
                let low_r = self.damp2_r[k];
                let mut fl = (hf_l + (low_l - hf_l) * 0.15) * self.fb_l[k] + x_l * (if k==0 {1.0} else {0.0});
                let mut fr = (hf_r + (low_r - hf_r) * 0.15) * self.fb_r[k] + x_r * (if k==0 {1.0} else {0.0});
                if thickness > 0.001 { fl = soft_sat(fl, thickness); fr = soft_sat(fr, thickness); }
                if !fl.is_finite() { fl = 0.0; }
                if !fr.is_finite() { fr = 0.0; }
                self.lines_l[k].write(fl);
                self.lines_r[k].write(fr);
                late_l += vl[k] * (if k % 2 == 0 { 0.125 } else { -0.125 });
                late_r += vr[k] * (if k % 2 == 0 { 0.125 } else { 0.125 });
            }

            let mut out_wl = early_l * early_mix * 0.35 + late_l * late_mix;
            let mut out_wr = early_r * early_mix * 0.35 + late_r * late_mix;

            // width M/S
            let mid = (out_wl + out_wr) * 0.5;
            let side = (out_wl - out_wr) * 0.5 * width;
            out_wl = mid + side;
            out_wr = mid - side;
            // Post EQ
            for k in 0..6 { let b=p.post_eq[k]; if b.enabled { out_wl = self.post_l[k].process(out_wl); out_wr = self.post_r[k].process(out_wr); } }
            out_wl *= wet_gain * gate_gain;
            out_wr *= wet_gain * gate_gain;

            l[i] = in_l * (1.0 - mix) + out_wl * mix;
            r[i] = in_r * (1.0 - mix) + out_wr * mix;
        }
    }
}

#[inline]
fn soft_sat(x: f32, amt: f32) -> f32 {
    let drive = 1.0 + amt * 2.0;
    (x * drive).tanh() / drive.sqrt()
}

#[inline]
fn hadamard8(v: [f32;8]) -> [f32;8] {
    // in-place style butterfly
    let mut a = v;
    let mut step = 1;
    while step < 8 {
        let mut i = 0;
        while i < 8 {
            for j in 0..step {
                let x = a[i+j];
                let y = a[i+j+step];
                a[i+j] = x + y;
                a[i+j+step] = x - y;
            }
            i += step*2;
        }
        step *= 2;
    }
    let s = 0.35355338f32; // 1/sqrt(8)
    for x in &mut a { *x *= s; }
    a
}
