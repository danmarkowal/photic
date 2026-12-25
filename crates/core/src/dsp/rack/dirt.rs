//! Rack effects that damage the sound.
use super::{Buf, Knobs};
use crate::dsp::crush::shape;
use crate::dsp::tune::hz;
use crate::dsp::util::{coef_hz, coef_ms, db, lerp, smoothstep, DcBlock, Line, OnePole, Over, Rng, Svf, SvfC};
use crate::dsp::{Clock, Ctx};
use crate::fx::Fx;

pub struct Dirt {
    over: [Over; 2],
    dc: [DcBlock; 2],
    svf: [[Svf; 2]; 2],
    env: [OnePole; 2],
    held: [f32; 2],
    slew: [f32; 2],
    ph: f32,
    next: f32,
    drive: f32,
    rng: Rng,
    clock: Clock,
    gain: f32,
    open: f32,
    spark: [f32; 2],
    line: [Line; 2],
    /// Distortion model now and before, with the crossfade between them.
    model: [usize; 2],
    x: f32,
}

impl Dirt {
    pub fn new(sr: f32) -> Self {
        let line = || Line::new((sr * 0.07) as usize);
        Dirt {
            over: Default::default(),
            dc: Default::default(),
            svf: Default::default(),
            env: Default::default(),
            held: [0.0; 2],
            slew: [0.0; 2],
            ph: 0.0,
            next: 1.0,
            drive: 1.0,
            rng: Rng::new(17),
            clock: Clock::default(),
            gain: 1.0,
            open: 1.0,
            spark: [0.0; 2],
            line: [line(), line()],
            model: [0; 2],
            x: 1.0,
        }
    }
    pub fn reset(&mut self) {
        self.over = Default::default();
        self.dc = Default::default();
        self.svf = Default::default();
        self.env = Default::default();
        self.held = [0.0; 2];
        self.slew = [0.0; 2];
        self.gain = 1.0;
        self.open = 1.0;
        self.clock.reset();
        self.line.iter_mut().for_each(Line::clear);
    }
    /// Sample and hold at `hz`, with the edge placed between samples to keep aliasing musical.
    fn hold(&mut self, w: &mut Buf, i: usize, step: f32, dirt: f32, smooth: f32) {
        self.ph += 1.0;
        if self.ph >= self.next {
            self.ph -= self.next;
            self.held = [w[0][i], w[1][i]];
            self.next = (step * (1.0 + self.rng.bi() * 0.9 * dirt)).max(1.0);
        }
        let k = lerp(1.0, (2.0 / step).min(1.0), smooth);
        for ch in 0..2 {
            self.slew[ch] += (self.held[ch] - self.slew[ch]) * k;
            w[ch][i] = self.slew[ch];
        }
    }
    pub fn run(&mut self, fx: Fx, w: &mut Buf, n: usize, c: &mut Ctx, k: &Knobs) {
        let sr = c.sr;
        match fx {
            Fx::Distort => {
                let kind = k.b as usize;
                if kind != self.model[0] {
                    self.model = [kind, self.model[0]];
                    self.x = 0.0;
                }
                let was = self.model[1];
                let target = db(k.a);
                let make = db(-k.a * 0.42);
                let tc = SvfC::new(k.c.min(sr * 0.45), 0.707, sr);
                for i in 0..n {
                    self.drive += (target - self.drive) * 0.01;
                    let x = self.x;
                    self.x = (self.x + 1.0 / (0.004 * sr)).min(1.0);
                    for ch in 0..2 {
                        let y = self.over[ch].run(w[ch][i] * self.drive, |v| if x < 1.0 { lerp(shape(was, v), shape(kind, v), x) } else { shape(kind, v) });
                        let mut y = self.dc[ch].run(y, 0.9985) * make;
                        if k.c < 19_000.0 {
                            y = self.svf[ch][0].run(y, &tc).0;
                        }
                        w[ch][i] = y;
                    }
                }
            }
            Fx::Decimate => {
                let step = (sr / k.a).max(1.0);
                for i in 0..n {
                    self.hold(w, i, step, k.b, k.c);
                }
            }
            Fx::Bits => {
                let q = 2f32.powf(k.a - 1.0);
                let step = (sr / k.c).max(1.0);
                for i in 0..n {
                    for ch in 0..2 {
                        let x = w[ch][i];
                        w[ch][i] = match k.b as usize {
                            0 => (x * q).round() / q,
                            // The step grows with the level, so quiet tails stay clean.
                            1 => {
                                let s = q / (0.05 + self.env[ch].lp(x.abs(), 0.002)).max(1e-3) * 0.3;
                                (x * s).round() / s
                            }
                            2 => {
                                let y = x.signum() * (1.0 + 255.0 * x.abs().min(1.0)).ln() / 5.545;
                                let y = (y * q).round() / q;
                                y.signum() * ((y.abs() * 5.545).exp() - 1.0) / 255.0
                            }
                            _ => ((x * 2.0).clamp(-1.0, 1.0) * q).round() / q * 0.6,
                        };
                    }
                    if step > 1.01 {
                        self.hold(w, i, step, 0.0, 0.0);
                    }
                }
            }
            Fx::Burn => {
                let f = hz(k.b).min(sr * 0.4);
                let co = SvfC::new(f, 0.9, sr);
                let (att, rel) = (coef_ms(0.6, sr), coef_ms(60.0, sr));
                let odds = k.c * k.c * 900.0 / sr;
                let fall = (-1.0 / (0.0012 * sr)).exp();
                for i in 0..n {
                    for ch in 0..2 {
                        let x = w[ch][i];
                        let a = x.abs();
                        let e = self.env[ch].lp(a, if a > self.env[ch].y { att } else { rel });
                        if self.rng.chance(odds) {
                            self.spark[ch] = self.rng.bi() * (0.6 + e);
                        }
                        self.spark[ch] *= fall;
                        let noise = self.rng.bi() * 1.8 + self.spark[ch] * 6.0;
                        let y = self.svf[ch][0].run(noise * e, &co).1;
                        w[ch][i] = x * (1.0 - k.a * 0.6) + y * k.a * 1.8;
                    }
                }
            }
            Fx::Dropout => {
                if let Some((_, idx)) = self.clock.tick(c, k.b as f64, 0.0, n) {
                    let mut r = c.step_rng(0xD20, idx, k.b as f64);
                    let hit = r.chance(c.wild(k.a));
                    self.gain = if hit { [0.0, 0.0, 0.12, 0.3][r.below(4)] } else { 1.0 };
                    self.next = if hit || r.chance(k.c * 0.5) { lerp(3000.0, 700.0, r.uni() * k.c) } else { 20_000.0 };
                }
                self.ph += (self.next.max(300.0) - self.ph) * 0.2;
                let co = SvfC::new(self.ph.clamp(200.0, sr * 0.45), 0.7, sr);
                let s = coef_ms(2.0, sr);
                let odds = k.c * k.c * 14.0 / sr;
                for i in 0..n {
                    self.open += (self.gain - self.open) * s;
                    let pop = if self.rng.chance(odds) { self.rng.bi() * c.env.min(0.5) * 0.35 } else { 0.0 };
                    for ch in 0..2 {
                        w[ch][i] = self.svf[ch][0].run(w[ch][i] * smoothstep(self.open), &co).0 + pop;
                    }
                }
            }
            _ => {
                let bits = k.b as u32;
                let d = (k.c * 0.001 * sr).clamp(1.0, sr * 0.069);
                let tc = coef_hz(9000.0, sr);
                for i in 0..n {
                    for ch in 0..2 {
                        let x = w[ch][i];
                        self.line[ch].push(x);
                        let old = self.line[ch].read(d);
                        let p = (x.clamp(-1.0, 1.0) * 32767.0) as i32;
                        let q = (old.clamp(-1.0, 1.0) * 32767.0) as i32;
                        // Only the lower bits get mixed up, so the damage follows the level.
                        let e = self.env[ch].lp(x.abs().max(old.abs()), 0.003);
                        let mask = ((1i32 << (bits + 3).min(15)) - 1).min((e * 60_000.0) as i32);
                        let y = (p ^ (q & mask)) as f32 / 32767.0;
                        self.slew[ch] += (y - self.slew[ch]) * tc;
                        w[ch][i] = lerp(x, self.slew[ch], (k.a * 1.6).min(1.0));
                    }
                }
            }
        }
    }
}
