//! BUFFER: records a slice of a millisecond to a second and loops it at any speed before taking a
//! new one. Short slices turn into pitched, robotic tones; tonality pulls those into key.
use super::util::{semi, smoothstep, Tape};
use super::{Ctx, Plain};
use crate::params::{Module, P};

pub struct Buffer {
    tape: Tape,
    start: f64,
    len: f64,
    rate: f64,
    pos: f64,
    left: f32,
    pan: f32,
}

impl Buffer {
    pub fn new(sr: f32) -> Self {
        Buffer { tape: Tape::new((sr * 8.0) as usize), start: 0.0, len: 1.0, rate: 1.0, pos: 0.0, left: 0.0, pan: 0.0 }
    }
    pub fn reset(&mut self) {
        self.tape.clear();
        self.left = 0.0;
    }
    /// Records without playing, while the module is off.
    pub fn record(&mut self, l: &[f32], r: &[f32]) {
        for i in 0..l.len() {
            self.tape.push(l[i], r[i]);
        }
    }
    fn capture(&mut self, c: &mut Ctx, p: &Plain) {
        let idx = (c.beat * 32.0) as i64;
        let mut r = c.step_rng(0xB0F, idx, 1.0 / 32.0);
        let wild = c.wild(p.get(P::BuChaos));
        let mut rate = p.get(P::BuRatio);
        let jump = c.tune.interval(1, p.get(P::BuJump) * c.chaos.min(1.0), &mut r);
        rate *= semi(jump);
        if r.chance(p.get(P::BuRev)) {
            rate = -rate;
        }
        if rate.abs() < 0.05 {
            rate = 0.05 * rate.signum();
        }
        let mut len = p.get(P::BuSize) * 0.001 * c.sr * (2.0f32).powf(r.bi() * 2.5 * wild);
        let f = rate.abs() * c.sr / len;
        if f > 28.0 {
            len = rate.abs() * c.sr / c.tune.snap_hz(f);
        }
        self.len = len.clamp(16.0, self.tape.len() as f32 * 0.4) as f64;
        self.rate = rate as f64;
        self.start = self.tape.now as f64 - self.len - 3.0;
        self.pos = 0.0;
        self.left = p.get(P::BuReps).round().max(1.0);
        self.pan = r.bi() * wild * 0.7;
        c.event(Module::Buffer, self.pan, jump + 12.0 * p.get(P::BuRatio).abs().max(0.1).log2(), 0.8, len * self.left / c.sr);
    }
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32], c: &mut Ctx, p: &Plain) {
        for i in 0..l.len() {
            self.tape.push(l[i], r[i]);
            if self.left <= 0.0 {
                self.capture(c, p);
            }
            let q = if self.rate < 0.0 { self.len - self.pos } else { self.pos };
            let x = self.tape.read(self.start + q);
            let fade = (c.sr as f64 * 0.0025).min(self.len * 0.22);
            let g = smoothstep((self.pos.min(self.len - self.pos) / fade) as f32);
            l[i] = x[0] * g * (1.0 - self.pan.max(0.0));
            r[i] = x[1] * g * (1.0 + self.pan.min(0.0));
            self.pos += self.rate.abs();
            if self.pos >= self.len {
                self.pos -= self.len;
                self.left -= 1.0;
                // Give up on a slice that has been looping for too long at a crawl.
                if self.tape.now as f64 - self.start > self.tape.len() as f64 * 0.9 {
                    self.left = 0.0;
                }
            }
        }
    }
}
