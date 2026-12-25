//! RING: ring and amplitude modulation, frequency shifting, and an FM voice that follows the
//! input's envelope.
use super::util::{coef_ms, osc, semi, Hilbert, OnePole, Rng};
use super::{Clock, Ctx, Plain};
use crate::params::{Module, DIV_BEATS, P};

pub struct Ring {
    ph: [f32; 2],
    mph: f32,
    hil: [Hilbert; 2],
    env: [OnePole; 2],
    clock: Clock,
    offset: f32,
    freq: f32,
    rng: Rng,
}

impl Ring {
    pub fn new() -> Self {
        Ring {
            ph: [0.0; 2],
            mph: 0.0,
            hil: Default::default(),
            env: Default::default(),
            clock: Clock::default(),
            offset: 0.0,
            freq: 220.0,
            rng: Rng::new(3),
        }
    }
    pub fn reset(&mut self) {
        *self = Self::new();
    }
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32], c: &mut Ctx, p: &Plain) {
        let n = l.len();
        let hop = p.int(P::RiHop);
        if hop == 0 {
            self.offset = 0.0;
        } else if let Some((_, k)) = self.clock.tick(c, DIV_BEATS[hop - 1], 0.0, n) {
            let mut rng = c.step_rng(0x12, k, DIV_BEATS[hop - 1]);
            self.offset = rng.bi() * p.get(P::RiRange) * c.chaos.min(1.0);
            c.event(Module::Ring, rng.bi(), self.offset, 0.7, 0.2);
        }
        let mode = p.int(P::RiMode);
        let f = c.tune.snap_hz(p.get(P::RiFreq) * semi(self.offset)).clamp(0.5, c.sr * 0.45);
        self.freq += (f - self.freq) * 0.35;
        let ratio = p.get(P::RiMod);
        // At full tonality the modulator sits on whole harmonics.
        let near = if ratio >= 1.0 { ratio.round() } else { 1.0 / (1.0 / ratio).round() };
        let ratio = ratio + (near - ratio) * ((c.tune.tonality - 0.5) * 2.0).clamp(0.0, 1.0);
        let fm = p.get(P::RiFm);
        let index = fm * fm * 1.3;
        let wave = p.int(P::RiWave);
        let noise = p.get(P::RiNoise);
        let wide = p.get(P::RiWide);
        let dt = self.freq / c.sr;
        let mdt = (dt * ratio).min(0.45);
        let det = wide * 1.5 / c.sr + dt * wide * 0.003;
        let (att, rel) = (coef_ms(1.0, c.sr), coef_ms(45.0, c.sr));
        for i in 0..n {
            self.mph += mdt;
            self.mph -= self.mph.floor();
            let m = osc(0, self.mph, mdt) * index;
            let w = self.rng.bi() * noise;
            for (ch, x) in [&mut l[i], &mut r[i]].into_iter().enumerate() {
                let inc = dt + if ch == 0 { -det } else { det };
                self.ph[ch] += inc;
                self.ph[ch] -= self.ph[ch].floor();
                let mut q = self.ph[ch] + m;
                q -= q.floor();
                let o = osc(wave, q, inc.abs().max(1e-6)) * (1.0 - noise) + w;
                *x = match mode {
                    0 => *x * o * 1.4,
                    1 => *x * (0.5 + 0.5 * o) * 1.3,
                    2 => {
                        let (re, im) = self.hil[ch].run(*x);
                        let mut q2 = q + 0.25;
                        q2 -= q2.floor();
                        re * osc(0, q2, dt) - im * osc(0, q, dt) + *x * w
                    }
                    _ => {
                        let a = x.abs();
                        let e = &mut self.env[ch];
                        let e = e.lp(a, if a > e.y { att } else { rel });
                        o * e * 1.6
                    }
                };
            }
        }
    }
}
impl Default for Ring {
    fn default() -> Self {
        Self::new()
    }
}
