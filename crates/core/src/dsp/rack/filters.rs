//! Rack effects that shape tone: ladders, state variable filters, combs and equalisers.
use super::{Buf, Knobs};
use crate::dsp::filter::{LEVELS, VOWELS};
use crate::dsp::tune::hz;
use crate::dsp::util::{coef_hz, db, lerp, sat, semi, Ladder, LadderC, Line, OnePole, Svf, SvfC};
use crate::dsp::Ctx;
use crate::fx::Fx;

pub struct Filters {
    lad: [Ladder; 2],
    svf: [[Svf; 6]; 2],
    one: [OnePole; 2],
    line: [Line; 2],
    fb: [OnePole; 2],
    d: f32,
}

impl Filters {
    pub fn new(sr: f32) -> Self {
        let line = || Line::new((sr / 14.0) as usize);
        Filters { lad: Default::default(), svf: Default::default(), one: Default::default(), line: [line(), line()], fb: Default::default(), d: 0.0 }
    }
    pub fn reset(&mut self) {
        self.lad = Default::default();
        self.svf = Default::default();
        self.one = Default::default();
        self.fb = Default::default();
        self.line.iter_mut().for_each(Line::clear);
        self.d = 0.0;
    }
    pub fn run(&mut self, fx: Fx, w: &mut Buf, n: usize, c: &Ctx, k: &Knobs) {
        let sr = c.sr;
        let f = hz(k.a).clamp(16.0, sr * 0.45);
        match fx {
            Fx::LadderLp | Fx::LadderHp | Fx::LadderBp | Fx::Acid => {
                let acid = fx == Fx::Acid;
                let co = LadderC::new(f, k.b * if acid { 3.97 } else { 3.95 }, sr);
                let drive = db(k.c * if acid { 30.0 } else { 24.0 });
                // Resonance eats the lows; give most of them back.
                let make = (1.0 + co_k(k.b) * 0.45) / drive.powf(0.72);
                let hc = coef_hz(90.0, sr);
                for ch in 0..2 {
                    for x in &mut w[ch][..n] {
                        let o = self.lad[ch].run(*x * drive, &co);
                        let y = match fx {
                            Fx::LadderLp => o[4],
                            Fx::LadderBp => 3.2 * (o[2] - 2.0 * o[3] + o[4]),
                            Fx::LadderHp => o[0] - 4.0 * o[1] + 6.0 * o[2] - 4.0 * o[3] + o[4],
                            // Three poles with the bass kept tight, then a little grit.
                            _ => {
                                let y = o[3] * 0.6 + o[4] * 0.6;
                                sat((y - self.one[ch].lp(y, hc) * 0.35) * 1.6) * 0.8
                            }
                        };
                        *x = y * make;
                    }
                }
            }
            Fx::MsLp | Fx::MsHp => {
                let co = SvfC::new(f, 0.6 + 24.0 * k.b * k.b, sr);
                let two = SvfC::new(f, 0.7, sr);
                let drive = db(k.c * 24.0);
                let make = 1.15 / drive.powf(0.75);
                for ch in 0..2 {
                    for x in &mut w[ch][..n] {
                        let (lo, _, hi) = self.svf[ch][0].run(sat(*x * drive * 0.7) * 1.3, &co);
                        self.svf[ch][0].clip(1.4);
                        *x = make * if fx == Fx::MsLp { sat(lo) * 1.05 } else { self.svf[ch][1].run(sat(hi), &two).2 };
                    }
                }
            }
            Fx::SteepLp | Fx::SteepHp => {
                const Q: [f32; 4] = [2.5629, 0.5098, 0.6013, 0.9];
                let stages = (k.c as usize).clamp(1, 4);
                let co: [SvfC; 4] = std::array::from_fn(|i| {
                    let q = if i == 0 { lerp(if stages == 4 { Q[0] } else { 0.75 }, 14.0, k.b * k.b) } else { Q[i] };
                    SvfC::new(f, q, sr)
                });
                let make = 1.0 / (1.0 + k.b * 0.9);
                for ch in 0..2 {
                    for x in &mut w[ch][..n] {
                        let mut y = *x;
                        for i in 0..stages {
                            let o = self.svf[ch][i].run(y, &co[i]);
                            y = if fx == Fx::SteepLp { o.0 } else { o.2 };
                        }
                        y *= make;
                        *x = if y.abs() > 1.5 { 1.5 * sat(y / 1.5) } else { y };
                    }
                }
            }
            Fx::Notches => {
                let count = (k.c as usize).clamp(1, 6);
                let gap = semi(3.0 + 24.0 * k.b);
                let co: [SvfC; 6] = std::array::from_fn(|i| {
                    SvfC::new((f * gap.powf(i as f32 - (count - 1) as f32 * 0.5)).clamp(20.0, sr * 0.45), 1.4, sr)
                });
                for ch in 0..2 {
                    for x in &mut w[ch][..n] {
                        for i in 0..count {
                            let (lo, _, hi) = self.svf[ch][i].run(*x, &co[i]);
                            *x = lo + hi;
                        }
                    }
                }
            }
            Fx::Dual => {
                let half = semi(1.0 + 30.0 * k.b);
                let q = 0.7 + 11.0 * k.c * k.c;
                let hi = SvfC::new((f / half).clamp(20.0, sr * 0.45), q, sr);
                let lo = SvfC::new((f * half).clamp(20.0, sr * 0.45), q, sr);
                for ch in 0..2 {
                    for x in &mut w[ch][..n] {
                        let y = self.svf[ch][0].run(*x, &hi).2;
                        let y = self.svf[ch][1].run(y, &lo).0;
                        *x = 1.4 * sat(y * 0.8);
                    }
                }
            }
            Fx::Formant => {
                let v = k.a * 4.0;
                let a = (v as usize).min(3);
                let t = v - a as f32;
                let q = 4.0 + 26.0 * k.b;
                let throat = semi(k.c);
                let mut co = [SvfC::new(500.0, 1.0, sr); 3];
                let mut lv = [0.0; 3];
                for i in 0..3 {
                    let f = VOWELS[a][i] * (VOWELS[a + 1][i] / VOWELS[a][i]).powf(t);
                    co[i] = SvfC::new((f * throat).min(sr * 0.4), q, sr);
                    lv[i] = lerp(LEVELS[a][i], LEVELS[a + 1][i], t) * q.sqrt() * 0.95;
                }
                for ch in 0..2 {
                    for x in &mut w[ch][..n] {
                        let i = *x;
                        *x = (0..3).map(|j| self.svf[ch][j].run(i, &co[j]).1 * lv[j]).sum();
                    }
                }
            }
            Fx::Comb | Fx::CombNeg => {
                let neg = fx == Fx::CombNeg;
                let bright = coef_hz(500.0 * 36f32.powf(k.c), sr);
                let lag = (1.0 - bright) / bright;
                // An inverted loop sounds an octave down, so halve it to stay on the note.
                let len = (sr / f * if neg { 0.5 } else { 1.0 } - lag).max(2.0);
                if self.d == 0.0 {
                    self.d = len;
                }
                let g = (0.3 + 0.69 * k.b).min(0.99) * if neg { -1.0 } else { 1.0 };
                let inp = (1.0 - g * g).sqrt() * 1.3;
                for i in 0..n {
                    self.d += (len - self.d) * 0.004;
                    for ch in 0..2 {
                        let y = w[ch][i] * inp + g * self.fb[ch].lp(self.line[ch].read(self.d - 1.0), bright);
                        let y = if y.abs() > 1.6 { 1.6 * sat(y / 1.6) } else { y };
                        self.line[ch].push(y);
                        w[ch][i] = y;
                    }
                }
            }
            Fx::Bell => {
                let co = SvfC::new(f, 0.4 * 40f32.powf(k.c), sr);
                let g = db(k.b) - 1.0;
                for ch in 0..2 {
                    for x in &mut w[ch][..n] {
                        *x += self.svf[ch][0].run(*x, &co).1 * g;
                        *x = if x.abs() > 1.5 { 1.5 * sat(*x / 1.5) } else { *x };
                    }
                }
            }
            _ => {
                let co = coef_hz(hz(k.b).min(sr * 0.4), sr);
                self.d = if self.d == 0.0 { k.a + 1e-6 } else { self.d };
                let from = self.d;
                self.d += (k.a - self.d) * 0.25;
                let (g0, g1) = (db(from), db(self.d));
                for ch in 0..2 {
                    for (i, x) in w[ch][..n].iter_mut().enumerate() {
                        let g = lerp(g0, g1, i as f32 / n as f32);
                        let lo = self.one[ch].lp(*x, co);
                        *x = lo / g + (*x - lo) * g;
                    }
                }
            }
        }
    }
}

fn co_k(b: f32) -> f32 {
    b * 4.0
}
