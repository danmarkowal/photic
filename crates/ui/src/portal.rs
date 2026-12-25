//! The play page: the portal, its XY star, and particles fired by what the engine really plays.
use crate::app::*;
use crate::canvas::*;
use crate::ui::*;
use photic_core::params::*;
use std::f32::consts::TAU;

pub(crate) const CX: i32 = 231;
pub(crate) const CY: i32 = 180;
pub(crate) const R: f32 = 126.0;

impl App {
    fn puck(&self) -> (f32, f32) {
        let v = &self.ui.values;
        (CX as f32 + (v[P::X as usize] - 0.5) * R * 1.36, CY as f32 - (v[P::Y as usize] - 0.5) * R * 1.36)
    }

    /// Turns engine events into stars.
    pub(crate) fn spawn(&mut self, feed: &Feed) {
        let (px, py) = self.puck();
        let u = &mut self.ui;
        let limit = if u.calm { 90 } else { 420 };
        for e in &feed.events {
            if self.stars.len() >= limit {
                break;
            }
            // Pan steers left and right, pitch up and down.
            let up = if e.pitch.abs() < 0.3 { u.rng.bi() } else { (e.pitch / 14.0).clamp(-1.0, 1.0) + u.rng.bi() * 0.25 };
            let (dx, dy) = (e.pan + u.rng.bi() * 0.18, -up);
            let n = (dx * dx + dy * dy).sqrt().max(0.05);
            let speed = (22.0 / (e.dur.clamp(0.02, 2.0) + 0.12)).clamp(24.0, 170.0);
            let size = 1 + (e.amp > 0.55) as i32 + (e.dur > 0.2) as i32;
            let spin = 0.9 + u.rng.uni() * 0.5;
            // A few sparks fly beside each star, slower and dimmer.
            for _ in 0..if u.calm { 0 } else { 1 + (e.amp * 3.0) as usize } {
                let (s, k) = (u.rng.bi() * 0.45).sin_cos();
                let (dx, dy) = ((dx * k - dy * s) / n, (dx * s + dy * k) / n);
                let d = 5.0 + u.rng.uni() * 7.0;
                let c = if u.rng.chance(0.3) { WHITE } else { STRIPES[u.rng.below(4)] };
                self.stars.push(Star { x: px + dx * d, y: py + dy * d, dx, dy, speed: speed * (0.4 + 0.4 * u.rng.uni()), spin: spin * 1.2, age: u.rng.uni(), trail: [(-99.0, -99.0); 4], life: 1.2 + u.rng.uni() * 1.5, size: 1, c });
            }
            self.stars.push(Star {
                x: px + dx / n * 7.0,
                y: py + dy / n * 7.0,
                dx: dx / n,
                dy: dy / n,
                speed: speed * 0.8,
                spin,
                age: u.rng.uni() * 0.4,
                trail: [(-99.0, -99.0); 4],
                life: 6.0,
                size,
                c: if e.kind == 2 { STRIPES[((e.pitch / 7.0).rem_euclid(4.0)) as usize % 4] } else { module_color(e.kind as usize) },
            });
        }
        // The room breathes even when nothing plays.
        if u.rng.chance(u.i.dt * 14.0) && self.stars.len() < 60 {
            let a = u.rng.uni() * TAU;
            let sp = 9.0 + u.rng.uni() * 20.0;
            self.stars.push(Star { x: px, y: py, dx: a.cos(), dy: a.sin(), speed: sp, spin: 0.35, age: 0.0, trail: [(-99.0, -99.0); 4], life: 14.0, size: 1, c: HAZE });
        }
        let dt = u.i.dt;
        let hits = &mut self.hits;
        let show = self.page == Page::Play;
        self.stars.retain_mut(|s| {
            let was = ((s.x - CX as f32).powi(2) + (s.y - CY as f32).powi(2)).sqrt();
            // Things speed up as they near the rim.
            s.speed *= 1.0 + dt * (0.5 + was / R);
            // Everything curls the same way as it leaves, so a busy sound draws spiral arms.
            let (k, h) = (s.spin * dt * (1.0 - was / R).max(0.0)).sin_cos();
            (s.dx, s.dy) = (s.dx * h - s.dy * k, s.dx * k + s.dy * h);
            s.age += dt;
            let last = s.trail[0];
            if (last.0 - s.x).hypot(last.1 - s.y) > 5.0 {
                s.trail.rotate_right(1);
                s.trail[0] = (s.x, s.y);
            }
            s.x += s.dx * s.speed * dt;
            s.y += s.dy * s.speed * dt;
            s.life -= dt;
            let (dx, dy) = (s.x - CX as f32, s.y - CY as f32);
            let inside = dx * dx + dy * dy < (R - 4.0).powi(2);
            if !inside && show && s.c != HAZE && s.c != WHITE {
                hits.push(((dx.atan2(-dy) / TAU).rem_euclid(1.0), 1.0, s.c));
            }
            inside && s.life > 0.0
        });
        hits.retain_mut(|h| {
            h.1 -= dt * 3.5;
            h.1 > 0.0
        });
        if hits.len() > 160 {
            hits.drain(..hits.len() - 160);
        }
    }

    pub(crate) fn supernova(&mut self) {
        let (px, py) = self.puck();
        let n = if self.ui.calm { 16 } else { 110 };
        for i in 0..n {
            let a = i as f32 / n as f32 * TAU + self.ui.rng.bi() * 0.05;
            let sp = 60.0 + self.ui.rng.uni() * 130.0;
            self.stars.push(Star { x: px, y: py, dx: a.cos(), dy: a.sin(), speed: sp, spin: 1.3, age: 0.0, trail: [(-99.0, -99.0); 4], life: 4.0, size: 1 + (i % 3 == 0) as i32, c: STRIPES[i % 4] });
        }
    }

    pub(crate) fn play(&mut self, feed: &Feed) {
        let t = self.ui.time;
        let level = ((20.0 * self.levels[2].max(self.levels[3]).max(1e-5).log10() + 42.0) / 42.0).clamp(0.0, 1.0);
        self.characters(feed, true);

        // Portal's dotted ground, in the corners outside the circle.
        for y in (42..322).step_by(12) {
            for x in (86..382).step_by(12) {
                let d = (((x - CX) * (x - CX) + (y - CY) * (y - CY)) as f32).sqrt();
                if d > R + 9.0 {
                    self.ui.c.dot(x, y, DUST);
                }
            }
        }
        for (x, y, s, ph) in [(92, 52, 3, 0.0), (104, 66, 1, 1.0), (368, 300, 4, 2.0), (354, 314, 1, 0.5), (374, 70, 2, 3.0), (90, 296, 2, 4.0)] {
            let tw = (t * 0.8 + ph).sin() * 0.5 + 0.5;
            self.ui.c.sparkle(x, y, s - (tw < 0.3) as i32, WHITE);
        }
        self.poke();
        let float = ((t * 0.7).sin() * 2.0) as i32;
        planet(&mut self.ui.c, 355, 62 + float, self.secret.turned + if self.ui.calm { 0.0 } else { t });
        galaxy(&mut self.ui.c, 107, 297 - float, if self.ui.calm { 0.0 } else { t });

        let inside = |x: i32, y: i32| (((x - CX).pow(2) + (y - CY).pow(2)) as f32) < (R - 4.0).powi(2);
        if self.black_hole() {
            self.rim(feed);
            return;
        }
        // Far stars wheel slowly round the pad's star.
        let (sx, sy) = self.puck();
        for i in 0..90u32 {
            let h = photic_core::dsp::util::hash(i, 91);
            let d = 12.0 + (h & 0xff) as f32 / 255.0 * 190.0;
            let a = (h >> 8 & 0xfff) as f32 / 4096.0 * TAU + t * (0.012 + 0.5 / (d + 20.0));
            let (x, y) = ((sx + a.cos() * d) as i32, (sy + a.sin() * d) as i32);
            if inside(x, y) {
                let tw = (t * 1.3 + i as f32).sin();
                match i % 15 {
                    0 => self.ui.c.sparkle(x, y, 1 + (tw > 0.4) as i32, WHITE),
                    1..=5 => self.ui.c.dot(x, y, HAZE),
                    _ => self.ui.c.dot(x, y, DUST),
                }
            }
        }
        // The horizon rises with the output level, in the cover's halftone.
        let top = CY + R as i32 - (14.0 + level * 92.0) as i32;
        for y in top..CY + R as i32 {
            let f = (y - top) as f32 / (CY + R as i32 - top) as f32;
            let c = band(1.0 - f.min(0.999));
            for x in CX - R as i32..=CX + R as i32 {
                let bend = ((x - CX) as f32 / R).powi(2) * 12.0;
                let g = ((y - top) as f32 - bend) / (CY + R as i32 - top) as f32;
                if g > 0.0 && inside(x, y) && dither(x, y, g * 0.62) {
                    self.ui.c.dot(x, y, c);
                }
            }
        }

        // Shock ring from a newly loaded sound.
        let q = self.fresh / 0.55;
        let (px, py) = self.puck();
        if q < 1.0 {
            let r = (1.0 - (1.0 - q).powi(3)) * R * 1.5;
            for i in 0..900 {
                let a = i as f32 / 900.0 * TAU;
                let (x, y) = ((px + a.cos() * r) as i32, (py + a.sin() * r) as i32);
                if inside(x, y) && dither(x, y, 1.0 - q) {
                    self.ui.c.dot(x, y, WHITE);
                }
            }
        }

        // The pad's star is the heart of a small galaxy that swells with the sound.
        for i in 0..150u32 {
            let h = photic_core::dsp::util::hash(i, 17);
            let u = i as f32 / 150.0;
            let d = 6.0 + u * (20.0 + level * 22.0) + (h & 0xff) as f32 / 90.0;
            let a = (i % 2) as f32 * TAU * 0.5 + (d * 0.34 + 1.0).ln() * 3.1 - t * 0.7 + ((h >> 8 & 0xff) as f32 / 255.0 - 0.5) * 0.75;
            let (x, y) = ((px + a.cos() * d).round() as i32, (py + a.sin() * d * 0.86).round() as i32);
            if inside(x, y) {
                let c = if u < 0.3 { YELLOW } else if u < 0.6 { PEACH } else { PINK };
                self.ui.c.dot(x, y, shade(c, if h >> 16 & 3 == 0 { 1.0 } else { 0.78 - u * 0.34 }));
            }
        }
        for s in &self.stars {
            let (x, y) = (s.x.round() as i32, s.y.round() as i32);
            if s.c == HAZE {
                self.ui.c.dot(x, y, HAZE);
                continue;
            }
            // Loose glitter, thinning out behind: never a line.
            for (k, (gx, gy)) in s.trail.iter().enumerate().skip(1) {
                if (k as i32) < s.size + 1 {
                    self.ui.c.dot(*gx as i32, *gy as i32, shade(s.c, 0.62 - 0.16 * k as f32));
                }
            }
            let bright = (s.age * 11.0).sin() > -0.35;
            match (s.size, bright) {
                (1, true) => self.ui.c.dot(x, y, s.c),
                (1, false) => self.ui.c.dot(x, y, shade(s.c, 0.6)),
                (2, true) => {
                    self.ui.c.sparkle(x, y, 1, s.c);
                    self.ui.c.dot(x, y, WHITE);
                }
                (2, false) => self.ui.c.dot(x, y, s.c),
                (_, true) => {
                    self.ui.c.sparkle(x, y, 3, shade(s.c, 0.7));
                    self.ui.c.sparkle(x, y, 2, s.c);
                    self.ui.c.dot(x, y, WHITE);
                }
                (_, false) => {
                    self.ui.c.sparkle(x, y, 2, shade(s.c, 0.7));
                    self.ui.c.sparkle(x, y, 1, WHITE);
                }
            }
        }

        self.rim(feed);

        // Hits knock slices of the picture sideways.
        if !self.ui.calm && self.kick > 0.25 {
            for i in 0..4 {
                let y = CY - 110 + ((i * 61 + (t * 11.0) as i32 * 37) % 210);
                let dx = ((self.kick * 9.0) as i32 + 1) * if i % 2 == 0 { 1 } else { -1 };
                self.ui.c.slip(rect(CX - R as i32 - 10, y, 2 * R as i32 + 20, 3 + i * 2), dx);
            }
        }

        self.xy();
    }

    /// The stripes turn with the beat, and light up where a star leaves.
    fn rim(&mut self, feed: &Feed) {
        let turn = (feed.view.beat / 16.0).rem_euclid(1.0) as f32;
        let hits = &self.hits;
        self.ui.c.ring(CX, CY, R, 3.0, |a| Some(STRIPES[(((a + turn) * 8.0) as usize) % 4]));
        for (a, l, c) in hits {
            // A glow along the rim that shrinks to a point.
            let w = 0.004 + 0.016 * l;
            for k in -8..=8 {
                let (s, q) = ((a + w * k as f32 / 8.0) * TAU).sin_cos();
                let lift = R - 1.0 + (1.0 - (k as f32 / 8.0).powi(2)) * 2.4 * l;
                self.ui.c.dot((CX as f32 + s * lift).round() as i32, (CY as f32 - q * lift).round() as i32, if *l > 0.7 { WHITE } else { c.map(|v| v.saturating_add(90)) });
            }
            let (s, q) = (a * TAU).sin_cos();
            let d = R + 3.0 + (1.0 - l) * 6.0;
            self.ui.c.dot((CX as f32 + s * d) as i32, (CY as f32 - q * d) as i32, shade(*c, 0.3 + 0.7 * l));
        }
    }

    fn xy(&mut self) {
        let wid = id("xy", 0);
        let (xi, yi) = (P::X as usize, P::Y as usize);
        let (mx, my) = (self.ui.i.x, self.ui.i.y);
        let over = !self.ui.modal && (mx - CX as f32).powi(2) + (my - CY as f32).powi(2) < R * R;
        if over {
            self.ui.hint = "DRAG THE STAR".into();
            if self.ui.i.pressed {
                self.ui.active = wid;
                self.ui.actions.extend([Action::Begin(xi), Action::Begin(yi)]);
            }
        }
        let held = self.ui.active == wid;
        if held {
            if self.ui.i.down {
                let x = ((mx - CX as f32) / (R * 1.36) + 0.5).clamp(0.0, 1.0);
                let y = (0.5 - (my - CY as f32) / (R * 1.36)).clamp(0.0, 1.0);
                for (p, v) in [(xi, x), (yi, y)] {
                    if self.ui.values[p] != v {
                        self.ui.values[p] = v;
                        self.ui.actions.push(Action::Set(p, v));
                    }
                }
            } else {
                self.ui.actions.extend([Action::End(xi), Action::End(yi)]);
                self.ui.active = 0;
            }
        }
        let (x, y) = self.puck();
        let (x, y) = (x as i32, y as i32);
        let r = 8 + (self.levels[2].max(self.levels[3]).min(1.0) * 8.0) as i32 + if held { 3 } else { 0 };
        self.ui.c.disc(x, y, 5.0, BLACK);
        for o in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
            self.ui.c.sparkle(x + o.0, y + o.1, r, BLACK);
        }
        let c = if held { WHITE } else { YELLOW };
        self.ui.c.sparkle(x, y, r, c);
        self.ui.c.disc(x, y, 3.0, c);

        // What the pad does in this sound.
        let name = |src: usize| -> String {
            let v = &self.ui.values;
            let hits = (0..N_SLOT).filter(|i| {
                let a = SPECS[slot(*i, 0)].plain(v[slot(*i, 0)]) as usize;
                let via = SPECS[slot(*i, 3)].plain(v[slot(*i, 3)]) as usize;
                (a == src || via == src) && v[slot(*i, 1)] > 0.0
            });
            let names: Vec<String> = hits.take(2).map(|i| label(v, DESTS[SPECS[slot(i, 1)].plain(v[slot(i, 1)]) as usize])).collect();
            if names.is_empty() { "--".into() } else { names.join(" + ") }
        };
        let (nx, ny) = (name(13), name(14));
        let c = &mut self.ui.c;
        // Portal's corner brackets.
        c.fill(rect(82, 40, 1, 20), WHITE);
        c.fill(rect(82, 40, 8, 1), WHITE);
        c.fill(rect(381, 302, 1, 20), WHITE);
        c.fill(rect(374, 321, 8, 1), WHITE);
        let tag = |c: &mut Canvas, x: i32, y: i32, k: &str, s: &str, col: Color| {
            let w = small_w(s) + 11;
            c.fill(rect(x - 2, y - 2, w + 4, 9), BLACK);
            c.small(x, y, k, col);
            c.small(x + 9, y, s, WHITE);
        };
        tag(c, 94, 38, "Y", &ny, YELLOW);
        let w = small_w(&nx) + 11;
        tag(c, 370 - w, 318, "X", &nx, CYAN);
    }
}

/// Picks one of a few tones by brightness, dithering between neighbours.
pub(crate) fn tone(x: i32, y: i32, light: f32, tones: &[Color]) -> Color {
    let f = light.clamp(0.0, 0.999) * (tones.len() - 1) as f32;
    let i = f as usize;
    tones[i + dither(x, y, f.fract()) as usize]
}

/// A ringed gas giant, lit from the upper left. The clouds drift and the storm comes round.
pub(crate) fn planet(c: &mut Canvas, cx: i32, cy: i32, t: f32) {
    const PR: f32 = 13.0;
    const FLAT: f32 = 0.27;
    const NIGHT: Color = [0x1A, 0x12, 0x2C];
    const CREAM: Color = [0xFF, 0xF0, 0xCE];
    const ROSE: Color = [0xE8, 0x86, 0xA8];
    const MAUVE: Color = [0xA8, 0x6C, 0xC0];
    let (sa, ca) = (-0.42f32).sin_cos();
    let light = [-0.58f32, -0.52, 0.627];
    let ring = |u: f32, v: f32| (u * u + (v / FLAT).powi(2)).sqrt() / PR;
    for y in -20..=20 {
        for x in -30..=30 {
            let (fx, fy) = (x as f32, y as f32);
            let (u, v) = (fx * ca + fy * sa, -fx * sa + fy * ca);
            let rr = ring(u, v);
            // Two broad rings, a gap, and a thin one outside.
            let tint = match rr {
                r if (1.28..1.42).contains(&r) => Some(MAUVE),
                r if (1.42..1.68).contains(&r) => Some(CREAM),
                r if (1.78..1.98).contains(&r) => Some(PEACH),
                r if (2.06..2.13).contains(&r) => Some(ROSE),
                _ => None,
            };
            let body = fx * fx + fy * fy < PR * PR - 2.0;
            if let (Some(k), true) = (tint, v > 0.0 || !body) {
                // The planet's shadow falls across the far side of the rings.
                let dark = v < 0.0 && u > 0.0 && (fx * 0.67 - fy * 0.74).abs() < PR * 0.9 && u < PR * 1.75;
                c.dot(cx + x, cy + y, if dark { shade(k, 0.22) } else if v > 0.0 { k } else { shade(k, 0.62) });
                continue;
            }
            if !body {
                continue;
            }
            let (nx, ny) = (fx / PR, fy / PR);
            let nz = (1.0 - nx * nx - ny * ny).max(0.0).sqrt();
            let (lat, lon) = (v / PR, (u / PR).atan2(nz) - t * 0.22);
            // Bands of cloud with wavy edges.
            let wave = 0.055 * (lon * 3.0 + lat * 9.0).sin() + 0.03 * (lon * 7.0 - lat * 5.0).sin();
            let base = match ((lat + wave + 1.0) * 5.5) as i32 {
                0 => MAUVE,
                1 | 4 | 8 => ROSE,
                2 | 6 => CREAM,
                10 => MAUVE,
                _ => PEACH,
            };
            let spot = ((lon + 1.2).rem_euclid(TAU) - 1.2, lat - 0.42);
            let base = match (spot.0 / 0.42).powi(2) + (spot.1 / 0.17).powi(2) {
                d if d < 0.45 => PINK,
                d if d < 1.0 => CREAM,
                _ => base,
            };
            let mut lum = nx * light[0] + ny * light[1] + nz * light[2];
            // The rings cast a line of shade on the clouds.
            if (1.3..1.95).contains(&ring(u, v + 3.6)) && v + 3.6 > 0.0 {
                lum -= 0.3;
            }
            let bright = base.map(|q| q.saturating_add(40));
            let edge = nz < 0.36 && lum < 0.0;
            let k = if edge { shade(base, 0.3) } else { tone(x, y, (lum + 0.12) * 0.98, &[NIGHT, shade(base, 0.42), shade(base, 0.72), base, bright]) };
            c.dot(cx + x, cy + y, k);
        }
    }
}

/// A spiral galaxy seen at an angle, turning slowly.
fn galaxy(c: &mut Canvas, cx: i32, cy: i32, t: f32) {
    let (sa, ca) = 0.5f32.sin_cos();
    for y in -17..=17 {
        for x in -21..=21 {
            let (fx, fy) = (x as f32, y as f32);
            let (u, v) = (fx * ca + fy * sa, (-fx * sa + fy * ca) / 0.52);
            let d = u.hypot(v);
            if d > 20.0 {
                continue;
            }
            let turn = 2.0 * (v.atan2(u) - (d * 0.5 + 1.0).ln() * 2.2 + t * 0.12);
            let arm = (0.5 + 0.5 * turn.cos()).powf(1.6);
            let core = (-(d / 3.4).powi(2)).exp();
            let fade = (1.0 - d / 20.0).max(0.0);
            let lum = core * 1.3 + arm * fade.powf(0.8) * 0.95 + fade * 0.1;
            let far = if d < 5.0 { PEACH } else if d < 11.0 { PINK } else { [0x7A, 0x9C, 0xFF] };
            if lum > 0.07 {
                let k = tone(x, y, lum, &[BLACK, shade(far, 0.34), shade(far, 0.7), far, [0xFF, 0xF6, 0xDC]]);
                if k != BLACK {
                    c.dot(cx + x, cy + y, k);
                }
            }
        }
    }
    // Young stars in the arms.
    for i in 0..9u32 {
        let h = photic_core::dsp::util::hash(i, 5);
        let d = 7.0 + (h & 0xff) as f32 / 24.0;
        let a = (i % 2) as f32 * TAU * 0.5 + (d * 0.5 + 1.0).ln() * 2.2 - t * 0.12 + 0.1;
        let (u, v) = (a.cos() * d, a.sin() * d * 0.52);
        if (t * 1.7 + i as f32 * 2.0).sin() > -0.2 {
            c.dot(cx + (u * ca - v * sa).round() as i32, cy + (u * sa + v * ca).round() as i32, WHITE);
        }
    }
}
