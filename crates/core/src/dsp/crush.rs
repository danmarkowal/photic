//! CRUSH: eighteen distortions at 4x oversampling, followed by sample rate and bit reduction.
use super::util::{db, lerp, sat, DcBlock, Over, Rng, Svf, SvfC};
use super::{Ctx, Plain};
use crate::params::P;

#[derive(Default)]
struct Chan {
    over: Over,
    dc: DcBlock,
    lp: [Svf; 2],
    held: f32,
    ph: f32,
}

pub struct Crush {
    ch: [Chan; 2],
    rng: Rng,
    next: f32,
    drive: f32,
    /// Type now and before, with the crossfade between them.
    model: [usize; 2],
    x: f32,
    /// Level going into the bit reduction, and power before and after everything, for DIRT.
    level: f32,
    power: [f32; 2],
    even: f32,
}

#[inline]
pub(super) fn shape(kind: usize, x: f32) -> f32 {
    match kind {
        0 => sat(x),
        1 => (x * std::f32::consts::FRAC_PI_2).sin(),
        2 => x.signum() * (1.0 - (-3.0 * x.abs()).exp()) * 0.9,
        3 => {
            if x.abs() <= 1.0 {
                x
            } else {
                -x.signum() * (2.0 - x.abs()).clamp(-1.0, 1.0).abs().max(0.6)
            }
        }
        4 => {
            if x > 0.0 {
                1.0 - (-x).exp()
            } else {
                sat(x * 0.7) * 1.1
            }
        }
        5 => {
            let i = (x.clamp(-1.0, 1.0) * 127.0) as i32;
            ((i ^ (i >> 1) ^ 0x15) - 21) as f32 / 127.0
        }
        // DIODE: a pair of unlike diodes.
        6 => {
            if x > 0.0 { 0.75 * (1.0 - (-2.2 * x).exp()) } else { -0.95 * (1.0 - (1.4 * x).exp()) }
        }
        7 => x.clamp(-0.8, 0.8) * 1.1,
        // FUZZ: starved, with a dead zone around zero.
        8 => {
            let y = x - 0.12 * sat(x * 9.0);
            (y * 6.0).clamp(-0.75, 0.9)
        }
        9 => (x + 1.0).rem_euclid(2.0) - 1.0,
        10 => sat(x.abs() * 1.6) * 1.2 - 0.5,
        // OCTAVE: half the wave flipped over.
        11 => sat(if x > 0.0 { x * 1.5 } else { x * -0.9 }) * 1.1 - 0.35 + 0.35 * sat(x),
        // CHEBY: third and fifth harmonic from a clean tone.
        12 => {
            let y = sat(x);
            let y2 = y * y;
            0.45 * y + 0.4 * y * (4.0 * y2 - 3.0) + 0.25 * y * (16.0 * y2 * y2 - 20.0 * y2 + 5.0)
        }
        13 => {
            let y = sat(x) * 4.0;
            (y.round() + 0.25 * sat((y - y.round()) * 8.0)) * 0.25
        }
        // ZERO X: only the sign survives, softened near zero.
        14 => sat(x * 60.0) * 0.6 * (0.35 + 0.65 * sat(x.abs() * 2.0)),
        // PINCH: crossover distortion.
        15 => {
            let a = (x.abs() - 0.16).max(0.0);
            x.signum() * sat(a * 1.5) * 1.05
        }
        // BITWISE: ands neighbouring levels together.
        16 => {
            let i = (x.abs().min(1.5) * 170.0) as i32;
            x.signum() * ((i & (i.wrapping_mul(3) >> 1)) | (i & 0x30)) as f32 / 190.0
        }
        // OVERKILL: folded, then crushed flat.
        _ => sat(3.0 * (x * 2.4 + 0.6 * (x * 9.0).sin()).sin()) * 0.85,
    }
}

impl Crush {
    pub fn new() -> Self {
        Crush { ch: Default::default(), rng: Rng::new(9), next: 1.0, drive: 1.0, model: [0; 2], x: 1.0, level: 0.0, power: [0.0; 2], even: 1.0 }
    }
    pub fn reset(&mut self) {
        *self = Self::new();
    }
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32], c: &mut Ctx, p: &Plain) {
        let kind = p.int(P::CrType);
        if kind != self.model[0] {
            self.model = [kind, self.model[0]];
            self.x = 0.0;
        }
        let was = self.model[1];
        let d = p.get(P::CrDrive);
        let target = db(d);
        let bias = p.get(P::CrBias) * 0.7;
        let makeup = db(-d * 0.42);
        let rate = p.get(P::CrRate);
        let bits = p.get(P::CrBits);
        let q = 2f32.powf(bits - 1.0);
        let jit = c.wild(p.get(P::CrJit));
        let tone = p.get(P::CrTone);
        let tc = SvfC::new(tone.min(c.sr * 0.45), 0.707, c.sr);
        let dirty = d > 0.05 || bias.abs() > 0.01 || kind == 5 || kind >= 7;
        let (up, down) = (1.0 - (-1.0 / (0.001 * c.sr)).exp(), 1.0 - (-1.0 / (0.12 * c.sr)).exp());
        // DIRT adds grit, not level, whatever comes in.
        let hold = (p.get(P::M1) * 4.0).min(1.0);
        let pace = 1.0 - (-1.0 / (0.06 * c.sr)).exp();
        for i in 0..l.len() {
            // The steps shrink along with quiet music, which would otherwise round to silence.
            let scale = (self.level * 2.0).clamp(1e-5, 1.0);
            let mut loudest = 0.0f32;
            let before = l[i] * l[i] + r[i] * r[i];
            self.drive += (target - self.drive) * 0.01;
            let x4 = self.x;
            self.x = (self.x + 1.0 / (0.004 * c.sr)).min(1.0);
            for (ch, x) in [&mut l[i], &mut r[i]].into_iter().enumerate() {
                let s = &mut self.ch[ch];
                let mut y = *x;
                if dirty {
                    let y4 = s.over.run(y * self.drive + bias, |v| if x4 < 1.0 { lerp(shape(was, v), shape(kind, v), x4) } else { shape(kind, v) });
                    y = s.dc.run(y4, 0.9985) * makeup;
                }
                if rate > 1.01 {
                    s.ph += 1.0;
                    if s.ph >= self.next {
                        s.ph -= self.next;
                        s.held = y;
                        if ch == 1 {
                            self.next = (rate * (1.0 + self.rng.bi() * 0.9 * jit)).max(1.0);
                        }
                    }
                    y = s.held;
                }
                loudest = loudest.max(y.abs());
                if bits < 15.9 {
                    y = (y / scale * q).round() / q * scale;
                }
                if tone < 19_000.0 {
                    y = s.lp[0].run(y, &tc).0;
                    y = s.lp[1].run(y, &tc).0;
                }
                *x = y;
            }
            self.level += (loudest - self.level) * if loudest > self.level { up } else { down };
            self.power[0] += (before - self.power[0]) * pace;
            self.power[1] += (l[i] * l[i] + r[i] * r[i] - self.power[1]) * pace;
            let want = ((self.power[0] + 1e-10) / (self.power[1] + 1e-10)).sqrt().clamp(0.1, 4.0);
            self.even += (1.0 + (want - 1.0) * hold - self.even) * pace;
            l[i] *= self.even;
            r[i] *= self.even;
        }
    }
}
impl Default for Crush {
    fn default() -> Self {
        Self::new()
    }
}
