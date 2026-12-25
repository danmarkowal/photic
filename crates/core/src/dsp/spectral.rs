//! SPECTRAL: freezes, smears, thins out, crumbles, scrambles and shifts the short-time spectrum.
use super::util::{db, lerp, semi, Rng};
use super::{Clock, Ctx, Plain};
use crate::params::{Module, DIV_BEATS, P};
use realfft::num_complex::Complex32;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};
use std::f32::consts::TAU;
use std::sync::Arc;

const BANDS: usize = 40;

struct Chan {
    inp: Vec<f32>,
    out: Vec<f32>,
    last: Vec<f32>,
    synth: Vec<f32>,
    smear: Vec<f32>,
    held: Vec<f32>,
    held_f: Vec<f32>,
}

pub struct Spectral {
    n: usize,
    hop: usize,
    pos: usize,
    fill: usize,
    fwd: Arc<dyn RealToComplex<f32>>,
    inv: Arc<dyn ComplexToReal<f32>>,
    win: Vec<f32>,
    ch: [Chan; 2],
    time: Vec<f32>,
    spec: Vec<Complex32>,
    scratch: Vec<Complex32>,
    mag: Vec<f32>,
    freq: Vec<f32>,
    mag2: Vec<f32>,
    freq2: Vec<f32>,
    band: [f32; BANDS],
    band_gain: [f32; BANDS],
    perm: [usize; BANDS],
    clock: Clock,
    rng: Rng,
    hold: f32,
    holding: bool,
    capture: bool,
    shift_rnd: f32,
    was_pv: bool,
}

impl Spectral {
    pub fn new(sr: f32) -> Self {
        let n = if sr > 64_000.0 { 4096 } else { 2048 };
        let mut pl = RealFftPlanner::<f32>::new();
        let fwd = pl.plan_fft_forward(n);
        let inv = pl.plan_fft_inverse(n);
        let bins = n / 2 + 1;
        let chan = || Chan {
            inp: vec![0.0; n],
            out: vec![0.0; n],
            last: vec![0.0; bins],
            synth: vec![0.0; bins],
            smear: vec![0.0; bins],
            held: vec![0.0; bins],
            held_f: vec![0.0; bins],
        };
        let scratch = vec![Complex32::default(); fwd.get_scratch_len().max(inv.get_scratch_len())];
        Spectral {
            n,
            hop: n / 4,
            pos: 0,
            fill: 0,
            fwd,
            inv,
            win: (0..n).map(|i| 0.5 - 0.5 * (TAU * i as f32 / n as f32).cos()).collect(),
            ch: [chan(), chan()],
            time: vec![0.0; n],
            spec: vec![Complex32::default(); bins],
            scratch,
            mag: vec![0.0; bins],
            freq: vec![0.0; bins],
            mag2: vec![0.0; bins],
            freq2: vec![0.0; bins],
            band: [1.0; BANDS],
            band_gain: [1.0; BANDS],
            perm: std::array::from_fn(|i| i),
            clock: Clock::default(),
            rng: Rng::new(5),
            hold: 0.0,
            holding: false,
            capture: false,
            shift_rnd: 1.0,
            was_pv: false,
        }
    }
    /// Delay of the wet signal in samples; the engine delays the module's dry path to match.
    pub fn latency(&self) -> usize {
        self.n
    }
    pub fn reset(&mut self) {
        for c in &mut self.ch {
            for v in [&mut c.inp, &mut c.out, &mut c.last, &mut c.synth, &mut c.smear, &mut c.held, &mut c.held_f] {
                v.fill(0.0);
            }
        }
        self.hold = 0.0;
        self.holding = false;
    }
    /// Roughly logarithmic band index of a bin.
    fn band_of(&self, k: usize) -> usize {
        let x = (k as f32 / 2.0 + 1.0).log2() / ((self.n / 4) as f32 + 1.0).log2();
        ((x * BANDS as f32) as usize).min(BANDS - 1)
    }
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32], c: &mut Ctx, p: &Plain) {
        let len = l.len();
        let div = DIV_BEATS[p.int(P::SpRate)];
        if let Some((_, k)) = self.clock.tick(c, div, 0.0, len) {
            self.rng = c.step_rng(0x57, k, div);
            let was = self.holding;
            self.holding = self.rng.chance(p.get(P::SpFreeze));
            self.capture = self.holding;
            self.shift_rnd = if self.rng.chance(0.35 * c.chaos) { self.rng.bi() * 1.5 } else { 1.0 };
            if self.holding && !was {
                c.event(Module::Spectral, 0.0, 0.0, 1.0, (div / c.bps.max(1e-9)) as f32 / c.sr);
            }
            let amount = c.wild(p.get(P::SpScramble));
            for i in 0..BANDS {
                self.perm[i] = i;
            }
            for i in 0..BANDS {
                if self.rng.chance(amount) {
                    let reach = 2 + (amount * 18.0) as usize;
                    let j = (i + self.rng.below(reach)).min(BANDS - 1);
                    self.perm.swap(i, j);
                }
            }
        }
        for i in 0..len {
            for (ch, x) in [&mut l[i], &mut r[i]].into_iter().enumerate() {
                let s = &mut self.ch[ch];
                s.inp[self.pos] = *x;
                *x = s.out[self.pos];
                s.out[self.pos] = 0.0;
            }
            self.pos = (self.pos + 1) % self.n;
            self.fill += 1;
            if self.fill == self.hop {
                self.fill = 0;
                self.frame(c, p);
            }
        }
    }
    fn frame(&mut self, c: &Ctx, p: &Plain) {
        let (n, hop) = (self.n, self.hop as f32);
        let bins = n / 2 + 1;
        let target = if self.holding { 1.0 } else { 0.0 };
        self.hold += (target - self.hold) * if self.holding { 0.8 } else { 0.35 };
        if self.hold < 0.01 && !self.holding {
            self.hold = 0.0;
        }
        let smear = p.get(P::SpSmear);
        let ratio = semi(c.tune.snap(p.get(P::SpStretch)));
        let sh = p.get(P::SpShift);
        let shift = sh * sh.abs() * 1500.0 * self.shift_rnd * n as f32 / c.sr;
        let holes = p.get(P::SpGate);
        let crumble = c.wild(p.get(P::SpCrumble));
        let scramble = p.get(P::SpScramble) > 0.001;
        let pv = self.hold > 0.0 || smear > 0.001 || (ratio - 1.0).abs() > 1e-3 || shift.abs() > 0.05;
        for b in 0..BANDS {
            if self.rng.chance(0.3) {
                self.band[b] = if self.rng.chance(crumble * 0.9) { 0.0 } else { 1.0 };
            }
            self.band_gain[b] += (self.band[b] - self.band_gain[b]) * 0.7;
        }
        for ch in 0..2 {
            for i in 0..n {
                self.time[i] = self.ch[ch].inp[(self.pos + i) % n] * self.win[i];
            }
            let _ = self.fwd.process_with_scratch(&mut self.time, &mut self.spec, &mut self.scratch);
            let mut peak = 1e-9f32;
            for k in 0..bins {
                self.mag[k] = self.spec[k].norm();
                peak = peak.max(self.mag[k]);
            }
            let thr = peak * db(lerp(-80.0, -8.0, holes));
            for k in 0..bins {
                let mut g = 1.0;
                if holes > 0.001 {
                    let x = self.mag[k] / thr;
                    g = if x > 1.0 { 1.0 } else { x * x * x };
                }
                if crumble > 0.001 {
                    g *= self.band_gain[self.band_of(k)];
                }
                self.mag[k] *= g;
                self.spec[k] *= g;
            }
            if scramble {
                self.mag2.copy_from_slice(&self.mag);
                // Move whole bands by swapping spectral envelopes between them.
                let mut e = [1e-9f32; BANDS];
                for k in 0..bins {
                    let b = self.band_of(k);
                    e[b] = e[b].max(self.mag2[k]);
                }
                for k in 0..bins {
                    let b = self.band_of(k);
                    let g = (e[self.perm[b]] / e[b]).min(200.0);
                    self.mag[k] *= g;
                    self.spec[k] *= g;
                }
            }
            if pv {
                if !self.was_pv {
                    for k in 0..bins {
                        self.ch[ch].synth[k] = self.spec[k].arg();
                    }
                }
                let s = &mut self.ch[ch];
                for k in 0..bins {
                    let ph = self.spec[k].arg();
                    let w = TAU * k as f32 * hop / n as f32;
                    let mut d = ph - s.last[k] - w;
                    d -= TAU * (d / TAU).round();
                    s.last[k] = ph;
                    self.freq[k] = w + d;
                    let m = self.mag[k];
                    let up = lerp(1.0, 0.25, smear);
                    let down = 1.0 - smear.powf(0.25) * 0.985;
                    let cf = if smear < 0.001 { 1.0 } else if m > s.smear[k] { up } else { down };
                    s.smear[k] += (m - s.smear[k]) * cf;
                    if self.capture {
                        s.held[k] = s.smear[k];
                        s.held_f[k] = self.freq[k];
                    }
                    self.mag[k] = lerp(s.smear[k], s.held[k], self.hold);
                    if self.hold > 0.5 {
                        self.freq[k] = s.held_f[k];
                    }
                }
                self.mag2.fill(0.0);
                self.freq2.fill(0.0);
                for k in 0..bins {
                    let t = k as f32 * ratio + shift;
                    if t < 0.0 || t >= (bins - 1) as f32 {
                        continue;
                    }
                    let j = (t + 0.5) as usize;
                    if self.mag[k] > self.mag2[j] {
                        self.freq2[j] = self.freq[k] * ratio + shift * TAU * hop / n as f32;
                    }
                    self.mag2[j] = (self.mag2[j].powi(2) + self.mag[k].powi(2)).sqrt();
                }
                let blur = 0.25 * self.hold + 0.5 * smear;
                for k in 0..bins {
                    let mut a = s.synth[k] + self.freq2[k] + self.rng.bi() * blur;
                    a -= TAU * (a / TAU).round();
                    s.synth[k] = a;
                    self.spec[k] = Complex32::from_polar(self.mag2[k], a);
                }
            } else {
                for k in 0..bins {
                    self.ch[ch].last[k] = self.spec[k].arg();
                }
            }
            self.spec[0].im = 0.0;
            self.spec[bins - 1].im = 0.0;
            let _ = self.inv.process_with_scratch(&mut self.spec, &mut self.time, &mut self.scratch);
            let g = 1.0 / (n as f32 * 1.5);
            for i in 0..n {
                self.ch[ch].out[(self.pos + i) % n] += self.time[i] * self.win[i] * g;
            }
        }
        self.capture = false;
        self.was_pv = pv;
    }
}
