//! SPACE: an eight-line feedback delay network with shimmer and freeze.
use super::util::{coef_hz, lerp, sat, semi, Line, OnePole, Shifter};
use super::{Ctx, Plain};
use crate::params::P;
use std::f32::consts::TAU;

const LENS: [f32; 8] = [31.71, 37.11, 41.23, 47.93, 53.57, 61.27, 71.39, 83.41];
const DIFF: [[f32; 4]; 2] = [[4.77, 3.59, 12.73, 9.31], [5.13, 3.83, 11.97, 9.89]];

struct Ap {
    line: Line,
}
impl Ap {
    #[inline]
    fn run(&mut self, x: f32, d: usize, g: f32) -> f32 {
        let z = self.line.tap(d - 1);
        let v = x - g * z;
        self.line.push(v);
        z + g * v
    }
}

pub struct Space {
    pre: [Line; 2],
    hp: [OnePole; 2],
    diff: Vec<Ap>,
    line: Vec<Line>,
    damp: [OnePole; 8],
    shim: [Shifter; 2],
    shim_out: [f32; 2],
    ph: f32,
    size: f32,
    out: [OnePole; 2],
}

impl Space {
    pub fn new(sr: f32) -> Self {
        let ms = |x: f32| (x * 0.001 * sr) as usize + 8;
        Space {
            pre: [Line::new(ms(260.0)), Line::new(ms(260.0))],
            hp: Default::default(),
            diff: (0..8).map(|i| Ap { line: Line::new(ms(DIFF[i / 4][i % 4])) }).collect(),
            line: LENS.iter().map(|l| Line::new(ms(l * 2.0 + 6.0))).collect(),
            damp: Default::default(),
            shim: [Shifter::new(sr, 90.0), Shifter::new(sr, 97.0)],
            shim_out: [0.0; 2],
            ph: 0.0,
            size: 0.6,
            out: Default::default(),
        }
    }
    pub fn reset(&mut self) {
        self.pre.iter_mut().for_each(Line::clear);
        self.diff.iter_mut().for_each(|d| d.line.clear());
        self.line.iter_mut().for_each(Line::clear);
        self.shim.iter_mut().for_each(Shifter::clear);
        self.shim_out = [0.0; 2];
        self.damp = Default::default();
    }
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32], c: &mut Ctx, p: &Plain) {
        let sr = c.sr;
        let ms = 0.001 * sr;
        let frozen = p.on(P::SpaFreeze);
        let decay = p.get(P::SpaDecay);
        let pre = p.get(P::SpaPre) * ms + 1.0;
        let hpc = coef_hz(p.get(P::SpaLow), sr);
        let damp = if frozen { 1.0 } else { coef_hz(p.get(P::SpaDamp), sr) };
        let shim = if frozen { 0.0 } else { p.get(P::SpaShim) };
        let ratio = semi(c.tune.snap(p.get(P::SpaShimP)));
        let modd = p.get(P::SpaMod) * 0.9 * ms;
        let width = p.get(P::SpaWidth);
        let input = if frozen { 0.0 } else { 1.0 };
        self.size += (p.get(P::SpaSize) - self.size) * 0.01;
        let scale = lerp(0.35, 1.9, self.size);
        let mut g = [0.0; 8];
        let mut mean = 0.0;
        for i in 0..8 {
            g[i] = if frozen { 1.0 } else { 10f32.powf(-3.0 * LENS[i] * scale * 0.001 / decay) };
            mean += g[i] / 8.0;
        }
        // Long tails accumulate energy; give back most of it.
        let level = if frozen { 0.55 } else { (1.0 - (mean * mean).min(0.99995)).powf(0.36) * 1.15 };
        for i in 0..l.len() {
            self.ph += 0.31 / sr;
            self.ph -= self.ph.floor();
            let mut x = [0.0; 2];
            for (ch, s) in [l[i], r[i]].into_iter().enumerate() {
                self.pre[ch].push(self.hp[ch].hp(s, hpc) * input);
                let mut y = self.pre[ch].read(pre) + self.shim_out[ch] * shim * 0.75;
                for k in 0..4 {
                    let d = (DIFF[ch][k] * ms) as usize;
                    y = self.diff[ch * 4 + k].run(y, d.max(2), 0.62);
                }
                x[ch] = y;
            }
            let mut o = [0.0; 8];
            let mut sum = 0.0;
            for k in 0..8 {
                let m = (TAU * (self.ph * (1.0 + 0.37 * k as f32) + k as f32 * 0.125)).sin();
                let d = LENS[k] * scale * ms + modd * (1.0 + m);
                let z = self.damp[k].lp(self.line[k].read(d), damp) * g[k];
                o[k] = z;
                sum += z;
            }
            sum *= 0.25;
            for k in 0..8 {
                let inp = x[k & 1] * if k & 2 == 0 { 0.5 } else { -0.5 };
                let v = inp + o[k] - sum;
                self.line[k].push(if v.abs() > 1.0 { 3.0 * sat(v / 3.0) } else { v });
            }
            let wl = o[0] - o[2] + o[4] - o[6];
            let wr = o[1] - o[3] + o[5] - o[7];
            if shim > 0.0 {
                self.shim_out = [self.shim[0].run(wr * 0.5, ratio), self.shim[1].run(wl * 0.5, ratio)];
            } else {
                self.shim_out = [0.0; 2];
            }
            let m = (wl + wr) * 0.5;
            let s = (wl - wr) * 0.5 * width;
            l[i] = self.out[0].lp(m + s, 0.9) * level;
            r[i] = self.out[1].lp(m - s, 0.9) * level;
        }
    }
}
