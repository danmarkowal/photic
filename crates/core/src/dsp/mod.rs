pub mod buffer;
pub mod color;
pub mod crush;
pub mod delay;
pub mod filter;
pub mod grain;
pub mod master;
pub mod motion;
pub mod rack;
pub mod reson;
pub mod ring;
pub mod shatter;
pub mod space;
pub mod spectral;
pub mod stft;
pub mod tune;
pub mod util;

use crate::params::{Module, Values, N_PARAMS, P, SPECS};
use tune::Tune;
use util::Rng;

/// Parameters are modulated and modules run in blocks of at most this many samples.
pub const BLOCK: usize = 32;

/// Plain (musical-unit) parameter values after modulation.
pub struct Plain(pub [f32; N_PARAMS]);

impl Plain {
    pub fn new(v: &Values) -> Self {
        Plain(std::array::from_fn(|i| SPECS[i].plain(v[i])))
    }
    #[inline]
    pub fn get(&self, p: P) -> f32 {
        self.0[p as usize]
    }
    #[inline]
    pub fn int(&self, p: P) -> usize {
        self.0[p as usize].max(0.0) as usize
    }
    #[inline]
    pub fn on(&self, p: P) -> bool {
        self.0[p as usize] > 0.5
    }
}

/// Something that happened in the engine that the UI may want to draw.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Event {
    /// Index into [`crate::params::CHAIN`].
    pub kind: u8,
    /// -1..1
    pub pan: f32,
    /// Pitch offset in semitones.
    pub pitch: f32,
    /// 0..1
    pub amp: f32,
    /// Seconds.
    pub dur: f32,
}

/// Everything a module needs to know about the moment it is rendering.
pub struct Ctx {
    pub sr: f32,
    pub bpm: f64,
    /// Beat position at the start of the block.
    pub beat: f64,
    /// Beats per sample.
    pub bps: f64,
    pub tune: Tune,
    /// Scales every random amount: 0 = off, 1 = as dialled in, 2 = double.
    pub chaos: f32,
    pub seed: u32,
    pub loop_mode: LoopMode,
    /// Set when a transient started in this block.
    pub onset: bool,
    pub env: f32,
    /// Set when a MIDI note arrived before this block.
    pub note_on: bool,
    /// Free running generator for [`LoopMode::Endless`].
    pub rng: Rng,
    pub events: [Event; 32],
    pub n_events: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LoopMode {
    /// Never repeats.
    Endless,
    /// Random, but always the same at a given song position.
    Song,
    /// Repeats every n beats.
    Beats(f64),
}

impl LoopMode {
    pub fn from_index(i: usize) -> Self {
        match i {
            0 => LoopMode::Endless,
            1 => LoopMode::Song,
            n => LoopMode::Beats([2.0, 4.0, 8.0, 16.0, 32.0][(n - 2).min(4)]),
        }
    }
}

impl Ctx {
    pub fn new(sr: f32) -> Self {
        Ctx {
            sr,
            bpm: 120.0,
            beat: 0.0,
            bps: 0.0,
            tune: Tune::default(),
            chaos: 1.0,
            seed: 1,
            loop_mode: LoopMode::Endless,
            onset: false,
            env: 0.0,
            note_on: false,
            rng: Rng::new(0x9E37_79B9),
            events: [Event::default(); 32],
            n_events: 0,
        }
    }
    pub fn event(&mut self, m: Module, pan: f32, pitch: f32, amp: f32, dur: f32) {
        if self.n_events < self.events.len() {
            let kind = crate::params::CHAIN.iter().position(|c| *c == m).unwrap_or(0) as u8;
            self.events[self.n_events] = Event { kind, pan, pitch, amp, dur };
            self.n_events += 1;
        }
    }
    /// A generator for step `idx` of a clock with `div` beats per step. Depending on the loop
    /// mode the same step gives the same numbers again.
    pub fn step_rng(&mut self, salt: u32, idx: i64, div: f64) -> Rng {
        let k = match self.loop_mode {
            LoopMode::Endless => return Rng::new(self.rng.next_u32() ^ salt),
            LoopMode::Song => idx,
            LoopMode::Beats(b) => idx.rem_euclid(((b / div).round() as i64).max(1)),
        };
        Rng::new(util::hash(util::hash(self.seed, salt), k as u32))
    }
    /// Scales a 0..1 random amount by the global chaos control.
    #[inline]
    pub fn wild(&self, amount: f32) -> f32 {
        (amount * self.chaos).min(1.0)
    }
}

/// Detects step boundaries of a musical clock.
#[derive(Clone, Copy, Debug)]
pub struct Clock {
    last: i64,
}

impl Default for Clock {
    fn default() -> Self {
        Clock { last: i64::MIN }
    }
}

impl Clock {
    /// Returns the sample offset and index of a step that begins in this block.
    pub fn tick(&mut self, ctx: &Ctx, div: f64, swing: f32, n: usize) -> Option<(usize, i64)> {
        let at = |i: usize| {
            let pos = (ctx.beat + ctx.bps * i as f64) / div;
            let k = pos.floor();
            if swing > 0.0 && (k as i64) & 1 == 1 && pos - k < swing as f64 * 0.5 {
                k as i64 - 1
            } else {
                k as i64
            }
        };
        if at(n - 1) == self.last {
            return None;
        }
        for i in 0..n {
            let k = at(i);
            if k != self.last {
                self.last = k;
                return Some((i, k));
            }
        }
        None
    }
    pub fn reset(&mut self) {
        self.last = i64::MIN;
    }
}
