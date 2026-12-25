//! MOTION: chorus, flanger, phaser, unstable tape and five more ways to move.
use super::util::{coef_hz, lerp, sat, Line, OnePole, Rng};
use super::rack::{level::Level, tones::Tones, Buf, Knobs};
use super::{Ctx, Plain, BLOCK};
use crate::fx::Fx;
use crate::params::P;
use std::f32::consts::TAU;

pub struct Motion {
    line: [Line; 2],
    ph: f32,
    fb: [f32; 2],
    ap: [[f32; 6]; 2],
    rng: Rng,
    walk: [f32; 2],
    slow: [OnePole; 2],
    drop: f32,
    drop_s: f32,
    count: u32,
    depth: f32,
    center: f32,
    tones: Tones,
    level: Level,
    kind: usize,
}

impl Motion {
    pub fn new(sr: f32) -> Self {
        Motion {
            line: [Line::new((sr * 0.12) as usize), Line::new((sr * 0.12) as usize)],
            ph: 0.0,
            fb: [0.0; 2],
            ap: [[0.0; 6]; 2],
            rng: Rng::new(21),
            walk: [0.0; 2],
            slow: Default::default(),
            drop: 1.0,
            drop_s: 1.0,
            count: 0,
            depth: 0.0,
            center: 0.4,
            tones: Tones::new(sr),
            level: Level::new(sr),
            kind: 0,
        }
    }
    pub fn reset(&mut self) {
        self.line.iter_mut().for_each(Line::clear);
        self.fb = [0.0; 2];
        self.ap = [[0.0; 6]; 2];
        self.tones.reset();
        self.level.reset();
    }
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32], c: &mut Ctx, p: &Plain) {
        let kind = p.int(P::MoType);
        let rate = p.get(P::MoRate);
        let feed = p.get(P::MoFeed);
        if kind >= 4 {
            let n = l.len();
            if kind != self.kind {
                self.tones.reset();
                self.level.reset();
            }
            self.kind = kind;
            let mut w: Buf = [[0.0; BLOCK]; 2];
            w[0][..n].copy_from_slice(l);
            w[1][..n].copy_from_slice(r);
            let (depth, center) = (p.get(P::MoDepth), p.get(P::MoCenter));
            self.ph += rate * n as f32 / c.sr;
            self.ph -= self.ph.floor();
            let up = 0.5 - 0.5 * (TAU * self.ph).cos();
            let k = |a, b, c| Knobs { a, b, c };
            match kind {
                4 => self.tones.run(Fx::Barber, &mut w, n, c, &k((rate / 6.0).sqrt().min(1.0) * if feed < 0.0 { -1.0 } else { 1.0 }, 0.3 + 0.65 * depth, 0.4 + 9.0 * center * center)),
                5 => self.tones.run(Fx::Ensemble, &mut w, n, c, &k(rate, depth, 1.0)),
                6 => self.tones.run(Fx::Rotary, &mut w, n, c, &k(rate, depth, center * 0.6)),
                7 => self.level.run(Fx::Tremolo, &mut w, n, c, &k(rate, depth, center)),
                _ => self.tones.run(Fx::ChordFlange, &mut w, n, c, &k(depth * up, 0.6 + 0.38 * feed.abs(), 0.4 + 0.6 * center)),
            }
            l.copy_from_slice(&w[0][..n]);
            r.copy_from_slice(&w[1][..n]);
            return;
        }
        let ms = c.sr * 0.001;
        let inc = rate / c.sr;
        let wc = coef_hz(rate.max(0.3) * 2.0, c.sr);
        for i in 0..l.len() {
            self.depth += (p.get(P::MoDepth) - self.depth) * 0.002;
            self.center += (p.get(P::MoCenter) - self.center) * 0.002;
            let (depth, center) = (self.depth, self.center);
            self.ph += inc;
            self.ph -= self.ph.floor();
            if kind == 3 {
                if self.count == 0 {
                    // A new random destination a few times per cycle.
                    self.count = (c.sr / (rate.max(0.3) * 3.0)) as u32;
                    self.walk = [self.rng.bi(), self.rng.bi()];
                    self.drop = if self.rng.chance(depth * 0.22 * c.chaos) { lerp(1.0, 0.15, self.rng.uni()) } else { 1.0 };
                }
                self.count -= 1;
                self.drop_s += (self.drop - self.drop_s) * 0.002;
            }
            for (ch, x) in [&mut l[i], &mut r[i]].into_iter().enumerate() {
                let q = self.ph + ch as f32 * 0.25;
                let s = |o: f32| (TAU * (q + o)).sin();
                match kind {
                    0 => {
                        self.line[ch].push(*x + sat(self.fb[ch] * feed));
                        let base = 6.0 + center * 22.0;
                        let dep = depth * (2.0 + 5.0 * center) / (1.0 + rate * 0.35);
                        let mut y = 0.0;
                        for k in 0..3 {
                            let o = k as f32 / 3.0;
                            y += self.line[ch].read((base * (1.0 + 0.23 * k as f32) + dep * s(o)) * ms);
                        }
                        *x = y * 0.62;
                        self.fb[ch] = *x;
                    }
                    1 => {
                        self.line[ch].push(*x + sat(self.fb[ch] * feed));
                        let base = 0.25 + center * center * 9.0;
                        let y = self.line[ch].read((base * (1.0 + 0.95 * depth * s(0.0))).max(0.05) * ms);
                        *x = y;
                        self.fb[ch] = y;
                    }
                    2 => {
                        let f = 180.0 * 40f32.powf((center + 0.5 * depth * s(0.0)).clamp(0.0, 1.0));
                        let w = (std::f32::consts::PI * f / c.sr).tan();
                        let a = (w - 1.0) / (w + 1.0);
                        let mut y = *x + sat(self.fb[ch] * feed);
                        for z in self.ap[ch].iter_mut() {
                            let o = a * y + *z;
                            *z = y - a * o;
                            y = o;
                        }
                        *x = y;
                        self.fb[ch] = y;
                    }
                    _ => {
                        self.line[ch].push(*x);
                        let wow = self.slow[ch].lp(self.walk[0] * 0.8 + self.walk[ch] * 0.2, wc);
                        let flutter = (TAU * (q * 11.0)).sin() * 0.03;
                        let d = 22.0 + (wow + flutter) * depth * 20.0 / (0.6 + rate * 0.25);
                        *x = self.line[ch].read(d.max(0.2) * ms) * self.drop_s;
                    }
                }
            }
        }
    }
}
