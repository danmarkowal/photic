//! RESON: six tuned resonators that force any sound, however noisy, into a chord.
use super::tune::hz;
use super::util::{coef_hz, coef_ms, lerp, pan, sat, DcBlock, Line, OnePole, Rng};
use super::{Clock, Ctx, Plain};
use crate::params::{Module, DIV_BEATS, P};

const V: usize = 6;

struct Voice {
    line: [Line; 2],
    damp: [OnePole; 2],
    note: f32,
    target: f32,
}

pub struct Reson {
    v: Vec<Voice>,
    exc: [Line; 2],
    dc: [DcBlock; 2],
    clock: Clock,
    key: [i32; 6],
}

impl Reson {
    pub fn new(sr: f32) -> Self {
        let n = (sr / 24.0) as usize;
        Reson {
            v: (0..V)
                .map(|_| Voice { line: [Line::new(n), Line::new(n)], damp: Default::default(), note: 48.0, target: 48.0 })
                .collect(),
            exc: [Line::new(n), Line::new(n)],
            dc: Default::default(),
            clock: Clock::default(),
            key: [-1; 6],
        }
    }
    pub fn reset(&mut self) {
        for v in &mut self.v {
            v.line.iter_mut().for_each(Line::clear);
            v.damp = Default::default();
        }
        self.exc.iter_mut().for_each(Line::clear);
        self.dc = Default::default();
    }
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32], c: &mut Ctx, p: &Plain) {
        let n = l.len();
        let sr = c.sr;
        let oct = p.get(P::ReOct) as i32;
        let mode = p.int(P::ReChord);
        let key = [
            c.tune.key as i32,
            c.tune.scale as i32,
            oct,
            mode as i32,
            (c.tune.tonality * 50.0) as i32,
            c.tune.held[..c.tune.n_held].iter().fold(c.seed as i32, |a, b| a * 31 + *b as i32),
        ];
        if key != self.key {
            self.key = key;
            let mut rng = Rng::new(c.seed);
            for i in 0..V {
                self.v[i].target = c.tune.chord(mode, i, oct, &mut rng);
            }
        }
        let hop = p.int(P::ReHop);
        if hop > 0 {
            if let Some((_, k)) = self.clock.tick(c, DIV_BEATS[hop - 1], 0.0, n) {
                let mut rng = c.step_rng(0x3E5, k, DIV_BEATS[hop - 1]);
                for i in 0..V {
                    if rng.chance(p.get(P::ReOdds)) {
                        let t = c.tune.hop(mode, oct, &mut rng);
                        c.event(Module::Reson, i as f32 / 2.5 - 1.0, t - 60.0, 0.6, 0.3);
                        self.v[i].target = t;
                    }
                }
            }
        }
        let glide = 1.0 - (1.0 - coef_ms(p.get(P::ReGlide), sr)).powi(n as i32);
        let bright = p.get(P::ReBright);
        let cut = 700.0 * 26.0f32.powf(bright);
        let dc = coef_hz(cut, sr);
        let comp = (1.0 - dc) / dc;
        let wide = p.get(P::ReWide);
        let hollow = p.get(P::ReOdd);
        let t60 = p.get(P::ReDecay);
        let input: ([f32; super::BLOCK], [f32; super::BLOCK]) = {
            let mut a = ([0.0; super::BLOCK], [0.0; super::BLOCK]);
            a.0[..n].copy_from_slice(l);
            a.1[..n].copy_from_slice(r);
            a
        };
        l.fill(0.0);
        r.fill(0.0);
        // The excitation history is needed for the hollow setting's comb notch.
        for i in 0..n {
            self.exc[0].push(input.0[i]);
            self.exc[1].push(input.1[i]);
        }
        for (i, v) in self.v.iter_mut().enumerate() {
            v.note += (v.target - v.note) * glide;
            let side = if i & 1 == 0 { -1.0 } else { 1.0 };
            let (gl, gr) = pan(side * wide * (0.35 + 0.13 * i as f32));
            for ch in 0..2 {
                let det = (ch as f32 * 2.0 - 1.0) * wide * 0.05 * (1.0 + 0.2 * i as f32);
                let f = hz(v.note + det).clamp(26.0, sr * 0.2);
                let d = (sr / f - comp).max(2.0);
                let g = 10f32.powf(-3.0 * (sr / f) / (t60 * sr)).min(0.9995);
                let a = (1.0 - g * g).sqrt() * 1.5;
                let src = if ch == 0 { &input.0 } else { &input.1 };
                let out: &mut [f32] = if ch == 0 { l } else { r };
                let pg = if ch == 0 { gl } else { gr };
                let half = sr / f * 0.5;
                for s in 0..n {
                    let mut x = src[s];
                    if hollow > 0.0 {
                        x -= hollow * self.exc[ch].read(half + (n - 1 - s) as f32);
                    }
                    let y = x * a + g * v.damp[ch].lp(v.line[ch].read(d - 1.0), dc);
                    // Only clips when resonances pile up.
                    let y = if y.abs() > 2.0 { 2.0 * sat(y * 0.5) } else { y };
                    v.line[ch].push(y);
                    out[s] += y * pg * lerp(0.45, 0.6, bright);
                }
            }
        }
        for s in 0..n {
            l[s] = self.dc[0].run(l[s], 0.998);
            r[s] = self.dc[1].run(r[s], 0.998);
        }
    }
}
