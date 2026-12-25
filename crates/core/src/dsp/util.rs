//! Small DSP building blocks.
use std::f32::consts::{PI, TAU};

#[inline]
pub fn hash(a: u32, b: u32) -> u32 {
    let mut x = a.wrapping_mul(0x9E37_79B1) ^ b.wrapping_add(0x7F4A_7C15).wrapping_mul(0x85EB_CA77);
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    x = x.wrapping_mul(0x297A_2D39);
    x ^ (x >> 15)
}

#[derive(Clone, Copy, Debug)]
pub struct Rng(u32);
impl Rng {
    pub fn new(seed: u32) -> Self {
        Rng(hash(seed, 0xA5A5_1234) | 1)
    }
    #[inline]
    pub fn next_u32(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x.wrapping_mul(0x9E37_79B1) ^ (x >> 16)
    }
    /// 0..1
    #[inline]
    pub fn uni(&mut self) -> f32 {
        (self.next_u32() >> 8) as f32 * (1.0 / 16_777_216.0)
    }
    /// -1..1
    #[inline]
    pub fn bi(&mut self) -> f32 {
        self.uni() * 2.0 - 1.0
    }
    #[inline]
    pub fn chance(&mut self, p: f32) -> bool {
        self.uni() < p
    }
    #[inline]
    pub fn below(&mut self, n: usize) -> usize {
        ((self.uni() * n as f32) as usize).min(n.saturating_sub(1))
    }
}

#[inline]
pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}
#[inline]
pub fn db(x: f32) -> f32 {
    (x * 0.115_129_25).exp()
}
#[inline]
pub fn semi(x: f32) -> f32 {
    (x * 0.057_762_265).exp()
}
#[inline]
pub fn smoothstep(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}
/// Per-sample coefficient of a one-pole that covers 63% of the way in `ms`.
#[inline]
pub fn coef_ms(ms: f32, sr: f32) -> f32 {
    1.0 - (-1.0 / (ms.max(0.01) * 0.001 * sr)).exp()
}
/// Per-sample coefficient of a one-pole lowpass.
#[inline]
pub fn coef_hz(hz: f32, sr: f32) -> f32 {
    1.0 - (-TAU * hz.min(sr * 0.49) / sr).exp()
}
/// Rational tanh approximation; monotonic and bounded to ±1.
#[inline]
pub fn sat(x: f32) -> f32 {
    let x = x.clamp(-3.0, 3.0);
    x * (27.0 + x * x) / (27.0 + 9.0 * x * x)
}
/// Equal power pan gains, unity at centre.
#[inline]
pub fn pan(p: f32) -> (f32, f32) {
    let a = (p.clamp(-1.0, 1.0) + 1.0) * PI * 0.25;
    (a.cos() * std::f32::consts::SQRT_2, a.sin() * std::f32::consts::SQRT_2)
}
#[inline]
pub fn hermite(xm: f32, x0: f32, x1: f32, x2: f32, t: f32) -> f32 {
    let c = (x1 - xm) * 0.5;
    let v = x0 - x1;
    let w = c + v;
    let a = w + v + (x2 - x0) * 0.5;
    ((((a * t) - (w + a)) * t) + c) * t + x0
}

/// Stereo history, addressed by absolute sample time.
pub struct Tape {
    buf: Vec<[f32; 2]>,
    mask: usize,
    /// Number of samples written so far; the next write goes here.
    pub now: i64,
}
impl Tape {
    pub fn new(min_len: usize) -> Self {
        let len = min_len.next_power_of_two();
        Tape { buf: vec![[0.0; 2]; len], mask: len - 1, now: 0 }
    }
    pub fn clear(&mut self) {
        self.buf.fill([0.0; 2]);
    }
    pub fn len(&self) -> usize {
        self.buf.len()
    }
    pub fn is_empty(&self) -> bool {
        self.now == 0
    }
    #[inline]
    pub fn push(&mut self, l: f32, r: f32) {
        let i = self.now as usize & self.mask;
        self.buf[i] = [l, r];
        self.now += 1;
    }
    #[inline]
    pub fn at(&self, t: i64) -> [f32; 2] {
        self.buf[t as usize & self.mask]
    }
    /// Cubic read at an absolute, fractional time.
    #[inline]
    pub fn read(&self, t: f64) -> [f32; 2] {
        let i = t.floor();
        let f = (t - i) as f32;
        let i = i as i64;
        let (a, b, c, d) = (self.at(i - 1), self.at(i), self.at(i + 1), self.at(i + 2));
        [hermite(a[0], b[0], c[0], d[0], f), hermite(a[1], b[1], c[1], d[1], f)]
    }
}

/// Mono delay line.
pub struct Line {
    buf: Vec<f32>,
    mask: usize,
    pos: usize,
}
impl Line {
    pub fn new(min_len: usize) -> Self {
        let len = (min_len + 4).next_power_of_two();
        Line { buf: vec![0.0; len], mask: len - 1, pos: 0 }
    }
    pub fn clear(&mut self) {
        self.buf.fill(0.0);
    }
    #[inline]
    pub fn push(&mut self, x: f32) {
        self.pos = (self.pos + 1) & self.mask;
        self.buf[self.pos] = x;
    }
    #[inline]
    fn back(&self, n: usize) -> f32 {
        self.buf[self.pos.wrapping_sub(n) & self.mask]
    }
    /// `d` samples ago; 0 is the last pushed sample.
    #[inline]
    pub fn read(&self, d: f32) -> f32 {
        let d = d.clamp(1.0, (self.mask - 3) as f32);
        let i = d as usize;
        let f = d - i as f32;
        hermite(self.back(i - 1), self.back(i), self.back(i + 1), self.back(i + 2), f)
    }
    #[inline]
    pub fn tap(&self, d: usize) -> f32 {
        self.back(d)
    }
}

#[derive(Clone, Copy, Default)]
pub struct OnePole {
    pub y: f32,
}
impl OnePole {
    #[inline]
    pub fn lp(&mut self, x: f32, c: f32) -> f32 {
        self.y += (x - self.y) * c;
        self.y
    }
    #[inline]
    pub fn hp(&mut self, x: f32, c: f32) -> f32 {
        x - self.lp(x, c)
    }
}

/// Trapezoidal state variable filter.
#[derive(Clone, Copy, Default)]
pub struct Svf {
    a: f32,
    b: f32,
}
#[derive(Clone, Copy)]
pub struct SvfC {
    g: f32,
    k: f32,
    a1: f32,
}
impl SvfC {
    /// `q` of 0.707 is flat.
    pub fn new(hz: f32, q: f32, sr: f32) -> Self {
        let g = (PI * (hz / sr).clamp(1e-5, 0.49)).tan();
        let k = 1.0 / q;
        SvfC { g, k, a1: 1.0 / (1.0 + g * (g + k)) }
    }
}
impl Svf {
    /// Returns (low, band, high); band is scaled to unity peak gain.
    #[inline]
    pub fn run(&mut self, x: f32, c: &SvfC) -> (f32, f32, f32) {
        let v3 = x - self.b;
        let v1 = c.a1 * (self.a + c.g * v3);
        let v2 = self.b + c.g * v1;
        self.a = 2.0 * v1 - self.a;
        self.b = 2.0 * v2 - self.b;
        (v2, v1 * c.k, x - c.k * v1 - v2)
    }
}

impl Svf {
    /// Softly limits the filter's memory, which is what makes some analogue filters growl.
    #[inline]
    pub fn clip(&mut self, lim: f32) {
        self.a = lim * sat(self.a / lim);
        self.b = lim * sat(self.b / lim);
    }
}

/// Linkwitz-Riley 24 dB/oct split.
#[derive(Clone, Copy, Default)]
pub struct Split {
    s: [Svf; 3],
}
impl Split {
    #[inline]
    pub fn run(&mut self, x: f32, c: &SvfC) -> (f32, f32) {
        let (l, _, h) = self.s[0].run(x, c);
        let (ll, _, _) = self.s[1].run(l, c);
        let (_, _, hh) = self.s[2].run(h, c);
        (ll, hh)
    }
}

pub struct DcBlock {
    x: f32,
    y: f32,
}
impl Default for DcBlock {
    fn default() -> Self {
        DcBlock { x: 0.0, y: 0.0 }
    }
}
impl DcBlock {
    #[inline]
    pub fn run(&mut self, x: f32, r: f32) -> f32 {
        self.y = x - self.x + r * self.y;
        self.x = x;
        self.y
    }
}

/// 2x up/down sampling with polyphase allpass half-band filters.
#[derive(Clone, Copy, Default)]
pub struct Half {
    a: [[f32; 2]; 2],
    b: [[f32; 2]; 2],
}
const HA: [f32; 2] = [0.079_866_43, 0.545_353_65];
const HB: [f32; 2] = [0.283_829_34, 0.834_411_9];
#[inline]
fn ap(s: &mut [f32; 2], x: f32, c: f32) -> f32 {
    let y = s[0] + c * (x - s[1]);
    s[0] = x;
    s[1] = y;
    y
}
impl Half {
    #[inline]
    pub fn up(&mut self, x: f32) -> [f32; 2] {
        let mut p = x;
        let mut q = x;
        for i in 0..2 {
            p = ap(&mut self.a[i], p, HA[i]);
            q = ap(&mut self.b[i], q, HB[i]);
        }
        [p, q]
    }
    #[inline]
    pub fn down(&mut self, x: [f32; 2]) -> f32 {
        let mut p = x[1];
        let mut q = x[0];
        for i in 0..2 {
            p = ap(&mut self.a[i], p, HA[i]);
            q = ap(&mut self.b[i], q, HB[i]);
        }
        (p + q) * 0.5
    }
}

/// Two-tap granular pitch shifter for feedback paths.
pub struct Shifter {
    line: Line,
    phase: f32,
    win: f32,
}
impl Shifter {
    pub fn new(sr: f32, ms: f32) -> Self {
        let win = ms * 0.001 * sr;
        Shifter { line: Line::new(win as usize + 8), phase: 0.0, win }
    }
    pub fn clear(&mut self) {
        self.line.clear();
    }
    #[inline]
    pub fn run(&mut self, x: f32, ratio: f32) -> f32 {
        self.line.push(x);
        self.phase += (1.0 - ratio) / self.win;
        self.phase -= self.phase.floor();
        let p2 = if self.phase >= 0.5 { self.phase - 0.5 } else { self.phase + 0.5 };
        let w = |p: f32| {
            let s = (PI * p).sin();
            s * s
        };
        self.line.read(self.phase * self.win + 1.0) * w(self.phase)
            + self.line.read(p2 * self.win + 1.0) * w(p2)
    }
}

/// Band-limited-enough oscillator shapes for modulators and carriers. `p` is 0..1.
#[inline]
pub fn osc(kind: usize, p: f32, dt: f32) -> f32 {
    let blep = |t: f32| {
        if t < dt {
            let t = t / dt;
            t + t - t * t - 1.0
        } else if t > 1.0 - dt {
            let t = (t - 1.0) / dt;
            t * t + t + t + 1.0
        } else {
            0.0
        }
    };
    match kind {
        0 => (TAU * p).sin(),
        1 => 1.0 - 4.0 * (p - 0.5).abs(),
        2 => 2.0 * p - 1.0 - blep(p),
        _ => {
            let q = if p >= 0.5 { p - 0.5 } else { p + 0.5 };
            (if p < 0.5 { 1.0 } else { -1.0 }) + blep(p) - blep(q)
        }
    }
}

/// 90 degree phase difference network (Olli Niemitalo).
#[derive(Clone, Copy, Default)]
pub struct Hilbert {
    x: [[[f32; 2]; 4]; 2],
    y: [[[f32; 2]; 4]; 2],
    d: f32,
}
const H0: [f32; 4] = [0.692_387_8, 0.936_065_4, 0.988_229_5, 0.998_748_8];
const H1: [f32; 4] = [0.402_192_12, 0.856_171_1, 0.972_291, 0.995_288_5];
impl Hilbert {
    #[inline]
    pub fn run(&mut self, input: f32) -> (f32, f32) {
        let mut out = [input; 2];
        for b in 0..2 {
            for s in 0..4 {
                let c = if b == 0 { H0[s] } else { H1[s] };
                let x = out[b];
                let y = c * c * (x + self.y[b][s][1]) - self.x[b][s][1];
                self.x[b][s] = [x, self.x[b][s][0]];
                self.y[b][s] = [y, self.y[b][s][0]];
                out[b] = y;
            }
        }
        let re = self.d;
        self.d = out[0];
        (re, out[1])
    }
}


/// Four times oversampling around a waveshaper.
#[derive(Clone, Copy, Default)]
pub struct Over {
    up: [Half; 2],
    down: [Half; 2],
}
impl Over {
    #[inline]
    pub fn run(&mut self, x: f32, f: impl Fn(f32) -> f32) -> f32 {
        let a = self.up[0].up(x);
        let mut b = [0.0; 2];
        for (j, a) in a.into_iter().enumerate() {
            let o = self.up[1].up(a);
            b[j] = self.down[1].down([f(o[0]), f(o[1])]);
        }
        self.down[0].down(b)
    }
}

/// Four-stage ladder with a saturating feedback path.
#[derive(Clone, Copy, Default)]
pub struct Ladder {
    s: [f32; 4],
}
#[derive(Clone, Copy)]
pub struct LadderC {
    g: f32,
    d: f32,
    k: f32,
}
impl LadderC {
    /// `k` self-oscillates at 4.
    pub fn new(hz: f32, k: f32, sr: f32) -> Self {
        let g = (PI * (hz / sr).clamp(1e-5, 0.47)).tan();
        LadderC { g: g / (1.0 + g), d: 1.0 / (1.0 + g), k }
    }
}
impl Ladder {
    /// Returns the input after feedback and the four stage outputs.
    #[inline]
    pub fn run(&mut self, x: f32, c: &LadderC) -> [f32; 5] {
        let g = c.g;
        let s = (((self.s[0] * g + self.s[1]) * g + self.s[2]) * g + self.s[3]) * c.d;
        let u = sat((x - c.k * s) / (1.0 + c.k * g * g * g * g));
        let mut o = [u; 5];
        for i in 0..4 {
            let v = (o[i] - self.s[i]) * g;
            let y = v + self.s[i];
            self.s[i] = y + v;
            o[i + 1] = y;
        }
        o
    }
}

/// Granular pitch shifter with two overlapping, optionally jittered grains. Each grain keeps the
/// ratio and length it was born with, so both can change at any time without a click.
#[derive(Clone, Copy)]
pub struct Grains {
    ph: [f32; 2],
    inc: [f32; 2],
    ratio: [f32; 2],
    /// How far back the grain starts.
    from: [f32; 2],
    /// Set until the first grain has begun.
    idle: bool,
}
impl Default for Grains {
    fn default() -> Self {
        Grains { ph: [1.0, 0.5], inc: [1e-4; 2], ratio: [1.0; 2], from: [0.0; 2], idle: true }
    }
}
impl Grains {
    /// Reads `line`, which must have been fed already, at `ratio`. `len` is in samples.
    #[inline]
    pub fn run(&mut self, line: &Line, ratio: f32, len: f32, jitter: f32, rng: &mut Rng) -> f32 {
        self.read_at(|d| line.read(d), 0.0, ratio, len, |len| jitter * rng.uni() * len)
    }
    /// The same through any delay line, reading `age` samples back.
    #[inline]
    pub fn read_at(&mut self, read: impl Fn(f32) -> f32, age: f32, ratio: f32, len: f32, mut jitter: impl FnMut(f32) -> f32) -> f32 {
        for j in 0..2 {
            if self.ph[j] >= 1.0 {
                // Follow the other grain by exactly half a window.
                let gap = if self.idle { 0.0 } else { (self.ph[1 - j] - 0.5).max(0.0) };
                self.inc[j] = if self.idle { 1.0 / len } else { self.inc[1 - j] };
                self.ph[j] = gap.min(0.4);
                if self.ph[1 - j] < 0.75 {
                    self.inc = [1.0 / len; 2];
                }
                self.ratio[j] = ratio;
                // Going up, a grain has to start early enough not to overtake the present.
                self.from[j] = jitter(len) + (ratio - 1.0).max(0.0) / self.inc[j];
                self.idle = false;
            }
        }
        let mut y = 0.0;
        for j in 0..2 {
            let p = self.ph[j];
            let s = (PI * p.min(1.0)).sin();
            y += read(age + self.from[j] + (1.0 - self.ratio[j]) * p / self.inc[j] + 1.0) * s * s;
            self.ph[j] += self.inc[j];
        }
        y
    }
}
