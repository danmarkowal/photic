//! Rack effects that shape level and position: gates, compressors, panners.
use super::{Buf, Knobs};
use crate::dsp::util::{coef_ms, db, lerp, pan, sat, smoothstep, Line, OnePole, Split, Svf, SvfC};
use crate::dsp::Ctx;
use crate::fx::{Fx, RHYTHM_BITS};
use std::f32::consts::TAU;

/// Three bands compressed from above and lifted from below, as loud as they went in.
#[derive(Default)]
pub struct Bands {
    split: [[Split; 2]; 2],
    env: [f32; 3],
    gain: [f32; 3],
}
impl Bands {
    /// `amount` 0..1, `ms` release, `tilt` -1..1 favours lows or highs, `filth` clips each band.
    #[allow(clippy::too_many_arguments)]
    pub fn run(&mut self, l: &mut [f32], r: &mut [f32], sr: f32, amount: f32, ms: f32, tilt: f32, filth: f32) {
        let lo = SvfC::new(160.0, 0.707, sr);
        let hi = SvfC::new(2600.0, 0.707, sr);
        let att = [coef_ms(8.0, sr), coef_ms(3.0, sr), coef_ms(0.8, sr)];
        let rel = [coef_ms(ms * 1.6, sr), coef_ms(ms, sr), coef_ms(ms * 0.6, sr)];
        let trim = [db(-3.0 * tilt), 1.0, db(4.0 * tilt)];
        // Where each band sits in ordinary music.
        let aim = [0.17, 0.12, 0.06];
        for i in 0..l.len() {
            let mut b = [[0.0; 2]; 3];
            for (ch, x) in [l[i], r[i]].into_iter().enumerate() {
                let (a, rest) = self.split[ch][0].run(x, &lo);
                let (m, h) = self.split[ch][1].run(rest, &hi);
                b[0][ch] = a;
                b[1][ch] = m;
                b[2][ch] = h;
            }
            let mut o = [0.0; 2];
            for k in 0..3 {
                let p = b[k][0].abs().max(b[k][1].abs());
                self.env[k] += (p - self.env[k]) * if p > self.env[k] { att[k] } else { rel[k] };
                if i & 7 == 0 {
                    let e = self.env[k].max(1e-6);
                    // Four to one both ways, but silence stays silent.
                    let g = (aim[k] / e).powf(0.78 * amount);
                    let g = g.min(1.0 + 15.0 * amount) * smoothstep(e * 2500.0);
                    self.gain[k] += (g - self.gain[k]) * 0.35;
                }
                for ch in 0..2 {
                    let y = b[k][ch] * self.gain[k] * trim[k];
                    o[ch] += if filth > 0.0 {
                        let d = 1.0 + filth * 9.0;
                        lerp(y, sat(y * d * 2.0) * 0.42 / d.powf(0.35), filth)
                    } else {
                        y
                    };
                }
            }
            l[i] = o[0];
            r[i] = o[1];
        }
    }
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

pub struct Level {
    pub bands: Bands,
    env: [OnePole; 4],
    svf: [Svf; 2],
    line: Line,
    gain: f32,
    gains: [f32; 2],
    hold: f32,
    ph: f32,
    ready: bool,
}

impl Level {
    pub fn new(sr: f32) -> Self {
        Level {
            bands: Bands::default(),
            env: Default::default(),
            svf: Default::default(),
            line: Line::new((sr * 0.06) as usize),
            gain: 1.0,
            gains: [1.0; 2],
            hold: 0.0,
            ph: 0.0,
            ready: false,
        }
    }
    pub fn reset(&mut self) {
        self.bands.reset();
        self.env = Default::default();
        self.svf = Default::default();
        self.line.clear();
        self.gain = 1.0;
        self.gains = [1.0; 2];
        self.ready = false;
    }
    pub fn run(&mut self, fx: Fx, w: &mut Buf, n: usize, c: &Ctx, k: &Knobs) {
        let sr = c.sr;
        match fx {
            Fx::Rhythm => {
                let bits = RHYTHM_BITS[(k.a as usize).min(15)];
                let (att, rel) = (coef_ms(1.2, sr), coef_ms(4.0 + 26.0 * k.c * k.c, sr));
                for i in 0..n {
                    let pos = (c.beat + c.bps * i as f64) / k.b as f64;
                    let s = pos.floor();
                    let on = bits >> (s as i64).rem_euclid(16) & 1 == 1 && (pos - s) < k.c.max(0.05) as f64;
                    let t = if on { 1.0 } else { 0.0 };
                    self.gain += (t - self.gain) * if on { att } else { rel };
                    w[0][i] *= self.gain;
                    w[1][i] *= self.gain;
                }
            }
            Fx::Tremolo => {
                for i in 0..n {
                    self.ph += k.a / sr;
                    self.ph -= self.ph.floor();
                    for ch in 0..2 {
                        let s = (TAU * (self.ph + ch as f32 * 0.5 * k.c)).sin();
                        w[ch][i] *= 1.0 - k.b * (0.5 + 0.5 * s);
                    }
                }
            }
            Fx::Gain => {
                let g = if k.a < -59.0 { 0.0 } else { db(k.a) };
                if !self.ready {
                    self.gain = g;
                }
                let s = coef_ms(1.5, sr);
                for i in 0..n {
                    self.gain += (g - self.gain) * s;
                    w[0][i] *= self.gain;
                    w[1][i] *= self.gain;
                }
            }
            Fx::Pan => {
                let (gl, gr) = pan(k.a);
                let wide = k.b * 2.0;
                let s = coef_ms(2.0, sr);
                let ang = k.a * std::f32::consts::FRAC_PI_2;
                for i in 0..n {
                    let m = (w[0][i] + w[1][i]) * 0.5;
                    let d = (w[0][i] - w[1][i]) * 0.5 * wide;
                    let (tl, tr) = if k.c as usize == 1 { (ang.cos(), ang.sin()) } else { (gl.min(1.0 + k.a.abs() * 0.3), gr.min(1.0 + k.a.abs() * 0.3)) };
                    self.gains[0] += (tl - self.gains[0]) * s;
                    self.gains[1] += (tr - self.gains[1]) * s;
                    let (a, b) = (self.gains[0], self.gains[1]);
                    let (l, r) = match k.c as usize {
                        0 => ((m + d) * a, (m - d) * b),
                        1 => ((m + d) * a - (m - d) * b, (m + d) * b + (m - d) * a),
                        // Only the middle moves; the sides stay where they are.
                        _ => (m * a + d, m * b - d),
                    };
                    w[0][i] = l;
                    w[1][i] = r;
                }
            }
            Fx::Widen => {
                let co = SvfC::new(k.c, 0.707, sr);
                let d = (k.b * 0.001 * sr).max(2.0);
                for i in 0..n {
                    let m = (w[0][i] + w[1][i]) * 0.5;
                    let s = (w[0][i] - w[1][i]) * 0.5;
                    self.line.push(m);
                    // A delayed copy in the sides cancels in mono, so nothing is lost there.
                    let e = self.svf[0].run(self.line.read(d), &co).2 * k.a * 0.7;
                    let s = s * (1.0 + 0.5 * k.a) + e;
                    w[0][i] = m + s;
                    w[1][i] = m - s;
                }
            }
            Fx::Gate => {
                let thr = db(k.a);
                let co = SvfC::new(k.c.min(sr * 0.4), 0.707, sr);
                let (att, rel) = (coef_ms(0.8, sr), coef_ms(4.0 + k.b * 0.4, sr));
                let env = coef_ms(12.0, sr);
                for i in 0..n {
                    let x = self.svf[0].run((w[0][i] + w[1][i]) * 0.5, &co).2.abs();
                    let e = &mut self.env[0];
                    let e = if x > e.y { e.y = x; x } else { e.lp(x, env) };
                    if e > thr {
                        self.hold = k.b * 0.001 * sr;
                    }
                    self.hold -= 1.0;
                    let on = self.hold > 0.0;
                    self.gain += (on as i32 as f32 - self.gain) * if on { att } else { rel };
                    w[0][i] *= self.gain;
                    w[1][i] *= self.gain;
                }
            }
            Fx::Squash | Fx::Maximise => {
                let sq = fx == Fx::Squash;
                let push = if sq { db(k.a * 30.0) } else { db(k.a) };
                let (att, rel) = if sq { (coef_ms(lerp(1.5, 18.0, k.c), sr), coef_ms(k.b, sr)) } else { (coef_ms(0.4, sr), coef_ms(k.b, sr)) };
                let make = if sq { 0.55 } else { 0.72 };
                if !self.ready {
                    self.gain = push;
                }
                for i in 0..n {
                    self.gain += (push - self.gain) * 0.004;
                    let push = self.gain;
                    let x = [w[0][i] * push, w[1][i] * push];
                    let p = x[0].abs().max(x[1].abs());
                    let e = &mut self.env[0];
                    let e = e.lp(p, if p > e.y { att } else { rel });
                    let g = if sq { (0.35 / e.max(0.35)).powf(0.92) } else { 0.9 / e.max(0.9) };
                    for ch in 0..2 {
                        w[ch][i] = 1.6 * sat(x[ch] * g / 1.6) * make * if sq { 1.5 } else { 1.0 };
                    }
                }
            }
            Fx::Multiband => {
                let [l, r] = w;
                self.bands.run(&mut l[..n], &mut r[..n], sr, k.a, k.b, k.c, 0.0);
            }
            Fx::Overkill => {
                let [l, r] = w;
                self.bands.run(&mut l[..n], &mut r[..n], sr, k.a, 35.0, k.c, k.b);
            }
            Fx::Transient => {
                let co = [coef_ms(0.6, sr), coef_ms(22.0, sr), coef_ms(30.0, sr), coef_ms(260.0, sr)];
                let s = coef_ms(0.5, sr);
                for i in 0..n {
                    let p = w[0][i].abs().max(w[1][i].abs());
                    for j in 0..3 {
                        let up = [co[0], co[1], co[0]][j];
                        let down = [co[2], co[2], co[3]][j];
                        let e = &mut self.env[j];
                        e.lp(p, if p > e.y { up } else { down });
                    }
                    let (f, m, t) = (self.env[0].y + 1e-5, self.env[1].y + 1e-5, self.env[2].y + 1e-5);
                    let hit = (f / m).log2().clamp(0.0, 3.0);
                    let tail = (t / f).log2().clamp(0.0, 4.0);
                    let g = 2f32.powf(hit * k.a * 1.6 + tail * k.b * 1.3).min(6.0);
                    self.gain += (g - self.gain) * s;
                    for ch in 0..2 {
                        w[ch][i] = 1.7 * sat(w[ch][i] * self.gain / 1.7);
                    }
                }
            }
            _ => {
                let s = coef_ms(2.0, sr);
                let e = 0.5 + 3.0 * k.c;
                for i in 0..n {
                    let p = ((c.beat + c.bps * i as f64) / k.b as f64).rem_euclid(1.0) as f32;
                    let t = 1.0 - k.a * (1.0 - p).powf(1.0 / e * 1.6).min(1.0) * smoothstep((1.0 - p) * 12.0);
                    self.gain += (t - self.gain) * s;
                    w[0][i] *= self.gain;
                    w[1][i] *= self.gain;
                }
            }
        }
        self.ready = true;
    }
}
