//! Rack effects that grab a moment and play it back differently: loops, stretching, tape and vinyl.
use super::{Buf, Knobs};
use crate::dsp::tune::hz;
use crate::dsp::util::{lerp, semi, smoothstep, Rng, Tape};
use crate::dsp::{Clock, Ctx};
use crate::fx::Fx;
use crate::params::Module;
use std::f32::consts::{PI, TAU};

/// One grabbed moment being played.
#[derive(Clone, Copy)]
struct Head {
    fx: Fx,
    /// Absolute time the grab began and how many samples have played since.
    start: f64,
    n: f64,
    /// Samples until the next grab.
    dur: f64,
    len: f64,
    /// Position inside the loop, or accumulated position for speed effects.
    p: f64,
    rate: f64,
    cycle: u32,
    fade: f64,
    gain: f32,
    pan: f32,
    back: bool,
    live: bool,
    seed: u32,
    base: f64,
}

pub struct TimeFx {
    tape: Tape,
    /// Nothing recorded before this may be played, since it belongs to an earlier sound.
    since: i64,
    clock: Clock,
    cur: Head,
    old: Head,
    x: f32,
    xinc: f32,
    rng: Rng,
    ph: f32,
    walk: [f32; 2],
    grain: [f64; 2],
    grain_n: [f64; 2],
}

const IDLE: Head = Head {
    fx: Fx::Gain, start: 0.0, n: 0.0, dur: 1.0, len: 1.0, p: 0.0, rate: 1.0, cycle: 0, fade: 1.0, gain: 1.0, pan: 0.0, back: false,
    live: true, seed: 0, base: 0.0,
};

/// Looped read whose end blends into what came just before the loop, so it closes without a click.
#[inline]
fn looped(tape: &Tape, start: f64, len: f64, q: f64, fade: f64, back: bool) -> [f32; 2] {
    let q = if back { len - q } else { q };
    let a = tape.read(start + q);
    let from = len - fade;
    if q > from {
        let b = tape.read(start + q - len);
        let g = smoothstep(((q - from) / fade) as f32);
        [lerp(a[0], b[0], g), lerp(a[1], b[1], g)]
    } else {
        a
    }
}

impl TimeFx {
    pub fn new(sr: f32) -> Self {
        TimeFx {
            tape: Tape::new((sr * 9.0) as usize),
            since: 0,
            clock: Clock::default(),
            cur: IDLE,
            old: IDLE,
            x: 1.0,
            xinc: 1.0,
            rng: Rng::new(33),
            ph: 0.0,
            walk: [0.0; 2],
            grain: [0.0; 2],
            grain_n: [0.0; 2],
        }
    }
    pub fn reset(&mut self) {
        self.since = self.tape.now;
        self.clock.reset();
        self.cur = IDLE;
        self.old = IDLE;
        self.x = 1.0;
    }
    pub fn record(&mut self, w: &Buf, n: usize) {
        for i in 0..n {
            self.tape.push(w[0][i], w[1][i]);
        }
    }

    fn head(&self, h: &mut Head, k: &Knobs, c: &Ctx) -> [f32; 2] {
        let now = (self.tape.now - 1) as f64;
        if h.live {
            return self.tape.at(self.tape.now - 1);
        }
        let floor = self.since as f64 + 4.0;
        let safe = |t: f64| t.clamp(floor.min(now - 2.0), now - 2.0);
        let out = match h.fx {
            Fx::LoopFree | Fx::LoopBeat | Fx::Pattern | Fx::Skip => {
                // The first pass is what is being played right now.
                let first = h.cycle == 0 && h.rate == 1.0 && !h.back;
                let (s, q) = if first { (h.start, h.p) } else { (h.base, h.p) };
                let fade = h.fade.min(h.len * 0.45).max(1.0);
                let y = if first {
                    self.tape.read(safe(s + q))
                } else {
                    looped(&self.tape, safe(s), h.len, q.rem_euclid(h.len), fade, h.back)
                };
                let g = h.gain;
                h.p += h.rate;
                if h.p >= h.len {
                    h.p -= h.len;
                    h.cycle += 1;
                    self.next_cycle(h, k, c);
                }
                [y[0] * g * (1.0 - h.pan.max(0.0)), y[1] * g * (1.0 + h.pan.min(0.0))]
            }
            Fx::Varispeed | Fx::Slow => {
                let y = self.tape.read(safe(h.start + h.p));
                h.p += h.rate;
                y
            }
            Fx::Reverse => {
                let y = self.tape.read(safe(h.start - h.p));
                h.p += h.rate;
                y
            }
            Fx::TapeStop => {
                let t = (h.n / (h.dur * k.a.max(0.05) as f64)).min(1.0) as f32;
                let v = (1.0 - t).powf(0.4 + 2.2 * k.c);
                let y = self.tape.read(safe(h.start + h.p));
                h.p += v as f64;
                let g = smoothstep(v * 7.0);
                [y[0] * g, y[1] * g]
            }
            Fx::SpinUp => {
                let t = (h.n / (h.dur * k.a.max(0.05) as f64)).min(1.0) as f32;
                let v = t.powf(0.4 + 2.2 * k.c);
                let y = self.tape.read(safe(h.start + h.p));
                h.p += v as f64;
                let g = smoothstep(v * 7.0);
                [y[0] * g, y[1] * g]
            }
            _ => self.tape.read(safe(now - h.len)),
        };
        h.n += 1.0;
        out
    }

    /// What a pattern does between one repeat and the next.
    fn next_cycle(&self, h: &mut Head, k: &Knobs, c: &Ctx) {
        h.base = h.start;
        if h.fx != Fx::Pattern {
            return;
        }
        let i = h.cycle as i32;
        let unit = k.b as f64 / c.bps.max(1e-9);
        match k.a as usize {
            1 => h.back = true,
            2 => h.back = i % 4 == 3,
            3 => h.back = i % 4 >= 2,
            4 => {
                h.back = i & 1 == 1;
                h.fade = h.len * 0.2;
            }
            5 => h.len = (h.len * 0.84).max(90.0),
            6 => h.len = (unit * 0.12 * 1.22f64.powi(i)).min(unit * 2.0).min(h.n.max(90.0)),
            7 => h.len = (unit * if i & 1 == 0 { 0.75 } else { 0.25 }).max(90.0).min(h.n.max(90.0)),
            8 => {
                let r = Rng::new(h.seed ^ (i as u32 * 77)).uni();
                h.len = (unit * [0.25, 0.5, 0.5, 1.0][(r * 3.99) as usize]).max(90.0).min(h.n.max(90.0));
                h.back = r > 0.7;
            }
            9 => h.rate = semi(c.tune.degree(i)).min(6.0) as f64,
            10 => h.rate = semi(c.tune.degree(-i)).max(0.12) as f64,
            11 => h.pan = if i & 1 == 0 { -0.85 } else { 0.85 },
            12 => h.rate = [1.0, 0.5, 2.0, 1.0][(i % 4) as usize],
            13 => h.len = (unit * [1.0, 2.0 / 3.0, 1.0 / 3.0, 1.0 / 3.0][(i % 4) as usize]).max(90.0).min(h.n.max(90.0)),
            _ => {}
        }
    }

    fn switch(&mut self, mut h: Head, fade: f64) {
        h.base = h.start;
        self.old = self.cur;
        self.cur = h;
        self.x = 0.0;
        self.xinc = 1.0 / fade.max(24.0) as f32;
    }

    pub fn run(&mut self, fx: Fx, w: &mut Buf, n: usize, c: &mut Ctx, k: &Knobs, me: Module) {
        let beat = 1.0 / c.bps.max(1e-9);
        let max = self.tape.len() as f64 * 0.45;
        // Which knob holds how often a new moment is grabbed.
        let grab = match fx {
            Fx::Pattern => k.c,
            Fx::Reverse => k.a,
            Fx::Shuffle => k.b,
            Fx::Skip => 0.5,
            _ => k.b,
        } as f64;
        if fx == Fx::Scratch {
            return self.scratch(w, n, c, k);
        }
        let hit = self.clock.tick(c, grab, 0.0, n);
        let ms = c.sr as f64 * 0.001;
        for i in 0..n {
            self.tape.push(w[0][i], w[1][i]);
            if let Some((at, idx)) = hit {
                if at == i {
                    let mut r = c.step_rng(0x71 + me as u32, idx, grab);
                    let mut h = Head { fx, live: false, start: (self.tape.now - 1) as f64, dur: (grab * beat).min(max), seed: r.next_u32(), ..IDLE };
                    let room = (self.tape.now - self.since) as f64;
                    let mut fade = ms * 4.0;
                    let mut on = true;
                    match fx {
                        Fx::LoopBeat => {
                            h.len = (k.a as f64 * beat).clamp(48.0, h.dur);
                            h.fade = ms + h.len * 0.45 * k.c as f64;
                        }
                        Fx::Pattern => {
                            h.len = (k.b as f64 * beat).clamp(90.0, h.dur);
                            h.fade = 2.0 * ms;
                            if k.a as usize == 1 || k.a as usize == 6 {
                                // These start from what has just been played.
                                h.back = k.a as usize == 1;
                                h.len = h.len.min(room - 8.0).max(48.0);
                            }
                        }
                        Fx::LoopFree => h.fade = ms * 0.2,
                        Fx::Varispeed | Fx::Slow => fade = ms * (2.0 + 40.0 * if fx == Fx::Slow { k.c as f64 } else { 0.1 }),
                        Fx::Reverse => {
                            h.rate = k.b as f64;
                            fade = ms * (4.0 + 60.0 * k.c as f64);
                        }
                        Fx::Shuffle => {
                            on = r.chance(c.wild(k.a));
                            h.len = h.dur * (1 + r.below(k.c as usize)) as f64;
                            while h.len > max || (h.len > room && h.len > h.dur) {
                                h.len -= h.dur;
                            }
                            on &= h.len > 1.0 && h.len < room;
                        }
                        Fx::Skip => {
                            on = r.chance(c.wild(k.a) * 0.8);
                            h.len = (k.b as f64 * ms * (0.6 + 0.8 * r.uni() as f64)).clamp(48.0, max);
                            h.fade = ms * 0.7;
                        }
                        _ => {}
                    }
                    if on {
                        c.event(me, r.bi() * 0.7, semi_of(h.rate), 0.8, (h.dur / c.sr as f64) as f32);
                        self.grain = [0.0; 2];
                        self.grain_n = [0.0, -1.0];
                        self.ph = 0.0;
                        self.switch(h, fade);
                    } else if !self.cur.live {
                        self.switch(IDLE, fade);
                    }
                }
            }
            match fx {
                Fx::LoopFree => {
                    let len = (c.sr / hz(k.a).max(0.5)) as f64;
                    self.cur.len = if self.cur.cycle == 0 { len.min(max) } else { len.min(self.cur.n.max(16.0)) };
                    self.cur.fade = (self.cur.len * (0.05 + 0.4 * k.c as f64)).max(4.0);
                }
                Fx::Varispeed => {
                    let v = &mut self.cur.rate;
                    *v += (k.a as f64 - *v) / (k.c as f64 * ms).max(1.0);
                }
                Fx::Slow => self.cur.rate = SPEED[(k.a as usize).min(7)],
                _ => {}
            }
            let y = if fx == Fx::Stretch {
                self.stretch(c, k)
            } else {
                let mut h = self.cur;
                let mut a = self.head(&mut h, k, c);
                self.cur = h;
                if fx == Fx::Skip && h.cycle > 0 && h.p < h.rate && k.c > 0.0 {
                    let pop = self.rng.bi() * k.c * c.env.min(0.6);
                    a = [a[0] + pop, a[1] + pop];
                }
                a
            };
            let y = if self.x < 1.0 {
                let mut h = self.old;
                let b = self.head(&mut h, k, c);
                self.old = h;
                let g = smoothstep(self.x);
                self.x += self.xinc;
                [lerp(b[0], y[0], g), lerp(b[1], y[1], g)]
            } else {
                y
            };
            w[0][i] = y[0];
            w[1][i] = y[1];
        }
    }

    /// Two overlapping grains whose starting point crawls through the grabbed moment.
    fn stretch(&mut self, c: &Ctx, k: &Knobs) -> [f32; 2] {
        let h = &mut self.cur;
        let now = (self.tape.now - 1) as f64;
        if h.live {
            return self.tape.at(self.tape.now - 1);
        }
        let len = (c.sr / k.c).max(32.0) as f64;
        let was = self.ph;
        self.ph += (1.0 / len) as f32;
        if self.ph >= 1.0 {
            self.ph -= 1.0;
            self.grain[0] = h.p;
            self.grain_n[0] = 0.0;
        } else if was < 0.5 && self.ph >= 0.5 {
            self.grain[1] = h.p;
            self.grain_n[1] = 0.0;
        }
        let q = if self.ph >= 0.5 { self.ph - 0.5 } else { self.ph + 0.5 };
        let mut y = [0.0; 2];
        for (j, p) in [self.ph, q].into_iter().enumerate() {
            if self.grain_n[j] < 0.0 {
                continue;
            }
            let s = (PI * p).sin();
            let x = self.tape.read((h.start + self.grain[j] + self.grain_n[j]).min(now - 2.0));
            self.grain_n[j] += 1.0;
            y[0] += x[0] * s * s;
            y[1] += x[1] * s * s;
        }
        // The very first half grain has no partner yet, so the live sound fills in.
        if h.n < len * 0.5 {
            let g = (PI * (h.n / len) as f32).cos().powi(2);
            let x = self.tape.at(self.tape.now - 1);
            y = [y[0] + x[0] * g, y[1] + x[1] * g];
        }
        h.p += k.a as f64;
        h.n += 1.0;
        y
    }

    fn scratch(&mut self, w: &mut Buf, n: usize, c: &mut Ctx, k: &Knobs) {
        let cyc = k.b as f64 * 2.0;
        let span = (k.a as f64 * k.a as f64 * k.b as f64 / c.bps.max(1e-9)).min(c.sr as f64 * 2.0);
        let hit = self.clock.tick(c, k.b as f64, 0.0, n);
        if let Some((_, idx)) = hit {
            let mut r = c.step_rng(0x5C, idx, k.b as f64);
            self.walk = [self.walk[1], r.uni()];
        }
        let slew = 1.0 - (-1.0 / (0.009 * c.sr)).exp();
        for i in 0..n {
            self.tape.push(w[0][i], w[1][i]);
            let p = ((c.beat + c.bps * i as f64) / cyc).rem_euclid(1.0) as f32;
            let (tri, sine) = (1.0 - (2.0 * p - 1.0).abs(), 0.5 - 0.5 * (TAU * p).cos());
            let lag = match k.c as usize {
                0 => sine,
                1 => smoothstep(tri),
                2 => smoothstep((tri * 2.0).min(1.0)),
                3 => (tri + 0.16 * (TAU * 3.0 * p).sin()).clamp(0.0, 1.0),
                _ => lerp(self.walk[0], self.walk[1], smoothstep((p * 2.0).fract())),
            };
            let room = (self.tape.now - self.since) as f64 - 4.0;
            let want = (lag as f64 * span).min(room.max(2.0));
            self.cur.len += (want - self.cur.len) * slew as f64;
            let y = self.tape.read((self.tape.now - 1) as f64 - self.cur.len.max(2.0));
            // The needle lifts for the push in a chirp.
            let cut = if k.c as usize == 2 { smoothstep((0.75 - p).abs() * 12.0) } else { 1.0 };
            w[0][i] = y[0] * cut;
            w[1][i] = y[1] * cut;
        }
    }
}

const SPEED: [f64; 8] = [1.0, 0.75, 2.0 / 3.0, 0.5, 1.0 / 3.0, 0.25, 1.0 / 6.0, 0.125];

fn semi_of(rate: f64) -> f32 {
    12.0 * (rate.abs().max(0.05) as f32).log2()
}
