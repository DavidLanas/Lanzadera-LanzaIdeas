// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 David Lanas
//! Escala dB pura para medidores/faders del mixer (sin egui).
//! Fuente única de verdad para conversión dB↔posición y marcas.
//! Ley logarítmica tipo FL inspirada en el patrón documentado por Lynx Share
//! (AGPL-3.0, https://github.com/Ka1-S/LYNX-SHARE). Ver THIRD_PARTY_NOTICES.md.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MeterScaleLaw {
    /// Lineal en dB (por defecto).
    LinearDb,
    /// Ley logarítmica tipo FL: height = 0.22656*ln(1+41*gain), 0 dB al 85%.
    FlLog,
}

impl MeterScaleLaw {
    pub const fn id(self) -> &'static str {
        match self {
            MeterScaleLaw::LinearDb => "linear_db",
            MeterScaleLaw::FlLog => "fl_log",
        }
    }
    pub const fn name(self) -> &'static str {
        match self {
            MeterScaleLaw::LinearDb => "Lineal (dB)",
            MeterScaleLaw::FlLog => "Logarítmica (tipo FL)",
        }
    }
    pub fn from_id(id: &str) -> Self {
        match id.trim() {
            "fl_log" | "fl" | "log" => MeterScaleLaw::FlLog,
            _ => MeterScaleLaw::LinearDb,
        }
    }
}

impl Default for MeterScaleLaw {
    fn default() -> Self {
        MeterScaleLaw::LinearDb
    }
}

pub const DB_MIN: f32 = -60.0;
pub const DB_MAX: f32 = 6.0;

/// Prioridad de marcas (primero las más importantes).
pub const SCALE_MARKS_PRIORITY: [i32; 10] = [0, -12, -24, -48, -6, -36, 3, -3, -18, -9];

/// Marcas para el medidor detallado del Inspector. Incluye 0, ±3 y las
/// intermedias para que la graduación sea más fina cuando hay espacio.
pub const SCALE_MARKS_DETAILED: [i32; 16] = [
    0, -6, -12, -24, -48, -3, 3, -18, -36, -60, -9, 6, -30, -42, -54, -1,
];

/// Estas marcas llevan etiqueta numérica en el medidor detallado.
pub fn is_major_mark(db: i32) -> bool {
    matches!(db, 6 | 3 | 0 | -6 | -12 | -24 | -48)
}

/// Convierte dB a posición normalizada 0..1 (0 = abajo/min, 1 = arriba/max).
pub fn db_to_norm(db: f32, law: MeterScaleLaw) -> f32 {
    match law {
        MeterScaleLaw::LinearDb => ((db - DB_MIN) / (DB_MAX - DB_MIN)).clamp(0.0, 1.0),
        MeterScaleLaw::FlLog => {
            let gain = db_to_gain(db);
            // FL-like: 0.22656*ln(1+41*gain), 0dB ~= 0.8467
            let raw = 0.22656 * (1.0 + 41.0 * gain).ln();
            // Normalizar para que DB_MIN mapee cerca de 0 y DB_MAX cerca de 1.
            let raw_min = 0.22656 * (1.0 + 41.0 * db_to_gain(DB_MIN)).ln();
            let raw_max = 0.22656 * (1.0 + 41.0 * db_to_gain(DB_MAX)).ln();
            let denom = (raw_max - raw_min).max(1e-6);
            ((raw - raw_min) / denom).clamp(0.0, 1.0)
        }
    }
}

/// Convierte posición normalizada 0..1 a dB.
pub fn norm_to_db(norm: f32, law: MeterScaleLaw) -> f32 {
    let n = norm.clamp(0.0, 1.0);
    match law {
        MeterScaleLaw::LinearDb => DB_MIN + n * (DB_MAX - DB_MIN),
        MeterScaleLaw::FlLog => {
            let raw_min = 0.22656 * (1.0 + 41.0 * db_to_gain(DB_MIN)).ln();
            let raw_max = 0.22656 * (1.0 + 41.0 * db_to_gain(DB_MAX)).ln();
            let raw = raw_min + n * (raw_max - raw_min);
            // raw = 0.22656*ln(1+41*gain) => gain = (exp(raw/0.22656)-1)/41
            let gain = ((raw / 0.22656).exp() - 1.0) / 41.0;
            gain_to_db(gain.max(0.0))
        }
    }
}

pub fn db_to_gain(db: f32) -> f32 {
    10.0_f32.powf(db / 20.0)
}

pub fn gain_to_db(gain: f32) -> f32 {
    if gain <= 0.000_001 {
        DB_MIN
    } else {
        20.0 * gain.log10()
    }
}

/// Devuelve las marcas (dB) que caben en `height_px` con separación mínima.
pub fn scale_marks(height_px: f32, min_gap_px: f32) -> Vec<i32> {
    let mut out: Vec<i32> = Vec::new();
    if height_px <= 0.0 || min_gap_px <= 0.0 {
        return out;
    }
    // Usamos ley lineal para la decisión de espaciado visual? No: la escala visible
    // depende de la ley. Pero la función recibe height y la ley la aplica el caller.
    // Para simplicidad, esta función asume posicionamiento lineal en px sobre el rango.
    // Mejor: recibir una función/ley. Hacemos una versión con ley.
    for &db in SCALE_MARKS_PRIORITY.iter() {
        let y_norm = db_to_norm(db as f32, MeterScaleLaw::LinearDb);
        let y = (1.0 - y_norm) * height_px;
        let too_close = out.iter().any(|&kept: &i32| {
            let ky = (1.0 - db_to_norm(kept as f32, MeterScaleLaw::LinearDb)) * height_px;
            (ky - y).abs() < min_gap_px
        });
        if !too_close {
            out.push(db);
        }
    }
    out.sort_by(|a, b| b.cmp(a)); // de arriba (+) a abajo (-)
    out
}

/// Versión con ley explícita.
pub fn scale_marks_for_law(height_px: f32, min_gap_px: f32, law: MeterScaleLaw) -> Vec<i32> {
    let mut out: Vec<i32> = Vec::new();
    if height_px <= 0.0 || min_gap_px <= 0.0 {
        return out;
    }
    for &db in SCALE_MARKS_PRIORITY.iter() {
        let y_norm = db_to_norm(db as f32, law);
        let y = (1.0 - y_norm) * height_px;
        let too_close = out.iter().any(|&kept: &i32| {
            let ky = (1.0 - db_to_norm(kept as f32, law)) * height_px;
            (ky - y).abs() < min_gap_px
        });
        if !too_close {
            out.push(db);
        }
    }
    out.sort_by(|a, b| b.cmp(a));
    out
}

/// Versión detallada usada por el Inspector: más marcas y separación menor.
pub fn scale_marks_detailed(height_px: f32, min_gap_px: f32, law: MeterScaleLaw) -> Vec<i32> {
    let mut out: Vec<i32> = Vec::new();
    if height_px <= 0.0 || min_gap_px <= 0.0 {
        return out;
    }
    for &db in SCALE_MARKS_DETAILED.iter() {
        let y = (1.0 - db_to_norm(db as f32, law)) * height_px;
        let too_close = out.iter().any(|&kept| {
            let ky = (1.0 - db_to_norm(kept as f32, law)) * height_px;
            (ky - y).abs() < min_gap_px
        });
        if !too_close {
            out.push(db);
        }
    }
    out.sort_by(|a, b| b.cmp(a));
    out
}

pub fn format_db_mark(db: i32) -> String {
    if db > 0 {
        format!("+{}", db)
    } else {
        format!("{}", db)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linear_roundtrip() {
        for db in [-60.0, -24.0, -12.0, -6.0, 0.0, 3.0, 6.0] {
            let n = db_to_norm(db, MeterScaleLaw::LinearDb);
            let back = norm_to_db(n, MeterScaleLaw::LinearDb);
            assert!((back - db).abs() < 0.01, "db {db} back {back}");
        }
    }

    #[test]
    fn fl_roundtrip() {
        for db in [-60.0, -24.0, -12.0, -6.0, 0.0, 3.0, 6.0] {
            let n = db_to_norm(db, MeterScaleLaw::FlLog);
            let back = norm_to_db(n, MeterScaleLaw::FlLog);
            assert!((back - db).abs() < 0.15, "db {db} back {back}");
        }
    }

    #[test]
    fn zero_db_is_85_percent_in_fl() {
        let n = db_to_norm(0.0, MeterScaleLaw::FlLog);
        // In normalized range (including +6dB headroom) 0dB should be high (around 0.84 of full range)
        assert!(n > 0.75 && n < 0.95, "n={n}");
    }

    #[test]
    fn marks_respect_min_gap() {
        let marks = scale_marks_for_law(120.0, 11.0, MeterScaleLaw::LinearDb);
        // must include 0 and be sorted desc
        assert!(marks.contains(&0));
        for w in marks.windows(2) {
            assert!(w[0] > w[1]);
        }
        // check spacing
        for i in 0..marks.len() {
            for j in (i + 1)..marks.len() {
                let yi = (1.0 - db_to_norm(marks[i] as f32, MeterScaleLaw::LinearDb)) * 120.0;
                let yj = (1.0 - db_to_norm(marks[j] as f32, MeterScaleLaw::LinearDb)) * 120.0;
                assert!((yi - yj).abs() >= 10.9, "marks {:?} too close", marks);
            }
        }
    }

    #[test]
    fn small_height_shows_fewer_marks() {
        let small = scale_marks_for_law(60.0, 11.0, MeterScaleLaw::LinearDb);
        let big = scale_marks_for_law(300.0, 11.0, MeterScaleLaw::LinearDb);
        assert!(small.len() < big.len());
        assert!(small.contains(&0));
    }

    #[test]
    fn detailed_marks_include_zero_and_respect_gap() {
        let marks = scale_marks_detailed(140.0, 8.0, MeterScaleLaw::LinearDb);
        assert!(marks.contains(&0));
        assert!(marks.len() >= 5);
        for w in marks.windows(2) {
            let y0 = (1.0 - db_to_norm(w[0] as f32, MeterScaleLaw::LinearDb)) * 140.0;
            let y1 = (1.0 - db_to_norm(w[1] as f32, MeterScaleLaw::LinearDb)) * 140.0;
            assert!((y0 - y1).abs() >= 7.9, "marks {:?} too close", marks);
        }
    }

    #[test]
    fn format_marks() {
        assert_eq!(format_db_mark(3), "+3");
        assert_eq!(format_db_mark(0), "0");
        assert_eq!(format_db_mark(-6), "-6");
    }
}
