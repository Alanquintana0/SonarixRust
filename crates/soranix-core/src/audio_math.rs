use serde::{Deserialize, Serialize};

pub const EQ_FREQS: [f64; 10] = [
    70.0, 180.0, 320.0, 600.0, 1000.0, 3000.0, 6000.0, 12000.0, 14000.0, 16000.0,
];

pub const EQ_FLAT_THRESHOLD: f64 = 0.05;
pub const EQ_SOLVE_CLAMP: f64 = 36.0;

pub const VOICE_APPS: &[&str] = &[
    "discord",
    "discordptb",
    "discordcanary",
    "vesktop",
    "ts3client_win64",
    "ts3client_win32",
    "teamspeak",
    "mumble",
    "ms-teams",
    "teams",
    "zoom",
    "guilded",
    "element",
    "slack",
    "skype",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EqSettings {
    pub on: bool,
    pub pre: f64,
    pub bands: [f64; 10],
}

impl Default for EqSettings {
    fn default() -> Self {
        Self {
            on: false,
            pre: 0.0,
            bands: [0.0; 10],
        }
    }
}

impl EqSettings {
    pub fn clamped(mut self) -> Self {
        self.pre = self.pre.clamp(-12.0, 12.0);
        for b in &mut self.bands {
            *b = b.clamp(-12.0, 12.0);
        }
        self
    }
}

/// Computes octave bandwidths for the 10 Winamp center frequencies.
pub fn band_widths() -> [f64; 10] {
    let mut out = [1.0; 10];
    for i in 0..10 {
        let low = if i == 0 {
            3.0
        } else {
            0.5 * (EQ_FREQS[i] / EQ_FREQS[i - 1]).log2()
        };
        let high = if i == 9 {
            1.0
        } else {
            0.5 * (EQ_FREQS[i + 1] / EQ_FREQS[i]).log2()
        };
        out[i] = low + high;
    }
    out
}

pub fn q_of(hz: f64, width: f64, sample_rate: f64) -> f64 {
    let w0 = 2.0 * std::f64::consts::PI * hz / sample_rate;
    let sin_w0 = w0.sin();
    let s = ((std::f64::consts::LN_2 / 2.0) * width * w0 / sin_w0).sinh();
    1.0 / (2.0 * s)
}

/// Magnitude response (in dB) of a peaking EQ filter at frequency `at_hz`.
fn peaking_db(center_hz: f64, q: f64, gain_db: f64, at_hz: f64, sample_rate: f64) -> f64 {
    if gain_db.abs() < 1e-6 {
        return 0.0;
    }
    let a = 10.0_f64.powf(gain_db / 40.0);
    let w0 = 2.0 * std::f64::consts::PI * center_hz / sample_rate;
    let alpha = w0.sin() / (2.0 * q);
    let b0 = 1.0 + alpha * a;
    let b1 = -2.0 * w0.cos();
    let b2 = 1.0 - alpha * a;
    let a0 = 1.0 + alpha / a;
    let a1 = b1;
    let a2 = 1.0 - alpha / a;

    let w = 2.0 * std::f64::consts::PI * at_hz / sample_rate;
    let cw = w.cos();
    let sw = w.sin();
    let c2w = (2.0 * w).cos();
    let s2w = (2.0 * w).sin();

    let num_re = b0 + b1 * cw + b2 * c2w;
    let num_im = -(b1 * sw + b2 * s2w);
    let den_re = a0 + a1 * cw + a2 * c2w;
    let den_im = -(a1 * sw + a2 * s2w);

    let mag_sq = (num_re * num_re + num_im * num_im) / (den_re * den_re + den_im * den_im);
    10.0 * mag_sq.max(1e-20).log10()
}

/// Solves the coupled 10x10 peaking EQ gain system matching `eq-frame.js`'s `solvedGains`.
pub fn solved_gains(target: &[f64; 10], sample_rate: f64) -> [f64; 10] {
    let widths = band_widths();
    let mut g = *target;

    for _ in 0..6 {
        let mut res = [0.0_f64; 10];
        let mut max_err = 0.0_f64;
        for j in 0..10 {
            let mut sum = 0.0;
            for i in 0..10 {
                let q = q_of(EQ_FREQS[i], widths[i], sample_rate);
                sum += peaking_db(EQ_FREQS[i], q, g[i], EQ_FREQS[j], sample_rate);
            }
            res[j] = target[j] - sum;
            max_err = max_err.max(res[j].abs());
        }
        if max_err < 0.01 {
            break;
        }

        let mut m = [[0.0_f64; 11]; 10];
        for j in 0..10 {
            for i in 0..10 {
                let q = q_of(EQ_FREQS[i], widths[i], sample_rate);
                let eps = 0.05;
                let deriv = (peaking_db(EQ_FREQS[i], q, g[i] + eps, EQ_FREQS[j], sample_rate)
                    - peaking_db(EQ_FREQS[i], q, g[i] - eps, EQ_FREQS[j], sample_rate))
                    / (2.0 * eps);
                m[j][i] = deriv;
            }
            m[j][10] = res[j];
        }

        if let Some(delta) = gaussian_solve(&mut m) {
            for i in 0..10 {
                g[i] = (g[i] + delta[i]).clamp(-EQ_SOLVE_CLAMP, EQ_SOLVE_CLAMP);
            }
        } else {
            break;
        }
    }
    g
}

fn gaussian_solve(m: &mut [[f64; 11]; 10]) -> Option<[f64; 10]> {
    for col in 0..10 {
        let mut pivot = col;
        let mut best = m[col][col].abs();
        for (r, row) in m.iter().enumerate().skip(col + 1) {
            if row[col].abs() > best {
                best = row[col].abs();
                pivot = r;
            }
        }
        if best < 1e-9 {
            return None;
        }
        if pivot != col {
            m.swap(col, pivot);
        }
        let div = m[col][col];
        for cell in &mut m[col][col..=10] {
            *cell /= div;
        }
        let pivot_row = m[col];
        for (r, row) in m.iter_mut().enumerate() {
            if r == col {
                continue;
            }
            let factor = row[col];
            if factor.abs() > 1e-12 {
                for c in col..=10 {
                    row[c] -= factor * pivot_row[c];
                }
            }
        }
    }
    let mut out = [0.0; 10];
    for i in 0..10 {
        out[i] = m[i][10];
    }
    Some(out)
}

/// Left/right stereo balance & ducking channel gains (`windows-audio.js` `channels`).
pub fn channels(pan: f64, gain: f64) -> (f64, f64) {
    let p = pan.clamp(-100.0, 100.0);
    let g = gain.clamp(0.0, 1.0);
    let left = if p > 0.0 { 1.0 - p / 100.0 } else { 1.0 } * g;
    let right = if p < 0.0 { 1.0 + p / 100.0 } else { 1.0 } * g;
    (left, right)
}

/// Smooth ducking gain ramp (`windows-audio.js` `nextGain`).
pub fn next_gain(cur: f64, target: f64) -> f64 {
    if (cur - target).abs() < 0.005 {
        return target;
    }
    if cur > target {
        (cur - 0.12).max(target)
    } else {
        (cur + 0.03).min(target)
    }
}

pub fn is_voice_app_name(exe_stem: &str) -> bool {
    let lower = exe_stem.trim().to_ascii_lowercase();
    if VOICE_APPS.contains(&lower.as_str()) {
        return true;
    }
    lower.starts_with("ts3client")
        || lower.starts_with("teamspeak")
        || lower.starts_with("teams")
        || lower.starts_with("zoom")
        || lower.starts_with("element")
        || lower.starts_with("skype")
}
