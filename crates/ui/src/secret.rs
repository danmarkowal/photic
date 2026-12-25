//! Not mentioned anywhere: poke the planet three times.
use crate::app::*;
use crate::canvas::*;
use crate::portal::{tone, CX, CY, R};
use photic_core::dsp::util::hash;

const HX: f32 = CX as f32;
const HY: f32 = CY as f32 - 24.0;
/// Seconds until the hole gives everything back by itself.
const LONG: f32 = 24.0;
const ASTRONAUT: [&str; 10] = ["..####...", ".##ooo#..", ".#oooo#..", ".##ooo#..", "..####.#.", "=#####=#.", "=#=###...", "=#####...", "..#..#...", ".##..##.."];

#[derive(Default)]
pub(crate) struct Secret {
    pokes: u32,
    since: f32,
    /// Extra turning of the planet, and how fast it is being added.
    pub turned: f32,
    whirl: f32,
    /// Seconds since the black hole opened, and since it began to close.
    open: Option<f32>,
    closing: Option<f32>,
}

impl App {
    /// The planet reacts to being poked. Runs on the play page only.
    pub(crate) fn poke(&mut self) {
        let dt = self.ui.i.dt;
        let s = &mut self.secret;
        s.since += dt;
        s.whirl *= (-dt * 1.1).exp();
        s.turned += s.whirl * dt;
        if s.since > 3.0 {
            s.pokes = 0;
        }
        if s.pokes > 0 {
            self.ui.hint = ["", "HEY!", "THE PLANET IS GETTING DIZZY", "UH-OH"][s.pokes.min(3) as usize].into();
        }
        if self.ui.over(rect(328, 44, 54, 38)) && self.ui.i.pressed && s.open.is_none() {
            s.pokes += 1;
            s.since = 0.0;
            s.whirl += 26.0;
            let n = s.pokes as usize;
            if n >= 3 {
                (s.open, s.closing) = (Some(0.0), None);
            }
            self.ui.burst(355, 62, 12 * n, &STRIPES);
        }
    }

    /// Draws the black hole in the portal. False when there is none.
    pub(crate) fn black_hole(&mut self) -> bool {
        let dt = self.ui.i.dt;
        let calm = self.ui.calm;
        let Some(t) = self.secret.open.as_mut().map(|t| {
            *t += dt;
            *t
        }) else {
            return false;
        };
        let (mx, my) = (self.ui.i.x - CX as f32, self.ui.i.y - CY as f32);
        let over = !self.ui.modal && mx.hypot(my) < R;
        if over && t > 1.0 {
            self.ui.hint = "CLICK TO GO HOME".into();
        }
        if self.secret.closing.is_none() && (t > LONG || over && self.ui.i.pressed && t > 1.0) {
            self.secret.closing = Some(0.0);
        }
        let mut open = 1.0 - (1.0 - (t / 1.5).min(1.0)).powi(3);
        if let Some(q) = &mut self.secret.closing {
            *q += dt;
            open *= (1.0 - *q / 0.45).max(0.0);
            if *q >= 0.45 {
                self.secret = Secret::default();
                self.fresh = 0.0;
                self.supernova();
                return false;
            }
        }
        let level = self.levels[2].max(self.levels[3]).min(1.0);
        let c = &mut self.ui.c;
        let inside = |x: i32, y: i32| (((x - CX).pow(2) + (y - CY).pow(2)) as f32) < (R - 4.0).powi(2);
        let rh = (27.0 + if calm { 0.0 } else { self.kick * 2.0 }) * open + 0.01;

        // Light falling in, faster and more bent the closer it gets.
        for i in 0..if calm { 90 } else { 240u32 } {
            let h = hash(i, 23);
            let (a, b, k) = ((h & 0x3ff) as f32 / 1024.0, (h >> 10 & 0x3ff) as f32 / 1024.0, h >> 20);
            let p = (a + t * (0.07 + 0.1 * b)).fract();
            let at = |p: f32| {
                let d = rh + 175.0 * (1.0 - p).powf(1.5);
                let turn = b * 37.0 + t * 0.1 + 46.0 * open / (d / 9.0 + 1.0);
                ((HX + turn.cos() * d) as i32, (HY + turn.sin() * d * 0.9) as i32)
            };
            let color = if k % 3 == 0 { STRIPES[k as usize / 3 % 4] } else { WHITE };
            for j in (0..if p > 0.55 { 5 } else { 2 }).rev() {
                let (x, y) = at((p - j as f32 * 0.009).max(0.0));
                if inside(x, y) {
                    c.dot(x, y, shade(color, (0.35 + 0.65 * p) * (1.0 - j as f32 * 0.17)));
                }
            }
        }

        // Someone went to have a look.
        let a = t * 0.42 + 3.5;
        let (ax, ay) = ((HX + a.cos() * 92.0 * open) as i32, (HY + a.sin() * 34.0 * open - 6.0) as i32);
        if a.sin() < 0.0 {
            astronaut(c, ax, ay, t);
        }
        hole(c, rh, t, level, &inside);
        if a.sin() >= 0.0 {
            astronaut(c, ax, ay, t);
        }

        if self.secret.closing.is_none() {
            let say = |c: &mut Canvas, y: i32, s: &str| {
                let x = CX - small_w(s) / 2;
                c.fill(rect(x - 2, y - 2, small_w(s) + 4, 9), BLACK);
                c.small(x, y, s, HAZE);
            };
            if t > 1.8 {
                say(c, 218, "PHOTIC WAS MADE BY");
            }
            // The name comes through letter by letter.
            let name = "DANMARKOWAL";
            let mut x = CX - text_w(name);
            for (i, ch) in name.chars().enumerate() {
                let s = ch.to_string();
                let due = 2.3 + i as f32 * 0.13;
                if t > due - 0.5 {
                    let shown = if t > due || calm { s.clone() } else { (b"#%/!?X0+"[self.ui.rng.below(8)] as char).to_string() };
                    for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1), (2, 2)] {
                        c.big(x + dx, 228 + dy, &shown, BLACK);
                    }
                    let k = if calm { i } else { i + (100.0 - t * 5.0).max(0.0) as usize };
                    c.big(x, 228, &shown, if t > due { STRIPES[k % 4] } else { HAZE });
                }
                x += 2 * (text_w(&s) + 1);
            }
            if t > 5.0 {
                say(c, 249, "YOU ARE A LONG WAY FROM HOME");
            }
        }
        true
    }
}

/// A black hole with a glowing disc. Its light bends, so the far side shows above and below.
fn hole(c: &mut Canvas, rh: f32, t: f32, level: f32, inside: &impl Fn(i32, i32) -> bool) {
    const FLAT: f32 = 0.17;
    const HEAT: [Color; 7] = [BLACK, [0x3A, 0x14, 0x4E], [0xA8, 0x34, 0x86], PINK, PEACH, [0xFF, 0xF0, 0x9E], WHITE];
    let (sa, ca) = (-0.2f32).sin_cos();
    let reach = (rh * 4.1) as i32 + 1;
    for y in -reach..=reach {
        for x in -reach..=reach {
            let (px, py) = (HX as i32 + x, HY as i32 + y);
            if !inside(px, py) {
                continue;
            }
            let (fx, fy) = (x as f32, y as f32);
            let (u, v) = (fx * ca + fy * sa, -fx * sa + fy * ca);
            let h = fx.hypot(fy) / rh;
            let q = u.hypot(v / FLAT) / rh;
            // The side that turns towards us is brighter.
            let near = 1.0 - 0.42 * (u / (rh * 3.0)).clamp(-1.0, 1.0);
            let glow = |a: f32, q: f32| {
                let arms = 0.5 + 0.5 * (a * 2.0 - t * 2.6 + q.ln() * 7.0).sin();
                let grooves = 0.5 + 0.5 * (q * 17.0 + (a + t).sin()).sin();
                (0.5 + 0.32 * arms + 0.18 * grooves) * near * (0.86 + 0.4 * level)
            };
            let mut lum = 0.0f32;
            if (1.0..1.9).contains(&h) {
                let up = if v < 0.0 { 1.0 } else { 0.62 };
                lum = ((1.9 - h) / 0.9).powf(1.5) * glow(v.atan2(u), 1.0 + h) * up * 1.05;
            }
            if (h - 1.05).abs() * rh < 0.75 {
                lum = 1.0;
            }
            if (1.45..4.0).contains(&q) && (v > 0.0 || h > 1.0) {
                let edge = ((q - 1.45) / 0.2).min(1.0) * ((4.0 - q) / 2.1).min(1.0);
                let disc = edge * glow((v / FLAT).atan2(u), q) * 1.12;
                lum = if v > 0.0 && disc > 0.2 { disc } else { lum.max(disc) };
            }
            if h < 1.0 && lum == 0.0 {
                c.dot(px, py, BLACK);
            } else if lum > 0.03 {
                let k = tone(px, py, lum, &HEAT);
                if k != BLACK || h < 1.0 {
                    c.dot(px, py, k);
                }
            }
        }
    }
}

/// Tumbles in quarter turns, as sprites do.
fn astronaut(c: &mut Canvas, x: i32, y: i32, t: f32) {
    let turn = (t * 0.9) as i32 % 4;
    for (j, row) in ASTRONAUT.iter().enumerate() {
        for (i, ch) in row.chars().enumerate() {
            let color = match ch {
                '#' => WHITE,
                'o' => CYAN,
                '=' => PEACH,
                _ => continue,
            };
            let (i, j) = (i as i32 - 4, j as i32 - 5);
            let (i, j) = [(i, j), (-j, i), (-i, -j), (j, -i)][turn as usize];
            c.dot(x + i, y + j, color);
        }
    }
}
