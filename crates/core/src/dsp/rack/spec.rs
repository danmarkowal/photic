//! Rack effects that work on the short-time spectrum.
use super::{Buf, Knobs};
use crate::dsp::stft::{wrap, Complex32, Stft};
use crate::dsp::tune::hz;
use crate::dsp::util::{db, hash, lerp, semi, smoothstep, Rng};
use crate::dsp::{Clock, Ctx};
use crate::fx::Fx;
use std::f32::consts::TAU;

struct Chan {
    last: Vec<f32>,
    synth: Vec<f32>,
    /// Smoothed or held magnitudes.
    mem: Vec<f32>,
    memf: Vec<f32>,
    /// Past frames, newest at `head`.
    past: Vec<Complex32>,
}

struct State {
    n: usize,
    hop: usize,
    bins: usize,
    frames: usize,
    head: usize,
    seen: usize,
    ch: [Chan; 2],
    mag: Vec<f32>,
    freq: Vec<f32>,
    mag2: Vec<f32>,
    freq2: Vec<f32>,
    pick: Vec<(f32, u32)>,
    keep: Vec<f32>,
    rng: Rng,
    /// Frames since the last grab, and how far playback has crawled.
    since: f32,
    crawl: f32,
    seed: u32,
    level: [f32; 2],
    count: f32,
}

pub struct SpecFx {
    stft: Stft,
    s: State,
    clock: Clock,
}

impl SpecFx {
    pub fn new(sr: f32) -> Self {
        let n = if sr > 64_000.0 { 4096 } else { 2048 };
        let stft = Stft::new(n);
        let bins = stft.bins();
        let frames = (sr * 1.9) as usize / stft.hop + 2;
        let z = || vec![0.0; bins];
        let chan = || Chan { last: z(), synth: z(), mem: z(), memf: z(), past: vec![Complex32::default(); bins * frames] };
        SpecFx {
            s: State {
                n,
                hop: stft.hop,
                bins,
                frames,
                head: 0,
                seen: 0,
                ch: [chan(), chan()],
                mag: z(),
                freq: z(),
                mag2: z(),
                freq2: z(),
                pick: Vec::with_capacity(bins),
                keep: vec![1.0; bins],
                rng: Rng::new(57),
                since: 0.0,
                crawl: 0.0,
                seed: 1,
                level: [0.0; 2],
                count: 0.0,
            },
            stft,
            clock: Clock::default(),
        }
    }
    pub fn latency(&self) -> usize {
        self.stft.n
    }
    pub fn reset(&mut self) {
        self.stft.reset();
        for c in &mut self.s.ch {
            for v in [&mut c.last, &mut c.synth, &mut c.mem, &mut c.memf] {
                v.fill(0.0);
            }
        }
        self.s.keep.fill(1.0);
        self.s.seen = 0;
        self.s.crawl = 0.0;
        self.s.since = 0.0;
        self.s.level = [0.0; 2];
        self.clock.reset();
    }
    pub fn run(&mut self, fx: Fx, w: &mut Buf, n: usize, c: &mut Ctx, k: &Knobs) {
        let div = match fx {
            Fx::SStretch => k.b,
            Fx::SScatter => k.c,
            _ => 1.0,
        } as f64;
        if let Some((_, idx)) = self.clock.tick(c, div, 0.0, n) {
            self.s.since = 0.0;
            self.s.crawl = 0.0;
            self.s.seed = c.step_rng(0x5EC, idx, div).next_u32();
        }
        let s = &mut self.s;
        let [l, r] = w;
        self.stft.process(&mut l[..n], &mut r[..n], |spec| s.frame(fx, spec, c, k));
    }
}

impl State {
    /// Magnitude and true frequency (in bins) of one channel.
    fn analyse(&mut self, ch: usize, x: &[Complex32]) {
        let r = self.n as f32 / (TAU * self.hop as f32);
        let c = &mut self.ch[ch];
        for k in 0..self.bins {
            let ph = x[k].arg();
            // The phase advances by a quarter turn per bin and hop, since the hop is n/4.
            let d = wrap(ph - c.last[k] - (k & 3) as f32 * TAU * 0.25);
            c.last[k] = ph;
            self.mag[k] = x[k].norm();
            self.freq[k] = k as f32 + d * r;
        }
    }
    /// Rebuilds the spectrum from `mag2` and `freq2`, with phases that blur by `chaos`.
    fn synthesise(&mut self, ch: usize, x: &mut [Complex32], chaos: f32) {
        let r = TAU * self.hop as f32 / self.n as f32;
        let c = &mut self.ch[ch];
        for k in 0..self.bins {
            let a = wrap(c.synth[k] + self.freq2[k] * r + self.rng.bi() * chaos * 3.1);
            c.synth[k] = a;
            x[k] = Complex32::from_polar(self.mag2[k], a);
        }
    }
    /// Moves every bin to where `to` sends its frequency.
    fn remap(&mut self, spec: &mut [Vec<Complex32>; 2], to: impl Fn(f32) -> f32) {
        for ch in 0..2 {
            self.analyse(ch, &spec[ch]);
            self.mag2.fill(0.0);
            for (f, k) in self.freq2.iter_mut().zip(0..) {
                *f = k as f32;
            }
            for k in 1..self.bins {
                let t = to(self.freq[k]);
                if t < 0.5 || t >= (self.bins - 1) as f32 {
                    continue;
                }
                let j = (t + 0.5) as usize;
                if self.mag[k] > self.mag2[j] {
                    self.freq2[j] = t;
                }
                self.mag2[j] = (self.mag2[j] * self.mag2[j] + self.mag[k] * self.mag[k]).sqrt();
            }
            self.synthesise(ch, &mut spec[ch], 0.0);
        }
    }
    fn store(&mut self, ch: usize, x: &[Complex32]) {
        let at = self.head * self.bins;
        self.ch[ch].past[at..at + self.bins].copy_from_slice(x);
    }
    fn old(&self, ch: usize, back: usize, k: usize) -> Complex32 {
        if back >= self.seen {
            return Complex32::default();
        }
        self.ch[ch].past[(self.head + self.frames - back) % self.frames * self.bins + k]
    }
    fn frame(&mut self, fx: Fx, spec: &mut [Vec<Complex32>; 2], c: &Ctx, kn: &Knobs) {
        let bins = self.bins;
        let bin = c.sr / self.n as f32;
        let sec = self.hop as f32 / c.sr;
        self.head = (self.head + 1) % self.frames;
        self.seen = (self.seen + 1).min(self.frames - 1);
        self.since += 1.0;
        match fx {
            Fx::SShift => {
                let r = semi(c.tune.snap(kn.a));
                let s = kn.b * kn.b.abs() * 3000.0 / bin;
                self.remap(spec, |f| f * r + s);
            }
            Fx::SRotate => {
                let top = (kn.b / bin).clamp(16.0, (bins - 2) as f32);
                let by = kn.a * kn.a.abs() * top;
                self.remap(spec, |f| if f < top { (f + by).rem_euclid(top) } else { f });
            }
            Fx::STwist | Fx::SMirror => {
                let mid = hz(kn.a) / bin;
                let twist = fx == Fx::STwist;
                let half = if twist { kn.c } else { kn.b } * 0.5;
                self.remap(spec, |f| {
                    let o = (f.max(0.01) / mid).log2();
                    if o.abs() > half {
                        f
                    } else if twist {
                        let x = o / half;
                        f * 2f32.powf(kn.b * half * 1.6 * (1.0 - x * x) * (std::f32::consts::PI * x).cos())
                    } else {
                        mid * 2f32.powf(-o)
                    }
                });
            }
            Fx::SBand => {
                let mid = hz(kn.a);
                let half = kn.b * 0.5;
                for k in 0..bins {
                    let o = ((k as f32 * bin).max(1.0) / mid).log2().abs();
                    let inside = smoothstep((half - o) * 24.0 + 0.5);
                    let g = lerp(inside, 1.0 - inside, kn.c);
                    for s in spec.iter_mut() {
                        s[k] *= g;
                    }
                }
            }
            Fx::SStretch => {
                // Frames played back slower than they were recorded, from the last grab on.
                let back = (self.since - 1.0 - self.crawl).clamp(0.0, (self.frames - 3) as f32);
                self.crawl += kn.a;
                let (b0, t) = (back as usize, back.fract());
                for ch in 0..2 {
                    self.analyse(ch, &spec[ch]);
                    self.store(ch, &spec[ch]);
                    for k in 0..bins {
                        let (a, b) = (self.old(ch, b0, k), self.old(ch, b0 + 1, k));
                        self.mag2[k] = lerp(a.norm(), b.norm(), t);
                        let d = wrap(a.arg() - b.arg() - (k & 3) as f32 * TAU * 0.25);
                        self.freq2[k] = k as f32 + d * self.n as f32 / (TAU * self.hop as f32);
                    }
                    self.synthesise(ch, &mut spec[ch], kn.c);
                }
            }
            Fx::SScatter | Fx::SCascade => {
                let len = (kn.a * 0.001 / sec).min((self.frames - 4) as f32);
                let fb = kn.b * 0.93;
                let mid = if fx == Fx::SCascade { hz(kn.c) } else { 0.0 };
                for ch in 0..2 {
                    for k in 0..bins {
                        let u = if fx == Fx::SScatter {
                            // Neighbouring bins travel together, so partials stay whole.
                            (hash((k / 5) as u32, self.seed) & 0xffff) as f32 / 65536.0
                        } else {
                            (((k as f32 * bin).max(20.0) / mid).log2().abs() / 7.0).min(1.0)
                        };
                        let y = self.old(ch, ((u * len) as usize).max(1) - 1 + (u > 0.0) as usize, k);
                        let x = spec[ch][k];
                        self.put(ch, k, x + y * fb);
                        spec[ch][k] = if (u * len) as usize == 0 { x + y * fb * 0.5 } else { y };
                    }
                }
            }
            Fx::SSmear | Fx::SVerb => {
                let verb = fx == Fx::SVerb;
                let t60 = kn.a;
                let chaos = if verb { 0.35 } else { kn.b * kn.b * 0.8 };
                for ch in 0..2 {
                    self.analyse(ch, &spec[ch]);
                    for k in 0..bins {
                        let f = k as f32 * bin;
                        let t = if verb { t60 * (1.0 / (1.0 + (f / (400.0 * 40f32.powf(kn.b))).powi(2))).max(0.03) } else { t60 };
                        let fall = 10f32.powf(-3.0 * sec / t);
                        let m = &mut self.ch[ch];
                        let x = self.mag[k];
                        if x > m.mem[k] {
                            m.mem[k] += (x - m.mem[k]) * if verb { 0.35 } else { 0.8 };
                            m.memf[k] = self.freq[k];
                        } else {
                            m.mem[k] *= fall;
                        }
                        self.mag2[k] = m.mem[k];
                        self.freq2[k] = if m.memf[k] == 0.0 { k as f32 } else { m.memf[k] };
                    }
                    self.synthesise(ch, &mut spec[ch], chaos);
                }
                if verb && kn.c < 1.0 {
                    for k in 0..bins {
                        let m = (spec[0][k] + spec[1][k]) * 0.6;
                        for s in spec.iter_mut() {
                            s[k] = m + (s[k] - m) * kn.c;
                        }
                    }
                }
            }
            Fx::SComp => {
                let co = 1.0 - (-sec / (kn.c * 0.001)).exp();
                for ch in 0..2 {
                    let mut total = 0.0;
                    for k in 1..bins {
                        let x = spec[ch][k].norm();
                        let m = &mut self.ch[ch].mem[k];
                        *m += (x - *m) * if x > *m { co.max(0.5) } else { co };
                        total += x * x;
                    }
                    let l = &mut self.level[ch];
                    *l += (total.sqrt() - *l) * 0.4;
                    let norm = *l * 0.02;
                    for k in 1..bins {
                        // Pink-ish target, tilted by the tone knob.
                        let f = k as f32 * bin / 1000.0;
                        let want = norm * f.max(0.04).powf(-0.5 + kn.b * 0.5);
                        let g = (want / (self.ch[ch].mem[k] + norm * 0.02)).powf(kn.a).min(24.0);
                        spec[ch][k] *= g;
                    }
                }
            }
            Fx::SCorrupt => {
                for ch in 0..2 {
                    let mut hist = [0u32; 80];
                    let top = spec[ch].iter().fold(1e-9f32, |a, x| a.max(x.norm_sqr()));
                    let slot = |x: f32| ((-10.0 * (x / top).max(1e-12).log10()) as usize).min(79);
                    let hi = (12_000.0 / bin) as usize;
                    for x in &spec[ch][1..hi.min(bins)] {
                        hist[slot(x.norm_sqr())] += 1;
                    }
                    let (mut was, mut now) = (0.0, 0.0);
                    let cut = kn.a.abs().powf(0.6) * hi as f32 * 0.995;
                    let mut sum = 0.0;
                    let mut thr = 0;
                    if kn.a > 0.0 {
                        // Loudest first.
                        while thr < 79 && sum + (hist[thr] as f32) < cut {
                            sum += hist[thr] as f32;
                            thr += 1;
                        }
                    } else {
                        thr = 79;
                        while thr > 0 && sum + (hist[thr] as f32) < cut {
                            sum += hist[thr] as f32;
                            thr -= 1;
                        }
                    }
                    for k in 0..bins {
                        let s = slot(spec[ch][k].norm_sqr());
                        let on = if kn.a > 0.0 { s >= thr } else { s <= thr };
                        let g = &mut self.ch[ch].mem[k];
                        *g = if on { 1.0 } else { *g * kn.b * 0.95 };
                        was += spec[ch][k].norm_sqr();
                        spec[ch][k] *= *g;
                        now += spec[ch][k].norm_sqr();
                    }
                    // What is left gets some of the missing level back.
                    let lift = ((was + 1e-9) / (now + 1e-9)).powf(0.35).min(8.0);
                    self.level[ch] += (lift - self.level[ch]) * 0.3;
                    let g = self.level[ch];
                    spec[ch].iter_mut().for_each(|x| *x *= g);
                }
            }
            Fx::SLofi => {
                self.count -= 1.0;
                if self.count <= 0.0 {
                    self.count += (kn.c * 0.001 / sec).max(1.0);
                    let mut k = 0;
                    while k < bins {
                        // Blocks as wide as a codec's scale factor bands.
                        let w = 2 + k / 12;
                        let e: f32 = (k..(k + w).min(bins)).map(|i| spec[0][i].norm_sqr() + spec[1][i].norm_sqr()).sum();
                        let f = (k + 1) as f32 * bin;
                        let need = db(-20.0 * kn.a) * self.level[0] * 0.02 * (f / 800.0).powf(0.5) * kn.a;
                        let weak = (e / w as f32).sqrt() < need * 6.0;
                        let lost = self.rng.chance(kn.a * lerp(if weak { 1.0 } else { 0.15 }, 0.75, kn.b));
                        self.keep[k..(k + w).min(bins)].fill(if lost { 0.0 } else { 1.0 });
                        k += w;
                    }
                }
                let e = spec[0].iter().chain(&spec[1]).map(|x| x.norm_sqr()).sum::<f32>().sqrt();
                self.level[0] += (e - self.level[0]) * 0.3;
                let q = self.level[0] * 0.006 * (kn.a * 3.0).exp();
                for s in spec.iter_mut() {
                    for k in 0..bins {
                        let m = s[k].norm();
                        let r = (m / q.max(1e-9)).round() * q;
                        s[k] *= self.keep[k] * if m > 1e-9 { r / m } else { 0.0 };
                    }
                }
            }
            Fx::SSpread => {
                for ch in 0..2 {
                    self.analyse(ch, &spec[ch]);
                    // Running sums make a blur of any width cost the same.
                    let mut sum = 0.0;
                    for k in 0..bins {
                        sum += self.mag[k] * self.mag[k];
                        self.keep[k] = sum;
                    }
                    for k in 0..bins {
                        let half = (k as f32 * kn.a * kn.a * 0.55) as usize + (kn.a * 3.0) as usize;
                        let (a, b) = (k.saturating_sub(half + 1), (k + half).min(bins - 1));
                        let e = ((self.keep[b] - if k > half { self.keep[a] } else { 0.0 }).max(0.0) / (2 * half + 1) as f32).sqrt();
                        self.mag2[k] = e;
                        self.freq2[k] = if half == 0 { self.freq[k] } else { k as f32 };
                    }
                    self.synthesise(ch, &mut spec[ch], 0.05 + kn.b * 0.95);
                }
            }
            Fx::SVoice => {
                let r = semi(-kn.b);
                let robot = (-kn.a).max(0.0);
                let air = kn.a.max(0.0);
                for ch in 0..2 {
                    for k in 0..bins {
                        self.mag[k] = spec[ch][k].norm();
                    }
                    for k in 0..bins {
                        let t = k as f32 * r;
                        let i = t as usize;
                        let m = if i + 1 < bins { lerp(self.mag[i], self.mag[i + 1], t.fract()) } else { 0.0 };
                        let a = spec[ch][k].arg();
                        let a = a * (1.0 - robot) + self.rng.bi() * 3.14 * air;
                        spec[ch][k] = Complex32::from_polar(m * if k & 1 == 1 && robot > 0.99 { -1.0 } else { 1.0 }, a);
                    }
                }
            }
            Fx::SPeaks => {
                let count = kn.a as usize;
                for k in 0..bins {
                    self.freq2[k] = (spec[0][k].norm_sqr() + spec[1][k].norm_sqr()).sqrt();
                }
                self.pick.clear();
                for k in 2..bins - 2 {
                    let m = self.freq2[k];
                    if m > self.freq2[k - 1] && m >= self.freq2[k + 1] {
                        // Weighted so high partials get their turn.
                        self.pick.push((m * (k as f32 + 4.0).sqrt(), k as u32));
                    }
                }
                let count = count.clamp(1, self.pick.len().max(1));
                if count < self.pick.len() {
                    self.pick.select_nth_unstable_by(count, |a, b| b.0.total_cmp(&a.0));
                }
                let fall = if kn.b < 0.01 { 0.0 } else { 10f32.powf(-3.0 * sec / (0.05 + 6.0 * kn.b * kn.b)) };
                for v in &mut self.keep {
                    *v = 0.0;
                }
                for (_, k) in self.pick.iter().take(count) {
                    let k = *k as usize;
                    self.keep[k.saturating_sub(2)..(k + 3).min(bins)].fill(1.0);
                }
                for ch in 0..2 {
                    self.analyse(ch, &spec[ch]);
                    for k in 0..bins {
                        let x = self.mag[k] * self.keep[k];
                        let m = &mut self.ch[ch];
                        if x >= m.mem[k] * fall {
                            m.mem[k] = x;
                            m.memf[k] = self.freq[k];
                        } else {
                            m.mem[k] *= fall;
                        }
                        self.mag2[k] = m.mem[k];
                        self.freq2[k] = m.memf[k];
                    }
                    self.synthesise(ch, &mut spec[ch], 0.0);
                }
            }
            _ => {
                let p = 1.0 + 3.0 * kn.b;
                for ch in 0..2 {
                    let mut sum = 0.0;
                    for k in 0..bins {
                        self.mag[k] = spec[ch][k].norm();
                        sum += self.mag[k];
                        self.mag2[k] = sum;
                    }
                    for k in 0..bins {
                        let (a, b) = (k.saturating_sub(9), (k + 8).min(bins - 1));
                        let across = (self.mag2[b] - self.mag2[a]) / (b - a) as f32;
                        let m = &mut self.ch[ch].mem[k];
                        *m += (self.mag[k] - *m) * 0.12;
                        let (t, h) = (m.powf(p), across.powf(p));
                        let tonal = t / (t + h + 1e-20);
                        let g = if kn.a < 0.0 { lerp(1.0, tonal, -kn.a) } else { lerp(1.0, 1.0 - tonal, kn.a) };
                        spec[ch][k] *= g;
                    }
                }
            }
        }
    }
    fn put(&mut self, ch: usize, k: usize, x: Complex32) {
        let at = self.head * self.bins + k;
        self.ch[ch].past[at] = x;
    }
}
