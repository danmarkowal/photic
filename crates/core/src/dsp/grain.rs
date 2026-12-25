//! GRAIN: a granular cloud over the last few seconds of audio.
use super::util::{coef_hz, lerp, pan, sat, semi, OnePole, Rng, Svf, SvfC, Tape};
use super::{Clock, Ctx, LoopMode, Plain, BLOCK};
use crate::params::{Module, DIV_BEATS, P};
use std::f32::consts::PI;

const MAX: usize = 96;
const WINDOW: f32 = 4.0;

#[derive(Clone, Copy, Default)]
struct Grain {
    pos: f64,
    rate: f64,
    /// Envelope phase 0..1 and its increment.
    ph: f32,
    inc: f32,
    gain: [f32; 2],
    /// Offset of the right channel in samples, for width.
    haas: f64,
    /// How much of the band-limited copy to read, to keep up-pitched grains clean.
    dull: f32,
    env: u8,
    wait: u32,
}

fn window(kind: u8, p: f32) -> f32 {
    match kind {
        0 => {
            let s = (PI * p).sin();
            s * s
        }
        1 => 1.0 - (2.0 * p - 1.0).abs(),
        2 => (p * 50.0).min(1.0) * (1.0 - p) * (-4.5 * p).exp() * 1.25,
        3 => ((1.0 - p) * 30.0).min(1.0) * p * (-4.5 * (1.0 - p)).exp() * 1.25,
        _ => {
            let e = (p.min(1.0 - p) * 12.0).min(1.0);
            e * e * (3.0 - 2.0 * e)
        }
    }
}

pub struct Granular {
    tape: Tape,
    /// Low-passed copy for grains pitched up.
    soft: Tape,
    aa: [[Svf; 4]; 2],
    grains: Vec<Grain>,
    next: f32,
    clock: Clock,
    loop_clock: Clock,
    rng: Rng,
    /// How far the playhead has fallen behind through time stretching, in samples.
    lag: f64,
    norm: f32,
    /// The previous block of output, for the feedback path.
    fb: [[f32; BLOCK]; 2],
    hp: [OnePole; 2],
    pub active: usize,
}

impl Granular {
    pub fn new(sr: f32) -> Self {
        let len = (sr * (WINDOW * 2.0 + 3.0)) as usize;
        Granular {
            tape: Tape::new(len),
            soft: Tape::new(len),
            aa: Default::default(),
            grains: Vec::with_capacity(MAX),
            next: 0.0,
            clock: Clock::default(),
            loop_clock: Clock::default(),
            rng: Rng::new(77),
            lag: 0.0,
            norm: 1.0,
            fb: [[0.0; BLOCK]; 2],
            hp: Default::default(),
            active: 0,
        }
    }
    pub fn reset(&mut self) {
        self.tape.clear();
        self.soft.clear();
        self.grains.clear();
        self.fb = [[0.0; BLOCK]; 2];
        self.lag = 0.0;
    }
    fn soft_filter(sr: f32) -> [SvfC; 2] {
        [SvfC::new(sr * 0.115, 0.541, sr), SvfC::new(sr * 0.115, 1.307, sr)]
    }
    fn write(&mut self, x: [f32; 2], c: &[SvfC; 2]) {
        self.tape.push(x[0], x[1]);
        let mut y = x;
        for ch in 0..2 {
            for s in 0..4 {
                y[ch] = self.aa[ch][s].run(y[ch], &c[s & 1]).0;
            }
        }
        self.soft.push(y[0], y[1]);
    }
    /// Records without playing, while the module is off.
    pub fn record(&mut self, l: &[f32], r: &[f32], sr: f32) {
        let c = Self::soft_filter(sr);
        for i in 0..l.len() {
            self.write([l[i], r[i]], &c);
        }
    }
    fn spawn(&mut self, c: &mut Ctx, p: &Plain, wait: u32) {
        if self.grains.len() >= MAX {
            return;
        }
        let sr = c.sr;
        let ms = 0.001 * sr;
        let r = &mut self.rng;
        let size = p.get(P::GrSize) * (2.0f32).powf(r.bi() * 2.0 * c.wild(p.get(P::GrSizeC)));
        let dur = (size * ms).clamp(32.0, sr * 1.5);
        let jump = c.tune.interval(p.int(P::GrHarm), p.get(P::GrSpread) * c.chaos.min(1.0), r);
        let semis = c.tune.snap(p.get(P::GrPitch)) + jump;
        let cents = r.bi() * p.get(P::GrDetune) * 0.01;
        let mut rate = semi(semis + cents) as f64;
        let back = p.get(P::GrPos) + r.uni() * p.get(P::GrSpray) * c.chaos.min(1.5);
        // Keep the read head behind the write head for the entire grain.
        let need = (dur as f64 * (rate - 1.0)).max(0.0) + 8.0;
        let window = (WINDOW * sr) as f64;
        let mut off = (back * ms) as f64 + self.lag.rem_euclid(window);
        let rev = r.chance(p.get(P::GrRev));
        if rev {
            off += 8.0;
        } else {
            off = off.max(need);
        }
        off = off.min(self.tape.len() as f64 * 0.95 - dur as f64 * rate.max(1.0) - 16.0);
        let dull = ((rate as f32).log2() * 1.4).clamp(0.0, 1.0);
        if rev {
            rate = -rate;
        }
        let width = p.get(P::GrWidth);
        let pn = r.bi() * width;
        let (gl, gr) = pan(pn);
        let amp = 1.0 - r.uni() * c.wild(p.get(P::GrAmpC)) * 0.9;
        let env = p.int(P::GrEnv) as u8;
        self.grains.push(Grain {
            pos: self.tape.now as f64 - off,
            rate,
            ph: 0.0,
            inc: 1.0 / dur,
            gain: [gl * amp, gr * amp],
            haas: (r.bi() * width * 0.0006 * sr) as f64,
            dull,
            env,
            wait,
        });
        c.event(Module::Grain, pn, semis, amp, dur / sr);
    }
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32], c: &mut Ctx, p: &Plain) {
        let n = l.len();
        let sr = c.sr;
        let frozen = p.on(P::GrFreeze);
        let feed = p.get(P::GrFeed);
        let hpc = coef_hz(90.0, sr);
        let aac = Self::soft_filter(sr);
        for i in 0..n {
            // While frozen the tape stands still and the playhead moves over it.
            if !frozen {
                let mut x = [l[i], r[i]];
                for ch in 0..2 {
                    x[ch] += sat(self.hp[ch].hp(self.fb[ch][i], hpc) * feed);
                }
                self.write(x, &aac);
            }
            l[i] = 0.0;
            r[i] = 0.0;
        }
        // Stretch 1 follows the input, 0 parks the playhead, negative scans backwards.
        let stretch = p.get(P::GrStretch) as f64;
        self.lag += (if frozen { -stretch } else { 1.0 - stretch }) * n as f64;
        if (stretch - 1.0).abs() < 0.01 && !frozen {
            self.lag *= 0.98;
        }

        // Restart the random sequence at every loop point so patterns repeat.
        let loop_div = match c.loop_mode {
            LoopMode::Endless => 0.0,
            LoopMode::Song => 4.0,
            LoopMode::Beats(b) => b,
        };
        if loop_div > 0.0 {
            if let Some((_, k)) = self.loop_clock.tick(c, loop_div, 0.0, n) {
                self.rng = c.step_rng(0x6A, k, loop_div);
                self.next = 0.0;
            }
        }
        let size = p.get(P::GrSize) * 0.001 * sr;
        let jitter = c.wild(p.get(P::GrTimeC));
        let sync = p.int(P::GrSync);
        let period;
        if sync == 0 {
            period = sr / p.get(P::GrRate);
            while self.next < n as f32 {
                let wait = self.next.max(0.0) as u32;
                self.spawn(c, p, wait);
                let e = -(1.0 - self.rng.uni()).max(0.02).ln();
                self.next = self.next.max(0.0) + (period * lerp(1.0, e, jitter)).max(8.0);
            }
            self.next -= n as f32;
        } else {
            let div = DIV_BEATS[sync - 1];
            period = (div / c.bps.max(1e-9)) as f32;
            if let Some((at, _)) = self.clock.tick(c, div, 0.0, n) {
                let mut late = 0.0;
                if self.rng.chance(jitter * 0.6) {
                    late = [0.25, 0.5, 0.75][self.rng.below(3)] * period;
                }
                if !self.rng.chance(jitter * 0.25) {
                    self.spawn(c, p, at as u32 + late as u32);
                }
            }
        }
        // Overlapping grains add up like noise, so scale by the root of the overlap.
        let shape = [1.63, 1.73, 2.4, 2.4, 1.07][p.int(P::GrEnv).min(4)];
        let target = shape / (size / period).max(1.0).sqrt();
        self.norm += (target - self.norm) * 0.02;
        let norm = self.norm;

        for g in self.grains.iter_mut() {
            let from = (g.wait as usize).min(n);
            g.wait -= from as u32;
            for i in from..n {
                let w = window(g.env, g.ph);
                let mut a = [0.0; 2];
                if g.dull < 1.0 {
                    a[0] = self.tape.read(g.pos)[0];
                    a[1] = self.tape.read(g.pos - g.haas)[1];
                }
                if g.dull > 0.0 {
                    let b0 = self.soft.read(g.pos)[0];
                    let b1 = self.soft.read(g.pos - g.haas)[1];
                    a = [lerp(a[0], b0, g.dull), lerp(a[1], b1, g.dull)];
                }
                l[i] += a[0] * w * g.gain[0] * norm;
                r[i] += a[1] * w * g.gain[1] * norm;
                g.pos += g.rate;
                g.ph += g.inc;
                if g.ph >= 1.0 {
                    break;
                }
            }
        }
        self.grains.retain(|g| g.ph < 1.0);
        self.active = self.grains.len();
        self.fb[0][..n].copy_from_slice(l);
        self.fb[1][..n].copy_from_slice(r);
    }
}
