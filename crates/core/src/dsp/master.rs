//! Final stage: low-end protection, tone, dynamics, width, loudness matching and limiting.
use super::util::{coef_hz, coef_ms, db, DcBlock, OnePole, Split, Svf, SvfC};
use super::rack::{level::Level, Buf, Knobs};
use super::{Ctx, Plain, BLOCK};
use crate::fx::Fx;
use crate::params::P;

pub struct Master {
    /// OTT, squash, limit and overkill, shared with the rack.
    level: Level,
    split: [Split; 2],
    split_dry: [Split; 2],
    eq: [[Svf; 3]; 2],
    dc: [DcBlock; 2],
    side: Svf,
    env: f32,
    gate: f32,
    // Loudness matching
    ka: [OnePole; 2],
    kb: [OnePole; 2],
    e_dry: f32,
    e_wet: f32,
    makeup: f32,
    lim: f32,
    duck: f32,
    /// Makeup in dB and limiter reduction, for the UI.
    pub gain_db: f32,
}

impl Master {
    pub fn new(sr: f32) -> Self {
        Master {
            level: Level::new(sr),
            split: Default::default(),
            split_dry: Default::default(),
            eq: Default::default(),
            dc: Default::default(),
            side: Default::default(),
            env: 0.0,
            gate: 1.0,
            ka: Default::default(),
            kb: Default::default(),
            e_dry: 0.0,
            e_wet: 0.0,
            makeup: 1.0,
            lim: 1.0,
            duck: 0.0,
            gain_db: 0.0,
        }
    }
    pub fn reset(&mut self, sr: f32) {
        *self = Self::new(sr);
    }
    /// Processes the wet signal in `l`/`r`; `dl`/`dr` is the untouched input.
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32], dl: &[f32], dr: &[f32], c: &Ctx, p: &Plain) {
        let sr = c.sr;
        let n = l.len();
        let keep = p.get(P::LowKeep);
        if keep > 20.0 {
            let k = SvfC::new(keep, 0.707, sr);
            for (ch, (w, d)) in [(&mut *l, dl), (&mut *r, dr)].into_iter().enumerate() {
                for i in 0..n {
                    let hi = self.split[ch].run(w[i], &k).1;
                    let lo = self.split_dry[ch].run(d[i], &k).0;
                    w[i] = hi + lo;
                }
            }
        }
        let (lo, mid, hi) = (p.get(P::MaLow), p.get(P::MaMid), p.get(P::MaHigh));
        let cl = SvfC::new(180.0, 0.6, sr);
        let cm = SvfC::new(p.get(P::MaMidF), 0.9, sr);
        let ch_ = SvfC::new(5200.0, 0.6, sr);
        let (gl, gm, gh) = (db(lo) - 1.0, db(mid) - 1.0, db(hi) - 1.0);
        let dyn_ = p.int(P::MaDyn);
        let thr = db(p.get(P::MaThr));
        let ratio = p.get(P::MaRatio);
        let (att, rel) = (coef_ms(p.get(P::MaAtt), sr), coef_ms(p.get(P::MaRel), sr));
        let width = p.get(P::MaWidth);
        let mono = p.get(P::MaMono);
        let cs = SvfC::new(mono.max(20.0), 0.707, sr);
        let hp = coef_hz(140.0, sr);
        let shelf = coef_hz(1800.0, sr);
        let slow = coef_ms(1100.0, sr);
        let auto = p.on(P::Auto);
        let duck = p.get(P::Duck);
        let (da, dr_) = (coef_ms(4.0, sr), coef_ms(180.0, sr));
        let lrel = coef_ms(70.0, sr);
        let dcr = 1.0 - 60.0 / sr;
        if dyn_ >= 3 {
            let mut w: Buf = [[0.0; BLOCK]; 2];
            w[0][..n].copy_from_slice(l);
            w[1][..n].copy_from_slice(r);
            // The threshold knob reads as "how much": lower means more.
            let much = (-p.get(P::MaThr) / 48.0).clamp(0.0, 1.0);
            let rel = p.get(P::MaRel);
            let (fx, k) = match dyn_ {
                3 => (Fx::Multiband, Knobs { a: much, b: rel, c: 0.0 }),
                4 => (Fx::Squash, Knobs { a: much, b: rel, c: 0.3 }),
                5 => (Fx::Maximise, Knobs { a: much * 24.0, b: rel, c: 0.0 }),
                _ => (Fx::Overkill, Knobs { a: much, b: much, c: 0.0 }),
            };
            self.level.run(fx, &mut w, n, c, &k);
            l.copy_from_slice(&w[0][..n]);
            r.copy_from_slice(&w[1][..n]);
        }
        for i in 0..n {
            let mut x = [self.dc[0].run(l[i], dcr), self.dc[1].run(r[i], dcr)];
            for ch in 0..2 {
                let y = x[ch];
                let mut o = y;
                if gl != 0.0 {
                    o += self.eq[ch][0].run(y, &cl).0 * gl;
                }
                if gm != 0.0 {
                    o += self.eq[ch][1].run(y, &cm).1 * gm;
                }
                if gh != 0.0 {
                    o += self.eq[ch][2].run(y, &ch_).2 * gh;
                }
                x[ch] = o;
            }
            if dyn_ == 1 || dyn_ == 2 {
                let a = x[0].abs().max(x[1].abs());
                self.env += (a - self.env) * if a > self.env { att } else { rel };
                if dyn_ == 1 {
                    let over = (self.env / thr).max(1.0);
                    let g = over.powf(1.0 / ratio - 1.0);
                    // Half of the threshold reduction is made up.
                    let up = (1.0 / thr).powf((1.0 - 1.0 / ratio) * 0.5);
                    x = [x[0] * g * up, x[1] * g * up];
                } else {
                    let open = if self.env > thr { 1.0 } else { 0.0 };
                    self.gate += (open - self.gate) * if open > self.gate { 0.02 } else { rel };
                    x = [x[0] * self.gate, x[1] * self.gate];
                }
            }
            let m = (x[0] + x[1]) * 0.5;
            let mut s = (x[0] - x[1]) * 0.5 * width;
            if mono > 21.0 {
                s = self.side.run(s, &cs).2;
            }
            x = [m + s, m - s];

            // Loudness matching on a high-passed, treble-lifted signal, held while the input
            // is silent so tails fade naturally.
            let kd = self.ka[0].hp((dl[i] + dr[i]) * 0.5, hp);
            let kd = kd + 0.5 * self.kb[0].hp(kd, shelf);
            let kd2 = kd * kd + 0.25 * (dl[i] - dr[i]).powi(2) * 0.5;
            let kw = self.ka[1].hp((x[0] + x[1]) * 0.5, hp);
            let kw = kw + 0.5 * self.kb[1].hp(kw, shelf);
            let kw2 = kw * kw + 0.25 * (x[0] - x[1]).powi(2) * 0.5;
            if c.env > 0.002 {
                self.e_dry += (kd2 - self.e_dry) * slow;
                self.e_wet += (kw2 - self.e_wet) * slow;
            }
            let want = if auto {
                ((self.e_dry + 2e-6) / (self.e_wet + 2e-6)).sqrt().clamp(0.16, 5.0)
            } else {
                1.0
            };
            self.makeup += (want - self.makeup) * 0.0005;
            let a = dl[i].abs().max(dr[i].abs());
            self.duck += (a - self.duck) * if a > self.duck { da } else { dr_ };
            let g = self.makeup * (1.0 - duck * (self.duck * 4.0).min(1.0));
            x = [x[0] * g, x[1] * g];

            let pk = x[0].abs().max(x[1].abs());
            let need = if pk > 0.95 { 0.95 / pk } else { 1.0 };
            self.lim = if need < self.lim { need } else { self.lim + (need - self.lim) * lrel };
            l[i] = x[0] * self.lim;
            r[i] = x[1] * self.lim;
        }
        self.gain_db = 20.0 * (self.makeup * self.lim).max(1e-5).log10();
    }
}
