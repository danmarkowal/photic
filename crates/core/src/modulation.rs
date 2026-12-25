//! LFOs, envelope followers, random generators, step sequencers and the modulation matrix.
use crate::dsp::util::{hash, lerp, Rng};
use crate::dsp::{Clock, Ctx, Plain};
use crate::params::*;
use std::f32::consts::TAU;

pub const N_SRC: usize = 23;

#[derive(Clone, Copy, Default)]
struct Lfo {
    ph: f64,
    cycle: i64,
}

/// Hits spread evenly over eight steps, each ringing out until the next.
fn euclid(k: usize, p: f32) -> f32 {
    let x = p * 8.0;
    let since = |s: i32| (0..8).find(|d| ((s - d).rem_euclid(8) as usize * k) % 8 < k).unwrap_or(0) as f32;
    let t = since(x as i32) + x.fract();
    2.0 * (-1.6 * t).exp() - 1.0
}
/// Value of a wave at phase `p`. `a` and `b` are the random values of this cycle and the next, and
/// `seed` fixes the notes of the arpeggio shapes.
pub fn wave(kind: usize, p: f32, pw: f32, a: f32, b: f32, seed: u32) -> f32 {
    let tri = if p < pw { p / pw } else { (1.0 - p) / (1.0 - pw) } * 2.0 - 1.0;
    let sine = (TAU * p).sin();
    let fold = |x: f32| (x * 3.5).sin();
    match kind {
        0 => sine,
        1 => tri,
        2 => 2.0 * p - 1.0,
        3 => 1.0 - 2.0 * p,
        4 => if p < pw { 1.0 } else { -1.0 },
        5 => b,
        6 => lerp(a, b, p * p * (3.0 - 2.0 * p)),
        7 => (p * 4.0).floor() / 1.5 - 1.0,
        8 => (p * 8.0).floor() / 3.5 - 1.0,
        9 => (TAU * p * 8.0).sin() * (1.0 - p),
        10 => (TAU * p * 8.0).sin() * p,
        11 => 2.0 * (-6.0 * p).exp() - 1.0,
        12 => 2.0 * (-9.0 * ((p * 2.0).fract())).exp() * if p < 0.5 { 1.0 } else { 0.55 } - 1.0,
        13 => fold(sine),
        14 => fold(tri),
        15 => euclid(3, p),
        16 => euclid(5, p),
        17 => euclid(7, p),
        // Repeats that get faster and faster.
        18 => 1.0 - 2.0 * (8f32.powf(p) * 8.0 / 7.0).fract(),
        19 => {
            let q = 1.0 - p;
            2.0 * ((2f32.powf(4.0 * q) * TAU * 0.5).sin().abs() * q.powf(0.7)) - 1.0
        }
        20 => 2.0 * p * p * p - 1.0,
        21 => {
            let x = p * 8.0;
            let up = x.floor() / 7.0;
            2.0 * (up + if x as i32 & 1 == 0 { 0.0 } else { -0.3 }).clamp(0.0, 1.0) - 1.0
        }
        22 | 23 => {
            let n = if kind == 22 { 8.0 } else { 16.0 };
            (hash(hash(seed, 0xA7), (p * n) as u32) & 0xffff) as f32 / 32768.0 - 1.0
        }
        // SWEEP: falls fast and settles, the classic colour bass gesture.
        24 => 2.0 * (1.0 - p).powi(5) - 1.0,
        _ => if (p * 8.0).fract() < pw { 1.0 } else { -1.0 },
    }
}

/// One cycle of a wave shape for drawing. `p` in 0..1.
pub fn preview(kind: usize, p: f32, pw: f32) -> f32 {
    let r = |i: u32| (hash(i, 7) & 0xffff) as f32 / 32768.0 - 1.0;
    let k = (p * 4.0).floor();
    match kind {
        5 => r(k as u32),
        6 => wave(6, p * 4.0 - k, pw, r(k as u32), r(k as u32 + 1), 1),
        _ => wave(kind, p, pw, 0.0, 0.0, 1),
    }
}

#[derive(Clone, Copy, Default)]
struct Rnd {
    clock: Clock,
    target: f32,
    y: f32,
}
#[derive(Clone, Copy, Default)]
struct Seq {
    clock: Clock,
    step: usize,
    y: f32,
}

pub struct Modulation {
    lfo: [Lfo; N_LFO],
    env: [f32; N_ENV],
    rnd: [Rnd; N_RND],
    seq: [Seq; N_SEQ],
    pulse: f32,
    /// Current value of every entry in [`SOURCES`].
    pub src: [f32; N_SRC],
    norm: Box<Values>,
    plain: Box<Values>,
}

impl Default for Modulation {
    fn default() -> Self {
        Self::new()
    }
}

impl Modulation {
    pub fn new() -> Self {
        Modulation {
            lfo: Default::default(),
            env: [0.0; N_ENV],
            rnd: Default::default(),
            seq: Default::default(),
            pulse: 0.0,
            src: [0.0; N_SRC],
            norm: Box::new([f32::NAN; N_PARAMS]),
            plain: Box::new([0.0; N_PARAMS]),
        }
    }
    pub fn seq_step(&self, i: usize) -> usize {
        self.seq[i].step
    }
    /// Advances every source by one block. `p` holds the previous block's modulated values, so
    /// sources can modulate each other.
    pub fn update(&mut self, c: &mut Ctx, p: &Plain, peak: f32, n: usize, keytrack: f32, grid: (f32, f32)) {
        let dt = n as f64 / c.sr as f64;
        for i in 0..N_LFO {
            let s = &mut self.lfo[i];
            let sync = p.0[lfo(i, 1)] as usize;
            if sync == 0 {
                s.ph += p.0[lfo(i, 0)] as f64 * dt;
            } else {
                s.ph = c.beat / DIV_BEATS[sync - 1];
            }
            let cyc = s.ph.floor();
            s.cycle = cyc as i64;
            let r = |k: i64| {
                let k = match c.loop_mode {
                    crate::dsp::LoopMode::Beats(b) if sync > 0 => {
                        k.rem_euclid((b / DIV_BEATS[sync - 1]).ceil().max(1.0) as i64)
                    }
                    _ => k,
                };
                Rng::new(hash(hash(c.seed, 40 + i as u32), k as u32)).bi()
            };
            let kind = p.0[lfo(i, 2)] as usize;
            self.src[1 + i] = wave(kind, (s.ph - cyc) as f32, p.0[lfo(i, 3)], r(s.cycle), r(s.cycle + 1), c.seed + i as u32);
        }
        for i in 0..N_ENV {
            let x = (peak * crate::dsp::util::db(p.0[env(i, 0)])).min(1.0);
            let ms = p.0[env(i, if x > self.env[i] { 1 } else { 2 })];
            self.env[i] += (x - self.env[i]) * (1.0 - (-(dt as f32) / (ms * 0.001)).exp());
            self.src[5 + i] = self.env[i];
        }
        for i in 0..N_RND {
            let k = p.0[rnd(i, 0)] as usize;
            let hit = if k == 0 {
                c.onset.then_some((c.rng.next_u32() as i64, 0.25))
            } else {
                self.rnd[i].clock.tick(c, DIV_BEATS[k - 1], 0.0, n).map(|(_, x)| (x, DIV_BEATS[k - 1]))
            };
            if let Some((idx, div)) = hit {
                let mut r = c.step_rng(60 + i as u32, idx, div);
                if r.chance(p.0[rnd(i, 2)]) {
                    self.rnd[i].target = r.bi();
                }
            }
            let smooth = p.0[rnd(i, 1)];
            let k = 1.0 - (-(dt as f32) / (0.001 + smooth * smooth * 0.8)).exp();
            self.rnd[i].y += (self.rnd[i].target - self.rnd[i].y) * k;
            self.src[7 + i] = self.rnd[i].y * c.chaos.min(1.6);
        }
        for i in 0..N_SEQ {
            let div = DIV_BEATS[p.0[seq(i, 0)] as usize];
            if let Some((_, k)) = self.seq[i].clock.tick(c, div, 0.0, n) {
                let len = (p.0[seq(i, 1)] as i64).max(1);
                self.seq[i].step = match p.0[seq(i, 2)] as usize {
                    0 => k.rem_euclid(len),
                    1 => len - 1 - k.rem_euclid(len),
                    2 => {
                        let m = (2 * len - 2).max(1);
                        let q = k.rem_euclid(m);
                        if q < len { q } else { m - q }
                    }
                    _ => c.step_rng(80 + i as u32, k, div).below(len as usize) as i64,
                } as usize;
            }
            let target = p.0[seq(i, 4 + self.seq[i].step)];
            let glide = p.0[seq(i, 3)] * (div / c.bps.max(1e-9)) as f32 / c.sr;
            let k = 1.0 - (-(dt as f32) / (0.0015 + glide * 0.4)).exp();
            self.seq[i].y += (target - self.seq[i].y) * k;
            self.src[11 + i] = self.seq[i].y;
        }
        self.src[13] = p.get(P::X) * 2.0 - 1.0;
        self.src[14] = p.get(P::Y) * 2.0 - 1.0;
        for (i, m) in [P::M1, P::M2, P::M3, P::M4].into_iter().enumerate() {
            self.src[15 + i] = p.get(m);
        }
        if c.onset {
            self.pulse = 1.0;
        }
        self.src[19] = self.pulse;
        self.pulse *= (-(dt as f32) / 0.09).exp();
        self.src[20] = keytrack;
        self.src[21] = grid.0;
        self.src[22] = grid.1;
    }
    /// Whether a source swings both ways around zero.
    pub fn bipolar(src: usize) -> bool {
        matches!(src, 1..=4 | 7..=10 | 13 | 14 | 20 | 22)
    }
    /// Adds the matrix to normalized `base` and writes musical units to `out`. Only values that
    /// changed since the last call are converted again.
    pub fn apply(&mut self, base: &Values, out: &mut Plain) {
        let mut v = *base;
        for i in 0..N_SLOT {
            let s = SPECS[slot(i, 0)].plain(base[slot(i, 0)]) as usize;
            let d = SPECS[slot(i, 1)].plain(base[slot(i, 1)]) as usize;
            if s == 0 || d == 0 {
                continue;
            }
            let amt = SPECS[slot(i, 2)].plain(base[slot(i, 2)]);
            let via = SPECS[slot(i, 3)].plain(base[slot(i, 3)]) as usize;
            let by = match via {
                0 => 1.0,
                x if Self::bipolar(x) => self.src[x] * 0.5 + 0.5,
                x => self.src[x],
            };
            v[DESTS[d]] += self.src[s] * amt * by;
        }
        for i in 0..N_PARAMS {
            if v[i] != self.norm[i] {
                self.norm[i] = v[i];
                self.plain[i] = SPECS[i].plain(v[i]);
            }
        }
        out.0.copy_from_slice(&self.plain[..]);
    }
}
