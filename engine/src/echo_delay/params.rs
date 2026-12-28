 
use std::sync::atomic::{AtomicU32, Ordering};

pub const PARAM_COUNT: usize = 40;

// Índices de parámetros
pub const P_INPUT_GAIN:      usize = 0;
pub const P_CLIP_D:          usize = 1;
pub const P_CHANNEL_MODE:    usize = 2;
pub const P_SYNC:            usize = 3;
pub const P_SYNC_MODE:       usize = 4;
pub const P_DELAY_L:         usize = 5;
pub const P_DELAY_R:         usize = 6;
pub const P_OFFSET_L:        usize = 7;
pub const P_OFFSET_R:        usize = 8;
pub const P_STEREO_LINK:     usize = 9;
pub const P_FEEDBACK:        usize = 10;
pub const P_FEEDBACK_INVERT: usize = 11;
pub const P_HP_FREQ:         usize = 12;
pub const P_HP_RES:          usize = 13;
pub const P_LP_FREQ:         usize = 14;
pub const P_LP_RES:          usize = 15;
pub const P_LFO_WAVE:        usize = 16;
pub const P_LFO_SYNC:        usize = 17;
pub const P_LFO_FREQ:        usize = 18;
pub const P_LFO_PHASE:       usize = 19;
pub const P_MOD_DELAY:       usize = 20;
pub const P_MOD_DELAY_X4:    usize = 21;
pub const P_MOD_FILTER:      usize = 22;
pub const P_ENV_MIX:         usize = 23;
pub const P_NOISE:           usize = 24;
pub const P_NOISE_MORPH:     usize = 25;
pub const P_WOBBLE:          usize = 26;
pub const P_WOBBLE_MORPH:    usize = 27;
pub const P_GATE_ON:         usize = 28;
pub const P_GATE_THRESH:     usize = 29;
pub const P_GATE_RELEASE:    usize = 30;
pub const P_DUCK_ON:         usize = 31;
pub const P_DUCK_THRESH:     usize = 32;
pub const P_DUCK_RELEASE:    usize = 33;
pub const P_REVERB_AMOUNT:   usize = 34;
pub const P_REVERB_DECAY:    usize = 35;
pub const P_REVERB_LOCATION: usize = 36;
pub const P_STEREO_WIDTH:    usize = 37;
pub const P_DRY_WET:         usize = 38;
pub const P_OUTPUT_GAIN:     usize = 39;

pub struct ParamInfo {
    pub name:    &'static str,
    pub default: f32,
}

pub const PARAM_INFOS: [ParamInfo; PARAM_COUNT] = [
    ParamInfo { name: "Input Gain",      default:     0.0 },
    ParamInfo { name: "Clip D",          default:     0.0 },
    ParamInfo { name: "Channel Mode",    default:     0.0 },
    ParamInfo { name: "Sync",            default:     1.0 },
    ParamInfo { name: "Sync Mode",       default:     0.0 },
    ParamInfo { name: "Delay L",         default:   250.0 },
    ParamInfo { name: "Delay R",         default:   250.0 },
    ParamInfo { name: "Offset L",        default:     0.0 },
    ParamInfo { name: "Offset R",        default:     0.0 },
    ParamInfo { name: "Stereo Link",     default:     1.0 },
    ParamInfo { name: "Feedback",        default:    40.0 },
    ParamInfo { name: "Feedback Invert", default:     0.0 },
    ParamInfo { name: "HP Freq",         default:    20.0 },
    ParamInfo { name: "HP Res",          default:     0.1 },
    ParamInfo { name: "LP Freq",         default: 20000.0 },
    ParamInfo { name: "LP Res",          default:     0.1 },
    ParamInfo { name: "LFO Wave",        default:     0.0 },
    ParamInfo { name: "LFO Sync",        default:     1.0 },
    ParamInfo { name: "LFO Freq",        default:     1.0 },
    ParamInfo { name: "LFO Phase",       default:     0.0 },
    ParamInfo { name: "Mod Delay",       default:     0.0 },
    ParamInfo { name: "Mod Delay x4",    default:     0.0 },
    ParamInfo { name: "Mod Filter",      default:     0.0 },
    ParamInfo { name: "Env Mix",         default:     0.0 },
    ParamInfo { name: "Noise",           default:     0.0 },
    ParamInfo { name: "Noise Morph",     default:     0.0 },
    ParamInfo { name: "Wobble",          default:     0.0 },
    ParamInfo { name: "Wobble Morph",    default:     0.0 },
    ParamInfo { name: "Gate",            default:     0.0 },
    ParamInfo { name: "Gate Threshold",  default:   -60.0 },
    ParamInfo { name: "Gate Release",    default:     0.2 },
    ParamInfo { name: "Duck",            default:     0.0 },
    ParamInfo { name: "Duck Threshold",  default:   -60.0 },
    ParamInfo { name: "Duck Release",    default:     0.2 },
    ParamInfo { name: "Reverb",          default:     0.0 },
    ParamInfo { name: "Reverb Decay",    default:     0.5 },
    ParamInfo { name: "Reverb Location", default:     2.0 },
    ParamInfo { name: "Stereo Width",    default:     1.0 },
    ParamInfo { name: "Dry/Wet",         default:     0.5 },
    ParamInfo { name: "Output Gain",     default:     0.0 },
];

/// Bloque de parámetros compartido entre hilo GUI y hilo de audio.
/// AtomicU32 con bit-cast de f32: acceso sin lock, RT-safe.
pub struct Params {
    data: [AtomicU32; PARAM_COUNT],
}

unsafe impl Send for Params {}
unsafe impl Sync for Params {}

impl Params {
    pub fn new() -> Self {
        Self {
            data: std::array::from_fn(|i| {
                AtomicU32::new(PARAM_INFOS[i].default.to_bits())
            }),
        }
    }

    #[inline]
    pub fn set(&self, idx: usize, val: f32) {
        self.data[idx].store(val.to_bits(), Ordering::Relaxed);
    }

    #[inline]
    pub fn get(&self, idx: usize) -> f32 {
        f32::from_bits(self.data[idx].load(Ordering::Relaxed))
    }

    #[inline]
    pub fn get_bool(&self, idx: usize) -> bool { self.get(idx) != 0.0 }

    #[inline]
    pub fn get_u32(&self, idx: usize) -> u32 { self.get(idx) as u32 }
}
