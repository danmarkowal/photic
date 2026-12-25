//! Ties the modules together: lanes, ordering, modulation, one-knob macros and safety.
use crate::dsp::{
    buffer::Buffer, color::Color, crush::Crush, delay::Delay, filter::Filter, grain::Granular, master::Master,
    motion::Motion, rack::Rack, reson::Reson, ring::Ring, shatter::Shatter, space::Space, spectral::Spectral,
    util::Line, Clock, Ctx, Event, LoopMode, Plain, BLOCK,
};
use crate::modulation::{Modulation, N_SRC};
use crate::params::*;

#[derive(Clone, Copy, Debug)]
pub struct Transport {
    pub playing: bool,
    pub bpm: f64,
    /// Position in quarter notes at the start of the buffer, if the host reports it.
    pub beat: Option<f64>,
}
impl Default for Transport {
    fn default() -> Self {
        Transport { playing: false, bpm: 120.0, beat: None }
    }
}

/// A snapshot of the engine for the UI.
#[derive(Clone, Copy, Debug, Default)]
pub struct View {
    pub src: [f32; N_SRC],
    pub grains: usize,
    /// Partials the COLOR module is moving.
    pub partials: usize,
    pub grid_step: usize,
    pub pattern: usize,
    /// Envelope value and phase of each rack slot.
    pub env: [[f32; 2]; N_FX],
    pub shatter_step: usize,
    pub seq_step: [usize; N_SEQ],
    pub beat: f64,
    pub gain_db: f32,
}

/// What incoming notes do to the harmony. They also reach the grid and the modulation, always.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Midi {
    Off,
    /// The lowest note becomes the key and stays it.
    Key,
    /// Held notes replace the chord that resonators, COLOR and the rack are tuned to.
    #[default]
    Notes,
    /// The same, but a chord rings on until the next one.
    Latch,
}
impl Midi {
    pub const ALL: [Midi; 4] = [Midi::Off, Midi::Key, Midi::Notes, Midi::Latch];
    pub fn from_index(i: usize) -> Self {
        Self::ALL.get(i).copied().unwrap_or_default()
    }
}

const N_MOD: usize = CHAIN.len();

pub struct Engine {
    sr: f32,
    ctx: Ctx,
    target: Values,
    smooth: Values,
    plain: Box<Plain>,
    modulation: Modulation,
    shatter: Shatter,
    buffer: Buffer,
    grain: Granular,
    spectral: Spectral,
    reson: Reson,
    ring: Ring,
    crush: Crush,
    filter: Filter,
    motion: Motion,
    delay: Delay,
    space: Space,
    color: Color,
    rack: [Rack; N_FX],
    grid: Grid,
    master: Master,
    /// Dry path matching the spectral module's latency.
    align: Vec<[Line; 2]>,
    /// How far each module's dry path has moved over to the delayed copy.
    aligned: [f32; N_MOD],
    /// Fade state of each module's on switch.
    on: [f32; N_MOD],
    /// Smoothed wet amounts.
    mix: [f32; N_MOD],
    dry_wet: f32,
    out: f32,
    morph: f32,
    /// Wet fade used to hide preset changes.
    veil: f32,
    switching: bool,
    fast: f32,
    slow: f32,
    refractory: f32,
    beat: f64,
    pub notes: [bool; 128],
    pub midi: Midi,
    /// The last chord played, for [`Midi::Latch`].
    latched: [bool; 128],
    last_note: f32,
    pub events: Vec<Event>,
    first: bool,
}

impl Engine {
    pub fn new(sr: f32) -> Self {
        let d = defaults();
        let spectral = Spectral::new(sr);
        let color = Color::new(sr);
        // Long enough for COLOR's finest setting.
        let lat = if sr > 64_000.0 { 16_384 } else { 8192 };
        Engine {
            sr,
            ctx: Ctx::new(sr),
            target: d,
            smooth: d,
            plain: Box::new(Plain::new(&d)),
            modulation: Modulation::new(),
            shatter: Shatter::new(sr),
            buffer: Buffer::new(sr),
            grain: Granular::new(sr),
            spectral,
            reson: Reson::new(sr),
            ring: Ring::new(),
            crush: Crush::new(),
            filter: Filter::new(sr),
            motion: Motion::new(sr),
            delay: Delay::new(sr),
            space: Space::new(sr),
            color,
            rack: std::array::from_fn(|i| Rack::new(sr, i, CHAIN[FIRST_FX + i])),
            grid: Grid::default(),
            master: Master::new(sr),
            align: (0..N_MOD)
                .map(|m| {
                    let n = if m == 11 { lat } else if m == 3 || m >= FIRST_FX { lat / 2 } else { 0 };
                    [Line::new(n + 8), Line::new(n + 8)]
                })
                .collect(),
            aligned: [0.0; N_MOD],
            on: [0.0; N_MOD],
            mix: [1.0; N_MOD],
            dry_wet: 1.0,
            out: 1.0,
            morph: 0.0,
            veil: 1.0,
            switching: false,
            fast: 0.0,
            slow: 0.0,
            refractory: 0.0,
            beat: 0.0,
            notes: [false; 128],
            midi: Midi::Notes,
            latched: [false; 128],
            last_note: 60.0,
            events: Vec::with_capacity(512),
            first: true,
        }
    }
    pub fn reset(&mut self) {
        for i in 0..N_MOD {
            self.reset_module(i);
        }
        self.master.reset(self.sr);
        self.align.iter_mut().flatten().for_each(Line::clear);
        self.notes = [false; 128];
        self.latched = [false; 128];
        self.first = true;
    }
    fn reset_module(&mut self, i: usize) {
        match CHAIN[i] {
            Module::Shatter => self.shatter.reset(),
            Module::Buffer => self.buffer.reset(),
            Module::Grain => self.grain.reset(),
            Module::Spectral => self.spectral.reset(),
            Module::Reson => self.reson.reset(),
            Module::Ring => self.ring.reset(),
            Module::Crush => self.crush.reset(),
            Module::Filter => self.filter.reset(),
            Module::Motion => self.motion.reset(),
            Module::Delay => self.delay.reset(),
            Module::Color => self.color.reset(),
            Module::Fx1 | Module::Fx2 | Module::Fx3 | Module::Fx4 => self.rack[i - FIRST_FX].reset(),
            _ => self.space.reset(),
        }
    }
    /// Call when a whole new patch has arrived. The engine fades the wet signal out on the old
    /// values, jumps to the new ones and fades back in.
    pub fn switch(&mut self) {
        self.switching = true;
    }
    pub fn note(&mut self, note: u8, on: bool) {
        let i = note as usize & 127;
        if on && !self.notes.contains(&true) {
            self.latched = [false; 128];
        }
        self.notes[i] = on;
        if on {
            self.latched[i] = true;
            self.last_note = note as f32;
            self.ctx.note_on = true;
        }
    }
    /// Notes below this pick grid patterns and are not part of the harmony.
    fn lowest(&self) -> usize {
        if self.plain.on(P::GdOn) && self.plain.int(P::GdMode) == 6 { 12 } else { 0 }
    }
    /// The key that is being played, for [`Midi::Key`]: the lowest note held, C = 0.
    pub fn played_key(&self) -> Option<f32> {
        if self.midi != Midi::Key {
            return None;
        }
        (self.lowest()..128).find(|i| self.notes[*i]).map(|i| (i % 12) as f32)
    }
    /// Pitch classes that MIDI currently puts in place of the chosen chord, C = bit 0.
    pub fn played(&self) -> u16 {
        let t = &self.ctx.tune;
        t.held[..t.n_held].iter().fold(0, |m, h| m | 1 << (h % 12))
    }
    pub fn view(&self) -> View {
        View {
            src: self.modulation.src,
            grains: if self.on[2] > 0.0 { self.grain.active } else { 0 },
            partials: if self.on[11] > 0.0 { self.color.partials } else { 0 },
            grid_step: self.grid.step,
            pattern: self.grid.pattern,
            env: std::array::from_fn(|i| [self.rack[i].env, self.rack[i].phase]),
            shatter_step: self.shatter.step,
            seq_step: [self.modulation.seq_step(0), self.modulation.seq_step(1)],
            beat: self.beat,
            gain_db: self.master.gain_db,
        }
    }

    pub fn process(&mut self, l: &mut [f32], r: &mut [f32], values: &Values, t: Transport) {
        self.ctx.bpm = t.bpm.clamp(20.0, 999.0);
        self.ctx.bps = self.ctx.bpm / 60.0 / self.sr as f64;
        if let (true, Some(b)) = (t.playing, t.beat) {
            self.beat = b;
        }
        let mut at = 0;
        while at < l.len() {
            let n = (l.len() - at).min(BLOCK);
            self.block(&mut l[at..at + n], &mut r[at..at + n], values);
            at += n;
        }
    }

    fn block(&mut self, l: &mut [f32], r: &mut [f32], values: &Values) {
        let n = l.len();
        let mut dl = [0.0; BLOCK];
        let mut dr = [0.0; BLOCK];
        for i in 0..n {
            // A host glitch must not poison the feedback paths.
            dl[i] = if l[i].is_finite() { l[i].clamp(-8.0, 8.0) } else { 0.0 };
            dr[i] = if r[i].is_finite() { r[i].clamp(-8.0, 8.0) } else { 0.0 };
        }

        // Preset changes: fade out on the old values, then jump.
        if self.first || (self.switching && self.veil <= 0.0) {
            self.switching = false;
            self.smooth = *values;
        }
        if !self.switching {
            self.target = *values;
        }
        let k = 1.0 - (-(n as f32) / (0.006 * self.sr)).exp();
        for i in 0..N_PARAMS {
            let t = self.target[i];
            let s = &mut self.smooth[i];
            if SPECS[i].is_discrete() || (t - *s).abs() < 1e-5 {
                *s = t;
            } else {
                *s += (t - *s) * k;
            }
        }

        // Level and transient detection.
        let mut peak = 0.0f32;
        for i in 0..n {
            peak = peak.max(dl[i].abs()).max(dr[i].abs());
        }
        let dt = n as f32 / self.sr;
        let kr = |ms: f32| 1.0 - (-dt / (ms * 0.001)).exp();
        self.fast += (peak - self.fast) * if peak > self.fast { kr(1.0) } else { kr(30.0) };
        self.slow += (peak - self.slow) * if peak > self.slow { kr(45.0) } else { kr(140.0) };
        self.refractory -= dt;
        let c = &mut self.ctx;
        c.onset = self.refractory <= 0.0 && self.fast > 0.012 && self.fast > self.slow * 1.7;
        if c.onset {
            self.refractory = 0.07;
        }
        c.env = self.slow.max(self.fast);
        c.beat = self.beat;
        c.n_events = 0;

        self.modulation.update(c, &self.plain, peak, n, (self.last_note - 60.0) / 24.0, self.grid.sources());
        self.modulation.apply(&self.smooth, &mut self.plain);
        one_knobs(&mut self.plain);
        let first = self.lowest();
        let c = &mut self.ctx;
        let p = &*self.plain;

        c.chaos = p.get(P::Chaos) * 2.0;
        c.seed = p.get(P::Seed) as u32;
        c.loop_mode = LoopMode::from_index(p.int(P::Loop));
        c.tune.key = p.get(P::Key);
        c.tune.scale = p.int(P::Scale);
        c.tune.tonality = p.get(P::Tonality);
        c.tune.n_held = 0;
        let notes = match self.midi {
            Midi::Off | Midi::Key => &[false; 128],
            Midi::Notes => &self.notes,
            Midi::Latch => &self.latched,
        };
        for i in first..128 {
            if notes[i] && c.tune.n_held < 8 {
                c.tune.held[c.tune.n_held] = i as u8;
                c.tune.n_held += 1;
            }
        }

        let live = self.grid.update(&mut self.ctx, &self.plain, n, &self.notes);
        let p = &*self.plain;

        // Chain order, tolerating duplicates.
        let mut order = [0usize; N_MOD];
        let mut used = [false; N_MOD];
        let mut len = 0;
        for i in 0..N_MOD {
            let m = p.0[chain(i)] as usize;
            if !used[m] {
                used[m] = true;
                order[len] = m;
                len += 1;
            }
        }
        for m in 0..N_MOD {
            if !used[m] {
                order[len] = m;
                len += 1;
            }
        }

        let mut a = (dl, dr);
        let mut b = (dl, dr);
        for sum in [false, true] {
            if sum {
                let k = 1.0 - (-dt / 0.004).exp();
                self.morph += (self.plain.get(P::Morph) - self.morph) * k;
                if self.morph > 1e-4 {
                    let x = self.morph * std::f32::consts::FRAC_PI_2;
                    let (gb, ga) = x.sin_cos();
                    for i in 0..n {
                        a.0[i] = a.0[i] * ga + b.0[i] * gb;
                        a.1[i] = a.1[i] * ga + b.1[i] * gb;
                    }
                }
            }
            for &m in &order {
                let on = on_param(CHAIN[m]);
                let gate = live[m];
                let lane = self.plain.0[on + 2] as usize;
                if (lane == 2) != sum {
                    continue;
                }
                let buf = if lane == 1 { &mut b } else { &mut a };
                let want = self.plain.0[on] > 0.5;
                if !want && self.on[m] <= 0.0 {
                    // Keep recording so switching on has material straight away.
                    self.idle(m, buf, n);
                    continue;
                }
                if want && self.on[m] <= 0.0 && m > 2 {
                    if m >= FIRST_FX { self.rack[m - FIRST_FX].wake() } else { self.reset_module(m) }
                }
                let step = dt / 0.008;
                let from = self.on[m];
                let to = (from + if want { step } else { -step }).clamp(0.0, 1.0);
                self.on[m] = to;
                let mix0 = self.mix[m];
                let mix1 = mix0 + (self.plain.0[on + 1] - mix0) * (1.0 - (-dt / 0.004).exp());
                self.mix[m] = mix1;
                let additive = match m {
                    9 | 10 => true,
                    FIRST_FX.. => self.rack[m - FIRST_FX].additive(),
                    _ => false,
                };
                let mut w = *buf;
                if additive {
                    // The grid mutes what goes into an echo, so its tail still rings out.
                    for i in 0..n {
                        let g = gate[0] + (gate[1] - gate[0]) * (i + 1) as f32 / n as f32;
                        w.0[i] *= g;
                        w.1[i] *= g;
                    }
                }
                let (wl, wr) = (&mut w.0[..n], &mut w.1[..n]);
                let (c, p) = (&mut self.ctx, &*self.plain);
                match CHAIN[m] {
                    Module::Shatter => self.shatter.process(wl, wr, c, p),
                    Module::Buffer => self.buffer.process(wl, wr, c, p),
                    Module::Grain => self.grain.process(wl, wr, c, p),
                    Module::Spectral => self.spectral.process(wl, wr, c, p),
                    Module::Reson => self.reson.process(wl, wr, c, p),
                    Module::Ring => self.ring.process(wl, wr, c, p),
                    Module::Crush => self.crush.process(wl, wr, c, p),
                    Module::Filter => self.filter.process(wl, wr, c, p),
                    Module::Motion => self.motion.process(wl, wr, c, p),
                    Module::Delay => self.delay.process(wl, wr, c, p),
                    Module::Color => self.color.process(wl, wr, c, p),
                    Module::Fx1 | Module::Fx2 | Module::Fx3 | Module::Fx4 => self.rack[m - FIRST_FX].process(wl, wr, c, p),
                    _ => self.space.process(wl, wr, c, p),
                }
                let lat = match m {
                    3 => self.spectral.latency(),
                    11 => self.color.latency(),
                    FIRST_FX.. => self.rack[m - FIRST_FX].latency(),
                    _ => 0,
                };
                let can_lag = m == 3 || m >= 11;
                let al0 = self.aligned[m];
                let al1 = (al0 + if lat > 0 { step } else { -step }).clamp(0.0, 1.0);
                self.aligned[m] = al1;
                for i in 0..n {
                    let t = (i + 1) as f32 / n as f32;
                    let on = from + (to - from) * t;
                    let mix = mix0 + (mix1 - mix0) * t;
                    let mut d = [buf.0[i], buf.1[i]];
                    if can_lag {
                        let line = &mut self.align[m];
                        line[0].push(d[0]);
                        line[1].push(d[1]);
                        let k = on * (al0 + (al1 - al0) * t);
                        if lat > 0 && k > 0.0 {
                            for ch in 0..2 {
                                d[ch] += (line[ch].tap(lat) - d[ch]) * k;
                            }
                        }
                    }
                    // Echoes and reverb leave the dry signal alone up to half way.
                    let (gd, gw) = if additive {
                        ((2.0 - 2.0 * mix).min(1.0), (2.0 * mix).min(1.0))
                    } else {
                        (1.0 - mix, mix)
                    };
                    // A muted step hands back the dry sound; echoes were muted at their input.
                    let open = gate[0] + (gate[1] - gate[0]) * t;
                    let gd = 1.0 + (gd - 1.0) * on * open;
                    let gw = gw * on * if additive { 1.0 } else { open };
                    buf.0[i] = d[0] * gd + w.0[i] * gw;
                    buf.1[i] = d[1] * gd + w.1[i] * gw;
                }
            }
        }

        let p = &*self.plain;
        self.master.process(&mut a.0[..n], &mut a.1[..n], &dl[..n], &dr[..n], &self.ctx, p);

        let kk = 1.0 - (-1.0 / (0.004 * self.sr)).exp();
        let veil_step = 1.0 / (0.012 * self.sr);
        let out = crate::dsp::util::db(p.get(P::Out));
        let hide = self.switching;
        let mut ok = true;
        for i in 0..n {
            self.dry_wet += (p.get(P::Mix) - self.dry_wet) * kk;
            self.out += (out - self.out) * kk;
            self.veil = (self.veil + if hide { -veil_step } else { veil_step }).clamp(0.0, 1.0);
            let x = self.dry_wet.clamp(0.0, 1.0) * std::f32::consts::FRAC_PI_2;
            let (gw, gd) = if x < 1e-4 { (0.0, 1.0) } else { x.sin_cos() };
            let gw = gw * self.veil;
            l[i] = (dl[i] * gd + a.0[i] * gw) * self.out;
            r[i] = (dr[i] * gd + a.1[i] * gw) * self.out;
            ok &= l[i].is_finite() && r[i].is_finite();
        }
        if !ok {
            self.reset();
            l.copy_from_slice(&dl[..n]);
            r.copy_from_slice(&dr[..n]);
        }
        let c = &self.ctx;
        for e in &c.events[..c.n_events] {
            if self.events.len() < self.events.capacity() {
                self.events.push(*e);
            }
        }
        self.beat += c.bps * n as f64;
        self.ctx.note_on = false;
        self.first = false;
    }

    fn idle(&mut self, m: usize, buf: &([f32; BLOCK], [f32; BLOCK]), n: usize) {
        let mut w = *buf;
        let (wl, wr) = (&mut w.0[..n], &mut w.1[..n]);
        match m {
            0 => self.shatter.record(wl, wr),
            1 => self.buffer.record(wl, wr),
            2 => self.grain.record(wl, wr, self.sr),
            FIRST_FX.. => self.rack[m - FIRST_FX].idle(wl, wr),
            _ => {}
        }
    }
}

/// Switches modules on and off step by step, from one of four patterns.
#[derive(Default)]
struct Grid {
    clock: Clock,
    turn: Clock,
    step: usize,
    pattern: usize,
    rnd: f32,
    open: [f32; N_MOD],
    started: bool,
}
impl Grid {
    /// Values of the PATTERN and GRID RND modulation sources.
    fn sources(&self) -> (f32, f32) {
        (self.pattern as f32 / (N_PAT - 1) as f32, self.rnd)
    }
    /// How open each module is at the start and the end of this block.
    fn update(&mut self, c: &mut Ctx, p: &Plain, n: usize, notes: &[bool; 128]) -> [[f32; 2]; N_MOD] {
        let on = p.on(P::GdOn);
        let div = DIV_BEATS[p.int(P::GdRate)];
        let hold = DIV_BEATS[p.int(P::GdHold)];
        let mode = p.int(P::GdMode);
        if let Some((_, k)) = self.turn.tick(c, hold, 0.0, n) {
            match mode {
                4 => self.pattern = k.rem_euclid(N_PAT as i64) as usize,
                5 => self.pattern = c.step_rng(0x9A7, k, hold).below(N_PAT),
                _ => {}
            }
        }
        match mode {
            0..=3 => self.pattern = mode,
            6 => {
                if let Some(k) = (0..12).rev().find(|k| notes[*k]) {
                    self.pattern = k % N_PAT;
                }
            }
            _ => {}
        }
        if let Some((_, k)) = self.clock.tick(c, div, p.get(P::GdSwing), n) {
            let len = p.int(P::GdLen).max(1) as i64;
            self.step = k.rem_euclid(len) as usize;
            self.rnd = c.step_rng(0x66D, k, div).bi();
        }
        let k = 1.0 - (-(n as f32) / (p.get(P::GdFade) * 0.001 * c.sr)).exp();
        std::array::from_fn(|m| {
            let half = p.0[grid(self.pattern, m, self.step / 16)] as u32;
            let want = !on || half >> (self.step % 16) & 1 == 1;
            let was = self.open[m];
            let t = want as i32 as f32;
            let to = if !self.started || (t - was).abs() < 0.002 { t } else { was + (t - was) * k };
            self.open[m] = to;
            if m + 1 == N_MOD {
                self.started = true;
            }
            [if self.started { was } else { to }, to]
        })
    }
}

/// DIRT, SPACE, DRIFT and BREAK do something sensible on every preset, switching modules on if
/// they have to. At zero they leave the preset untouched.
fn one_knobs(p: &mut Plain) {
    /// Raises a module's wet amount; returns whether it had to be switched on.
    fn bring(p: &mut Plain, on: P, wet: f32) -> bool {
        let i = on as usize;
        if p.0[i] < 0.5 {
            p.0[i] = 1.0;
            p.0[i + 1] = wet;
            p.0[i + 2] = 2.0;
            true
        } else {
            p.0[i + 1] += (1.0 - p.0[i + 1]) * wet * 0.7;
            false
        }
    }
    let up = |p: &mut Plain, t: P, to: f32, k: f32| {
        let x = &mut p.0[t as usize];
        *x += (to - *x) * k;
    };
    let m = p.get(P::M1);
    if m > 0.002 {
        if bring(p, P::CrOn, (m * 4.0).min(1.0)) {
            p.0[P::CrType as usize] = 4.0;
            p.0[P::CrTone as usize] = 14_000.0;
        }
        // Never cleaner than the preset, and never so coarse that the music gets lost.
        let (drive, bits, rate) = (p.get(P::CrDrive), p.get(P::CrBits), p.get(P::CrRate));
        up(p, P::CrDrive, drive.max(36.0), m * 0.8);
        up(p, P::CrBits, bits.min(5.0), m * m * 0.8);
        up(p, P::CrRate, rate.max(6.0), m * m * 0.6);
    }
    let m = p.get(P::M2);
    if m > 0.002 {
        bring(p, P::SpaOn, m * 0.62);
        up(p, P::SpaDecay, 14.0, m * m);
        up(p, P::SpaSize, 0.95, m * 0.7);
        up(p, P::SpaShim, 0.55, m * m * 0.7);
    }
    let m = p.get(P::M3);
    if m > 0.002 {
        if bring(p, P::MoOn, (m * 5.0).min(1.0)) {
            p.0[P::MoType as usize] = 3.0;
            p.0[P::MoRate as usize] = 0.6 + 1.6 * m;
            p.0[P::MoDepth as usize] = m * 0.8;
        } else {
            up(p, P::MoDepth, 1.0, m * 0.8);
        }
    }
    let m = p.get(P::M4);
    if m > 0.002 {
        if bring(p, P::ShOn, 1.0) {
            p.0[P::ShProb as usize] = m;
        } else {
            up(p, P::ShProb, 1.0, m);
            up(p, P::ShVary, 1.0, m * 0.5);
        }
    }
}
