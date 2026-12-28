use super::{
    smoothed::SmoothedValue,
    delay_line::DelayLine,
    biquad::{Biquad, BiquadCoeffs},
    lfo::{Lfo, LfoWave},
    envelope::EnvelopeFollower,
    reverb::Reverb,
    character::NoiseGen,
};
use super::params::*;
use std::f32::consts::{PI, TAU};

const MAX_DELAY_SEC: f32 = 2.5;
const MAX_MOD_SEC:   f32 = 0.02; // 20 ms de profundidad máxima de modulación

#[inline]
fn db_to_lin(db: f32) -> f32 { 10f32.powf(db / 20.0) }

#[inline]
fn soft_clip(x: f32) -> f32 { x.tanh() }

/// Mapea resonancia normalizada [0,1] a Q logarítmico [0.5, 10].
#[inline]
fn map_res(res: f32) -> f32 {
    0.5 * (20.0f32).powf(res.clamp(0.0, 1.0))
}

pub struct Processor {
    sample_rate: f32,

    // Líneas de delay
    delay_l: DelayLine,
    delay_r: DelayLine,

    // Filtros en el lazo de feedback (HP + LP por canal)
    hp_l: Biquad, hp_r: Biquad,
    lp_l: Biquad, lp_r: Biquad,

    // Valores suavizados
    time_l:  SmoothedValue,
    time_r:  SmoothedValue,
    fb_sm:   SmoothedValue,
    ig_sm:   SmoothedValue,
    og_sm:   SmoothedValue,
    dw_sm:   SmoothedValue,
    width_sm: SmoothedValue,
    rev_sm:  SmoothedValue,
    noise_sm: SmoothedValue,

    // Modulación
    lfo: Lfo,
    lfo_phase_off: f32,
    wobble_phase: f32,
    wobble_inc: f32,
    env: EnvelopeFollower,

    // Character
    noise_gen: NoiseGen,
    gate_env: EnvelopeFollower,
    gate_gain: f32,
    gate_rel_coeff: f32,
    duck_env: EnvelopeFollower,
    duck_gain: f32,
    duck_rel_coeff: f32,

    // Reverb
    reverb: Reverb,
}

impl Processor {
    pub fn new(sample_rate: f32) -> Self {
        let max_samples = (sample_rate * MAX_DELAY_SEC) as usize;
        Self {
            sample_rate,
            delay_l: DelayLine::new(max_samples),
            delay_r: DelayLine::new(max_samples),
            hp_l: Biquad::new(), hp_r: Biquad::new(),
            lp_l: Biquad::new(), lp_r: Biquad::new(),
            time_l: SmoothedValue::new(sample_rate, 0.020),
            time_r: SmoothedValue::new(sample_rate, 0.020),
            fb_sm:  SmoothedValue::new(sample_rate, 0.010),
            ig_sm:  SmoothedValue::new(sample_rate, 0.010),
            og_sm:  SmoothedValue::new(sample_rate, 0.010),
            dw_sm:  SmoothedValue::new(sample_rate, 0.020),
            width_sm: SmoothedValue::new(sample_rate, 0.020),
            rev_sm: SmoothedValue::new(sample_rate, 0.020),
            noise_sm: SmoothedValue::new(sample_rate, 0.020),
            lfo: Lfo::new(sample_rate),
            lfo_phase_off: 0.0,
            wobble_phase: 0.0,
            wobble_inc: 5.0 / sample_rate,
            env: EnvelopeFollower::new(sample_rate, 5.0, 100.0),
            noise_gen: NoiseGen::new(),
            gate_env: EnvelopeFollower::new(sample_rate, 1.0, 200.0),
            gate_gain: 1.0,
            gate_rel_coeff: (-1.0f32 / (sample_rate * 0.2)).exp(),
            duck_env: EnvelopeFollower::new(sample_rate, 1.0, 200.0),
            duck_gain: 1.0,
            duck_rel_coeff: (-1.0f32 / (sample_rate * 0.2)).exp(),
            reverb: Reverb::new(sample_rate),
        }
    }

    pub fn prepare(&mut self, sample_rate: f32) {
        *self = Self::new(sample_rate);
    }

    pub fn reset(&mut self) {
        self.delay_l.clear();
        self.delay_r.clear();
        self.hp_l.reset(); self.hp_r.reset();
        self.lp_l.reset(); self.lp_r.reset();
        self.lfo.reset();
        self.reverb.reset();
        self.gate_gain = 1.0;
        self.duck_gain = 1.0;
    }

        /// Procesa un bloque interleaved estéreo en sitio: [L0,R0,L1,R1,...]
        pub fn process(&mut self, params: &Params, left: &mut [f32], right: &mut [f32], bpm: f32) {
        let n = left.len();
            if n == 0 { return; }

        // --- Lectura de parámetros (block-rate) ---
        let input_gain_db  = params.get(P_INPUT_GAIN);
        let clip_d         = params.get_bool(P_CLIP_D);
        let channel_mode   = params.get_u32(P_CHANNEL_MODE);
        let sync           = params.get_bool(P_SYNC);
        let sync_mode      = params.get_u32(P_SYNC_MODE);
        let delay_l_val    = params.get(P_DELAY_L);
        let delay_r_val    = params.get(P_DELAY_R);
        let offset_l       = params.get(P_OFFSET_L);
        let offset_r       = params.get(P_OFFSET_R);
        let stereo_link    = params.get_bool(P_STEREO_LINK);
        let feedback_pct   = params.get(P_FEEDBACK);
        let fb_invert      = params.get_bool(P_FEEDBACK_INVERT);
        let hp_freq        = params.get(P_HP_FREQ);
        let hp_res         = params.get(P_HP_RES);
        let lp_freq        = params.get(P_LP_FREQ);
        let lp_res         = params.get(P_LP_RES);
        let lfo_wave       = params.get_u32(P_LFO_WAVE);
        let lfo_sync       = params.get_bool(P_LFO_SYNC);
        let lfo_freq       = params.get(P_LFO_FREQ);
        let lfo_phase_deg  = params.get(P_LFO_PHASE);
        let mod_delay      = params.get(P_MOD_DELAY);
        let mod_delay_x4   = params.get_bool(P_MOD_DELAY_X4);
        let mod_filter     = params.get(P_MOD_FILTER);
        let env_mix        = params.get(P_ENV_MIX);
        let noise_amt      = params.get(P_NOISE);
        let noise_morph    = params.get(P_NOISE_MORPH);
        let wobble_amt     = params.get(P_WOBBLE);
        let wobble_morph   = params.get(P_WOBBLE_MORPH);
        let gate_on        = params.get_bool(P_GATE_ON);
        let gate_thresh_db = params.get(P_GATE_THRESH);
        let gate_release_s = params.get(P_GATE_RELEASE);
        let duck_on        = params.get_bool(P_DUCK_ON);
        let duck_thresh_db = params.get(P_DUCK_THRESH);
        let duck_release_s = params.get(P_DUCK_RELEASE);
        let reverb_amount  = params.get(P_REVERB_AMOUNT);
        let reverb_decay   = params.get(P_REVERB_DECAY);
        let reverb_loc     = params.get_u32(P_REVERB_LOCATION);
        let width          = params.get(P_STEREO_WIDTH);
        let dry_wet        = params.get(P_DRY_WET);
        let output_gain_db = params.get(P_OUTPUT_GAIN);

        // --- Tiempos de delay en ms ---
        let beat_ms = 60_000.0 / bpm.max(20.0);
        let sync_mult = match sync_mode {
            0 => 1.0,          // Notes  (unidad base = negra)
            1 => 2.0 / 3.0,    // Triplet
            2 => 3.0 / 2.0,    // Dotted
            3 => 1.0 / 4.0,    // 16th
            _ => 1.0,
        };
        let mut d_l_ms = if sync { (delay_l_val / 1000.0) * beat_ms * sync_mult } else { delay_l_val };
        let mut d_r_ms = if sync { (delay_r_val / 1000.0) * beat_ms * sync_mult } else { delay_r_val };
        if stereo_link { d_r_ms = d_l_ms; }

        // Offset (swing) como % del tiempo
        d_l_ms += d_l_ms * offset_l / 100.0;
        d_r_ms += d_r_ms * offset_r / 100.0;

        let max_ms = MAX_DELAY_SEC * 1000.0;
        d_l_ms = d_l_ms.clamp(0.0, max_ms);
        d_r_ms = d_r_ms.clamp(0.0, max_ms);

        let sr = self.sample_rate;
        let d_l_samp = (d_l_ms * sr / 1000.0).max(1.0);
        let d_r_samp = (d_r_ms * sr / 1000.0).max(1.0);

        self.time_l.set_target(d_l_samp);
        self.time_r.set_target(d_r_samp);

        // Feedback y ganancias
        let fb_val = (feedback_pct / 100.0).clamp(0.0, 1.5);
        self.fb_sm.set_target(fb_val);
        let fb_sign = if fb_invert { -1.0 } else { 1.0 };

        self.ig_sm.set_target(db_to_lin(input_gain_db));
        self.og_sm.set_target(db_to_lin(output_gain_db));
        self.dw_sm.set_target(dry_wet.clamp(0.0, 1.0));
        self.width_sm.set_target(width.clamp(0.0, 2.0));
        self.rev_sm.set_target(reverb_amount.clamp(0.0, 1.0));
        self.noise_sm.set_target(noise_amt.clamp(0.0, 1.0));

        // LFO
        self.lfo.set_wave(LfoWave::from_u32(lfo_wave));
        let lfo_hz = if lfo_sync { bpm / 60.0 } else { lfo_freq };
        self.lfo.set_freq_sr(lfo_hz, sr);
        self.lfo_phase_off = lfo_phase_deg / 360.0;

        // Wobble
        self.wobble_inc = (0.5 + wobble_morph * 5.5) / sr;

        // Filtros (coeficientes iniciales del bloque; se actualizan cada 32 muestras si mod_filter > 0)
        let hp_q = map_res(hp_res);
        let lp_q = map_res(lp_res);
        self.hp_l.set_coeffs(BiquadCoeffs::highpass(sr, hp_freq, hp_q));
        self.hp_r.set_coeffs(BiquadCoeffs::highpass(sr, hp_freq, hp_q));
        self.lp_l.set_coeffs(BiquadCoeffs::lowpass(sr, lp_freq, lp_q));
        self.lp_r.set_coeffs(BiquadCoeffs::lowpass(sr, lp_freq, lp_q));

        // Reverb
        self.reverb.set_decay(reverb_decay);

        // Gate / Duck
        self.gate_env.set_release(sr, gate_release_s * 1000.0);
        self.gate_rel_coeff = (-1.0f32 / (sr * gate_release_s.max(0.001))).exp();
        let gate_thresh_lin = db_to_lin(gate_thresh_db);

        self.duck_env.set_release(sr, duck_release_s * 1000.0);
        self.duck_rel_coeff = (-1.0f32 / (sr * duck_release_s.max(0.001))).exp();
        let duck_thresh_lin = db_to_lin(duck_thresh_db);

        // Profundidad de modulación
        let mod_scale = if mod_delay_x4 { 4.0 } else { 1.0 };
        let mod_depth_samples = sr * MAX_MOD_SEC * mod_delay * mod_scale;

        // Estado para actualización periódica de filtros modulados
        let mut filt_update_counter: u32 = 0;

        // --- Bucle de audio ---
        for i in 0..n {
            let in_l = left[i];
            let in_r = right[i];

            // Input gain
            let ig = self.ig_sm.next();
            let x_l = in_l * ig;
            let x_r = in_r * ig;

            // Dry (con clip opcional)
            let (dry_l, dry_r) = if clip_d {
                (soft_clip(x_l), soft_clip(x_r))
            } else {
                (x_l, x_r)
            };

            // Gate (afecta solo a la entrada del delay)
            let mono = (x_l + x_r) * 0.5;
            let gate_gain = if gate_on {
                let e = self.gate_env.process(mono);
                let target = if e > gate_thresh_lin { 1.0 } else { 0.0 };
                if target > self.gate_gain {
                    self.gate_gain = target;
                } else {
                    self.gate_gain = target + self.gate_rel_coeff * (self.gate_gain - target);
                }
                self.gate_gain
            } else { 1.0 };

            let xl_in = x_l * gate_gain;
            let xr_in = x_r * gate_gain;

            // Envelope follower para modulación
            let env_val = self.env.process(mono);

            // LFO estéreo con desfase
            let lfo_l = self.lfo.next(0.0);
            let lfo_r = self.lfo.peek(self.lfo_phase_off);

            let mod_l = (1.0 - env_mix) * lfo_l + env_mix * env_val;
            let mod_r = (1.0 - env_mix) * lfo_r + env_mix * env_val;

            // Wobble (wow & flutter)
            let wobble_val = (self.wobble_phase * TAU).sin();
            self.wobble_phase += self.wobble_inc;
            if self.wobble_phase >= 1.0 { self.wobble_phase -= 1.0; }
            let wobble_samples = wobble_val * wobble_amt * 0.001 * sr;

            // Delay times con modulación
            let base_l = self.time_l.next();
            let base_r = self.time_r.next();
            let dly_l = (base_l + mod_l * mod_depth_samples + wobble_samples).max(1.0);
            let dly_r = (base_r + mod_r * mod_depth_samples + wobble_samples).max(1.0);

            // Actualización modulada de filtros cada 32 muestras
            if mod_filter > 0.0001 && filt_update_counter == 0 {
                let m = (mod_l + mod_r) * 0.5;
                let oct = m * mod_filter * 4.0; // ±4 octavas
                let hp_c = (hp_freq * 2.0f32.powf(oct)).clamp(20.0, 20_000.0);
                let lp_c = (lp_freq * 2.0f32.powf(oct)).clamp(20.0, 20_000.0);
                let hc = BiquadCoeffs::highpass(sr, hp_c, hp_q);
                let lc = BiquadCoeffs::lowpass(sr, lp_c, lp_q);
                self.hp_l.set_coeffs(hc); self.hp_r.set_coeffs(hc);
                self.lp_l.set_coeffs(lc); self.lp_r.set_coeffs(lc);
            }
            filt_update_counter = (filt_update_counter + 1) & 31;

            // Lectura de delay
            let del_l = self.delay_l.read_interpolated(dly_l);
            let del_r = self.delay_r.read_interpolated(dly_r);

            // Filtro en el lazo
            let filt_l = self.lp_l.process(self.hp_l.process(del_l));
            let filt_r = self.lp_r.process(self.hp_r.process(del_r));

            // Feedback
            let fb_gain = self.fb_sm.next();
            let mut fb_l = filt_l * fb_gain * fb_sign;
            let mut fb_r = filt_r * fb_gain * fb_sign;

            // Saturación suave solo si feedback > 1.0
            if fb_gain > 1.0 {
                fb_l = fb_l.tanh();
                fb_r = fb_r.tanh();
            }

            let rev_amt = self.rev_sm.next();

            // Reverb en el lazo de feedback
            if reverb_loc == 2 && rev_amt > 0.0001 {
                let rev = self.reverb.process([fb_l, fb_r]);
                fb_l = fb_l * (1.0 - rev_amt) + rev[0] * rev_amt;
                fb_r = fb_r * (1.0 - rev_amt) + rev[1] * rev_amt;
            }

            // Reverb pre (sobre señal de entrada al delay)
            let (mut xl_dly, mut xr_dly) = (xl_in, xr_in);
            if reverb_loc == 0 && rev_amt > 0.0001 {
                let rev = self.reverb.process([xl_in, xr_in]);
                xl_dly = xl_in * (1.0 - rev_amt) + rev[0] * rev_amt;
                xr_dly = xr_in * (1.0 - rev_amt) + rev[1] * rev_amt;
            }

            // Escritura en delays según modo de canal
            match channel_mode {
                0 => { // Stereo
                    self.delay_l.write(xl_dly + fb_l);
                    self.delay_r.write(xr_dly + fb_r);
                }
                1 => { // Ping-Pong (feedback cruzado)
                    self.delay_l.write(xl_dly + fb_r);
                    self.delay_r.write(xr_dly + fb_l);
                }
                2 => { // Mid/Side
                    let m = (xl_dly + xr_dly) * 0.5;
                    let s = (xl_dly - xr_dly) * 0.5;
                    self.delay_l.write(m + fb_l);
                    self.delay_r.write(s + fb_r);
                }
                _ => {}
            }

            // Señal wet decodificada
            let (mut wet_l, mut wet_r) = match channel_mode {
                2 => {
                    let m = filt_l; let s = filt_r;
                    (m + s, m - s)
                }
                _ => (filt_l, filt_r),
            };

            // Reverb post
            if reverb_loc == 1 && rev_amt > 0.0001 {
                let rev = self.reverb.process([wet_l, wet_r]);
                wet_l = wet_l * (1.0 - rev_amt) + rev[0] * rev_amt;
                wet_r = wet_r * (1.0 - rev_amt) + rev[1] * rev_amt;
            }

            // Noise (hiss) sobre la señal wet
            if noise_amt > 0.0001 {
                let na = self.noise_sm.next();
                wet_l += self.noise_gen.morph(noise_morph) * na;
                wet_r += self.noise_gen.morph(noise_morph) * na;
            }

            // Ducking
            if duck_on {
                let e = self.duck_env.process(mono);
                let target = if e > duck_thresh_lin { 0.0 } else { 1.0 };
                if target < self.duck_gain {
                    self.duck_gain = target;
                } else {
                    self.duck_gain = target + self.duck_rel_coeff * (self.duck_gain - target);
                }
                wet_l *= self.duck_gain;
                wet_r *= self.duck_gain;
            }

            // Stereo width (sobre wet)
            let w = self.width_sm.next();
            let m = (wet_l + wet_r) * 0.5;
            let s = (wet_l - wet_r) * 0.5 * w;
            let wet_lw = m + s;
            let wet_rw = m - s;

            // Dry/Wet (equal-power)
            let dw = self.dw_sm.next();
            let dry_g = (dw * PI * 0.5).cos();
            let wet_g = (dw * PI * 0.5).sin();
            let out_l = dry_l * dry_g + wet_lw * wet_g;
            let out_r = dry_r * dry_g + wet_rw * wet_g;

            // Output gain
            let og = self.og_sm.next();
            left[i]  = out_l * og;
            right[i] = out_r * og;
        }
    }
}
