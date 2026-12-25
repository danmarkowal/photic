//! FILTER: multimode state variable filter, a morphing vowel filter and seven analogue characters.
use super::util::{lerp, sat, semi, Svf, SvfC};
use super::rack::{filters::Filters, Buf, Knobs};
use super::{tune, Ctx, Plain, BLOCK};
use crate::fx::Fx;
use crate::params::P;

/// First three formants of A E I O U and their levels.
pub(super) const VOWELS: [[f32; 3]; 5] =
    [[800.0, 1150.0, 2900.0], [400.0, 1600.0, 2700.0], [270.0, 2140.0, 2950.0], [450.0, 800.0, 2830.0], [325.0, 700.0, 2700.0]];
pub(super) const LEVELS: [[f32; 3]; 5] = [[1.0, 0.6, 0.35], [1.0, 0.35, 0.4], [1.0, 0.4, 0.35], [1.0, 0.45, 0.15], [1.0, 0.25, 0.1]];

pub struct Filter {
    s: [[Svf; 3]; 2],
    /// The rack's filters, one per side so the two can be split.
    extra: [Filters; 2],
    kind: usize,
}

impl Filter {
    pub fn new(sr: f32) -> Self {
        Filter { s: Default::default(), extra: [Filters::new(sr), Filters::new(sr)], kind: 0 }
    }
    pub fn reset(&mut self) {
        self.s = Default::default();
        self.extra.iter_mut().for_each(Filters::reset);
    }
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32], c: &mut Ctx, p: &Plain) {
        let kind = p.int(P::FiType);
        let res = p.get(P::FiRes);
        let q = 0.6 * 30f32.powf(res);
        let split = p.get(P::FiSplit) * 24.0;
        if kind >= 7 {
            if kind != self.kind {
                self.extra.iter_mut().for_each(Filters::reset);
            }
            self.kind = kind;
            let fx = [Fx::LadderLp, Fx::Acid, Fx::MsLp, Fx::Comb, Fx::CombNeg, Fx::Dual, Fx::SteepLp][(kind - 7).min(6)];
            let n = l.len();
            for (ch, x) in [l, r].into_iter().enumerate() {
                let f = p.get(P::FiCut) * semi(if ch == 0 { -split } else { split });
                // Combs are heard as notes, so they belong in the key.
                let f = if matches!(fx, Fx::Comb | Fx::CombNeg) { c.tune.snap_hz(f * 0.25) } else { f };
                let (b, d) = match fx {
                    Fx::Comb | Fx::CombNeg => (0.4 + 0.58 * res, 0.75),
                    Fx::Dual => (0.4, res),
                    Fx::SteepLp => (res, 4.0),
                    _ => (res, 0.35),
                };
                let mut w: Buf = [[0.0; BLOCK]; 2];
                w[ch][..n].copy_from_slice(x);
                self.extra[ch].run(fx, &mut w, n, c, &Knobs { a: tune::note(f), b, c: d });
                x.copy_from_slice(&w[ch][..n]);
            }
            return;
        }
        for (ch, x) in [l, r].into_iter().enumerate() {
            let s = &mut self.s[ch];
            let off = semi(if ch == 0 { -split } else { split });
            if kind == 6 {
                let v = p.get(P::FiVow).clamp(0.0, 4.0);
                let a = (v as usize).min(3);
                let t = v - a as f32;
                let fq = 6.0 + 18.0 * res;
                // The cutoff knob scales the whole throat; 4 kHz is a human one.
                let throat = (p.get(P::FiCut) / 4000.0).clamp(0.4, 2.5) * off;
                let mut co = [SvfC::new(500.0, 1.0, c.sr); 3];
                let mut lv = [0.0; 3];
                for k in 0..3 {
                    let f = VOWELS[a][k] * (VOWELS[a + 1][k] / VOWELS[a][k]).powf(t);
                    co[k] = SvfC::new(f * throat, fq, c.sr);
                    lv[k] = lerp(LEVELS[a][k], LEVELS[a + 1][k], t) * fq.sqrt() * 0.9;
                }
                for x in x.iter_mut() {
                    let i = *x;
                    let mut y = 0.0;
                    for k in 0..3 {
                        y += s[k].run(i, &co[k]).1 * lv[k];
                    }
                    *x = y;
                }
                continue;
            }
            let f = (p.get(P::FiCut) * off).clamp(20.0, c.sr * 0.45);
            let c1 = SvfC::new(f, q, c.sr);
            let c2 = SvfC::new(f, 0.7, c.sr);
            let bp = q.max(0.7).sqrt();
            let trim = 1.0 / (1.0 + res * 0.8);
            for x in x.iter_mut() {
                let (lo, ba, hi) = s[0].run(*x, &c1);
                let y = match kind {
                    0 => lo * trim,
                    1 => s[1].run(lo, &c2).0 * trim,
                    2 => ba * bp,
                    3 => hi * trim,
                    4 => s[1].run(hi, &c2).2 * trim,
                    _ => lo + hi,
                };
                *x = if y.abs() > 1.5 { 1.5 * sat(y / 1.5) } else { y };
            }
        }
    }
}
