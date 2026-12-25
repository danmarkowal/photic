//! The die on RANDOMISE. A press throws it out of its slot; it tumbles across the portal for as
//! long as the search takes, lands on a face when the sound is there, and hops back home.
use crate::app::App;
use crate::canvas::*;
use photic_core::dsp::util::lerp;

/// Half an edge of the die, in its slot and in full flight.
const SMALL: f32 = 6.5;
const BIG: f32 = 15.0;
/// Where the die lies in the button, and the ground it rolls on.
const SLOT: (f32, f32) = (413.0, 51.0);
const FLOOR: f32 = 236.0;
const LEFT: f32 = 156.0;
const RIGHT: f32 = 306.0;
/// Seconds per throw, bounce, landing, pause and hop home.
const THROW: f32 = 0.4;
const BOUNCE: f32 = 0.34;
const LAND: f32 = 0.5;
const SHOW: f32 = 0.6;
const HOME: f32 = 0.4;
/// Bounces before it may land, so every throw is a proper roll.
const LEAST: usize = 2;

type Mat = [[f32; 3]; 3];
fn mul(a: &Mat, b: &Mat) -> Mat {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum()))
}
/// A turn by `t` about a unit axis.
fn turn(ax: [f32; 3], t: f32) -> Mat {
    let (s, c) = t.sin_cos();
    let [x, y, z] = ax;
    let k = 1.0 - c;
    [[c + x * x * k, x * y * k - z * s, x * z * k + y * s], [y * x * k + z * s, c + y * y * k, y * z * k - x * s], [z * x * k - y * s, z * y * k + x * s, c + z * z * k]]
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Phase {
    Home,
    Throw,
    Roll(usize),
    Land,
    Show,
    Back,
}

pub(crate) struct Die {
    pub face: usize,
    phase: Phase,
    t: f32,
    /// Where this phase began, and which way it is heading.
    from: (f32, f32),
    dir: f32,
    at: (f32, f32),
}
impl Default for Die {
    fn default() -> Self {
        Die { face: 5, phase: Phase::Home, t: 0.0, from: SLOT, dir: -1.0, at: SLOT }
    }
}
impl Die {
    pub fn home(&self) -> bool {
        self.phase == Phase::Home
    }
    /// Still going, as opposed to showing what it landed on.
    pub fn rolling(&self) -> bool {
        matches!(self.phase, Phase::Throw | Phase::Roll(_))
    }
    pub fn throw(&mut self, face: usize) {
        *self = Die { face, phase: Phase::Throw, t: 0.0, from: self.at, dir: -1.0, at: self.at };
    }
    fn go(&mut self, phase: Phase) {
        self.phase = phase;
        self.t = 0.0;
        self.from = self.at;
    }
}

/// Pips of a face, as positions from -1 to 1.
fn pips(n: usize) -> &'static [(f32, f32)] {
    const ALL: [(f32, f32); 12] = [
        (0.0, 0.0), (-1.0, -1.0), (1.0, 1.0), (0.0, 0.0), (-1.0, 1.0), (1.0, -1.0), (-1.0, -1.0), (1.0, 1.0), (-1.0, 0.0), (1.0, 0.0), (0.0, 0.0), (0.0, 0.0),
    ];
    match n {
        1 => &ALL[0..1],
        2 => &ALL[1..3],
        3 => &ALL[1..4],
        4 => &ALL[4..8],
        5 => &ALL[3..8],
        _ => &ALL[4..10],
    }
}

/// The die lying flat in its button.
pub(crate) fn flat(c: &mut Canvas, x: i32, y: i32, n: usize) {
    c.fill(rect(x, y, 13, 13), WHITE);
    for (u, v) in pips(n) {
        let (px, py) = (x + 6 + (*u * 3.5).round() as i32, y + 6 + (*v * 3.5).round() as i32);
        if n == 1 {
            c.fill(rect(px - 1, py - 1, 3, 3), PINK);
        } else {
            let o = |k: f32| (k < 0.0) as i32;
            c.fill(rect(px - 1 + o(*u), py - 1 + o(*v), 2, 2), BLACK);
        }
    }
}
/// The empty slot it left behind.
pub(crate) fn slot(c: &mut Canvas, x: i32, y: i32) {
    c.fill(rect(x, y, 13, 13), shade(PINK, 0.35));
    c.fill(rect(x, y, 13, 2), shade(PINK, 0.2));
}

/// A solid die of half edge `h`, seen square on. Three flat tones, pips and nothing smoother.
fn solid(c: &mut Canvas, at: (f32, f32), h: f32, m: &Mat, front: usize) {
    const SIDE: Color = [0xC6, 0xC0, 0xE6];
    const DARK: Color = [0x7E, 0x74, 0xB0];
    // Opposite faces add up to seven.
    let mut rest = [1, 2, 3].into_iter().filter(|p| *p != front && 7 - *p != front);
    let (p, q) = (rest.next().unwrap_or(1), rest.next().unwrap_or(2));
    let faces = [(0, 1.0, p), (0, -1.0, 7 - p), (1, -1.0, q), (1, 1.0, 7 - q), (2, 1.0, front), (2, -1.0, 7 - front)];
    let col = |k: usize| [m[0][k], m[1][k], m[2][k]];
    let (cx, cy) = (at.0.round() as i32, at.1.round() as i32);
    let reach = (h * 1.75) as i32 + 3;
    for pass in 0..2 {
        // A black rim first, so it stands out from anything.
        let size = if pass == 0 { h + 1.6 } else { h };
        for y in -reach..=reach {
            for x in -reach..=reach {
                for (axis, sign, n) in faces {
                    let k = col(axis).map(|v| v * sign);
                    if k[2] < 0.02 {
                        continue;
                    }
                    let (fx, fy) = (x as f32, y as f32);
                    let z = (size - k[0] * fx - k[1] * fy) / k[2];
                    let along = |o: usize| { let a = col(o); a[0] * fx + a[1] * fy + a[2] * z };
                    let (u, v) = (along((axis + 1) % 3), along((axis + 2) % 3));
                    if u.abs() > size || v.abs() > size {
                        continue;
                    }
                    let mut ink = BLACK;
                    if pass == 1 {
                        let light = -0.45 * k[0] - 0.62 * k[1] + 0.64 * k[2];
                        ink = if light > 0.6 { WHITE } else if light > 0.15 { SIDE } else { DARK };
                        let big = if n == 1 { 0.28 } else { 0.17 } * h;
                        if pips(n).iter().any(|(a, b)| (u - a * h * 0.52).abs().max((v - b * h * 0.52).abs()) < big) {
                            ink = if n == 1 { PINK } else { BLACK };
                        }
                    }
                    c.dot(cx + x, cy + y, ink);
                    break;
                }
            }
        }
    }
}

impl App {
    /// Moves the die along and draws it over everything else.
    pub(crate) fn tumble(&mut self, busy: bool) {
        let dt = self.ui.i.dt;
        let d = &mut self.die;
        if d.home() {
            return;
        }
        d.t += dt;
        let mut thud = 0;
        // Height above the ground, and half an edge.
        let (mut up, mut h) = (0.0, BIG);
        let hop = |u: f32| 4.0 * u * (1.0 - u);
        match d.phase {
            Phase::Home => {}
            Phase::Throw => {
                let u = (d.t / THROW).min(1.0);
                d.at = (lerp(d.from.0, RIGHT, u), lerp(d.from.1, FLOOR, u));
                up = hop(u) * 58.0;
                h = lerp(SMALL, BIG, (u * 2.0).min(1.0));
                if u >= 1.0 {
                    thud = 14;
                    d.go(Phase::Roll(0));
                }
            }
            Phase::Roll(k) => {
                let u = (d.t / BOUNCE).min(1.0);
                d.at.0 += d.dir * 235.0 * dt;
                if d.at.0 < LEFT || d.at.0 > RIGHT {
                    d.at.0 = d.at.0.clamp(LEFT, RIGHT);
                    d.dir = -d.dir;
                    thud = 6;
                }
                up = hop(u) * if k == 0 { 44.0 } else { 26.0 };
                if u >= 1.0 {
                    thud = 9;
                    let done = k + 1 >= LEAST && !busy;
                    let mid = (LEFT + RIGHT) * 0.5;
                    if done && (d.at.0 - mid) * d.dir > 0.0 {
                        // Come to rest near the middle.
                        d.dir = -d.dir;
                    }
                    d.go(if done { Phase::Land } else { Phase::Roll(k + 1) });
                }
            }
            Phase::Land => {
                let u = (d.t / LAND).min(1.0);
                // Runs out of speed, with one last small hop.
                let to = (d.from.0 + d.dir * 40.0).clamp(LEFT, RIGHT);
                d.at.0 = lerp(d.from.0, to, 1.0 - (1.0 - u) * (1.0 - u));
                up = if u < 0.6 { hop(u / 0.6) * 12.0 } else { 0.0 };
                if u >= 1.0 {
                    thud = 30;
                    d.go(Phase::Show);
                }
            }
            Phase::Show => {
                if d.t >= SHOW {
                    d.go(Phase::Back);
                }
            }
            Phase::Back => {
                let u = (d.t / HOME).min(1.0);
                d.at = (lerp(d.from.0, SLOT.0, u), lerp(d.from.1, SLOT.1, u));
                up = hop(u) * 34.0;
                h = lerp(BIG, SMALL, u * u);
                if u >= 1.0 {
                    *d = Die { face: d.face, ..Default::default() };
                    thud = 10;
                }
            }
        }
        // Drawn on twos, like hand-made frames.
        let t = (d.t * 20.0).floor() / 20.0;
        let axis = [0.42 * d.dir, 0.3, 0.857 * d.dir];
        // Lying down, the number that was rolled is on top. Back home it faces out.
        let lean = |k: f32| mul(&turn([1.0, 0.0, 0.0], 1.0 * k), &turn([0.0, 0.0, 1.0], 0.6 * k));
        let m = match d.phase {
            Phase::Throw | Phase::Roll(_) => mul(&turn(axis, (self.ui.time * 20.0).floor() / 20.0 * 11.0), &lean(1.0)),
            Phase::Land => mul(&turn(axis, -2.75 * (1.0 - (t / LAND).min(1.0)).powi(2)), &lean(1.0)),
            Phase::Back => lean(1.0 - (t / HOME).min(1.0)),
            _ => lean(1.0),
        };
        let (face, at, phase) = (d.face, d.at, d.phase);
        let (x, y) = (at.0, at.1 - up);
        if phase != Phase::Home {
            // Its shadow stays on the ground.
            if !matches!(phase, Phase::Throw | Phase::Back) {
                let w = h * (1.35 - up / 90.0);
                for sy in -4..=4 {
                    for sx in -(w as i32)..=w as i32 {
                        if (sx as f32 / w).powi(2) + (sy as f32 / 4.5).powi(2) < 1.0 && dither(sx + at.0 as i32, sy, 0.7) {
                            self.ui.c.dot(at.0 as i32 + sx, (at.1 + h) as i32 + 3 + sy, BLACK);
                        }
                    }
                }
            }
            solid(&mut self.ui.c, (x, y), h, &m, face);
            if phase == Phase::Show {
                let s = (3.0 - (self.die.t / SHOW - 0.35).abs() * 9.0) as i32;
                if s > 0 {
                    self.ui.c.sparkle((x + h * 0.95) as i32, (y - h * 1.05) as i32, s + 1, YELLOW);
                }
            } else if self.ui.rng.chance(dt * 40.0) {
                self.ui.burst(x as i32, y as i32, 1, &STRIPES);
            }
        }
        if thud > 0 {
            self.ui.burst(at.0 as i32, if phase == Phase::Home { SLOT.1 as i32 } else { (at.1 + h) as i32 }, thud, &STRIPES);
            self.kick = self.kick.max(thud as f32 / 30.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn faces_have_their_pips() {
        for n in 1..=6 {
            assert_eq!(pips(n).len(), n);
        }
    }

    #[test]
    fn it_rolls_until_the_sound_is_there_and_comes_home() {
        let mut app = App::new();
        app.ui.i.dt = 1.0 / 60.0;
        app.die.throw(3);
        // A slow search keeps it rolling.
        for _ in 0..300 {
            app.tumble(true);
            assert!(app.die.rolling());
        }
        let mut n = 0;
        while !app.die.home() {
            app.tumble(false);
            n += 1;
            assert!(n < 130, "stuck in {:?}", app.die.phase);
        }
        assert_eq!((app.die.face, app.die.at), (3, SLOT));
    }
}
