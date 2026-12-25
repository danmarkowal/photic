//! COLOR: takes a sound apart into its partials and moves every one of them onto the notes of the
//! key, a chord or the held MIDI notes, in real time. Noise, drums and growls come out as chords.
//!
//! Each spectral peak is tracked from frame to frame. Its neighbourhood is moved with a phase
//! rotation that matches the new frequency, blended with an exact resynthesis of the partial, so
//! the result ranges from the original texture in a new key to pure glass.
use super::stft::{wrap, Complex32, Stft};
use super::tune::{note, Tune};
use super::util::{db, hash, lerp, semi, Line, OnePole};
use super::{Clock, Ctx, Plain};
use crate::params::{Module, DIV_BEATS, P};
use std::f32::consts::{PI, TAU};

const NOTES: usize = 136;
/// Bins either side of a partial that a resynthesised one fills.
const LOBE: i32 = 3;

#[derive(Clone, Copy, Default)]
struct Peak {
    bin: usize,
    /// True frequency in bins.
    f: f32,
    note: f32,
    /// Combined magnitude.
    m: f32,
    from: usize,
    to: usize,
    /// Where it should go, as a note.
    target: f32,
}

#[derive(Clone, Copy, Default)]
struct Held {
    amp: [f32; 2],
    ph: [f32; 2],
    f: f32,
}

struct Settings {
    mode: usize,
    classes: u16,
    amt: f32,
    thr: f32,
    feel: f32,
    glide: f32,
    pure: f32,
    elec: f32,
    shift: f32,
    form: f32,
    gamma: f32,
    sust: f32,
    wide: f32,
    lo: usize,
    hi: usize,
    bin: f32,
    sec: f32,
    loose: f32,
    seed: u32,
    fresh: bool,
}

pub struct Color {
    stft: [Stft; 3],
    focus: usize,
    s: State,
    dry: [Line; 2],
    fast: OnePole,
    slow: OnePole,
    punch: f32,
    /// Power going in (slow to forget, so held notes survive) and coming out.
    power: [f32; 2],
    level: f32,
    clock: Clock,
    degree: i32,
    roll: u32,
    onset: bool,
    fade: f32,
    /// How many partials are being moved, for the UI.
    pub partials: usize,
}

struct State {
    pow: Vec<f32>,
    cum: Vec<f32>,
    last: [Vec<f32>; 2],
    /// Rotation, offset in semitones and level of the region that held each bin last frame.
    rot: [Vec<f32>; 2],
    offs: Vec<f32>,
    lev: Vec<f32>,
    rot2: [Vec<f32>; 2],
    offs2: Vec<f32>,
    out: [Vec<Complex32>; 2],
    peaks: Vec<Peak>,
    roots: Vec<(f32, f32)>,
    held: [Held; NOTES],
    gain: f32,
}

/// Spectrum of a Hann window `d` bins away from a partial, 1 at its centre.
#[inline]
fn lobe(d: f32) -> f32 {
    let a = d.abs();
    if a < 1e-3 {
        1.0
    } else if (a - 1.0).abs() < 1e-3 {
        0.5
    } else {
        (PI * d).sin() / (PI * d * (1.0 - d * d))
    }
}

/// Writes a pure partial: `ph` is its phase at the start of the frame.
#[inline]
fn put(out: &mut [Complex32], f: f32, amp: f32, ph: f32) {
    let c = f.round() as i32;
    let n = out.len() as i32;
    if c < 1 || c >= n - 1 || amp < 1e-9 {
        return;
    }
    let (s, co) = (ph + PI * (f - c as f32)).sin_cos();
    for j in (c - LOBE).max(1)..=(c + LOBE).min(n - 2) {
        let sign = if (j - c) & 1 == 0 { amp } else { -amp };
        let a = lobe(j as f32 - f) * sign;
        out[j as usize] += Complex32::new(co * a, s * a);
    }
}

impl Color {
    pub fn new(sr: f32) -> Self {
        let base = if sr > 64_000.0 { 4096 } else { 2048 };
        let max = base * 4;
        let bins = max / 2 + 1;
        let z = || vec![0.0; bins];
        let c = || vec![Complex32::default(); bins];
        Color {
            stft: [Stft::new(base), Stft::new(base * 2), Stft::new(max)],
            focus: 1,
            s: State {
                pow: z(),
                cum: z(),
                last: [z(), z()],
                rot: [z(), z()],
                offs: z(),
                lev: z(),
                rot2: [z(), z()],
                offs2: z(),
                out: [c(), c()],
                peaks: Vec::with_capacity(bins),
                roots: Vec::with_capacity(16),
                held: [Held::default(); NOTES],
                gain: 1.0,
            },
            dry: [Line::new(max + 8), Line::new(max + 8)],
            fast: OnePole::default(),
            slow: OnePole::default(),
            punch: 0.0,
            power: [0.0; 2],
            level: 1.0,
            clock: Clock::default(),
            degree: 0,
            roll: 0,
            onset: false,
            fade: 1.0,
            partials: 0,
        }
    }
    pub fn latency(&self) -> usize {
        self.stft[self.focus].n
    }
    pub fn reset(&mut self) {
        self.stft[self.focus].reset();
        let s = &mut self.s;
        for v in [&mut s.offs, &mut s.lev].into_iter().chain(&mut s.last).chain(&mut s.rot) {
            v.fill(0.0);
        }
        s.held = [Held::default(); NOTES];
        s.gain = 1.0;
        self.dry.iter_mut().for_each(Line::clear);
    }
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32], c: &mut Ctx, p: &Plain) {
        let n = l.len();
        let sr = c.sr;
        let want = p.int(P::CoFocus).min(2);
        if want != self.focus && self.fade <= 0.0 {
            self.focus = want;
            self.reset();
        }
        let hop = p.int(P::CoHop);
        if hop == 0 {
            self.degree = 0;
        } else if let Some((_, k)) = self.clock.tick(c, DIV_BEATS[hop - 1], 0.0, n) {
            let mut g = c.step_rng(0xC01, k, DIV_BEATS[hop - 1]);
            self.roll = g.next_u32();
            if g.chance(p.get(P::CoOdds)) {
                let was = self.degree;
                self.degree = [0, 5, 3, 4, 2, 6][g.below(6)];
                if was != self.degree {
                    c.event(Module::Color, 0.0, c.tune.degree(self.degree), 1.0, 0.6);
                }
            }
        }
        self.onset |= c.onset;
        for i in 0..n {
            self.dry[0].push(l[i]);
            self.dry[1].push(r[i]);
        }

        let st = &mut self.stft[self.focus];
        let bin = sr / st.n as f32;
        let sec = st.hop as f32 / sr;
        let tight = c.tune.tonality;
        let set = Settings {
            mode: p.int(P::CoMode),
            classes: c.tune.classes(p.int(P::CoNotes), self.degree),
            amt: p.get(P::CoAmt),
            thr: p.get(P::CoThr),
            feel: p.get(P::CoFeel),
            glide: 1.0 - (-sec / (p.get(P::CoGlide) * 0.001).max(1e-4)).exp(),
            pure: p.get(P::CoPure),
            elec: p.get(P::CoElec),
            shift: p.get(P::CoShift),
            form: semi(p.get(P::CoForm)),
            gamma: p.get(P::CoGamma),
            sust: p.get(P::CoSust),
            wide: p.get(P::CoWide),
            lo: (p.get(P::CoFloor) / bin) as usize,
            hi: (p.get(P::CoCeil) / bin) as usize,
            bin,
            sec,
            loose: (1.0 - 2.0 * tight).max(0.0),
            seed: c.seed ^ self.roll,
            fresh: self.onset,
        };
        let s = &mut self.s;
        let (n_fft, hop_n) = (st.n, st.hop);
        let mut ran = false;
        let key = c.tune.key;
        st.process(l, r, |spec| {
            s.frame(spec, &set, n_fft, hop_n, key);
            ran = true;
        });
        if ran {
            self.onset = false;
            self.partials = self.s.peaks.len();
            // Show the strongest few.
            let mut best = [(0.0f32, 0.0f32); 3];
            for q in &self.s.peaks {
                if q.m > best[2].0 {
                    best[2] = (q.m, q.target);
                    best.sort_by(|a, b| b.0.total_cmp(&a.0));
                }
            }
            if c.env > 0.01 {
                for (i, (m, t)) in best.into_iter().enumerate() {
                    if m > 0.0 {
                        c.event(Module::Color, (i as f32 - 1.0) * 0.8, t - 60.0, c.env.min(1.0), sec);
                    }
                }
            }
        }

        // Real transients on top, lined up with the wet signal.
        let lat = self.latency();
        let amount = p.get(P::CoTrans);
        let (fa, fr) = (1.0 - (-1.0 / (0.0005 * sr)).exp(), 1.0 - (-1.0 / (0.012 * sr)).exp());
        let (sa, sr_) = (1.0 - (-1.0 / (0.02 * sr)).exp(), 1.0 - (-1.0 / (0.08 * sr)).exp());
        let step = 1.0 / (0.005 * sr) * if want != self.focus { -1.0 } else { 1.0 };
        // Stacked chords and held notes can pile up: never much louder than what came in.
        let (up, hold, avg) = (1.0 - (-1.0 / (0.05 * sr)).exp(), 1.0 - (-1.0 / (4.0 * sr)).exp(), 1.0 - (-1.0 / (0.12 * sr)).exp());
        let most = 1.5 * self.power[0].sqrt() / (self.power[1].sqrt() + 1e-6);
        let goal = most.clamp(0.1, 1.0);
        for i in 0..n {
            let back = lat + n - 1 - i;
            let d = [self.dry[0].tap(back), self.dry[1].tap(back)];
            let (pi, po) = (d[0] * d[0] + d[1] * d[1], l[i] * l[i] + r[i] * r[i]);
            self.power[0] += (pi - self.power[0]) * if pi > self.power[0] { up } else { hold };
            self.power[1] += (po - self.power[1]) * avg;
            self.level += (goal - self.level) * avg;
            (l[i], r[i]) = (l[i] * self.level, r[i] * self.level);
            let a = d[0].abs().max(d[1].abs());
            let f = self.fast.lp(a, if a > self.fast.y { fa } else { fr });
            let e = self.slow.lp(a, if a > self.slow.y { sa } else { sr_ });
            let t = ((f / (e + 1e-4) - 1.35) * 1.6).clamp(0.0, 1.0) * amount;
            self.punch += (t - self.punch) * if t > self.punch { 0.08 } else { 0.004 };
            self.fade = (self.fade + step).clamp(0.0, 1.0);
            let k = self.punch;
            l[i] = (l[i] * (1.0 - 0.6 * k) + d[0] * k) * self.fade;
            r[i] = (r[i] * (1.0 - 0.6 * k) + d[1] * k) * self.fade;
        }
    }
}

impl State {
    fn frame(&mut self, spec: &mut [Vec<Complex32>; 2], s: &Settings, n: usize, hop: usize, key: f32) {
        let bins = n / 2 + 1;
        let to_bins = n as f32 / (TAU * hop as f32);
        let step = TAU * hop as f32 / n as f32;
        let mut top = 1e-12f32;
        let mut sum = 0.0;
        for k in 0..bins {
            let e = spec[0][k].norm_sqr() + spec[1][k].norm_sqr();
            self.pow[k] = e;
            sum += e.sqrt();
            self.cum[k] = sum;
            top = top.max(e);
        }
        let env = |cum: &[f32], f: f32| {
            let k = (f as usize).clamp(1, bins - 2);
            let w = 6 + k / 6;
            let (a, b) = (k.saturating_sub(w), (k + w).min(bins - 1));
            (cum[b] - cum[a]) / (b - a) as f32 + 1e-9
        };
        for o in &mut self.out {
            o[..bins].fill(Complex32::default());
        }

        // Peaks. Purifying also drops those that barely stand out.
        let floor = top * db(lerp(-90.0, -48.0, s.pure)).powi(2);
        let (lo, hi) = (s.lo.clamp(1, bins - 4), s.hi.clamp(3, bins - 3));
        self.peaks.clear();
        let mut k = lo.max(2);
        while k < hi {
            let e = self.pow[k];
            if e > floor && e > self.pow[k - 1] && e >= self.pow[k + 1] && e > self.pow[k - 2] && e >= self.pow[k + 2] {
                let ch = (spec[1][k].norm_sqr() > spec[0][k].norm_sqr()) as usize;
                let d = wrap(spec[ch][k].arg() - self.last[ch][k] - (k & 3) as f32 * TAU * 0.25);
                // Phase gives the precise frequency; the neighbours keep it honest on onsets.
                let (a, b, c) = (self.pow[k - 1].max(1e-20).ln(), e.ln(), self.pow[k + 1].max(1e-20).ln());
                let near = 0.5 * (a - c) / (a - 2.0 * b + c).min(-1e-6);
                let near = near.clamp(-0.5, 0.5);
                let fine = d * to_bins;
                let f = k as f32 + if (fine - near).abs() < 0.45 { fine } else { near };
                self.peaks.push(Peak { bin: k, f, note: note(f * s.bin), m: e.sqrt(), ..Default::default() });
                k += 2;
            } else {
                k += 1;
            }
        }
        for ch in 0..2 {
            for (l, x) in self.last[ch][..bins].iter_mut().zip(&spec[ch]) {
                *l = x.arg();
            }
        }
        // Each region reaches to the quietest bin between two peaks.
        let count = self.peaks.len();
        for i in 0..count {
            let from = if i == 0 { lo } else { self.peaks[i - 1].to };
            let to = if i + 1 == count {
                hi
            } else {
                let (a, b) = (self.peaks[i].bin, self.peaks[i + 1].bin);
                (a + 1..=b).min_by(|x, y| self.pow[*x].total_cmp(&self.pow[*y])).unwrap_or(b)
            };
            self.peaks[i].from = from;
            self.peaks[i].to = to;
        }
        self.aim(s, key);

        // What lies outside the working range passes through.
        for ch in 0..2 {
            let keep = 1.0 - 0.8 * s.pure;
            for k in 0..lo {
                self.out[ch][k] = spec[ch][k];
            }
            for k in hi..bins {
                self.out[ch][k] = spec[ch][k] * keep;
            }
        }
        for v in &mut self.offs2[..bins] {
            *v = 0.0;
        }
        for h in &mut self.held {
            // Notes die away unless something feeds them this frame.
            let fall = if s.sust < 0.005 { 0.0 } else { 10f32.powf(-3.0 * s.sec / (0.08 * 120f32.powf(s.sust))) };
            h.amp = h.amp.map(|a| if a * fall > 1e-7 { a * fall } else { 0.0 });
        }
        let big = top.sqrt();
        let split = 2f32.powf(0.0016 * s.wide * (0.4 + s.wide));
        for i in 0..count {
            let q = self.peaks[i];
            let k = q.bin;
            // Tracks glide from where they were; new sounds start on the right note.
            let goal = q.target - q.note;
            let known = self.lev[k] > q.m * 0.12 && !(s.fresh && q.m > self.lev[k] * 1.8);
            let was = self.offs[k];
            let off = if known { was + (goal - was) * s.glide } else { goal };
            let f1 = q.f * semi(off);
            if f1 < 1.0 || f1 > (bins - 5) as f32 {
                continue;
            }
            let ratio = q.m / big;
            let mut g = if s.gamma == 0.0 { 1.0 } else { ratio.max(1e-3).powf(s.gamma * if s.gamma > 0.0 { 1.0 } else { 0.55 }) };
            if (s.form - 1.0).abs() > 1e-3 {
                g *= (env(&self.cum, f1 / s.form) / env(&self.cum, f1)).clamp(0.03, 16.0);
            }
            if s.elec > 0.0 {
                g *= ratio.max(1e-3).powf(-0.35 * s.elec);
            }
            let side = ((hash(q.target.round() as i32 as u32, 11) & 0xff) as f32 / 127.5 - 1.0) * s.wide * 0.75;
            let sides = [g * (1.0 - side.max(0.0)), g * (1.0 + side.min(0.0))];
            let slot = q.target.round().clamp(0.0, NOTES as f32 - 1.0) as usize;
            for ch in 0..2 {
                let ft = f1 * if ch == 0 { 1.0 / split } else { split };
                let df = ft - q.f;
                let rot = if known { wrap(self.rot[ch][k] + df * step) } else { wrap(-PI * df) };
                self.rot2[ch][q.from..q.to].fill(rot);
                let x = spec[ch][k];
                let g = sides[ch];
                let shift = df.round() as i32;
                // The texture: this partial's surroundings, moved as they are.
                let rough = 1.0 - s.pure;
                let (sn, cs) = (rot + PI * (df - shift as f32)).sin_cos();
                let turn = Complex32::new(cs, sn) * g;
                if rough > 0.01 {
                    let (a, b) = (q.from as i32, q.to as i32);
                    for j in a..b {
                        let t = j + shift;
                        if t > 0 && t < bins as i32 - 1 {
                            self.out[ch][t as usize] += spec[ch][j as usize] * turn * rough;
                        }
                    }
                }
                // The partial itself, written exactly.
                let amp = x.norm() / lobe(k as f32 - q.f).max(0.3) * g;
                let ph = x.arg() - PI * (q.f - k as f32) + rot;
                if s.pure > 0.01 {
                    put(&mut self.out[ch][..bins], ft, amp * s.pure, ph);
                }
                if s.elec > 0.01 && ratio > 0.02 {
                    for h in 2..=4 {
                        put(&mut self.out[ch][..bins], ft * h as f32, amp * s.elec * 0.7 / h as f32, ph * h as f32);
                    }
                }
                if s.mode == 5 {
                    // BLOOM: every partial brings along its neighbours in the chord.
                    let near = Tune::walk(s.classes, q.target, 1) - q.target;
                    for (d, a) in [(near, 0.55), (12.0, 0.4), (-12.0, 0.25)] {
                        let r = semi(d);
                        put(&mut self.out[ch][..bins], ft * r, amp * a, ph * r + i as f32);
                    }
                }
                if s.sust > 0.005 {
                    let h = &mut self.held[slot];
                    if amp >= h.amp[ch] {
                        h.amp[ch] = amp;
                        h.f = ft;
                        h.ph[ch] = ph;
                    }
                }
            }
            self.offs2[q.from..q.to].fill(off);
        }
        if s.sust > 0.005 {
            for h in &mut self.held {
                for ch in 0..2 {
                    if h.amp[ch] > 1e-6 {
                        put(&mut self.out[ch][..bins], h.f, h.amp[ch] * s.sust * 0.8, h.ph[ch]);
                        h.ph[ch] = wrap(h.ph[ch] + h.f * step);
                    }
                }
            }
        }
        for k in 0..bins {
            self.lev[k] = self.pow[k].sqrt();
        }
        // Regions are compared by their peak's level, not by the bin's own.
        for q in &self.peaks {
            self.lev[q.from..q.to].fill(q.m);
        }
        std::mem::swap(&mut self.rot, &mut self.rot2);
        std::mem::swap(&mut self.offs, &mut self.offs2);

        // Many partials landing on one note would otherwise change the level.
        let e_in: f32 = self.pow[..bins].iter().sum();
        let e_out: f32 = (0..2).map(|ch| self.out[ch][..bins].iter().map(|x| x.norm_sqr()).sum::<f32>()).sum();
        let want = if s.sust > 0.005 { 1.0 } else { ((e_in + 1e-9) / (e_out + 1e-9)).sqrt() };
        self.gain += (want.clamp(0.25, 3.0) - self.gain) * if s.fresh { 0.9 } else { 0.35 };
        for ch in 0..2 {
            for (x, y) in spec[ch].iter_mut().zip(&self.out[ch]) {
                *x = *y * self.gain;
            }
        }
    }

    /// Decides which note every partial goes to.
    fn aim(&mut self, s: &Settings, key: f32) {
        if s.classes == 0 {
            return;
        }
        let near = |x: f32| Tune::nearest_in(s.classes, x);
        self.roots.clear();
        for i in 0..self.peaks.len() {
            let q = self.peaks[i];
            let x = q.note + s.shift;
            let t = match s.mode {
                0 => {
                    // NOTES: overtones follow the fundamental they belong to, so timbres survive.
                    let own = self.roots.iter().find_map(|(f0, off)| {
                        let r = q.f / f0;
                        let h = r.round();
                        ((r - h).abs() < 0.035 * h.min(4.0) && h < 24.0).then_some(*off)
                    });
                    match own {
                        Some(off) => q.note + off,
                        None => {
                            let t = near(x);
                            if self.roots.len() < 8 {
                                self.roots.push((q.f, t - q.note));
                            }
                            t
                        }
                    }
                }
                2 => Tune::walk(s.classes, near(x), [0, 1, 0, 2, -1, 1][i % 6]),
                3 => {
                    let r = hash(near(x) as i32 as u32, s.seed) % 6;
                    Tune::walk(s.classes, near(x), r as i32 - 2)
                }
                4 => near(2.0 * (key + 60.0) - q.note + s.shift + 12.0),
                _ => near(x),
            };
            // Loose tuning bends each note its own way, for scales nobody has named.
            let t = t + s.loose * ((hash(t as i32 as u32, 77) & 0xff) as f32 / 127.5 - 1.0) * 0.9;
            let off = t - q.note;
            let stay = s.thr > 0.0 && s.shift == 0.0 && off.abs() < s.thr;
            let human = s.feel * off.clamp(-0.6, 0.6) * 0.8;
            self.peaks[i].target = if stay { q.note } else { q.note + (off - human) * s.amt };
        }
    }
}
