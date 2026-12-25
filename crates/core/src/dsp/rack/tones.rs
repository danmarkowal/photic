//! Rack effects that change pitch or move: phasers, shifters, modulation, harmony and vocoders.
use super::{Buf, Knobs};
use crate::dsp::tune::hz;
use crate::dsp::util::{coef_hz, coef_ms, db, lerp, osc, pan, sat, semi, DcBlock, Grains, Hilbert, Line, OnePole, Rng, Svf, SvfC};
use crate::dsp::Ctx;
use crate::fx::Fx;
use std::f32::consts::{PI, TAU};

const BANDS: usize = 20;
const VOICES: usize = 5;

pub struct Tones {
    line: [Line; 2],
    comb: Vec<Line>,
    comb_lp: [[OnePole; 2]; VOICES],
    comb_d: [f32; VOICES],
    ap: [[f32; 12]; 2],
    hil: [Hilbert; 2],
    fb: [f32; 2],
    ph: [f32; 8],
    grains: [[Grains; 3]; 2],
    svf: [[Svf; 24]; 2],
    ana: [Svf; BANDS],
    env: [f32; BANDS],
    lp: [[OnePole; 2]; 2],
    dc: [DcBlock; 2],
    flip: [f32; 2],
    was: bool,
    freq: f32,
    d: f32,
    rng: Rng,
}

impl Tones {
    pub fn new(sr: f32) -> Self {
        let line = || Line::new((sr * 1.4) as usize);
        Tones {
            line: [line(), line()],
            comb: (0..VOICES * 2).map(|_| Line::new((sr / 20.0) as usize)).collect(),
            comb_lp: Default::default(),
            comb_d: [0.0; VOICES],
            ap: [[0.0; 12]; 2],
            hil: Default::default(),
            fb: [0.0; 2],
            ph: [0.0; 8],
            grains: Default::default(),
            svf: Default::default(),
            ana: Default::default(),
            env: [0.0; BANDS],
            lp: Default::default(),
            dc: Default::default(),
            flip: [1.0; 2],
            was: false,
            freq: 0.0,
            d: 0.0,
            rng: Rng::new(29),
        }
    }
    pub fn reset(&mut self) {
        self.line.iter_mut().for_each(Line::clear);
        self.comb.iter_mut().for_each(Line::clear);
        self.comb_lp = Default::default();
        self.comb_d = [0.0; VOICES];
        self.ap = [[0.0; 12]; 2];
        self.hil = Default::default();
        self.fb = [0.0; 2];
        self.grains = Default::default();
        self.svf = Default::default();
        self.ana = Default::default();
        self.env = [0.0; BANDS];
        self.lp = Default::default();
        self.freq = 0.0;
        self.d = 0.0;
    }
    /// Advances phase accumulator `i` and returns it.
    #[inline]
    fn turn(&mut self, i: usize, by: f32) -> f32 {
        self.ph[i] += by;
        self.ph[i] -= self.ph[i].floor();
        self.ph[i]
    }
    pub fn run(&mut self, fx: Fx, w: &mut Buf, n: usize, c: &mut Ctx, k: &Knobs) {
        let sr = c.sr;
        let ms = sr * 0.001;
        let f = hz(k.a).clamp(0.5, sr * 0.45);
        if self.freq == 0.0 {
            self.freq = f;
        }
        self.freq += (f - self.freq) * 0.5;
        let f = self.freq;
        match fx {
            Fx::Phaser | Fx::PhaserDuo => {
                let stages = if fx == Fx::Phaser { 12 } else { 4 };
                let gap = 1.0 + k.c * if stages == 12 { 0.35 } else { 2.0 };
                let co: [[f32; 12]; 2] = std::array::from_fn(|ch| {
                    std::array::from_fn(|i| {
                        let x = f * gap.powf(i as f32 - stages as f32 * 0.5) * if ch == 0 { 0.94 } else { 1.06 };
                        let t = (PI * (x / sr).clamp(1e-4, 0.45)).tan();
                        (t - 1.0) / (t + 1.0)
                    })
                });
                let fb = k.b * 0.92;
                let make = 0.62 * (1.0 - 0.3 * fb.abs());
                for i in 0..n {
                    for ch in 0..2 {
                        let x = w[ch][i];
                        let mut y = x + sat(self.fb[ch] * fb);
                        for s in 0..stages {
                            let a = co[ch][s];
                            let o = a * y + self.ap[ch][s];
                            self.ap[ch][s] = y - a * o;
                            y = o;
                        }
                        self.fb[ch] = y;
                        w[ch][i] = (x + y) * make;
                    }
                }
            }
            Fx::Barber => {
                let sp = k.a * k.a.abs() * 6.0 / sr;
                let fb = k.b * 0.95;
                let d = (k.c * ms).max(4.0);
                if self.d == 0.0 {
                    self.d = d;
                }
                for i in 0..n {
                    self.d += (d - self.d) * 0.002;
                    let p = self.turn(0, sp);
                    for ch in 0..2 {
                        let x = w[ch][i];
                        // A single sideband shifter in the loop makes the teeth of the comb drift.
                        let (re, im) = self.hil[ch].run(self.line[ch].read(self.d));
                        let q = TAU * (p + ch as f32 * 0.25);
                        let y = re * q.cos() - im * q.sin();
                        self.line[ch].push(x + sat(y * fb));
                        w[ch][i] = (x + y) * 0.62;
                    }
                }
            }
            Fx::FreqShift => {
                let s = k.a * k.a.abs() * k.a.abs() * 4000.0;
                self.freq = s;
                let d = (k.c * ms).max(2.0);
                if self.d == 0.0 {
                    self.d = d;
                }
                for i in 0..n {
                    self.d += (d - self.d) * 0.001;
                    let p = self.turn(0, s / sr);
                    for ch in 0..2 {
                        let x = w[ch][i] + sat(self.line[ch].read(self.d) * k.b * 0.95);
                        let (re, im) = self.hil[ch].run(x);
                        let q = TAU * (p + ch as f32 * 0.25 * k.b);
                        let y = re * q.cos() - im * q.sin();
                        self.line[ch].push(y);
                        w[ch][i] = y;
                    }
                }
            }
            Fx::RingMod => {
                let hard = 1.0 + 12.0 * k.b * k.b;
                for i in 0..n {
                    for ch in 0..2 {
                        let det = 1.0 + (ch as f32 - 0.5) * 0.02 * k.c;
                        let p = self.turn(ch, f * det / sr);
                        let o = sat((TAU * p).sin() * hard);
                        w[ch][i] *= o * 1.35;
                    }
                }
            }
            Fx::Fm => {
                let hard = 1.0 + 10.0 * k.c * k.c;
                // Depth in milliseconds, held to a sensible number of octaves at any pitch.
                let dep = k.b * k.b * (900.0 / f).clamp(0.02, 9.0);
                if self.d == 0.0 {
                    self.d = dep;
                }
                for i in 0..n {
                    self.d += (dep - self.d) * 0.004;
                    let p = self.turn(0, f / sr);
                    let o = sat((TAU * p).sin() * hard) / sat(hard);
                    for ch in 0..2 {
                        self.line[ch].push(w[ch][i]);
                        w[ch][i] = self.line[ch].read((self.d * (1.02 + o) + 0.05) * ms);
                    }
                }
            }
            Fx::SelfFm => {
                let co = coef_hz(k.b, sr);
                let dep = k.a * k.a * 5.0;
                for i in 0..n {
                    self.d += (dep - self.d) * 0.004;
                    for ch in 0..2 {
                        let x = w[ch][i] + sat(self.fb[ch] * k.c * 0.8);
                        self.line[ch].push(x);
                        let m = self.lp[ch][0].lp(sat(x * 2.0), co);
                        let m = self.lp[ch][1].lp(m, co);
                        let y = self.line[ch].read((self.d * (1.02 + m) + 0.05) * ms);
                        self.fb[ch] = y;
                        w[ch][i] = y;
                    }
                }
            }
            Fx::PitchShift => {
                let ratio = semi(k.a);
                let len = (sr / k.b).min(sr * 0.3);
                let jit = k.c * 0.8;
                for i in 0..n {
                    for ch in 0..2 {
                        self.line[ch].push(w[ch][i]);
                        w[ch][i] = self.grains[ch][0].run(&self.line[ch], ratio, len, jit, &mut self.rng);
                    }
                }
            }
            Fx::Harmonise => {
                let t = &c.tune;
                let v: [f32; 3] = match k.a as usize {
                    0 => [0.0, t.degree(2), t.degree(4)],
                    1 => [t.degree(2), t.degree(4), t.degree(6)],
                    2 => [-5.0, 7.0, 12.0],
                    3 => [-12.0, 12.0, 24.0],
                    4 => [t.degree(1), t.degree(2), t.degree(3)],
                    _ => [-12.0, t.degree(2) + 12.0, 19.0],
                };
                let r = v.map(semi);
                let len = (sr / k.b).min(sr * 0.25);
                let g: [(f32, f32); 3] = [pan(-k.c), pan(k.c), pan(0.3 * k.c)];
                for i in 0..n {
                    let mut o = [w[0][i] * 0.55, w[1][i] * 0.55];
                    for ch in 0..2 {
                        self.line[ch].push(w[ch][i]);
                        for j in 0..3 {
                            let y = self.grains[ch][j].run(&self.line[ch], r[j], len, 0.12, &mut self.rng);
                            o[ch] += y * 0.5 * if ch == 0 { g[j].0 } else { g[j].1 };
                        }
                    }
                    w[0][i] = o[0];
                    w[1][i] = o[1];
                }
            }
            Fx::Octaver => {
                let co = coef_hz(170.0, sr);
                let (att, rel) = (coef_ms(4.0, sr), coef_ms(60.0, sr));
                for i in 0..n {
                    let m = (w[0][i] + w[1][i]) * 0.5;
                    let low = self.lp[0][0].lp(m, co);
                    let low = self.lp[0][1].lp(low, co);
                    let e = &mut self.lp[1][0];
                    let e = e.lp(low.abs(), if low.abs() > e.y { att } else { rel });
                    // Flips at the zero crossing, but only after a proper swing below it.
                    if low < -e * 0.3 {
                        self.was = true;
                    } else if self.was && low >= 0.0 {
                        self.was = false;
                        self.flip[0] = -self.flip[0];
                        if self.flip[0] > 0.0 {
                            self.flip[1] = -self.flip[1];
                        }
                    }
                    let s1 = self.flip[0] * low.abs();
                    let s2 = self.flip[1] * low.abs();
                    let sub = self.lp[1][1].lp(s1 * k.a * 2.2 + s2 * k.b * 2.4, co * 1.8);
                    for ch in 0..2 {
                        let x = w[ch][i];
                        let up = self.dc[ch].run(x.abs() * 1.8, 0.995);
                        w[ch][i] = x * 0.75 + sub * 1.6 + up * k.c;
                    }
                }
            }
            Fx::ChordFlange => {
                let mut rng = Rng::new(c.seed);
                let up = semi(48.0 * k.a);
                let bright = coef_hz(700.0 * 25f32.powf(k.c), sr);
                let lag = (1.0 - bright) / bright;
                let mut len = [0.0; VOICES];
                for (v, len) in len.iter_mut().enumerate() {
                    let f = hz(c.tune.chord(3, v, 3, &mut rng)) * up;
                    *len = (sr / f.clamp(24.0, 3500.0) - lag).max(1.5);
                    if self.comb_d[v] == 0.0 {
                        self.comb_d[v] = *len;
                    }
                }
                let g = 0.55 + 0.44 * k.b;
                let inp = (1.0 - g * g).sqrt() * 1.15;
                let slew = coef_ms(6.0, sr);
                let gains: [(f32, f32); VOICES] = std::array::from_fn(|v| pan([0.0, -0.7, 0.7, -0.35, 0.35][v]));
                for i in 0..n {
                    let x = [w[0][i], w[1][i]];
                    let mut o = [x[0] * 0.25, x[1] * 0.25];
                    for v in 0..VOICES {
                        self.comb_d[v] += (len[v] - self.comb_d[v]) * slew;
                        for ch in 0..2 {
                            let d = self.comb_d[v] * (1.0 + (ch as f32 - 0.5) * 0.004);
                            let l = &mut self.comb[v * 2 + ch];
                            let y = x[ch] * inp + g * self.comb_lp[v][ch].lp(l.read(d - 1.0), bright);
                            let y = if y.abs() > 1.5 { 1.5 * sat(y / 1.5) } else { y };
                            l.push(y);
                            o[ch] += y * 0.52 * if ch == 0 { gains[v].0 } else { gains[v].1 };
                        }
                    }
                    w[0][i] = o[0];
                    w[1][i] = o[1];
                }
            }
            Fx::Tones => {
                let mut rng = Rng::new(c.seed);
                let q = 12.0 * 25f32.powf(k.b);
                let mut co = [SvfC::new(100.0, 1.0, sr); 24];
                let mut g = [0.0; 24];
                for v in 0..6 {
                    let f = hz(c.tune.chord(3, v, k.a as i32 + 1, &mut rng));
                    for h in 0..4 {
                        let x = f * (h + 1) as f32;
                        co[v * 4 + h] = SvfC::new(x.min(sr * 0.4), q * (1.0 + h as f32 * 0.6), sr);
                        g[v * 4 + h] = if x < sr * 0.4 { (0.25 + 0.75 * k.c).powi(h as i32) * q.sqrt() * 0.42 } else { 0.0 };
                    }
                }
                for ch in 0..2 {
                    for x in &mut w[ch][..n] {
                        let i = *x;
                        let mut o = 0.0;
                        for v in 0..24 {
                            // Chord tones alternate sides, with a little of each in both.
                            let side = if (v / 4) & 1 == ch { 1.0 } else { 0.55 };
                            o += self.svf[ch][v].run(i, &co[v]).1 * g[v] * side;
                        }
                        *x = if o.abs() > 1.5 { 1.5 * sat(o / 1.5) } else { o };
                    }
                }
            }
            Fx::Vocoder | Fx::ChordVox => {
                let shift = semi(k.b);
                let q = 6.5;
                let mut a = [SvfC::new(100.0, 1.0, sr); BANDS];
                let mut b = a;
                for i in 0..BANDS {
                    let f = 90.0 * 100f32.powf(i as f32 / (BANDS - 1) as f32);
                    a[i] = SvfC::new(f.min(sr * 0.4), q, sr);
                    b[i] = SvfC::new((f * shift).min(sr * 0.42), q, sr);
                }
                let mut rng = Rng::new(c.seed);
                let notes = if fx == Fx::Vocoder { 1 } else { 4 };
                let inc: [f32; 4] = std::array::from_fn(|i| {
                    if notes == 1 { f / sr } else { hz(c.tune.chord(3, i, k.a as i32 + 1, &mut rng)) / sr }
                });
                let (att, rel) = (coef_ms(2.0, sr), coef_ms(28.0, sr));
                let g = 1.0 / (notes as f32).sqrt();
                let breath = 0.12 + 0.5 * (k.c - 0.6).max(0.0);
                for i in 0..n {
                    let m = (w[0][i] + w[1][i]) * 0.5;
                    let mut car = [0.0; 2];
                    for v in 0..notes {
                        for ch in 0..2 {
                            let dt = inc[v] * (1.0 + (ch as f32 - 0.5) * 0.006);
                            let p = self.turn(v * 2 + ch, dt);
                            // Saw into square into a thin pulse.
                            let saw = osc(2, p, dt);
                            let pw = lerp(0.5, 0.06, (k.c * 2.0 - 1.0).max(0.0));
                            let p2 = if p + pw >= 1.0 { p + pw - 1.0 } else { p + pw };
                            let pulse = (osc(2, p, dt) - osc(2, p2, dt)) * 1.1;
                            car[ch] += lerp(saw, pulse, (k.c * 2.0).min(1.0)) * g;
                        }
                    }
                    let hiss = self.rng.bi() * breath;
                    let mut o = [0.0; 2];
                    for j in 0..BANDS {
                        let e = (self.ana[j].run(m, &a[j]).1 * 2.6).abs();
                        self.env[j] += (e - self.env[j]) * if e > self.env[j] { att } else { rel };
                        let lift = 1.0 + 2.2 * (j as f32 / BANDS as f32);
                        for ch in 0..2 {
                            o[ch] += self.svf[ch][j].run(car[ch] + hiss * (0.4 + j as f32 * 0.12), &b[j]).1 * self.env[j] * lift;
                        }
                    }
                    for ch in 0..2 {
                        w[ch][i] = o[ch] * 2.4;
                    }
                }
            }
            Fx::Ensemble => {
                let slow = k.a / sr;
                for i in 0..n {
                    let p = self.turn(0, slow);
                    let q = self.turn(1, slow * 9.7);
                    let x = [w[0][i], w[1][i]];
                    self.line[0].push(x[0]);
                    self.line[1].push(x[1]);
                    let mut o = [0.0; 2];
                    for j in 0..3 {
                        let a = j as f32 / 3.0;
                        let m = (TAU * (p + a)).sin() * 2.6 + (TAU * (q + a)).sin() * 0.35;
                        let d = (7.5 + j as f32 * 1.7 + m * k.b) * ms;
                        let (l, r) = pan([-1.0, 0.0, 1.0][j] * k.c);
                        o[0] += self.line[0].read(d) * l;
                        o[1] += self.line[1].read(d * 1.03) * r;
                    }
                    w[0][i] = o[0] * 0.5 + x[0] * 0.2;
                    w[1][i] = o[1] * 0.5 + x[1] * 0.2;
                }
            }
            _ => {
                let co = SvfC::new(800.0, 0.6, sr);
                let drive = db(k.c * 20.0);
                for i in 0..n {
                    let horn = self.turn(0, k.a / sr);
                    let drum = self.turn(1, k.a * 0.83 / sr);
                    for ch in 0..2 {
                        let x = sat(w[ch][i] * drive) / drive.powf(0.7);
                        let (lo, _, _) = self.svf[ch][0].run(x, &co);
                        let hi = x - lo;
                        self.line[ch].push(hi);
                        self.comb[ch].push(lo);
                        let o = ch as f32 * 0.3;
                        let (a, b) = ((TAU * (horn + o)).sin(), (TAU * (drum + o)).sin());
                        let hi = self.line[ch].read((1.2 + 0.55 * k.b * a) * ms) * (1.0 - 0.55 * k.b * (0.5 + 0.5 * (TAU * (horn + o)).cos()));
                        let lo = self.comb[ch].read((1.6 + 0.35 * k.b * b) * ms) * (1.0 - 0.3 * k.b * (0.5 + 0.5 * (TAU * (drum + o)).cos()));
                        w[ch][i] = (hi * 1.25 + lo) * 1.1;
                    }
                }
            }
        }
    }
}
