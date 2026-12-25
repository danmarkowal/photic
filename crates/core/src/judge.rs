//! Measures a rendered result against its source: the ears of the test bench and of the
//! randomise button, which auditions its ideas before letting anyone hear them.
use std::f32::consts::TAU;

pub type Audio = [Vec<f32>; 2];

pub fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt()
}
pub fn to_db(x: f32) -> f32 {
    20.0 * x.max(1e-6).log10()
}

#[derive(Default, Clone, Debug)]
pub struct Stats {
    /// Loudness relative to the source, dB (high-passed at 140 Hz with a treble lift).
    pub loud: f32,
    pub peak: f32,
    /// Share of samples held at the limiter ceiling.
    pub limited: f32,
    /// Share of 60 ms windows that are silent while the source plays.
    pub gaps: f32,
    /// Side to mid ratio in dB.
    pub side: f32,
    pub corr: f32,
    /// The source's own left/right correlation.
    pub src_corr: f32,
    /// Spectral centroid in Hz and share of energy above 9 kHz.
    pub bright: f32,
    pub fizz: f32,
    pub low: f32,
    /// Sudden sample jumps per second that stand out from their surroundings.
    pub clicks: f32,
    /// 0 = identical to the source, 1 = unrelated.
    pub change: f32,
    /// How different consecutive bars of output are, relative to those of the source.
    pub evolve: f32,
    pub tail_db: f32,
    /// CPU use in percent of real time; filled in by the caller.
    pub load: f32,
    pub bad: bool,
}

fn weigh(a: &Audio, n: usize) -> f32 {
    let mut e = 0.0;
    for c in a {
        let (mut y, mut z) = (0.0f32, 0.0f32);
        for x in &c[..n] {
            y += (x - y) * 0.018;
            let h = x - y;
            z += (h - z) * 0.21;
            let w = h + 0.5 * (h - z);
            e += w * w;
        }
    }
    (e / (2 * n) as f32).sqrt()
}

/// Energy per 30 ms frame in 5 bands: a cheap fingerprint of what is happening when.
fn bands(a: &Audio, n: usize) -> Vec<[f32; 5]> {
    let hop = 1440;
    let mut s = [0.0f32; 4];
    let c = [0.02, 0.07, 0.24, 0.6];
    a[0][..n]
        .chunks(hop)
        .zip(a[1][..n].chunks(hop))
        .map(|(l, r)| {
            let mut e = [0.0f32; 5];
            for (l, r) in l.iter().zip(r) {
                let mut x = (l + r) * 0.5;
                for k in (0..4).rev() {
                    s[k] += (x - s[k]) * c[k];
                    e[k + 1] += (x - s[k]).powi(2);
                    x = s[k];
                }
                e[0] += x * x;
            }
            e.map(|v| (v / hop as f32 + 1e-7).ln())
        })
        .collect()
}

/// Second differences that tower over their local average, at most one per 5 ms.
fn clicks(x: &[f32], sr: f32) -> f32 {
    let mut avg = 1e-4f32;
    let (mut count, mut skip) = (0, 0);
    for w in x.windows(3) {
        let d = (w[2] - 2.0 * w[1] + w[0]).abs();
        if skip > 0 {
            skip -= 1;
        } else if d > avg * 25.0 && d > 0.05 {
            count += 1;
            skip = (sr * 0.005) as usize;
        }
        avg = (avg + (d - avg) * 0.002).max(1e-4);
    }
    count as f32 / (x.len() as f32 / sr)
}

pub fn measure(src: &Audio, out: &Audio, sr: f32) -> Stats {
    let n = src[0].len();
    let mut s = Stats::default();
    s.bad = out.iter().any(|c| c.iter().any(|x| !x.is_finite()));
    s.loud = to_db(weigh(out, n)) - to_db(weigh(src, n));
    s.peak = out.iter().flat_map(|c| c.iter()).fold(0.0f32, |a, x| a.max(x.abs()));
    s.limited = out.iter().flat_map(|c| c.iter()).filter(|x| x.abs() > 0.93).count() as f32 / (2 * n) as f32;
    let w = (sr * 0.06) as usize;
    let mut act = 0;
    let mut gap = 0;
    for i in (0..n - w).step_by(w) {
        if rms(&src[0][i..i + w]) > 0.01 {
            act += 1;
            if rms(&out[0][i..i + w]).max(rms(&out[1][i..i + w])) < 0.002 {
                gap += 1;
            }
        }
    }
    s.gaps = gap as f32 / act.max(1) as f32;
    let (mut ll, mut rr, mut lr, mut mm, mut ss) = (1e-9f32, 1e-9f32, 0.0f32, 1e-9f32, 0.0f32);
    let (mut num, mut den, mut hi, mut lo, mut tot) = (0.0f32, 1e-9f32, 0.0f32, 0.0f32, 1e-9f32);
    let (mut y, mut z, mut z2) = (0.0f32, 0.0f32, 0.0f32);
    for i in 1..n {
        let (l, r) = (out[0][i], out[1][i]);
        ll += l * l;
        rr += r * r;
        lr += l * r;
        mm += (l + r).powi(2);
        ss += (l - r).powi(2);
        let d = l - out[0][i - 1];
        num += d * d;
        den += l * l;
        z += (l - z) * 0.69;
        z2 += (z - z2) * 0.69;
        hi += (l - z2).powi(2);
        y += (l - y) * 0.0105;
        lo += y * y;
        tot += l * l;
    }
    s.corr = lr / (ll * rr).sqrt();
    let dot = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f32>();
    s.src_corr = dot(&src[0], &src[1]) / (dot(&src[0], &src[0]) * dot(&src[1], &src[1])).sqrt().max(1e-9);
    s.side = 10.0 * (ss / mm).max(1e-6).log10();
    s.bright = (num / den).sqrt() * sr / TAU;
    s.fizz = hi / tot;
    s.low = lo / tot;
    s.clicks = (clicks(&out[0][..n], sr) - clicks(&src[0], sr)).max(0.0);
    let (a, b) = (bands(src, n), bands(out, n));
    let dist = |x: &[f32; 5], y: &[f32; 5]| x.iter().zip(y).map(|(a, b)| (a - b).abs().min(6.0)).sum::<f32>() / 5.0;
    let d = a.iter().zip(&b).map(|(x, y)| dist(x, y)).sum::<f32>() / a.len() as f32;
    s.change = 1.0 - (-d * 0.7).exp();
    let bar = (((sr * 2.0) / 1440.0) as usize).min(a.len() / 2);
    let ev = |v: &Vec<[f32; 5]>| (0..v.len().saturating_sub(bar)).map(|i| dist(&v[i], &v[i + bar])).sum::<f32>() / v.len() as f32;
    s.evolve = ev(&b) - ev(&a);
    let t = &out[0][n..];
    s.tail_db = if t.is_empty() { -120.0 } else { to_db(rms(&t[t.len() * 5 / 6..])) };
    s
}


impl Stats {
    /// Problems that would make a listener reach for the undo button.
    pub fn flags(&self) -> Vec<&'static str> {
        let mut f = vec![];
        let mut on = |c: bool, t| if c { f.push(t) };
        on(self.bad, "NAN");
        on(self.peak > 1.6, "PEAK");
        on(self.loud < -5.0, "QUIET");
        on(self.loud > 4.0, "LOUD");
        on(self.limited > 0.025, "LIMITED");
        on(self.gaps > 0.4, "GAPS");
        on(self.clicks > 8.0, "CLICKS");
        on(self.corr < -0.3 && self.corr < self.src_corr - 0.3, "PHASE");
        on(self.fizz > 0.5, "FIZZ");
        on(self.tail_db > -26.0, "RUNAWAY");
        f
    }
    /// Higher is better. Rewards results that are clearly transformed, wide and moving while
    /// staying about as loud and as bright as the source.
    pub fn score(&self, src_bright: f32) -> f32 {
        let hump = |x: f32, lo: f32, hi: f32, soft: f32| {
            let d = (lo - x).max(x - hi).max(0.0) / soft;
            (-d * d).exp()
        };
        let tone = (self.bright / src_bright.max(200.0)).log2();
        let s = 1.4 * hump(self.change, 0.42, 0.85, 0.15)
            + 1.0 * hump(self.evolve, 0.1, 1.3, 0.4)
            + 0.8 * hump(self.side, -14.0, -1.0, 6.0)
            + 1.0 * hump(self.loud, -2.0, 1.5, 2.0)
            + 1.0 * hump(tone, -0.7, 1.1, 0.7)
            + 0.7 * hump(self.gaps, 0.0, 0.12, 0.1)
            + 0.6 * hump(self.low, 0.0, 0.5, 0.2)
            + 0.6 * hump(self.clicks, 0.0, 1.0, 3.0);
        s - 3.0 * self.flags().len() as f32
    }
}

/// A compact description of a rendering for telling results apart: how the energy, brightness and
/// width behave over time.
pub fn fingerprint(a: &Audio) -> Vec<f32> {
    let n = a[0].len();
    let b = bands(a, n);
    let side: Audio = [
        a[0].iter().zip(&a[1]).map(|(l, r)| l - r).collect(),
        vec![0.0; n],
    ];
    let s = bands(&side, n);
    let mut out = vec![];
    for k in 0..5 {
        for v in [&b, &s] {
            let mean = v.iter().map(|x| x[k]).sum::<f32>() / v.len() as f32;
            let dev = v.iter().map(|x| (x[k] - mean).abs()).sum::<f32>() / v.len() as f32;
            let flux = v.windows(2).map(|w| (w[1][k] - w[0][k]).abs()).sum::<f32>() / v.len() as f32;
            out.extend([mean * 0.5, dev, flux * 2.0]);
        }
    }
    out
}
