//! Overlapping stereo Fourier frames: analysis, a closure that edits the spectra, resynthesis.
pub use realfft::num_complex::Complex32;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};
use std::f32::consts::TAU;
use std::sync::Arc;

pub struct Stft {
    pub n: usize,
    pub hop: usize,
    pos: usize,
    fill: usize,
    fwd: Arc<dyn RealToComplex<f32>>,
    inv: Arc<dyn ComplexToReal<f32>>,
    pub win: Vec<f32>,
    inp: [Vec<f32>; 2],
    out: [Vec<f32>; 2],
    time: Vec<f32>,
    spec: [Vec<Complex32>; 2],
    scratch: Vec<Complex32>,
}

impl Stft {
    pub fn new(n: usize) -> Self {
        let mut pl = RealFftPlanner::<f32>::new();
        let fwd = pl.plan_fft_forward(n);
        let inv = pl.plan_fft_inverse(n);
        let z = || vec![0.0; n];
        let s = || vec![Complex32::default(); n / 2 + 1];
        Stft {
            n,
            hop: n / 4,
            pos: 0,
            fill: 0,
            scratch: vec![Complex32::default(); fwd.get_scratch_len().max(inv.get_scratch_len())],
            fwd,
            inv,
            win: (0..n).map(|i| 0.5 - 0.5 * (TAU * i as f32 / n as f32).cos()).collect(),
            inp: [z(), z()],
            out: [z(), z()],
            time: z(),
            spec: [s(), s()],
        }
    }
    pub fn bins(&self) -> usize {
        self.n / 2 + 1
    }
    pub fn reset(&mut self) {
        for v in self.inp.iter_mut().chain(&mut self.out) {
            v.fill(0.0);
        }
    }
    /// The output is `n` samples behind the input.
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32], mut edit: impl FnMut(&mut [Vec<Complex32>; 2])) {
        for i in 0..l.len() {
            for (ch, x) in [&mut l[i], &mut r[i]].into_iter().enumerate() {
                self.inp[ch][self.pos] = *x;
                *x = std::mem::take(&mut self.out[ch][self.pos]);
            }
            self.pos = (self.pos + 1) & (self.n - 1);
            self.fill += 1;
            if self.fill >= self.hop {
                self.fill = 0;
                self.frame(&mut edit);
            }
        }
    }
    fn frame(&mut self, edit: &mut impl FnMut(&mut [Vec<Complex32>; 2])) {
        let n = self.n;
        let head = n - self.pos;
        for ch in 0..2 {
            let x = &self.inp[ch];
            for (i, t) in self.time.iter_mut().enumerate() {
                let j = if i < head { self.pos + i } else { i - head };
                *t = x[j] * self.win[i];
            }
            let _ = self.fwd.process_with_scratch(&mut self.time, &mut self.spec[ch], &mut self.scratch);
        }
        edit(&mut self.spec);
        let g = 1.0 / (n as f32 * 1.5);
        for ch in 0..2 {
            let s = &mut self.spec[ch];
            s[0].im = 0.0;
            s[n / 2].im = 0.0;
            let _ = self.inv.process_with_scratch(s, &mut self.time, &mut self.scratch);
            let o = &mut self.out[ch];
            for (i, t) in self.time.iter().enumerate() {
                let j = if i < head { self.pos + i } else { i - head };
                o[j] += *t * self.win[i] * g;
            }
        }
    }
}

/// Wraps a phase to ±π.
#[inline]
pub fn wrap(x: f32) -> f32 {
    x - TAU * (x * (1.0 / TAU)).round()
}
