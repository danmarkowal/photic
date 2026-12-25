//! A rack slot: any effect from [`crate::fx`], an envelope on its main knob that can snap to the
//! key, and tone, level and pan on the way out.
mod dirt;
mod echo;
pub(super) mod filters;
pub mod level;
mod spec;
mod time;
pub(super) mod tones;

use super::util::{coef_hz, db, hash, pan, OnePole, Rng, Svf, SvfC};
use super::{Ctx, LoopMode, Plain, BLOCK};
use crate::fx::{Fx, Group, Info, ALL, FX};
use crate::modulation::wave;
use crate::params::{rack, Module, DIV_BEATS, SHAPES, WAVES};

pub type Buf = [[f32; BLOCK]; 2];

/// Knob values in the units of the loaded effect.
#[derive(Clone, Copy, Default, Debug)]
pub struct Knobs {
    pub a: f32,
    pub b: f32,
    pub c: f32,
}

pub struct Rack {
    slot: usize,
    me: Module,
    kind: usize,
    fx: Fx,
    /// Fades the effect out before another one takes its place.
    fade: f32,
    filters: filters::Filters,
    tones: tones::Tones,
    dirt: dirt::Dirt,
    time: time::TimeFx,
    echo: echo::Echo,
    spec: spec::SpecFx,
    level: level::Level,
    tone: [[Svf; 2]; 2],
    gain: [f32; 2],
    ph: f64,
    shot: f32,
    follow: OnePole,
    slew: f32,
    /// Envelope value and phase, for the UI.
    pub env: f32,
    pub phase: f32,
}

impl Rack {
    pub fn new(sr: f32, slot: usize, me: Module) -> Self {
        Rack {
            slot,
            me,
            kind: 0,
            fx: ALL[0],
            fade: 1.0,
            filters: filters::Filters::new(sr),
            tones: tones::Tones::new(sr),
            dirt: dirt::Dirt::new(sr),
            time: time::TimeFx::new(sr),
            echo: echo::Echo::new(sr),
            spec: spec::SpecFx::new(sr),
            level: level::Level::new(sr),
            tone: Default::default(),
            gain: [1.0; 2],
            ph: 0.0,
            shot: 9.0,
            follow: OnePole::default(),
            slew: 0.0,
            env: 0.0,
            phase: 0.0,
        }
    }
    fn info(&self) -> &'static Info {
        &FX[self.kind]
    }
    pub fn reset(&mut self) {
        match self.info().group {
            Group::Filter => self.filters.reset(),
            Group::Pitch => self.tones.reset(),
            Group::Dirt => self.dirt.reset(),
            Group::Time => self.time.reset(),
            Group::Echo => self.echo.reset(),
            Group::Spectral => self.spec.reset(),
            Group::Level => self.level.reset(),
        }
        self.tone = Default::default();
        self.slew = f32::NAN;
    }
    /// Called when the slot is switched on.
    pub fn wake(&mut self) {
        if self.info().group != Group::Time {
            self.reset();
        }
    }
    pub fn latency(&self) -> usize {
        if self.info().group == Group::Spectral { self.spec.latency() } else { 0 }
    }
    /// Echoes and rooms add to the sound instead of replacing it.
    pub fn additive(&self) -> bool {
        self.info().group == Group::Echo
    }
    /// The main knob's envelope for this block, -1..1.
    fn envelope(&mut self, c: &Ctx, f: &[f32], n: usize) -> f32 {
        let dt = n as f64 / c.sr as f64;
        let sync = f[11] as usize;
        let (ph, hz) = if sync == 0 {
            self.ph += f[12] as f64 * dt;
            (self.ph, f[12])
        } else {
            let d = DIV_BEATS[sync - 1];
            (c.beat / d, (c.bps * c.sr as f64 / d) as f32)
        };
        let cyc = ph.floor();
        self.phase = (ph - cyc) as f32;
        let shape = f[10] as usize;
        if shape < WAVES.len() {
            let r = |k: i64| {
                let k = match c.loop_mode {
                    LoopMode::Beats(b) if sync > 0 => k.rem_euclid((b / DIV_BEATS[sync - 1]).ceil().max(1.0) as i64),
                    _ => k,
                };
                Rng::new(hash(hash(c.seed, 90 + self.slot as u32), k as u32)).bi()
            };
            let k = cyc as i64;
            return wave(shape, self.phase, 0.5, r(k), r(k + 1), c.seed + 31 * self.slot as u32);
        }
        match SHAPES[shape] {
            "FOLLOW" => {
                let x = (c.env * 2.5).min(1.0);
                let k = 1.0 - (-(dt as f32) / if x > self.follow.y { 0.004 } else { 0.12 }).exp();
                self.phase = 0.0;
                self.follow.lp(x, k) * 2.0 - 1.0
            }
            s => {
                if (s == "HIT" && c.onset) || (s == "NOTE" && c.note_on) {
                    self.shot = 0.0;
                }
                self.shot = (self.shot + dt as f32 * hz).min(1.0);
                self.phase = self.shot;
                2.0 * (1.0 - self.shot).powi(3) - 1.0
            }
        }
    }
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32], c: &mut Ctx, p: &Plain) {
        let n = l.len();
        let at = rack(self.slot, 0);
        let f: [f32; crate::params::RACK_STRIDE] = p.0[at..at + crate::params::RACK_STRIDE].try_into().unwrap_or_default();
        let want = (f[3] as usize).min(ALL.len() - 1);
        if want != self.kind && self.fade <= 0.0 {
            self.kind = want;
            self.fx = ALL[want];
            self.reset();
        }
        let info = self.info();
        let e = self.envelope(c, &f, n);
        self.env = e;
        let a = (f[4] + e * f[13]).clamp(0.0, 1.0);
        // Take the corners off jumps in the main knob, but only just.
        if !self.slew.is_finite() {
            self.slew = a;
        }
        self.slew += (a - self.slew) * (1.0 - (-(n as f32) / (0.0018 * c.sr)).exp());
        let u = info.knobs[0].unit;
        let mut k = Knobs { a: u.plain(self.slew), b: info.knobs[1].unit.plain(f[5]), c: info.knobs[2].unit.plain(f[6]) };
        let how = f[14] as usize;
        if how > 0 {
            k.a = match u {
                crate::fx::Unit::Note => c.tune.snap_note(how, u.plain(a)),
                crate::fx::Unit::Semi(_) if how == 1 => c.tune.snap(u.plain(a)),
                crate::fx::Unit::Semi(_) => {
                    let root = c.tune.key + 60.0;
                    c.tune.snap_note(2, root + u.plain(a)) - root
                }
                _ => k.a,
            };
        }
        let mut w: Buf = [[0.0; BLOCK]; 2];
        w[0][..n].copy_from_slice(l);
        w[1][..n].copy_from_slice(r);
        let fx = self.fx;
        match info.group {
            Group::Filter => self.filters.run(fx, &mut w, n, c, &k),
            Group::Pitch => self.tones.run(fx, &mut w, n, c, &k),
            Group::Dirt => self.dirt.run(fx, &mut w, n, c, &k),
            Group::Time => self.time.run(fx, &mut w, n, c, &k, self.me),
            Group::Echo => self.echo.run(fx, &mut w, n, c, &k),
            Group::Spectral => self.spec.run(fx, &mut w, n, c, &k),
            Group::Level => self.level.run(fx, &mut w, n, c, &k),
        }
        if info.group != Group::Time && c.onset {
            c.event(self.me, e * 0.5, e * 12.0, c.env.min(1.0), 0.15);
        }
        // One knob from low pass through open to high pass.
        let tone = f[7];
        if tone.abs() > 0.02 {
            let hz = if tone < 0.0 { 20_000.0 * 0.006f32.powf(-tone) } else { 20.0 * 350f32.powf(tone) };
            let co = SvfC::new(hz.min(c.sr * 0.45), 0.707, c.sr);
            for ch in 0..2 {
                for x in &mut w[ch][..n] {
                    for s in &mut self.tone[ch] {
                        let o = s.run(*x, &co);
                        *x = if tone < 0.0 { o.0 } else { o.2 };
                    }
                }
            }
        }
        let (gl, gr) = pan(f[9]);
        let g = db(f[8] + info.trim);
        let sl = coef_hz(60.0, c.sr);
        let step = 1.0 / (0.005 * c.sr) * if want != self.kind { -1.0 } else { 1.0 };
        for i in 0..n {
            self.gain[0] += (g * gl - self.gain[0]) * sl;
            self.gain[1] += (g * gr - self.gain[1]) * sl;
            self.fade = (self.fade + step).clamp(0.0, 1.0);
            l[i] = w[0][i] * self.gain[0] * self.fade;
            r[i] = w[1][i] * self.gain[1] * self.fade;
        }
    }
    /// Keeps the tape rolling while the slot is off, so a grab has something to hold on to.
    pub fn idle(&mut self, l: &[f32], r: &[f32]) {
        if self.info().group == Group::Time {
            let mut w: Buf = [[0.0; BLOCK]; 2];
            w[0][..l.len()].copy_from_slice(l);
            w[1][..r.len()].copy_from_slice(r);
            self.time.record(&w, l.len());
        }
    }
}
