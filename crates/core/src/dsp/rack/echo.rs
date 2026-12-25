//! Rack effects that repeat and reverberate.
use super::{Buf, Knobs};
use crate::dsp::util::{coef_hz, db, hash, lerp, pan, sat, semi, Grains, OnePole, Rng, Svf, SvfC};
use crate::dsp::Ctx;
use crate::fx::Fx;
use std::f32::consts::{PI, TAU};

/// A delay line that can forget its past at once: reads beyond what was written since the last
/// reset return silence, so nothing needs clearing on the audio thread.
struct Past {
    buf: Vec<f32>,
    mask: usize,
    pos: usize,
    filled: usize,
}
impl Past {
    fn new(min: usize) -> Self {
        let n = min.next_power_of_two();
        Past { buf: vec![0.0; n], mask: n - 1, pos: 0, filled: 0 }
    }
    fn len(&self) -> f32 {
        (self.mask - 4) as f32
    }
    fn forget(&mut self) {
        self.filled = 0;
    }
    #[inline]
    fn push(&mut self, x: f32) {
        self.pos = (self.pos + 1) & self.mask;
        self.buf[self.pos] = x;
        self.filled += 1;
    }
    #[inline]
    fn tap(&self, d: usize) -> f32 {
        if d >= self.filled { 0.0 } else { self.buf[self.pos.wrapping_sub(d) & self.mask] }
    }
    #[inline]
    fn read(&self, d: f32) -> f32 {
        let d = d.clamp(0.0, self.len());
        let i = d as usize;
        let f = d - i as f32;
        let (a, b) = (self.tap(i), self.tap(i + 1));
        a + (b - a) * f
    }
    /// Allpass diffuser of `d` samples.
    #[inline]
    fn diffuse(&mut self, x: f32, d: usize, g: f32) -> f32 {
        let z = self.tap(d - 1);
        let v = x - g * z;
        self.push(v);
        z + g * v
    }
}

const LENS: [f32; 8] = [29.7, 37.1, 41.1, 43.7, 53.3, 61.9, 71.7, 79.3];
const DIFF: [f32; 6] = [4.7, 7.9, 12.1, 17.3, 23.9, 31.3];
const BANDS: usize = 8;

pub struct Echo {
    line: [Past; 2],
    net: Vec<Past>,
    diff: Vec<Past>,
    damp: [OnePole; 8],
    low: [OnePole; 2],
    tone: [[OnePole; 2]; 2],
    svf: [[Svf; BANDS]; 2],
    grains: [Grains; 2],
    d: f32,
    /// The delay time before the last jump, and how far the crossfade to `d` has come.
    d0: f32,
    x: f32,
    ph: f32,
    slow: f32,
    fb: [f32; 2],
    held: [f32; 2],
    disp: [[f32; 28]; 2],
    rng: Rng,
}

impl Echo {
    pub fn new(sr: f32) -> Self {
        let ms = |x: f32| (x * 0.001 * sr) as usize + 16;
        Echo {
            line: [Past::new((sr * 4.2) as usize), Past::new((sr * 4.2) as usize)],
            net: LENS.iter().map(|l| Past::new(ms(l * 3.2))).collect(),
            diff: (0..12).map(|i| Past::new(ms(DIFF[i % 6] * 2.4))).collect(),
            damp: Default::default(),
            low: Default::default(),
            tone: Default::default(),
            svf: Default::default(),
            grains: Default::default(),
            d: 0.0,
            d0: 0.0,
            x: 1.0,
            ph: 0.0,
            slow: 0.0,
            fb: [0.0; 2],
            held: [0.0; 2],
            disp: [[0.0; 28]; 2],
            rng: Rng::new(41),
        }
    }
    pub fn reset(&mut self) {
        self.line.iter_mut().chain(&mut self.net).chain(&mut self.diff).for_each(Past::forget);
        self.damp = Default::default();
        self.low = Default::default();
        self.tone = Default::default();
        self.svf = Default::default();
        self.grains = Default::default();
        self.disp = [[0.0; 28]; 2];
        self.fb = [0.0; 2];
        self.held = [0.0; 2];
        self.d = 0.0;
        self.x = 1.0;
    }
    /// Darker below zero, thinner above.
    #[inline]
    fn colour(&mut self, ch: usize, x: f32, lp: f32, hp: f32) -> f32 {
        let y = self.tone[ch][0].lp(x, lp);
        self.tone[ch][1].hp(y, hp)
    }
    pub fn run(&mut self, fx: Fx, w: &mut Buf, n: usize, c: &mut Ctx, k: &Knobs) {
        let sr = c.sr;
        let ms = sr * 0.001;
        let tone = |t: f32| (coef_hz(9000.0 * 14f32.powf(t.min(0.0)), sr), coef_hz(70.0 * 25f32.powf(t.max(0.0)), sr));
        // Halve whatever does not fit until it does, which keeps it in time.
        let fit = |beats: f32| {
            let mut d = beats / c.bps.max(1e-9) as f32;
            while d > self.line[0].len() - 8.0 {
                d *= 0.5;
            }
            d
        };
        match fx {
            Fx::Delay | Fx::PingPong | Fx::FreeDelay | Fx::PitchDelay => {
                let d = match fx {
                    Fx::FreeDelay => k.a * ms,
                    Fx::PitchDelay => fit(k.c),
                    _ => fit(k.a),
                };
                let jump = fx != Fx::FreeDelay;
                if self.d == 0.0 {
                    self.d = d;
                } else if jump && (d - self.d).abs() > 1.0 && self.x >= 1.0 {
                    self.d0 = self.d;
                    self.d = d;
                    self.x = 0.0;
                }
                let (lp, hp) = tone(if fx == Fx::PitchDelay { -0.1 } else { k.c });
                let ratio = semi(k.a);
                let len = 55.0 * ms;
                let fb = k.b * 1.02;
                for i in 0..n {
                    if !jump {
                        self.d += (d - self.d) * 0.0002;
                    }
                    let mut y = [self.line[0].read(self.d), self.line[1].read(self.d)];
                    if self.x < 1.0 {
                        self.x += 1.0 / (0.015 * sr);
                        let g = smooth(self.x.min(1.0));
                        y = [0, 1].map(|ch| lerp(self.line[ch].read(self.d0), y[ch], g));
                    }
                    if fx == Fx::PitchDelay {
                        // Shift on the way in, so the first echo has moved already.
                        for ch in 0..2 {
                            y[ch] = self.shift(ch, ratio, len);
                        }
                    }
                    let (a, b) = if fx == Fx::PingPong {
                        ((w[0][i] + w[1][i]) * 0.7 + sat(y[1] * fb), sat(y[0] * fb.max(0.15)))
                    } else {
                        (w[0][i] + sat(y[0] * fb), w[1][i] + sat(y[1] * fb))
                    };
                    let (a, b) = (self.colour(0, a, lp, hp), self.colour(1, b, lp, hp));
                    self.line[0].push(a);
                    self.line[1].push(b);
                    w[0][i] = y[0];
                    w[1][i] = y[1];
                }
            }
            Fx::GhostDelay => {
                let goal = fit(k.a).min(self.line[0].len() * 0.48);
                if self.d == 0.0 {
                    (self.d, self.d0) = (goal, goal);
                }
                let (lp, hp) = tone(k.c);
                for i in 0..n {
                    // Two backward heads half a turn apart; a new size waits for its head to be silent.
                    self.ph += 1.0 / self.d;
                    if self.ph >= 1.0 {
                        self.ph -= 1.0;
                        self.d = goal;
                    }
                    self.x = if self.ph >= 0.5 { self.ph - 0.5 } else { self.ph + 0.5 };
                    if self.x < 1.0 / self.d {
                        self.d0 = self.d;
                    }
                    let mut y = [0.0; 2];
                    for (p, size) in [(self.ph, self.d), (self.x, self.d0)] {
                        let g = (PI * p).sin().powi(2);
                        for ch in 0..2 {
                            y[ch] += self.line[ch].read(2.0 * p * size + 1.0) * g;
                        }
                    }
                    for ch in 0..2 {
                        let x = self.colour(ch, w[ch][i] + sat(y[1 - ch] * k.b), lp, hp);
                        self.line[ch].push(x);
                        w[ch][i] = y[ch] * 1.15;
                    }
                }
            }
            Fx::BandDelay => {
                let mut co = [SvfC::new(100.0, 1.0, sr); BANDS];
                let mut d = [0.0; BANDS];
                let mut g = [(0.0, 0.0); BANDS];
                for j in 0..BANDS {
                    co[j] = SvfC::new((110.0 * 2f32.powf(j as f32 * 0.95)).min(sr * 0.4), 1.5, sr);
                    let o = match k.c as usize {
                        0 => j as f32,
                        1 => (BANDS - 1 - j) as f32,
                        2 => (hash(j as u32, c.seed) % 16) as f32 * 0.5,
                        _ => if j & 1 == 0 { j as f32 * 0.5 } else { (BANDS - 1 - j / 2) as f32 },
                    };
                    d[j] = o;
                    g[j] = pan(if j & 1 == 0 { -0.75 } else { 0.75 });
                }
                let gap = k.a * ms;
                self.d = if self.d == 0.0 { gap } else { self.d };
                for i in 0..n {
                    self.d += (gap - self.d) * 0.0006;
                    self.line[0].push(w[0][i] + sat(self.fb[1] * k.b));
                    self.line[1].push(w[1][i] + sat(self.fb[0] * k.b));
                    let mut o = [0.0; 2];
                    for j in 0..BANDS {
                        for ch in 0..2 {
                            let y = self.svf[ch][j].run(self.line[ch].read(d[j] * self.d + 1.0), &co[j]).1;
                            o[ch] += y * if ch == 0 { g[j].0 } else { g[j].1 };
                        }
                    }
                    self.fb = [o[0] * 0.85, o[1] * 0.85];
                    w[0][i] = o[0] * 0.95;
                    w[1][i] = o[1] * 0.95;
                }
            }
            Fx::Reflect => {
                const T: [f32; 12] = [0.083, 0.13, 0.211, 0.277, 0.34, 0.431, 0.5, 0.589, 0.683, 0.79, 0.887, 1.0];
                let (lp, hp) = tone(k.c);
                let size = k.a * ms;
                self.d = if self.d == 0.0 { size } else { self.d };
                let taps: [f32; 12] = std::array::from_fn(|j| {
                    (1.0 - 0.75 * T[j]) * smooth((k.b * 13.0 - j as f32).clamp(0.0, 1.0)) * if j % 3 == 1 { -1.0 } else { 1.0 }
                });
                let make = 1.0 / (1.0 + k.b * 11.0).sqrt() * 1.5;
                for i in 0..n {
                    let x = [w[0][i], w[1][i]];
                    self.line[0].push(x[0]);
                    self.line[1].push(x[1]);
                    let mut o = [0.0; 2];
                    self.d += (size - self.d) * 0.0006;
                    for (j, g) in taps.iter().enumerate() {
                        let ch = j & 1;
                        let a = T[j] * self.d;
                        o[0] += self.line[ch].read(a + 1.0) * g;
                        o[1] += self.line[1 - ch].read(a * 1.11 + 1.0) * g;
                    }
                    for ch in 0..2 {
                        w[ch][i] = self.colour(ch, o[ch], lp, hp) * make;
                    }
                }
            }
            Fx::Spring => {
                self.d = if self.d == 0.0 { k.a + 0.01 } else { self.d };
                let fb = 0.35 + 0.6 * k.b;
                let a = 0.35 + 0.4 * k.c;
                let lp = coef_hz(4200.0, sr);
                for i in 0..n {
                    self.d += (k.a + 0.01 - self.d) * 0.0005;
                    let d = [lerp(68.0, 24.0, self.d) * ms, lerp(79.0, 29.0, self.d) * ms];
                    for ch in 0..2 {
                        let back = self.line[ch].read(d[ch]);
                        let mut y = w[ch][i] * 0.8 - self.damp[ch].lp(back, lp) * fb;
                        // A long chain of allpasses lets the lows lag: that is the chirp.
                        for z in self.disp[ch].iter_mut() {
                            let o = a * y + *z;
                            *z = y - a * o;
                            y = o;
                        }
                        let y = self.low[ch].hp(sat(y), 0.012);
                        self.line[ch].push(y);
                        w[ch][i] = back * 1.5;
                    }
                }
            }
            _ => self.verb(fx, w, n, c, k),
        }
    }
    #[inline]
    fn shift(&mut self, ch: usize, ratio: f32, len: f32) -> f32 {
        // The same two-grain reader as elsewhere, but starting at the echo's age.
        let g = &mut self.grains[ch];
        let line = &self.line[ch];
        g.read_at(|d| line.read(d), self.d, ratio, len, |_| 0.0)
    }
    fn verb(&mut self, fx: Fx, w: &mut Buf, n: usize, c: &Ctx, k: &Knobs) {
        let sr = c.sr;
        let ms = sr * 0.001;
        // size, seconds, damping, diffusion, low cut
        let (size, t60, damp, diff, cut) = match fx {
            Fx::Hall => (1.0, k.a, 900.0 * 18f32.powf(k.b), 0.55, k.c),
            Fx::Void => (2.6, k.a, 350.0 * 30f32.powf(k.b), 0.45 + 0.32 * k.c, 60.0),
            _ => (k.a, 0.3 * 60f32.powf(k.b * 0.8), 5000.0 - 3200.0 * k.c, 0.6, 90.0),
        };
        if self.slow == 0.0 || self.d == 0.0 {
            self.slow = size;
            self.d = 1.0;
        }
        let lp = coef_hz(damp, sr);
        let hp = coef_hz(cut, sr);
        let lofi = fx == Fx::LofiVerb;
        let stages = if fx == Fx::Void { 6 } else { 4 };
        let hold = 1.0 + if lofi { k.c * 7.0 } else { 0.0 };
        let glide = if lofi { 0.0004 } else { 0.0001 };
        let g: [f32; 8] = std::array::from_fn(|j| 10f32.powf(-3.0 * LENS[j] * size * 0.001 / t60).min(0.9995));
        let make = match fx {
            Fx::Hall => 0.9 / (1.0 + 0.22 * t60.sqrt()),
            Fx::Void => 1.0 / (1.0 + 0.2 * t60.sqrt()),
            _ => 0.7,
        };
        for i in 0..n {
            self.slow += (size - self.slow) * glide;
            self.ph += 0.31 / sr;
            self.ph -= self.ph.floor();
            let mut x = [w[0][i], w[1][i]];
            for ch in 0..2 {
                x[ch] = self.low[ch].hp(x[ch], hp);
                for s in 0..stages {
                    let d = (DIFF[s] * ms * if ch == 0 { 1.0 } else { 1.13 } * if fx == Fx::Void { 2.0 } else { 1.0 }) as usize;
                    x[ch] = self.diff[ch * 6 + s].diffuse(x[ch], d.max(2), diff);
                }
            }
            let mut v = [0.0; 8];
            for j in 0..8 {
                let m = if lofi { 0.0 } else { (TAU * (self.ph + j as f32 * 0.125)).sin() * 0.22 };
                let y = self.net[j].read((LENS[j] * self.slow + m) * ms);
                v[j] = self.damp[j].lp(y, lp) * g[j];
            }
            let s = v.iter().sum::<f32>() * 0.25;
            for j in 0..8 {
                let y = x[j & 1] * 0.5 + v[j] - s;
                self.net[j].push(if lofi { sat(y) } else if y.abs() > 3.0 { 3.0 * sat(y / 3.0) } else { y });
            }
            let mut o = [v[0] - v[2] + v[4] - v[6], v[1] - v[3] + v[5] - v[7]];
            if lofi {
                self.held[0] += 1.0;
                if self.held[0] >= hold {
                    self.held[0] -= hold;
                    let q = db(-20.0 - 26.0 * (1.0 - k.c));
                    self.fb = o.map(|y| (y / q + self.rng.bi() * 0.3).round() * q);
                }
                o = self.fb;
            }
            w[0][i] = o[0] * make;
            w[1][i] = o[1] * make;
        }
    }
}

fn smooth(x: f32) -> f32 {
    x * x * (3.0 - 2.0 * x)
}
