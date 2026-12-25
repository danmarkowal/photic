//! SHATTER: a step sequencer that, with some probability per step, replaces the live signal with
//! a repeat, reverse, pitch jump, tape stop, time jump, chop, accelerating "zip", tuned buzz, stretch,
//! scratch, spin-up or a loop that turns, climbs or bounces with every pass.
use super::util::{hash, lerp, semi, smoothstep, Rng, Tape};
use super::{tune, Clock, Ctx, Plain};
use crate::params::{step, Module, DIV_BEATS, P};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Act {
    Live,
    Repeat,
    Reverse,
    Shift,
    Stop,
    Jump,
    Chop,
    Zip,
    Buzz,
    Stretch,
    Scratch,
    Spin,
    Flip,
}

#[derive(Clone, Copy)]
struct Voice {
    act: Act,
    start: i64,
    n: f64,
    dur: f64,
    len: f64,
    rate: f64,
    rev: bool,
    /// Gain per repeat.
    decay: f32,
    fade: f64,
    gain: [f32; 2],
    // Loop state
    cycle: u32,
    p: f64,
    pos: f64,
    shrink: f64,
    amp: f32,
    /// What a [`Act::Flip`] loop does on every pass: 0 turn, 1 climb, 2 bounce.
    style: u8,
    climb: f64,
}

impl Voice {
    fn live() -> Self {
        Voice {
            act: Act::Live,
            start: 0,
            n: 0.0,
            dur: 1.0,
            len: 1.0,
            rate: 1.0,
            rev: false,
            decay: 1.0,
            fade: 1.0,
            gain: [1.0; 2],
            cycle: 0,
            p: 0.0,
            pos: 0.0,
            shrink: 1.0,
            amp: 1.0,
            style: 0,
            climb: 1.0,
        }
    }
    #[inline]
    fn next(&mut self, tape: &Tape) -> [f32; 2] {
        let now = tape.now - 1;
        let s = self.start as f64;
        let (x, g) = match self.act {
            Act::Live => return tape.at(now),
            Act::Repeat | Act::Zip | Act::Buzz | Act::Flip => {
                let straight = self.cycle == 0 && self.rate == 1.0 && !self.rev;
                let base = if self.cycle == 0 && !straight { s - self.len } else { s };
                let q = (self.p * self.rate).rem_euclid(self.len);
                let q = if self.rev { self.len - q } else { q };
                let fade = self.fade.min(self.len * 0.25);
                let out = ((self.len - self.p) / fade).min(1.0);
                let inn = if self.cycle == 0 { 1.0 } else { (self.p / fade).min(1.0) };
                let g = smoothstep(out.min(inn) as f32) * self.amp;
                let x = tape.read((base + q).min(now as f64 - 2.0));
                self.p += 1.0;
                if self.p >= self.len {
                    self.p -= self.len;
                    self.cycle += 1;
                    self.amp *= self.decay;
                    self.len = (self.len * self.shrink).max(64.0);
                    if self.act == Act::Flip {
                        match self.style {
                            0 => self.rev = !self.rev,
                            1 => self.rate = (self.rate * self.climb).clamp(0.2, 5.0),
                            _ => self.gain.swap(0, 1),
                        }
                    }
                }
                (x, g)
            }
            Act::Reverse => (tape.read(s - self.n), 1.0),
            Act::Shift => {
                let lead = if self.rate > 1.0 { self.dur * (self.rate - 1.0) } else { 0.0 };
                (tape.read((s - lead + self.n * self.rate).min(now as f64 - 2.0)), 1.0)
            }
            Act::Stop => {
                let t = (1.0 - self.n / self.dur).max(0.0);
                self.pos += t.powf(1.4);
                (tape.read((s + self.pos).min(now as f64 - 2.0)), smoothstep(t as f32 * 6.0))
            }
            Act::Jump => (tape.at(now - self.len as i64), 1.0),
            Act::Stretch => {
                // Two grains whose origin crawls; everything follows from how long it has played.
                let t = self.len;
                let mut y = [0.0; 2];
                for m in [self.n, self.n + t * 0.5] {
                    let (j, q) = ((m / t).floor(), (m / t).fract());
                    let born = (j * t - (m - self.n)).max(0.0);
                    let g = (std::f64::consts::PI * q).sin().powi(2) as f32;
                    let x = tape.read((s + born * self.rate + (self.n - born)).min(now as f64 - 2.0));
                    y = [y[0] + x[0] * g, y[1] + x[1] * g];
                }
                (y, 1.0)
            }
            Act::Scratch => {
                let p = self.n / self.len * std::f64::consts::TAU;
                let lag = self.pos * (0.5 - 0.5 * p.cos());
                (tape.read(now as f64 - 2.0 - lag), 1.0)
            }
            Act::Spin => {
                let d = self.dur * 0.65;
                let p = if self.n < d { self.n * self.n / (2.0 * d) } else { self.n - d * 0.5 };
                (tape.read((s + p).min(now as f64 - 2.0)), smoothstep((self.n / d) as f32 * 6.0))
            }
            Act::Chop => {
                let p = self.n.rem_euclid(self.len);
                let on = self.len * 0.5;
                let g = (p / self.fade).min((on - p) / self.fade).clamp(0.0, 1.0);
                (tape.at(now), smoothstep(g as f32))
            }
        };
        self.n += 1.0;
        [x[0] * g * self.gain[0], x[1] * g * self.gain[1]]
    }
}

pub struct Shatter {
    tape: Tape,
    clock: Clock,
    cur: Voice,
    old: Voice,
    /// Crossfade progress 0..1
    x: f32,
    xinc: f32,
    /// Steps the current event still lasts.
    hold: u32,
    /// Latest step for the UI.
    pub step: usize,
}

impl Shatter {
    pub fn new(sr: f32) -> Self {
        Shatter {
            tape: Tape::new((sr * 18.0) as usize),
            clock: Clock::default(),
            cur: Voice::live(),
            old: Voice::live(),
            x: 1.0,
            xinc: 1.0,
            hold: 0,
            step: 0,
        }
    }
    pub fn reset(&mut self) {
        self.tape.clear();
        self.cur = Voice::live();
        self.old = Voice::live();
        self.clock.reset();
    }
    /// Records without playing, while the module is off.
    pub fn record(&mut self, l: &[f32], r: &[f32]) {
        for i in 0..l.len() {
            self.tape.push(l[i], r[i]);
        }
    }
    fn switch(&mut self, v: Voice, fade: f32) {
        self.old = self.cur;
        self.cur = v;
        self.x = 0.0;
        self.xinc = 1.0 / fade.max(8.0);
    }
    fn plan(&mut self, c: &mut Ctx, p: &Plain, idx: i64) {
        let div = DIV_BEATS[p.int(P::ShRate)];
        let mut r: Rng = c.step_rng(0x51, idx, div);
        let len = p.int(P::ShLen).max(1) as i64;
        let k = match p.int(P::ShDir) {
            0 => idx.rem_euclid(len),
            1 => len - 1 - idx.rem_euclid(len),
            2 => {
                let m = (2 * len - 2).max(1);
                let q = idx.rem_euclid(m);
                if q < len { q } else { m - q }
            }
            _ => (hash(idx as u32, c.seed) as i64).rem_euclid(len),
        } as usize;
        self.step = k;
        let fade = p.get(P::ShSmooth) * 0.001 * c.sr;
        let hit = r.chance(p.get(P::ShProb) * p.0[step(k)]);
        if self.hold > 0 && !hit {
            self.hold -= 1;
            return;
        }
        self.hold = 0;
        let mut act = Act::Live;
        if hit {
            let w = [
                (Act::Repeat, P::ShRepeat),
                (Act::Reverse, P::ShReverse),
                (Act::Shift, P::ShShift),
                (Act::Stop, P::ShStop),
                (Act::Jump, P::ShJump),
                (Act::Chop, P::ShGate),
                (Act::Zip, P::ShZip),
                (Act::Buzz, P::ShBuzz),
                (Act::Stretch, P::ShStretch),
                (Act::Scratch, P::ShScratch),
                (Act::Spin, P::ShSpin),
                (Act::Flip, P::ShFlip),
            ];
            let total: f32 = w.iter().map(|(_, q)| p.get(*q)).sum();
            let mut t = r.uni() * total;
            for (a, q) in w {
                t -= p.get(q);
                if t < 0.0 {
                    act = a;
                    break;
                }
            }
        }
        if act == Act::Live {
            if self.cur.act != Act::Live {
                self.switch(Voice::live(), fade);
            }
            return;
        }
        let beat = 1.0 / c.bps.max(1e-9);
        let dur = div * beat;
        // Vary the slice by whole musical subdivisions so it always stays in time.
        let base = DIV_BEATS[p.int(P::ShSize)].min(div);
        let vary = c.wild(p.get(P::ShVary));
        let mult = if r.chance(vary) { [0.25, 0.5, 0.5, 1.5, 2.0, 2.0 / 3.0][r.below(6)] } else { 1.0 };
        let mut slice = (base * mult).min(div) * beat;
        let range = p.get(P::ShPitch);
        let mut semis = 0.0;
        let mut v = Voice::live();
        match act {
            Act::Repeat => {
                if r.chance(p.get(P::ShShift) * 0.4) {
                    semis = c.tune.interval(1, range, &mut r);
                }
                v.rev = r.chance(p.get(P::ShReverse) * 0.35);
            }
            Act::Shift => {
                semis = c.tune.interval(1, range, &mut r);
                if semis == 0.0 {
                    semis = if r.chance(0.5) { 12.0 } else { -12.0 };
                }
            }
            // Stay within the last bar, so nothing old resurfaces after the music stops.
            Act::Jump => slice = dur * (1 + r.below((4.0 / div).clamp(1.0, 7.0) as usize)) as f64,
            Act::Zip => {
                v.shrink = lerp(0.62, 0.93, r.uni()) as f64;
                slice = slice.max(beat * 0.0625);
            }
            Act::Buzz => {
                let f = tune::hz(c.tune.hop(1, 2 + r.below(3) as i32, &mut r));
                slice = c.sr as f64 / f as f64;
            }
            Act::Flip => {
                v.style = r.below(3) as u8;
                v.climb = semi(c.tune.degree(if r.chance(0.6) { 1 } else { -1 }).clamp(-12.0, 12.0)) as f64;
            }
            Act::Stretch => slice = c.sr as f64 * [0.02, 0.045, 0.08][r.below(3)],
            Act::Scratch => slice = dur / [1.0, 2.0, 1.5][r.below(3)],
            _ => {}
        }
        // Long history reads must stay inside the tape.
        let max = self.tape.len() as f64 * 0.45;
        v.act = act;
        v.start = self.tape.now;
        v.dur = dur.min(max);
        v.len = slice.clamp(48.0, max);
        v.rate = semi(semis) as f64;
        match act {
            Act::Stretch => v.rate = [0.5, 0.33, 0.25, 0.12][r.below(4)],
            Act::Scratch => v.pos = (v.len * (0.2 + 0.5 * r.uni() as f64)).min(c.sr as f64 * 0.6),
            _ => {}
        }
        v.fade = fade as f64;
        v.decay = 1.0 - p.get(P::ShDecay) * if act == Act::Buzz { 0.05 } else { 0.55 };
        let pan = r.bi() * c.wild(p.get(P::ShPan));
        let pan = if act == Act::Flip && v.style == 2 { if pan < 0.0 { -0.9 } else { 0.9 } } else { pan };
        v.gain = [1.0 - pan.max(0.0) * 0.85, 1.0 + pan.min(0.0) * 0.85];
        if r.chance(0.18 * c.chaos) && act != Act::Stop {
            self.hold = 1;
            v.dur = (v.dur * 2.0).min(max);
        }
        c.event(Module::Shatter, pan, semis, 1.0, dur as f32 / c.sr);
        self.switch(v, fade);
    }
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32], c: &mut Ctx, p: &Plain) {
        let n = l.len();
        let div = DIV_BEATS[p.int(P::ShRate)];
        let hit = self.clock.tick(c, div, p.get(P::ShSwing), n);
        for i in 0..n {
            if let Some((at, idx)) = hit {
                if at == i {
                    self.plan(c, p, idx);
                }
            }
            self.tape.push(l[i], r[i]);
            let a = self.cur.next(&self.tape);
            if self.x < 1.0 {
                let b = self.old.next(&self.tape);
                let g = smoothstep(self.x);
                l[i] = lerp(b[0], a[0], g);
                r[i] = lerp(b[1], a[1], g);
                self.x += self.xinc;
            } else {
                l[i] = a[0];
                r[i] = a[1];
            }
        }
    }
}
