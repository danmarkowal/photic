//! DELAY: a stereo delay with a stutter, filter, pitch shifter and audio-rate modulated second
//! delay inside its cross-coupled feedback loop.
use super::util::{coef_ms, lerp, sat, semi, smoothstep, Line, Shifter, Svf, SvfC};
use super::{Clock, Ctx, Plain};
use crate::params::{Module, DIV_BEATS, P};
use std::f32::consts::TAU;

struct Chan {
    line: Line,
    wob: Line,
    lp: Svf,
    hp: Svf,
    shift: Shifter,
    /// Stutter loop
    st: Line,
    st_len: f32,
    st_pos: f32,
    st_age: f32,
    d: f32,
    d_old: f32,
    x: f32,
}

pub struct Delay {
    ch: [Chan; 2],
    ph: f32,
    warp: f32,
    slew: f32,
    clock: Clock,
    init: bool,
}

impl Delay {
    pub fn new(sr: f32) -> Self {
        let mk = || Chan {
            line: Line::new((sr * 5.0) as usize),
            wob: Line::new((sr * 0.05) as usize),
            lp: Svf::default(),
            hp: Svf::default(),
            shift: Shifter::new(sr, 70.0),
            st: Line::new((sr * 5.0) as usize),
            st_len: 1000.0,
            st_pos: 0.0,
            st_age: 0.0,
            d: 1000.0,
            d_old: 1000.0,
            x: 1.0,
        };
        Delay { ch: [mk(), mk()], ph: 0.0, warp: 1.0, slew: 120.0, clock: Clock::default(), init: false }
    }
    pub fn reset(&mut self) {
        for c in &mut self.ch {
            c.line.clear();
            c.wob.clear();
            c.shift.clear();
            c.st.clear();
            c.lp = Svf::default();
            c.hp = Svf::default();
        }
        self.init = false;
    }
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32], c: &mut Ctx, p: &Plain) {
        let n = l.len();
        let sr = c.sr;
        let sync = p.int(P::DeSync);
        let mut base = if sync == 0 {
            p.get(P::DeTime) * 0.001 * sr
        } else {
            (DIV_BEATS[sync - 1] / c.bps.max(1e-9)) as f32
        };
        // Very slow tempos: halve until the time fits in the line.
        while base > sr * 2.4 {
            base *= 0.5;
        }
        let warp = c.wild(p.get(P::DeWarp));
        let mut jump = false;
        if warp <= 0.0 {
            self.warp = 1.0;
        } else {
            let div = DIV_BEATS[p.int(P::DeWarpR)];
            if let Some((_, k)) = self.clock.tick(c, div, 0.0, n) {
                let mut g = c.step_rng(0xDE, k, div);
                let old = self.warp;
                self.warp = if g.chance(warp) {
                    [0.125, 0.25, 1.0 / 3.0, 0.5, 2.0 / 3.0, 0.75, 1.5, 2.0][g.below(8)]
                } else {
                    1.0
                };
                if self.warp != old {
                    // Either cut to the new time or slide there, which bends the pitch.
                    jump = g.chance(0.5);
                    self.slew = if jump { 120.0 } else { 15.0 + 60.0 * g.uni() };
                    c.event(Module::Delay, g.bi(), -12.0 * (self.warp / old).log2(), 0.8, base * self.warp / sr);
                }
            }
        }
        let sep = p.get(P::DeSep);
        let targets = [base * self.warp, (base * self.warp * (1.0 + sep)).min(sr * 4.8)];
        for (ch, s) in self.ch.iter_mut().enumerate() {
            if !self.init {
                s.d = targets[ch];
                s.x = 1.0;
            }
            if jump {
                s.d_old = s.d;
                s.d = targets[ch];
                s.x = 0.0;
            }
        }
        self.init = true;
        let slew = coef_ms(self.slew, sr);
        let xinc = 1.0 / (0.012 * sr);
        let feed = p.get(P::DeFeed);
        let ping = p.get(P::DePing);
        let lpc = SvfC::new(p.get(P::DeDamp), 0.707, sr);
        let hpc = SvfC::new(p.get(P::DeLow), 0.707, sr);
        let stut = p.get(P::DeStut);
        let st_speed = p.get(P::DeStSpeed);
        let st_rev = p.on(P::DeStRev);
        let pm = p.get(P::DePitchM);
        let ratio = semi(c.tune.snap(p.get(P::DePitch)));
        let mr = p.get(P::DeModR);
        let md = p.get(P::DeModD);
        let dev = md * 5.0 / (1.0 + (mr * 0.5).powf(0.7)) * 0.001 * sr;
        for i in 0..n {
            self.ph += mr / sr;
            self.ph -= self.ph.floor();
            let mut fb = [0.0; 2];
            let mut wet = [0.0; 2];
            for ch in 0..2 {
                let s = &mut self.ch[ch];
                s.d += (targets[ch] - s.d) * slew;
                let mut y = s.line.read(s.d - 1.0);
                if s.x < 1.0 {
                    y = lerp(s.line.read(s.d_old - 1.0), y, smoothstep(s.x));
                    s.x += xinc;
                }
                if stut > 0.001 {
                    s.st.push(y);
                    if s.st_pos >= s.st_len {
                        s.st_pos = 0.0;
                        s.st_age += 1.0;
                    }
                    if s.st_age >= 4.0 || s.st_age == 0.0 {
                        s.st_len = (p.get(P::DeStSize) * s.d).clamp(24.0, sr * 1.1);
                        s.st_age = 1.0;
                        s.st_pos = 0.0;
                    }
                    let elapsed = (s.st_age - 1.0) * s.st_len + s.st_pos;
                    let q = (s.st_pos * st_speed) % s.st_len;
                    let q = if st_rev { s.st_len - q } else { q };
                    // Loops the slice recorded just before the stutter began.
                    let back = elapsed + s.st_len - q;
                    let e = (s.st_pos.min(s.st_len - s.st_pos) / (s.st_len * 0.2).min(sr * 0.003)).min(1.0);
                    y = lerp(y, s.st.read(back.max(1.0)) * smoothstep(e), stut);
                    s.st_pos += 1.0;
                }
                if pm > 0.001 {
                    y = lerp(y, s.shift.run(y, ratio), pm);
                }
                y = s.lp.run(y, &lpc).0;
                y = s.hp.run(y, &hpc).2;
                wet[ch] = y;
            }
            for ch in 0..2 {
                let s = &mut self.ch[ch];
                // The modulated line sits on the opposite channel.
                s.wob.push(wet[ch]);
                let w = (TAU * (self.ph + 0.25 * ch as f32)).sin();
                fb[ch] = s.wob.read(2.0 + dev * (1.0 + w));
            }
            let mono = (l[i] + r[i]) * 0.6;
            let inp = [lerp(l[i], mono, ping), lerp(r[i], 0.0, ping)];
            for ch in 0..2 {
                let x = inp[ch] + feed * lerp(fb[ch], fb[1 - ch], ping);
                self.ch[ch].line.push(1.6 * sat(x / 1.6));
            }
            l[i] = fb[0];
            r[i] = fb[1];
        }
    }
}
