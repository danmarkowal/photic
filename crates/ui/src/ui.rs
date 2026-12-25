//! Immediate-mode widgets on the pixel canvas.
use crate::canvas::*;
use photic_core::dsp::util::{hash, Rng};
use photic_core::fx::{self, FX, GROUPS};
use photic_core::params::*;
use std::collections::HashMap;

#[derive(Clone, Debug, Default)]
pub struct Input {
    /// Pointer in canvas pixels.
    pub x: f32,
    pub y: f32,
    pub down: bool,
    pub pressed: bool,
    pub released: bool,
    pub right: bool,
    pub double: bool,
    pub scroll: f32,
    pub shift: bool,
    pub command: bool,
    pub text: String,
    pub back: bool,
    pub enter: bool,
    pub escape: bool,
    pub dt: f32,
}

#[derive(Clone, Debug)]
pub enum Action {
    /// Edits that go through the host so they can be automated and undone there.
    Begin(usize),
    Set(usize, f32),
    End(usize),
    /// Edits to structure the host does not know about.
    Quiet(Vec<(usize, f32)>),
    Load { values: Box<Values>, name: String, category: String },
    Randomise,
    Mutate,
    Dice(Module),
    Reroll,
    FindKey,
    Undo,
    Redo,
    Save(String),
    /// Removes one of the person's own presets, after they agreed.
    Delete(String),
    Panic,
    Zoom(u32),
    Calm(bool),
    /// What MIDI does to the harmony: an index into [`MIDI`].
    Midi(usize),
    /// Close the window.
    Close,
}

#[derive(Clone, Copy, Default)]
struct Press {
    /// How far the face is pushed in, 0..1 (may overshoot below 0 on release).
    d: f32,
    v: f32,
    hover: f32,
}

#[derive(Clone, Copy)]
pub struct Bit {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    life: f32,
    c: Color,
    star: bool,
}

pub enum Menu {
    Choice(usize),
    /// Attach a modulation source to this parameter.
    Assign(usize),
    /// Load an effect into this rack slot.
    Effect(usize),
    /// Fill one row of an effect grid: pattern, module.
    Row(usize, usize),
    /// Window sizes, with the one in use, and calm mode, with its state.
    View(u32, bool),
    /// What MIDI does, with the choice in use.
    Midi(usize),
}
/// In the order of [`photic_core::engine::Midi::ALL`].
pub const MIDI: [&str; 4] = ["KEY IGNORES MIDI", "MIDI SETS THE KEY", "MIDI PLAYS THE NOTES", "MIDI PLAYS, AND LATCHES"];
/// Window sizes on offer, in tenths of the canvas.
pub const SIZES: [(u32, &str); 5] = [(15, "SMALL"), (20, "MEDIUM"), (25, "LARGE"), (30, "HUGE"), (40, "WALL")];
/// What a click on a grid row's name offers.
pub const ROWS: [&str; 14] = [
    "ALL STEPS", "NO STEPS", "INVERT", "EVERY 2ND", "EVERY 4TH", "OFFBEATS", "SECOND HALVES", "3 IN 8", "5 IN 8", "7 IN 16",
    "RANDOM", "MOVE LEFT", "MOVE RIGHT", "COPY TO A B C D",
];
pub struct Popup {
    pub what: Menu,
    pub items: Vec<String>,
    pub r: Rect,
    /// Where each item goes.
    pub at: Vec<Rect>,
    pub heads: Vec<(&'static str, i32, i32)>,
    /// Swallows the click that opened it.
    fresh: bool,
}

pub struct Ui {
    pub c: Canvas,
    pub i: Input,
    pub time: f32,
    pub values: Values,
    /// Values with modulation applied, for showing what the engine is doing.
    pub live: Values,
    pub actions: Vec<Action>,
    pub active: u64,
    pub hot: u64,
    press: HashMap<u64, Press>,
    drag: f32,
    pub bits: Vec<Bit>,
    pub popup: Option<Popup>,
    /// Blocks widgets under an open popup.
    pub modal: bool,
    /// Shown as a speech bubble: text and anchor.
    pub bubble: Option<(String, i32, i32)>,
    pub hint: String,
    /// The second line of help.
    pub more: String,
    tip: Option<(String, Rect)>,
    tip_was: Option<(String, Rect)>,
    rest: f32,
    /// The control under the pointer accepts modulation.
    pub can_mod: bool,
    pub calm: bool,
    pub rng: Rng,
}

pub fn id(a: &str, n: usize) -> u64 {
    a.bytes().fold(0xcbf2_9ce4_8422_2325u64 ^ (n as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15), |h, b| {
        (h ^ b as u64).wrapping_mul(0x0100_0000_01b3)
    })
}

/// What a value is called when its module is not obvious from where it is shown.
pub fn label(v: &Values, p: usize) -> String {
    let s = &SPECS[p];
    let name = s.name.to_uppercase();
    if let Some((s, k)) = rack_knob(p) {
        return format!("FX {} {}", s + 1, effect(v, s).knobs[k].name);
    }
    match CHAIN.iter().position(|m| *m == s.module) {
        Some(m) if !name.starts_with(CHAIN_NAMES[m]) => format!("{} {}", CHAIN_NAMES[m], name),
        None if s.module == Module::Master => format!("MASTER {name}"),
        _ => name,
    }
}
/// Slot and knob number, if `p` is one of a rack slot's three effect knobs.
pub fn rack_knob(p: usize) -> Option<(usize, usize)> {
    let i = p.checked_sub(RACK_BASE)?;
    ((RACK_BASE..GRID_BASE).contains(&p) && (4..7).contains(&(i % RACK_STRIDE))).then_some((i / RACK_STRIDE, i % RACK_STRIDE - 4))
}
/// What a rack slot has loaded.
pub fn effect(v: &Values, slot: usize) -> &'static fx::Info {
    &FX[(SPECS[rack(slot, 3)].plain(v[rack(slot, 3)]) as usize).min(FX.len() - 1)]
}
/// A value in the units that make sense for it right now.
pub fn show(v: &Values, p: usize, n: f32) -> String {
    match rack_knob(p) {
        Some((s, k)) => effect(v, s).knobs[k].unit.show(n),
        None => SPECS[p].show(n),
    }
}
fn show_choice(v: &Values, p: usize, n: f32) -> String {
    let target = SPECS[p].id.starts_with("mod") && SPECS[p].id.ends_with(".dst");
    match SPECS[p].plain(n) as usize {
        d if target && d > 0 => label(v, DESTS[d]),
        _ => SPECS[p].show(n),
    }
}

impl Default for Ui {
    fn default() -> Self {
        Self::new()
    }
}

impl Ui {
    pub fn new() -> Self {
        let d = defaults();
        Ui {
            c: Canvas::new(),
            i: Input::default(),
            time: 0.0,
            values: d,
            live: d,
            actions: vec![],
            active: 0,
            hot: 0,
            press: HashMap::new(),
            drag: 0.0,
            bits: vec![],
            popup: None,
            modal: false,
            bubble: None,
            hint: String::new(),
            more: String::new(),
            tip: None,
            tip_was: None,
            rest: 0.0,
            can_mod: false,
            calm: false,
            rng: Rng::new(1234),
        }
    }
    pub fn over(&self, r: Rect) -> bool {
        !self.modal && r.has(self.i.x, self.i.y)
    }
    pub fn burst(&mut self, x: i32, y: i32, n: usize, colors: &[Color]) {
        for _ in 0..if self.calm { n / 4 } else { n } {
            let a = self.rng.uni() * std::f32::consts::TAU;
            let s = 20.0 + self.rng.uni() * 110.0;
            let c = colors[self.rng.below(colors.len())];
            let life = 0.25 + self.rng.uni() * 0.45;
            let star = self.rng.chance(0.25);
            self.bits.push(Bit { x: x as f32, y: y as f32, vx: a.cos() * s, vy: a.sin() * s - 30.0, life, c, star });
        }
    }
    pub fn draw_bits(&mut self) {
        let dt = self.i.dt;
        self.bits.retain_mut(|b| {
            b.life -= dt;
            b.x += b.vx * dt;
            b.y += b.vy * dt;
            b.vx *= 1.0 - 2.5 * dt;
            b.vy += 190.0 * dt;
            b.life > 0.0
        });
        for b in &self.bits {
            let (x, y) = (b.x as i32, b.y as i32);
            if b.star {
                self.c.sparkle(x, y, if b.life > 0.3 { 2 } else { 1 }, b.c);
            } else {
                self.c.fill(rect(x, y, 1 + (b.life > 0.25) as i32, 1 + (b.life > 0.25) as i32), b.c);
            }
        }
    }

    /// The press spring: snaps down at once, pops back with a little overshoot.
    fn spring(&mut self, id: u64, held: bool, hover: bool) -> (f32, f32) {
        let dt = self.i.dt.min(0.05);
        let calm = self.calm;
        let p = self.press.entry(id).or_default();
        if held {
            p.d += (1.0 - p.d) * (1.0 - (-dt * 90.0).exp());
            p.v = 0.0;
        } else if calm {
            p.d = 0.0;
        } else {
            let steps = 4;
            for _ in 0..steps {
                let h = dt / steps as f32;
                p.v += (-900.0 * p.d - 34.0 * p.v) * h;
                p.d += p.v * h;
            }
        }
        p.hover += ((hover as i32 as f32) - p.hover) * (1.0 - (-dt * 25.0).exp());
        (p.d, p.hover)
    }

    /// A nine-sliced button whose face drops onto its lip when pressed. `draw` paints the
    /// content at the face's current offset. Returns true on click.
    pub fn button(&mut self, id: u64, r: Rect, color: Color, on: bool, draw: impl FnOnce(&mut Canvas, Rect, Color)) -> bool {
        const DEPTH: i32 = 4;
        let over = self.over(r);
        if over && self.i.pressed {
            self.active = id;
        }
        let held = self.active == id && self.i.down && over;
        let click = self.active == id && self.i.released && over;
        if over {
            self.hot = id;
        }
        let (d, hover) = self.spring(id, held, over);
        let rest = if on { DEPTH - 2 } else { 0 };
        let dy = (rest as f32 + d * (DEPTH - rest) as f32).round().clamp(-1.0, DEPTH as f32) as i32;
        let face = if color == BLACK && hover > 0.4 { [0x24, 0x22, 0x30] } else { color };
        let light = if color == BLACK { face } else { color.map(|v| v.saturating_add(if hover > 0.4 { 90 } else { 45 })) };
        let lip = if color == BLACK { DUST } else { shade(color, 0.52) };
        let line = if color == BLACK { if on || hover > 0.4 { WHITE } else { HAZE } } else { BLACK };
        self.c.nine(rect(r.x, r.y + DEPTH, r.w, r.h - DEPTH), LIP, 3, |ch| match ch {
            '#' => Some(if color == BLACK { DUST } else { line }),
            'l' => Some(lip),
            _ => None,
        });
        let f = rect(r.x, r.y + dy, r.w, r.h - DEPTH);
        self.c.nine(f, FACE, 3, |ch| match ch {
            '#' => Some(line),
            'o' => Some(face),
            '+' => Some(light),
            _ => None,
        });
        let ink = if color == BLACK { WHITE } else { BLACK };
        draw(&mut self.c, f, ink);
        if click {
            let cols = if color == BLACK { [WHITE, HAZE] } else { [color, WHITE] };
            self.burst(r.cx(), r.cy(), 10, &cols);
        }
        click
    }
    pub fn text_button(&mut self, name: &str, r: Rect, color: Color, on: bool) -> bool {
        self.button(id(name, r.x as usize * 1000 + r.y as usize), r, color, on, |c, f, ink| {
            if text_w(name) > f.w - 6 {
                c.small_mid(f.cx(), f.cy() - 2, name, ink)
            } else {
                c.text_mid(f.cx(), f.cy() - 3, name, ink)
            }
        })
    }
    /// `name` and `more` explain it, in the help box and beside the button.
    pub fn icon_button(&mut self, name: &str, more: &str, icon: &'static [&'static str], r: Rect, color: Color, enabled: bool) -> bool {
        let click = self.button(id(name, r.y as usize), r, color, false, |c, f, ink| {
            let (w, h) = (icon[0].len() as i32, icon.len() as i32);
            let ink = if enabled { ink } else { DUST };
            c.sprite(f.cx() - w / 2, f.cy() - h / 2, icon, |ch| (ch == '#').then_some(ink));
        });
        self.explain(r, name, more, true);
        click && enabled
    }
    /// Describes the control at `r` while the pointer is on it: two lines in the help box and,
    /// for controls that do not carry their own name, a label beside them.
    pub fn explain(&mut self, r: Rect, name: &str, more: &str, label: bool) {
        if self.over(r) {
            self.hint = name.to_string();
            self.more = more.to_string();
            if label && !self.i.down {
                self.tip = Some((name.to_string(), r));
            }
        }
    }
    /// The label appears once the pointer rests.
    pub fn draw_tip(&mut self) {
        let tip = self.tip.take();
        match (&tip, &self.tip_was) {
            (Some(a), Some(b)) if a == b => self.rest += self.i.dt,
            _ => self.rest = 0.0,
        }
        self.tip_was = tip;
        let Some((s, r)) = self.tip_was.as_ref().filter(|_| self.rest > 0.3) else { return };
        let w = text_w(s) + 8;
        let x = (r.cx() - w / 2).clamp(2, W - w - 2);
        let under = r.y < H / 2;
        let y = if under { r.y + r.h + 5 } else { r.y - 16 };
        self.c.fill(rect(x - 1, y - 1, w + 2, 13), BLACK);
        self.c.fill(rect(x, y, w, 11), WHITE);
        for k in 0..3 {
            let y = if under { y - 1 - k } else { y + 11 + k };
            self.c.fill(rect(r.cx() - 2 + k, y, 5 - 2 * k, 1), WHITE);
        }
        self.c.text(x + 4, y + 2, s, BLACK);
    }

    fn begin(&mut self, p: usize) {
        self.actions.push(Action::Begin(p));
    }
    /// Sets a value as a complete host edit.
    pub fn commit(&mut self, p: usize, v: f32) {
        self.actions.extend([Action::Begin(p), Action::Set(p, v), Action::End(p)]);
        self.values[p] = v;
    }
    /// Drag, wheel, double click and right click behaviour shared by all value controls.
    fn value_input(&mut self, wid: u64, p: usize, r: Rect, sideways: bool) -> bool {
        let over = self.over(r);
        if over {
            self.hot = wid;
            self.hint = if rack_knob(p).is_some() { label(&self.values, p) } else { SPECS[p].name.clone() };
            self.can_mod = DESTS.contains(&p);
            if self.i.right {
                self.open_assign(p);
                return false;
            }
            if self.i.double || (self.i.pressed && self.i.command) {
                let v = match rack_knob(p) {
                    Some((s, k)) => effect(&self.values, s).knobs[k].start,
                    None => SPECS[p].default_norm(),
                };
                self.commit(p, v);
                self.active = 0;
                return true;
            }
            if self.i.pressed {
                self.active = wid;
                self.drag = self.values[p];
                self.begin(p);
                if sideways {
                    self.drag = ((self.i.x - r.x as f32) / r.w as f32).clamp(0.0, 1.0);
                }
            }
            if self.i.scroll != 0.0 && self.active != wid {
                let v = (self.values[p] + self.i.scroll * if self.i.shift { 0.0005 } else { 0.003 }).clamp(0.0, 1.0);
                self.commit(p, v);
            }
        }
        if self.active == wid {
            if self.i.down {
                let mut v = self.drag.clamp(0.0, 1.0);
                if SPECS[p].is_discrete() {
                    v = SPECS[p].norm(SPECS[p].plain(v));
                }
                if v != self.values[p] {
                    self.values[p] = v;
                    self.actions.push(Action::Set(p, v));
                }
            }
            if self.i.released || !self.i.down {
                self.actions.push(Action::End(p));
                self.active = 0;
            }
            return true;
        }
        over
    }
    /// Called once per frame before widgets with the pointer movement.
    pub fn feed_drag(&mut self, dx: f32, dy: f32) {
        if self.i.down {
            self.drag += (dx - dy) * if self.i.shift { 0.0008 } else { 0.006 };
            self.drag = self.drag.clamp(-0.05, 1.05);
        }
    }

    pub fn modulated(&self, p: usize) -> bool {
        let d = DESTS.iter().position(|x| *x == p);
        d.is_some_and(|d| {
            (0..N_SLOT).any(|i| {
                SPECS[slot(i, 1)].plain(self.values[slot(i, 1)]) as usize == d
                    && SPECS[slot(i, 0)].plain(self.values[slot(i, 0)]) as usize != 0
            })
        })
    }

    /// `r` is the radius; the label sits below. The arc fills with the four stripes and a white
    /// tick shows where modulation has moved the value.
    pub fn knob(&mut self, p: usize, cx: i32, cy: i32, r: i32, label: &str) {
        let wid = id("knob", p);
        let hit = rect(cx - r - 5, cy - r - 4, 2 * r + 10, 2 * r + 17);
        let lit = self.value_input(wid, p, hit, false);
        let v = self.values[p];
        let live = self.live[p];
        let bipolar = matches!(SPECS[p].kind, Kind::Lin(a, _) if a < 0.0);
        let pos = |a: f32| {
            // 0.625..1.375 turns clockwise from the top, as 0..1
            let a = if a < 0.5 { a + 1.0 } else { a };
            (a - 0.625) / 0.75
        };
        let zero = if bipolar { SPECS[p].norm(0.0) } else { 0.0 };
        let (lo, hi) = (v.min(zero), v.max(zero));
        self.c.ring(cx, cy, r as f32 + 3.0, 2.2, |a| {
            let t = pos(a);
            if !(-0.01..=1.01).contains(&t) {
                None
            } else if t >= lo - 0.012 && t <= hi + 0.012 {
                Some(band(t.clamp(0.0, 0.999)))
            } else {
                Some(DUST)
            }
        });
        let body = if lit { WHITE } else { BLACK };
        self.c.disc(cx, cy, r as f32 - 1.0, if lit { WHITE } else { HAZE });
        self.c.disc(cx, cy, r as f32 - 2.0, body);
        // Shading in the lower right, like the cover's round shapes.
        for y in 0..r - 2 {
            for x in 0..r - 2 {
                if x * x + y * y < (r - 3) * (r - 3) && x + y > r - 3 && dither(x, y, 0.4) {
                    self.c.dot(cx + x, cy + y, if lit { PEACH } else { DUST });
                }
            }
        }
        let dir = |t: f32| {
            let a = (0.625 + 0.75 * t) * std::f32::consts::TAU;
            (a.sin(), -a.cos())
        };
        let (dx, dy) = dir(v);
        let ink = if lit { BLACK } else { WHITE };
        let reach = r as f32 - 3.0;
        for k in 0..2 {
            let o = k as f32 * if dx.abs() > dy.abs() { 0.0 } else { 1.0 };
            let q = k as f32 * if dx.abs() > dy.abs() { 1.0 } else { 0.0 };
            self.c.line(cx as f32 + dx * reach * 0.35 + o, cy as f32 + dy * reach * 0.35 + q, cx as f32 + dx * reach + o, cy as f32 + dy * reach + q, ink);
        }
        if self.modulated(p) {
            let (mx, my) = dir(live);
            let m = r as f32 + 2.0;
            let (x, y) = ((cx as f32 + mx * m).round() as i32, (cy as f32 + my * m).round() as i32);
            self.c.fill(rect(x - 1, y - 1, 3, 3), BLACK);
            self.c.sparkle(x, y, 1, WHITE);
        }
        self.c.small_mid(cx, cy + r + 7, label, if lit { WHITE } else { HAZE });
        if lit {
            self.bubble = Some((show(&self.values, p, v), cx, cy - r - 6));
        }
    }

    /// A field with the current choice; click for a list, wheel to step.
    pub fn choice(&mut self, p: usize, r: Rect, label: &str) {
        let over = self.over(r);
        let (a, b) = SPECS[p].int_range();
        let n = b - a;
        if over {
            self.hint = SPECS[p].name.clone();
            if self.i.scroll != 0.0 {
                let k = (self.values[p] * n as f32).round() + if self.i.scroll > 0.0 { -1.0 } else { 1.0 };
                self.i.scroll = 0.0;
                self.commit(p, (k / n as f32).clamp(0.0, 1.0));
            }
            if self.i.pressed {
                let items: Vec<String> = (0..=n).map(|k| show_choice(&self.values, p, k as f32 / n as f32)).collect();
                self.open(Menu::Choice(p), items, r.x, r.y + r.h);
            }
        }
        self.field(r, over);
        let s = show_choice(&self.values, p, self.values[p]);
        let s = fit(&s, r.w - 11, true).to_string();
        self.c.small(r.x + 4, r.cy() - 2, &s, WHITE);
        self.arrow(r.x + r.w - 7, r.cy() - 1, if over { WHITE } else { HAZE });
        if !label.is_empty() {
            self.c.small_mid(r.cx(), r.y + r.h + 3, label, if over { WHITE } else { HAZE });
        }
    }
    fn arrow(&mut self, x: i32, y: i32, c: Color) {
        self.c.fill(rect(x - 1, y, 5, 1), c);
        self.c.fill(rect(x, y + 1, 3, 1), c);
        self.c.dot(x + 1, y + 2, c);
    }
    pub fn field(&mut self, r: Rect, over: bool) {
        self.c.nine(r, WELL, 1, |ch| match ch {
            '#' => Some(if over { WHITE } else { DUST }),
            _ => Some(BLACK),
        });
    }
    /// Horizontal slider, used for amounts and steps.
    pub fn slider(&mut self, p: usize, r: Rect) {
        let wid = id("slider", p);
        let lit = self.value_input(wid, p, r, true);
        self.field(r, lit);
        let v = self.values[p];
        let bi = matches!(SPECS[p].kind, Kind::Lin(a, _) if a < 0.0);
        let w = r.w - 4;
        let x = |t: f32| r.x + 2 + (t * w as f32) as i32;
        let (a, b) = if bi { (x(v.min(0.5)), x(v.max(0.5))) } else { (r.x + 2, x(v)) };
        for i in a..b.max(a + bi as i32) {
            let t = if bi { ((i - r.x - 2) as f32 / w as f32 - 0.5).abs() * 2.0 } else { (i - r.x - 2) as f32 / w as f32 };
            self.c.fill(rect(i, r.y + 2, 1, r.h - 4), band(t.min(0.999)));
        }
        if lit {
            self.hint = SPECS[p].name.clone();
            self.bubble = Some((SPECS[p].show(v), r.cx(), r.y - 1));
        }
    }
    /// Vertical bars drawn with the pointer, for step sequences.
    pub fn bars(&mut self, first: usize, n: usize, len: usize, step: usize, r: Rect) {
        let wid = id("bars", first);
        let over = self.over(r);
        let cw = r.w / n as i32;
        if over && self.i.pressed {
            self.active = wid;
        }
        if self.active == wid {
            if self.i.down {
                let k = (((self.i.x - r.x as f32) / cw as f32) as i32).clamp(0, n as i32 - 1) as usize;
                let v = (1.0 - (self.i.y - r.y as f32 - 2.0) / (r.h - 4) as f32).clamp(0.0, 1.0);
                let v = if v < 0.06 { 0.0 } else if v > 0.94 { 1.0 } else { v };
                if v != self.values[first + k] {
                    self.values[first + k] = v;
                    self.actions.push(Action::Quiet(vec![(first + k, v)]));
                }
                self.bubble = Some((format!("{:.0}%", v * 100.0), r.x + k as i32 * cw + cw / 2, r.y - 1));
            } else {
                self.active = 0;
            }
        }
        for k in 0..n {
            let q = rect(r.x + k as i32 * cw, r.y, cw - 1, r.h);
            let live = k < len;
            self.c.nine(q, WELL, 1, |ch| match ch {
                '#' => Some(if !live { [0x24, 0x22, 0x30] } else if k == step { WHITE } else { DUST }),
                _ => Some(BLACK),
            });
            let v = self.values[first + k];
            let h = (v * (q.h - 4) as f32).round() as i32;
            for y in 0..h {
                let t = y as f32 / (q.h - 4) as f32;
                let row = rect(q.x + 2, q.y + q.h - 3 - y, q.w - 4, 1);
                if k == step && live {
                    self.c.fill(row, WHITE);
                } else if live {
                    self.c.fill(row, band(1.0 - t.min(0.999)));
                } else {
                    self.c.shaded(row, DUST, 0.5);
                }
            }
        }
    }
    pub fn toggle(&mut self, p: usize, r: Rect, label: &str, color: Color) {
        let on = self.values[p] > 0.5;
        if self.over(r) {
            self.hint = SPECS[p].name.clone();
        }
        if self.text_button(label, r, if on { color } else { BLACK }, on) {
            self.commit(p, 1.0 - on as i32 as f32);
        }
    }

    pub fn open(&mut self, what: Menu, items: Vec<String>, x: i32, y: i32) {
        let widest = items.iter().map(|s| small_w(s)).max().unwrap_or(20).max(24) + 10;
        let n = items.len();
        let tall = if n > 124 { 35 } else if n > 40 { 31 } else { 16 };
        let cols = (n.div_ceil(tall) as i32).max(1);
        let rows = n.div_ceil(cols as usize) as i32;
        let cw = widest.min((W - 8) / cols);
        let (w, h) = (cw * cols + 4, rows * 10 + 4);
        let x = x.min(W - w - 2).max(2);
        let y = if y + h > H - 2 { (H - 2 - h).max(2) } else { y };
        let at = (0..n as i32).map(|k| rect(x + 2 + k / rows * cw, y + 2 + k % rows * 10, cw, 10)).collect();
        self.show_popup(Popup { what, items, r: rect(x, y, w, h), at, heads: vec![], fresh: true });
    }
    /// Only sizes that fit the screen are listed.
    pub fn open_view(&mut self, now: u32, most: u32, calm: bool, x: i32, y: i32) {
        let mut items: Vec<String> = SIZES.iter().filter(|(z, _)| *z <= most.max(15)).map(|(z, n)| format!("{n} WINDOW, {}%", z * 5)).collect();
        items.push(if calm { "TURN CALM MODE OFF" } else { "CALM MODE: LESS FLASHING" }.into());
        self.open(Menu::View(now, calm), items, x, y);
    }
    fn show_popup(&mut self, p: Popup) {
        self.popup = Some(p);
        self.active = 0;
        self.i.pressed = false;
        self.i.right = false;
    }
    /// The effect picker: one column for each family.
    pub fn open_effects(&mut self, slot: usize) {
        let wide = |g| FX.iter().filter(|f| f.group == g).map(|f| small_w(f.name)).max().unwrap_or(0) + 9;
        let total: i32 = GROUPS.iter().map(|(g, n)| wide(*g).max(small_w(n) + 9)).sum();
        let rows = GROUPS.iter().map(|(g, _)| FX.iter().filter(|f| f.group == *g).count()).max().unwrap_or(0) as i32;
        let r = rect((W - total - 4) / 2, 40, total + 4, rows * 11 + 32);
        let mut at = vec![rect(0, 0, 0, 0); FX.len()];
        let (mut x, mut heads) = (r.x + 2, vec![]);
        for (g, name) in GROUPS {
            let w = wide(g).max(small_w(name) + 9);
            heads.push((name, x + 4, r.y + 6));
            for (k, i) in (0..FX.len()).filter(|i| FX[*i].group == g).enumerate() {
                at[i] = rect(x, r.y + 15 + k as i32 * 11, w, 11);
            }
            x += w;
        }
        let items = FX.iter().map(|f| f.name.to_string()).collect();
        self.show_popup(Popup { what: Menu::Effect(slot), items, r, at, heads, fresh: true });
    }
    pub fn load_effect(&mut self, slot: usize, k: usize) {
        let mut e = vec![(rack(slot, 3), SPECS[rack(slot, 3)].norm(k as f32)), (rack(slot, 0), 1.0)];
        e.extend((0..3).map(|i| (rack(slot, 4 + i), FX[k].knobs[i].start)));
        self.quiet(e);
    }
    pub fn open_assign(&mut self, p: usize) {
        if DESTS.contains(&p) {
            let mut items: Vec<String> = SOURCES[1..].iter().map(|s| s.to_string()).collect();
            items.insert(0, "NO MODULATION".into());
            self.open(Menu::Assign(p), items, self.i.x as i32 + 4, self.i.y as i32 + 4);
        }
    }
    /// Drawn last. Handles the choice when an entry is clicked.
    pub fn run_popup(&mut self) {
        let Some(mut pop) = self.popup.take() else {
            return;
        };
        let r = pop.r;
        self.c.fill(r.moved(2, 2), BLACK);
        self.c.fill(r, BLACK);
        self.c.frame(r, WHITE);
        for (k, (s, x, y)) in pop.heads.iter().enumerate() {
            self.c.small(*x, *y, s, STRIPES[k % 4]);
        }
        let now = match pop.what {
            Menu::Choice(p) => {
                let (a, b) = SPECS[p].int_range();
                (self.values[p] * (b - a) as f32).round() as usize
            }
            Menu::Effect(s) => SPECS[rack(s, 3)].plain(self.values[rack(s, 3)]) as usize,
            Menu::View(z, _) => SIZES.iter().rposition(|(s, _)| *s <= z).unwrap_or(0),
            Menu::Midi(m) => m,
            _ => usize::MAX,
        };
        let mut chosen = None;
        let mut about = "";
        for (k, s) in pop.items.iter().enumerate() {
            let q = pop.at[k];
            let over = q.has(self.i.x, self.i.y);
            if over || k == now {
                self.c.fill(q, if over { WHITE } else { DUST });
            }
            self.c.small(q.x + 4, q.y + 3, fit(s, q.w - 6, true), if over { BLACK } else { WHITE });
            if let (true, Menu::Effect(_)) = (over || k == now && !r.has(self.i.x, self.i.y), &pop.what) {
                about = FX[k].about;
            }
            if over && self.i.pressed && !pop.fresh {
                chosen = Some(k);
            }
        }
        self.c.small(r.x + 6, r.y + r.h - 9, about, HAZE);
        let outside = self.i.pressed && !pop.fresh && !r.has(self.i.x, self.i.y);
        if let Some(k) = chosen {
            match pop.what {
                Menu::Choice(p) => {
                    let (a, b) = SPECS[p].int_range();
                    self.commit(p, k as f32 / (b - a) as f32);
                }
                Menu::Assign(p) => self.assign(p, k),
                Menu::Effect(s) => self.load_effect(s, k),
                Menu::View(_, calm) => self.actions.push(if k + 1 == pop.items.len() { Action::Calm(!calm) } else { Action::Zoom(SIZES[k].0) }),
                Menu::Midi(_) => self.actions.push(Action::Midi(k)),
                Menu::Row(p, m) => self.fill_row(p, m, k),
            }
            self.burst(self.i.x as i32, self.i.y as i32, 8, &STRIPES);
        } else if !(outside || self.i.escape) {
            pop.fresh = false;
            self.popup = Some(pop);
        }
    }
    /// Ready-made rows for the grid, in the order of [`ROWS`].
    fn fill_row(&mut self, pat: usize, m: usize, k: usize) {
        let len = SPECS[P::GdLen as usize].plain(self.values[P::GdLen as usize]) as u32;
        let old = grid_bits(&self.values, pat, m);
        let make = |f: &dyn Fn(u32) -> bool| (0..32).filter(|i| f(*i)).fold(0u32, |b, i| b | 1 << i);
        let euclid = |h: u32, n: u32| make(&|i| i % n * h % n < h);
        let seed = self.rng.next_u32();
        let bits = match k {
            0 => u32::MAX,
            1 => 0,
            2 => !old,
            3 => make(&|i| i % 2 == 0),
            4 => make(&|i| i % 4 == 0),
            5 => make(&|i| i % 4 == 2),
            6 => make(&|i| i % 8 >= 4),
            7 => euclid(3, 8),
            8 => euclid(5, 8),
            9 => euclid(7, 16),
            10 => make(&|i| hash(i / 2, seed) & 7 < 3),
            11 => make(&|i| old >> ((i + 1) % len) & 1 == 1),
            12 => make(&|i| old >> ((i + len - 1) % len) & 1 == 1),
            _ => old,
        };
        self.set_rows(if k == 13 { (0..N_PAT).map(|p| (p, m, bits)).collect() } else { vec![(pat, m, bits)] });
    }
    /// Writes grid rows, given as pattern, module and steps.
    pub fn set_rows(&mut self, rows: Vec<(usize, usize, u32)>) {
        let mut v = self.values;
        let mut e = vec![];
        for (p, m, bits) in rows {
            set_grid_bits(&mut v, p, m, bits);
            e.extend([0, 1].map(|h| (grid(p, m, h), v[grid(p, m, h)])));
        }
        if self.values[P::GdOn as usize] < 0.5 {
            e.push((P::GdOn as usize, 1.0));
        }
        self.quiet(e);
    }
    fn assign(&mut self, p: usize, src: usize) {
        let d = DESTS.iter().position(|x| *x == p).unwrap_or(0);
        let get = |v: &Values, i: usize, f: usize| SPECS[slot(i, f)].plain(v[slot(i, f)]) as usize;
        let put = |i: usize, f: usize, x: f32| (slot(i, f), SPECS[slot(i, f)].norm(x));
        let mut e = vec![];
        if src == 0 {
            for i in 0..N_SLOT {
                if get(&self.values, i, 1) == d {
                    e.extend([put(i, 0, 0.0), put(i, 1, 0.0), put(i, 2, 0.0), put(i, 3, 0.0)]);
                }
            }
        } else {
            let mine = (0..N_SLOT).find(|i| get(&self.values, *i, 1) == d && get(&self.values, *i, 0) == src);
            if mine.is_none() {
                if let Some(i) = (0..N_SLOT).find(|i| get(&self.values, *i, 0) == 0 || get(&self.values, *i, 1) == 0) {
                    e.extend([put(i, 0, src as f32), put(i, 1, d as f32), put(i, 2, 0.3), put(i, 3, 0.0)]);
                }
            }
        }
        self.quiet(e);
    }
    pub fn quiet(&mut self, e: Vec<(usize, f32)>) {
        for (i, v) in &e {
            self.values[*i] = *v;
        }
        if !e.is_empty() {
            self.actions.push(Action::Quiet(e));
        }
    }
    /// The value read-out, shaped like the cover's speech bubbles.
    pub fn draw_bubble(&mut self) {
        if let Some((s, x, y)) = self.bubble.take() {
            let w = text_w(&s) + 8;
            let x0 = (x - w / 2).clamp(2, W - w - 2);
            let y0 = (y - 15).max(2);
            self.c.fill(rect(x0 - 1, y0 - 1, w + 2, 13), BLACK);
            self.c.fill(rect(x0, y0, w, 11), WHITE);
            for k in 0..3 {
                self.c.fill(rect(x - 2 + k, y0 + 11 + k, 5 - 2 * k, 1), WHITE);
            }
            self.c.text(x0 + 4, y0 + 2, &s, BLACK);
        }
    }
}
