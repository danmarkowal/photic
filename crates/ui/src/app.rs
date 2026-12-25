//! The frame: top bar, module strip, control panel and page switching.
use crate::canvas::*;
use crate::ui::*;
use photic_core::dsp::Event;
use photic_core::engine::View;
use photic_core::modulation::Modulation;
use photic_core::params::*;
use photic_core::presets::{Preset, CATEGORIES, FACTORY};
use photic_core::random;
use std::collections::VecDeque;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Play,
    Fx,
    Grid,
    Mod,
    Presets,
}

/// What the plugin tells the interface each frame.
pub struct Feed<'a> {
    pub values: Values,
    pub view: View,
    pub events: Vec<Event>,
    /// Peak levels: input left, right, output left, right.
    pub levels: [f32; 4],
    pub title: (String, String),
    pub busy: bool,
    pub can_undo: bool,
    pub can_redo: bool,
    pub user: &'a [Preset],
    pub calm: bool,
    /// Index into [`MIDI`].
    pub midi: usize,
    /// Pitch classes played over MIDI in place of the chord, C = bit 0.
    pub played: u16,
    pub zoom: u32,
    /// The largest zoom the screen has room for.
    pub most_zoom: u32,
    /// The window has no title bar of its own, so the top bar moves and closes it.
    pub bare: bool,
    /// A message for the person, shown until replaced.
    pub note: String,
}

#[derive(Clone, Copy)]
pub(crate) struct Star {
    pub x: f32,
    pub y: f32,
    pub dx: f32,
    pub dy: f32,
    pub speed: f32,
    /// How fast it curls round, in radians a second.
    pub spin: f32,
    pub age: f32,
    /// Where it has just been, newest first.
    pub trail: [(f32, f32); 4],
    pub life: f32,
    pub size: i32,
    pub c: Color,
}

pub struct App {
    pub ui: Ui,
    pub page: Page,
    /// Position in [`CHAIN`], or [`MASTER`].
    pub module: usize,
    pub(crate) sub: usize,
    /// Index into [`CATEGORIES`]; one past the end is the person's own presets.
    pub(crate) cat: usize,
    /// The last listed preset that was loaded, where the arrows go on from.
    last_preset: String,
    /// The place in the list was handed over from an earlier window.
    placed: bool,
    pub(crate) scroll: f32,
    pub(crate) stars: Vec<Star>,
    pub(crate) hits: Vec<(f32, f32, Color)>,
    pub(crate) history: VecDeque<(f32, Event)>,
    pub(crate) levels: [f32; 4],
    title: (String, String),
    /// Seconds since a new sound arrived.
    pub(crate) fresh: f32,
    pub(crate) kick: f32,
    /// The name being typed for a new preset. The suggestion is replaced by the first key.
    saving: Option<(String, bool)>,
    /// The preset that is about to be deleted.
    pub(crate) deleting: Option<String>,
    /// The latest message, its age, and what was being pointed at when it came.
    note: (String, f32, String),
    strip: Option<(usize, f32)>,
    /// The grid pattern being edited, and what the pointer is painting.
    pub(crate) pat: usize,
    pub(crate) paint: Option<bool>,
    /// The last seconds of each rack envelope.
    pub(crate) traces: [VecDeque<f32>; N_FX],
    last: (f32, f32),
    first: bool,
    pub(crate) secret: crate::secret::Secret,
    pub(crate) die: crate::die::Die,
    /// Where the top bar has controls. The rest of it moves the window.
    taken: Vec<Rect>,
}

pub(crate) const PANEL_X: i32 = 390;
/// The left-hand area pages draw in.
pub(crate) const AREA: Rect = rect(8, 34, 374, 290);

/// Page number of the master section, after every module.
pub const MASTER: usize = CHAIN.len();
/// What fits on the strip along the bottom.
pub(crate) const SHORT: [&str; MASTER + 1] = [
    "SHATR", "BUFFR", "GRAIN", "SPECT", "RESON", "RING", "CRUSH", "FILTR", "MOTN", "DELAY", "SPACE", "COLOR", "FX 1", "FX 2", "FX 3", "FX 4", "MAIN",
];

pub fn module_color(i: usize) -> Color {
    [PINK, YELLOW, CYAN, WHITE, PEACH, PINK, YELLOW, CYAN, PEACH, PINK, CYAN, YELLOW, PINK, PEACH, YELLOW, CYAN, WHITE][i.min(MASTER)]
}
pub(crate) fn module_name(i: usize) -> &'static str {
    CHAIN_NAMES.get(i).copied().unwrap_or("MASTER")
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

impl App {
    pub fn new() -> Self {
        App {
            ui: Ui::new(),
            page: Page::Play,
            module: 2,
            sub: 0,
            cat: 0,
            last_preset: String::new(),
            placed: false,
            scroll: 0.0,
            stars: vec![],
            hits: vec![],
            history: VecDeque::new(),
            levels: [0.0; 4],
            title: Default::default(),
            fresh: 9.0,
            kick: 0.0,
            saving: None,
            deleting: None,
            note: Default::default(),
            strip: None,
            pat: 0,
            paint: None,
            traces: Default::default(),
            last: (0.0, 0.0),
            first: true,
            secret: Default::default(),
            die: Default::default(),
            taken: vec![],
        }
    }

    /// The place in the preset list: category and preset. It has to outlive the window.
    pub fn place(&self) -> (String, String) {
        (CATEGORIES.get(self.cat).copied().unwrap_or("MINE").into(), self.last_preset.clone())
    }
    /// Goes back to a place in the preset list from [`Self::place`].
    pub fn set_place(&mut self, (cat, name): (String, String)) {
        self.cat = CATEGORIES.iter().position(|c| *c == cat).unwrap_or(CATEGORIES.len());
        self.last_preset = name;
        self.placed = true;
    }

    /// Whether key presses are wanted.
    pub fn typing(&self) -> bool {
        self.saving.is_some() || self.deleting.is_some()
    }

    /// Whether a press here should move the window.
    pub fn grab(&self, x: f32, y: f32) -> bool {
        let outside = !rect(0, 0, W, H).has(x, y);
        self.ui.popup.is_none() && !self.typing() && (outside || y < 31.0 && !self.taken.iter().any(|r| r.has(x, y)))
    }

    /// Draws one frame and returns what the person did. The picture is in `self.ui.c.px`.
    pub fn frame(&mut self, input: Input, feed: &Feed) -> Vec<Action> {
        let dt = input.dt.clamp(0.0, 0.1);
        let u = &mut self.ui;
        u.i = input;
        u.i.dt = dt;
        u.time += dt;
        u.calm = feed.calm;
        u.values = feed.values;
        u.live = live(&feed.values, &feed.view);
        u.hot = 0;
        u.hint.clear();
        u.more.clear();
        u.can_mod = false;
        u.bubble = None;
        u.modal = u.popup.is_some() || self.saving.is_some() || self.deleting.is_some();
        let (dx, dy) = (u.i.x - self.last.0, u.i.y - self.last.1);
        self.last = (u.i.x, u.i.y);
        u.feed_drag(dx, dy);
        self.fresh += dt;
        for (a, b) in self.levels.iter_mut().zip(feed.levels) {
            *a = if b > *a { b } else { *a + (b - *a) * (1.0 - (-dt * 7.0).exp()) };
        }
        self.kick = (self.kick * (-dt * 9.0).exp()).max(feed.view.src[19].clamp(0.0, 1.0));
        if self.title != feed.title {
            self.title = feed.title.clone();
            // A sound that is in no list, like a randomised one, keeps the place.
            let (name, cat) = &self.title;
            let k = match FACTORY.iter().find(|p| p.name.eq_ignore_ascii_case(name)) {
                Some(p) if p.category == *cat => CATEGORIES.iter().position(|c| c == cat),
                _ => feed.user.iter().any(|p| p.name.eq_ignore_ascii_case(name)).then_some(CATEGORIES.len()),
            };
            if let (Some(k), false) = (k, self.first && self.placed) {
                self.cat = k;
                self.last_preset = name.clone();
            }
            if !self.first {
                self.fresh = 0.0;
                self.supernova();
            }
        }
        self.first = false;
        for (t, e) in self.traces.iter_mut().zip(feed.view.env) {
            t.push_back(e[0]);
            if t.len() > 360 {
                t.pop_front();
            }
        }
        let now = u_time(&self.ui);
        for e in &feed.events {
            self.history.push_back((now, *e));
        }
        while self.history.front().is_some_and(|(t, _)| now - t > 4.0) || self.history.len() > 900 {
            self.history.pop_front();
        }

        self.ui.c.unclip();
        self.ui.c.clear(BLACK);
        self.spawn(feed);
        match self.page {
            Page::Play => self.play(feed),
            Page::Fx => self.fx(feed),
            Page::Grid => self.grid(feed),
            Page::Mod => self.modulation(feed),
            Page::Presets => self.browser(feed),
        }
        self.panel(feed);
        self.strip(feed);
        self.top(feed);
        // After everything that can be pointed at.
        self.help(feed);
        self.tumble(feed.busy);
        self.cards();
        self.ui.draw_bits();
        self.ui.run_popup();
        self.ui.draw_bubble();
        self.ui.draw_tip();
        if self.ui.i.released {
            self.ui.active = 0;
        }
        std::mem::take(&mut self.ui.actions)
    }

    fn top(&mut self, feed: &Feed) {
        let t = self.ui.time;
        self.taken.clear();
        // Room for the handle and the close button, if they are up to us.
        let d = if feed.bare { 0 } else { 43 };
        if self.ui.over(rect(6, 5, 78, 21)) {
            self.ui.hint = if feed.bare { "DRAG HERE TO MOVE THE WINDOW".into() } else { "PHOTIC, MADE BY DANMARKOWAL".into() };
        }
        let mut x = 8;
        for (k, l) in WORDMARK.iter().enumerate() {
            // The four stripes sit in the lower half, as on the cover's lettering.
            let slip = if self.ui.calm { 0 } else { (self.kick * 3.0 * (k as f32 * 2.1 + t).sin()) as i32 };
            for (j, row) in l.iter().enumerate() {
                let c = if j < 6 { WHITE } else { STRIPES[((j - 6) / 2).min(3)] };
                self.ui.c.sprite(x, 8 + j as i32 + slip.min(0), &[row], |ch| (ch == '#').then_some(c));
            }
            x += l[0].len() as i32 + 2;
        }
        for (k, (p, name, w)) in [(Page::Play, "PLAY", 34), (Page::Fx, "FX", 26), (Page::Grid, "GRID", 34), (Page::Mod, "MOD", 30), (Page::Presets, "PRESETS", 50)].into_iter().enumerate() {
            let x = 88 + [0, 36, 64, 100, 132][k];
            let on = self.page == p;
            self.taken.push(rect(x, 5, w, 21));
            let about = ["THE PORTAL AND ITS XY PAD", "OPEN AND EDIT EVERY MODULE", "CHOOSE WHAT PLAYS ON EACH STEP", "WHAT MOVES BY ITSELF, AND HOW", "BROWSE ALL, DELETE YOUR OWN"][k];
            self.ui.explain(rect(x, 5, w, 21), name, about, false);
            if self.ui.text_button(name, rect(x, 5, w, 21), if on { WHITE } else { BLACK }, on) {
                self.page = p;
            }
        }

        // Preset name, with stepping through the current character.
        let r = rect(290, 7, 111 + d, 15);
        self.taken.extend([r, rect(272, 5, 16, 21), rect(403 + d, 5, 16, 21)]);
        let of = format!("OF {}", CATEGORIES.get(self.cat).copied().unwrap_or("MINE"));
        self.ui.explain(rect(272, 5, 16, 21), "PREVIOUS PRESET", &of, false);
        self.ui.explain(rect(403 + d, 5, 16, 21), "NEXT PRESET", &of, false);
        self.ui.explain(r, "THE SOUND YOU ARE HEARING", "CLICK TO BROWSE PRESETS", false);
        if self.ui.text_button("<", rect(272, 5, 16, 21), BLACK, false) {
            self.step_preset(-1, feed);
        }
        if self.ui.text_button(">", rect(403 + d, 5, 16, 21), BLACK, false) {
            self.step_preset(1, feed);
        }
        let over = self.ui.over(r);
        self.ui.field(r, over);
        {
            // A new name decodes itself letter by letter.
            let shown = (self.fresh * 34.0) as usize;
            let s: String = self
                .title
                .0
                .chars()
                .enumerate()
                .map(|(i, c)| if i < shown || self.ui.calm { c } else { b"#%/!?X0+"[self.ui.rng.below(8)] as char })
                .collect();
            if text_w(&s) <= r.w - 9 {
                self.ui.c.text(r.x + 5, r.y + 4, &s, WHITE);
            } else {
                self.ui.c.small(r.x + 5, r.y + 5, fit(&s, r.w - 9, true), WHITE);
            }
            if over && self.ui.i.pressed {
                self.page = Page::Presets;
            }
        }
        let icon = |k: i32| rect(469 + d + 19 * k, 5, 18, 21);
        let (new, save) = (rect(422 + d, 5, 20, 21), rect(443 + d, 5, 25, 21));
        self.taken.extend((0..3).map(icon).chain([new, save]));
        self.ui.explain(new, "START A NEW SOUND", "FROM NOTHING. UNDO BRINGS THIS BACK", true);
        if self.ui.text_button("NEW", new, BLACK, false) {
            self.ui.actions.push(Action::Load { values: Box::new(defaults()), name: "INIT".into(), category: "MINE".into() });
            self.page = Page::Fx;
        }
        self.ui.explain(save, "SAVE AS YOUR OWN PRESET", "ASKS FOR A NAME FIRST", true);
        if self.ui.text_button("SAVE", save, BLACK, false) {
            let known = feed.user.iter().any(|p| p.name == self.title.0) || FACTORY.iter().any(|p| p.name.eq_ignore_ascii_case(&self.title.0));
            let name = if known || self.title.0 == "INIT" { random::name(&mut self.ui.rng) } else { self.title.0.clone() };
            self.saving = Some((name, true));
        }
        let keys = if cfg!(target_os = "macos") { ["TAKES BACK THE LAST CHANGE (CMD Z)", "DOES IT AGAIN (SHIFT CMD Z)"] } else { ["TAKES BACK THE LAST CHANGE (CTRL Z)", "DOES IT AGAIN (SHIFT CTRL Z)"] };
        let (undo, redo) = (["NOTHING TO TAKE BACK YET", keys[0]], ["NOTHING TO DO AGAIN", keys[1]]);
        if self.ui.icon_button("UNDO", undo[feed.can_undo as usize], icons::UNDO, icon(0), BLACK, feed.can_undo) {
            self.ui.actions.push(Action::Undo);
        }
        if self.ui.icon_button("REDO", redo[feed.can_redo as usize], icons::REDO, icon(1), BLACK, feed.can_redo) {
            self.ui.actions.push(Action::Redo);
        }
        let look = if feed.calm { "CALM MODE IS ON" } else { "WINDOW SIZE AND CALM MODE" };
        if self.ui.icon_button("VIEW", look, icons::EYE, icon(2), if feed.calm { CYAN } else { BLACK }, true) {
            self.ui.open_view(feed.zoom, feed.most_zoom, feed.calm, icon(2).x, 28);
        }
        if feed.bare {
            // Not among the taken places, so a press here goes to the window and not to this button.
            self.ui.icon_button("MOVE THE WINDOW", "HOLD AND DRAG. THE LOGO WORKS TOO", icons::MOVE, rect(526, 5, 20, 21), BLACK, true);
            let r = rect(549, 5, 19, 21);
            self.taken.push(r);
            let c = if self.ui.over(r) { PINK } else { BLACK };
            if self.ui.icon_button("CLOSE THE WINDOW", "THE SOUND KEEPS PLAYING", icons::CLOSE, r, c, true) {
                self.ui.actions.push(Action::Close);
            }
        }
    }
    /// Questions that have to be answered first: a name for a preset, or whether to delete one.
    fn cards(&mut self) {
        if !self.typing() {
            return;
        }
        let box_ = rect(W / 2 - 116, 112, 232, 88);
        let u = &mut self.ui;
        let t = u.time;
        u.c.shaded(rect(0, 0, W, H), BLACK, 0.55);
        u.c.fill(rect(box_.x - 3, box_.y - 3, box_.w + 6, box_.h + 6), BLACK);
        u.c.nine(box_, PANEL, 4, |ch| (ch == '#').then_some(WHITE));
        // Only the card listens now.
        u.modal = false;
        let (yes, no) = (rect(box_.x + 12, box_.y + 58, 101, 21), rect(box_.x + 119, box_.y + 58, 101, 21));
        if let Some((name, fresh)) = &mut self.saving {
            for ch in u.i.text.chars().filter(|c| c.is_ascii() && !c.is_control() && !"[]|=".contains(*c)) {
                if std::mem::take(fresh) {
                    name.clear();
                }
                if name.len() < 18 {
                    name.push(ch.to_ascii_uppercase());
                }
            }
            if u.i.back {
                if std::mem::take(fresh) {
                    name.clear();
                }
                name.pop();
            }
            u.c.text(box_.x + 12, box_.y + 10, "SAVE AS A NEW PRESET", WHITE);
            u.c.small(box_.x + 12, box_.y + 22, "IT GOES INTO MINE. THE ORIGINAL STAYS AS IT IS", HAZE);
            let f = rect(box_.x + 12, box_.y + 34, 208, 16);
            u.field(f, true);
            if *fresh {
                u.c.fill(rect(f.x + 4, f.y + 3, text_w(name) + 3, 10), YELLOW);
            }
            let e = u.c.text(f.x + 6, f.y + 5, name, if *fresh { BLACK } else { YELLOW });
            if (t * 2.0).fract() < 0.6 {
                u.c.fill(rect(e + 1, f.y + 3, 1, 10), WHITE);
            }
            let ready = !name.trim().is_empty();
            let save = u.text_button("SAVE PRESET", yes, if ready { CYAN } else { BLACK }, false) || u.i.enter;
            let stop = u.text_button("CANCEL", no, BLACK, false) || u.i.escape;
            if stop {
                self.saving = None;
            } else if save && ready {
                let n = name.trim().to_string();
                u.actions.push(Action::Save(n));
                u.burst(W / 2, box_.cy(), 26, &STRIPES);
                self.cat = CATEGORIES.len();
                self.saving = None;
            }
        } else if let Some(name) = self.deleting.clone() {
            u.c.text(box_.x + 12, box_.y + 10, "DELETE THIS PRESET?", WHITE);
            u.c.text(box_.x + 12, box_.y + 26, &name, PINK);
            let where_to = if cfg!(target_os = "macos") { "YOU CAN STILL GET IT BACK FROM THE TRASH" } else { "THIS CANNOT BE UNDONE" };
            u.c.small(box_.x + 12, box_.y + 41, where_to, HAZE);
            let kill = u.text_button("DELETE", yes, PINK, false) || u.i.enter;
            let stop = u.text_button("KEEP IT", no, BLACK, false) || u.i.escape;
            if stop {
                self.deleting = None;
            } else if kill {
                u.actions.push(Action::Delete(name));
                self.deleting = None;
            }
        }
    }

    pub(crate) fn listed<'a>(&self, feed: &Feed<'a>) -> Vec<&'a Preset>
    where
        'static: 'a,
    {
        if self.cat == CATEGORIES.len() {
            return feed.user.iter().collect();
        }
        FACTORY.iter().filter(|p| p.category == CATEGORIES[self.cat]).collect()
    }
    pub(crate) fn load(&mut self, p: &Preset) {
        self.ui.actions.push(Action::Load { values: p.values.clone(), name: p.name.to_uppercase(), category: p.category.clone() });
    }
    fn step_preset(&mut self, d: i32, feed: &Feed) {
        let l = self.listed(feed);
        if l.is_empty() {
            return;
        }
        let at = l.iter().position(|p| p.name.eq_ignore_ascii_case(&self.last_preset));
        let k = match at {
            // Back from a sound that is in no list is the preset before it.
            Some(i) if d < 0 && !self.current(l[i]) => i,
            Some(i) => (i as i32 + d).rem_euclid(l.len() as i32) as usize,
            None if d < 0 => l.len() - 1,
            None => 0,
        };
        self.load(l[k]);
    }
    pub(crate) fn current(&self, p: &Preset) -> bool {
        p.name.eq_ignore_ascii_case(&self.title.0)
    }

    /// The character buttons. On the play page a press loads a preset at once.
    pub(crate) fn characters(&mut self, feed: &Feed, load: bool) {
        for k in 0..=CATEGORIES.len() {
            let name = CATEGORIES.get(k).copied().unwrap_or("MINE");
            let on = self.cat == k;
            let r = rect(AREA.x, AREA.y + 1 + k as i32 * 22, 68, 21);
            let mine = k == CATEGORIES.len();
            let (say, more) = match (load, mine) {
                (true, false) => (format!("PLAY A {name} PRESET"), "A DIFFERENT ONE EACH TIME"),
                (true, true) => ("PLAY ONE OF YOUR PRESETS".into(), "SEE THEM ALL UNDER PRESETS"),
                (false, false) => (format!("LIST THE {name} PRESETS"), ""),
                (false, true) => ("LIST YOUR OWN PRESETS".into(), "DELETE THEM HERE TOO"),
            };
            self.ui.explain(r, &say, more, false);
            if self.ui.text_button(name, r, if on { STRIPES[k % 4] } else { BLACK }, on) {
                self.cat = k;
                self.scroll = 0.0;
                if load {
                    let l: Vec<_> = self.listed(feed).into_iter().filter(|p| !self.current(p)).collect();
                    if !l.is_empty() {
                        let k = self.ui.rng.below(l.len());
                        self.load(l[k]);
                    }
                }
            }
        }
    }

    fn panel(&mut self, feed: &Feed) {
        let x = PANEL_X;
        let u = &mut self.ui;
        let t = u.time;
        let r = rect(x, 34, 180, 38);
        if u.over(r) {
            u.hint = "A NEW SOUND, TESTED ON YOUR AUDIO".into();
        }
        let busy = feed.busy;
        let calm = u.calm;
        let (away, rolling, face) = (!self.die.home(), self.die.rolling(), self.die.face);
        let click = u.button(id("randomise", 0), r, PINK, busy, |c, f, ink| {
            let tx = f.x + 48;
            let word = if busy || away && rolling { "ROLLING" } else { "RANDOMISE" };
            // The other searches only make it hop.
            let hop = if busy && !calm { ((t * 14.0).sin().abs() * 6.0) as i32 } else { 0 };
            if away {
                crate::die::slot(c, f.x + 17, f.y + 11);
            } else {
                // Calm mode turns the die over in its slot instead of throwing it.
                let n = if busy && calm { 1 + (t * 4.0) as usize % 6 } else { face };
                crate::die::flat(c, f.x + 17, f.y + 11 - hop, n);
            }
            c.big(tx, f.y + 11, word, ink);
        });
        if click && !busy {
            u.actions.push(Action::Randomise);
            u.burst(r.cx(), r.cy(), 46, &STRIPES);
            // Never the same face twice in a row, so it is clear that something happened.
            let n = 1 + (face + u.rng.below(5)) % 6;
            if calm {
                self.die.face = n;
            } else {
                self.die.throw(n);
            }
        }
        let r = rect(x, 75, 89, 22);
        if u.over(r) {
            u.hint = "A VARIATION ON THIS SOUND".into();
        }
        if u.text_button("MUTATE", r, CYAN, false) && !busy {
            u.actions.push(Action::Mutate);
        }
        let r = rect(x + 91, 75, 89, 22);
        if u.over(r) {
            u.hint = "SAME SOUND, NEW RANDOM PATTERN".into();
        }
        if u.text_button("REROLL", r, YELLOW, false) {
            u.actions.push(Action::Reroll);
        }

        for (i, (p, name)) in [(P::M1, "DIRT"), (P::M2, "SPACE"), (P::M3, "DRIFT"), (P::M4, "BREAK")].into_iter().enumerate() {
            u.knob(p as usize, x + 22 + 45 * i as i32, 119, 12, name);
        }
        u.knob(P::Tonality as usize, x + 26, 172, 16, "TONALITY");
        u.knob(P::Chaos as usize, x + 80, 172, 16, "CHAOS");
        u.choice(P::Key as usize, rect(x + 110, 153, 27, 13), "");
        let r = rect(x + 138, 151, 23, 18);
        if u.over(r) {
            u.hint = "GUESS THE KEY FROM YOUR AUDIO".into();
        }
        if u.text_button("FIND", r, BLACK, false) {
            u.actions.push(Action::FindKey);
        }
        let r = rect(x + 162, 151, 18, 18);
        let lit = match feed.midi {
            0 => BLACK,
            1 => CYAN,
            // Bright while notes are in charge.
            _ => if feed.played != 0 { PINK } else { YELLOW },
        };
        if u.icon_button(MIDI[feed.midi.min(3)], "CLICK TO CHOOSE WHAT MIDI DOES", icons::MIDI, r, lit, true) {
            u.open(Menu::Midi(feed.midi), MIDI.iter().map(|s| s.to_string()).collect(), r.x, r.y + r.h + 2);
        }
        u.choice(P::Scale as usize, rect(x + 110, 171, 70, 13), "");
        u.choice(P::Loop as usize, rect(x + 110, 188, 70, 13), "RANDOM LOOP");
        u.knob(P::Mix as usize, x + 26, 230, 16, "MIX");
        u.knob(P::Out as usize, x + 80, 230, 16, "OUTPUT");
        u.knob(P::LowKeep as usize, x + 126, 230, 11, "KEEP LOWS");
        u.knob(P::Duck as usize, x + 164, 230, 11, "DUCK");

        // Meters, -48..0 dB.
        for (i, name) in ["IN", "OUT"].into_iter().enumerate() {
            let y = 268 + i as i32 * 12;
            u.c.small(x, y + 1, name, HAZE);
            for ch in 0..2 {
                let l = self.levels[i * 2 + ch];
                let k = ((20.0 * l.max(1e-5).log10() + 48.0) / 48.0).clamp(0.0, 1.0);
                for b in 0..37 {
                    let f = b as f32 / 37.0;
                    let c = if f < k { if f > 0.93 { PINK } else if f > 0.78 { YELLOW } else { WHITE } } else { [0x24, 0x22, 0x30] };
                    u.c.fill(rect(x + 20 + b * 3, y + ch as i32 * 4, 2, 3), c);
                }
            }
        }

        let r = rect(x + 136, 266, 44, 22);
        if u.over(r) {
            u.hint = "SILENCE EVERY ECHO AND TAIL".into();
        }
        if u.text_button("PANIC", r, BLACK, false) {
            u.actions.push(Action::Panic);
        }
    }

    /// Two lines about whatever is being pointed at. News comes first, until the pointer moves on.
    fn help(&mut self, feed: &Feed) {
        let u = &mut self.ui;
        let r = rect(PANEL_X, 296, 180, 24);
        self.note.1 += u.i.dt;
        if self.note.0 != feed.note {
            self.note = (feed.note.clone(), 0.0, u.hint.clone());
        }
        let news = self.note.1 < 6.0 && !feed.note.is_empty() || feed.busy;
        let (a, b) = if news && (u.hint.is_empty() || u.hint == self.note.2) {
            // A message can bring its own second line.
            let (a, b) = feed.note.split_once('\n').unwrap_or((&feed.note, ""));
            (a.to_string(), b.to_string())
        } else if !u.hint.is_empty() {
            (u.hint.clone(), if u.can_mod { "RIGHT CLICK TO MODULATE".into() } else { u.more.clone() })
        } else if feed.played != 0 {
            let notes: Vec<&str> = (0..12).filter(|k| feed.played >> k & 1 == 1).map(|k| KEYS[k]).collect();
            (format!("MIDI PLAYS {}", notes.join(" ")), "IN PLACE OF THE KEY'S CHORD".into())
        } else {
            ("POINT AT ANYTHING FOR HELP".into(), String::new())
        };
        u.c.nine(r, PANEL, 4, |ch| (ch == '#').then_some(DUST));
        let (a, b) = (fit(&a, r.w - 12, true), fit(&b, r.w - 12, true));
        if b.is_empty() {
            u.c.small(r.x + 7, r.y + 10, a, WHITE);
        } else {
            u.c.small(r.x + 7, r.y + 6, a, WHITE);
            u.c.small(r.x + 7, r.y + 14, b, HAZE);
        }
    }

    /// The signal chain along the bottom. The lamp switches a module, the name opens it, and
    /// dragging changes the order.
    fn strip(&mut self, _feed: &Feed) {
        const CW: i32 = 33;
        let (x0, y0) = (8, 329);
        let order: Vec<usize> = (0..CHAIN.len()).map(|i| SPECS[chain(i)].plain(self.ui.values[chain(i)]) as usize).collect();
        let cell = |i: usize| rect(x0 + i as i32 * CW, y0, CW - 1, 28);
        let mut lifted = None;
        if let Some((from, at)) = self.strip {
            let moved = (self.ui.i.x - at).abs() > 7.0;
            let to = (((self.ui.i.x - x0 as f32) / CW as f32) as usize).min(CHAIN.len() - 1);
            if self.ui.i.released || !self.ui.i.down {
                if moved && to != from {
                    let mut o = order.clone();
                    let m = o.remove(from);
                    o.insert(to, m);
                    let e = o.iter().enumerate().map(|(i, m)| (chain(i), SPECS[chain(i)].norm(*m as f32))).collect();
                    self.ui.quiet(e);
                    let c = cell(to);
                    self.ui.burst(c.cx(), c.cy(), 14, &[module_color(m), WHITE]);
                }
                self.strip = None;
            } else if moved {
                lifted = Some((from, to));
            }
        }
        for i in 0..=CHAIN.len() {
            let m = order.get(i).copied().unwrap_or(MASTER);
            let r = cell(i);
            let on_p = (m < MASTER).then(|| on_param(CHAIN[m]));
            let on = on_p.is_none_or(|p| self.ui.values[p] > 0.5);
            let lamp = rect(r.x, r.y, r.w, 12);
            if lifted.is_some_and(|(f, _)| f == i) {
                self.ui.c.frame(rect(r.x, r.y + 4, r.w, r.h - 4), DUST);
                continue;
            }
            let over = self.ui.over(r);
            if over {
                let name = if m >= FIRST_FX && m < MASTER { effect(&self.ui.values, m - FIRST_FX).name } else { module_name(m) };
                self.ui.hint = if on_p.is_some() && self.ui.over(lamp) {
                    format!("{} {}", if on { "SWITCH OFF" } else { "SWITCH ON" }, name)
                } else {
                    format!("OPEN {}{}", name, if m < MASTER { ", DRAG TO REORDER" } else { "" })
                };
                if self.ui.i.pressed && m < MASTER && !self.ui.over(lamp) {
                    self.strip = Some((i, self.ui.i.x));
                }
            }
            let sel = self.page == Page::Fx && self.module == m;
            let col = module_color(m);
            let was = self.ui.i.x;
            // Activity: how recently this module did something audible.
            let act = self.history.iter().rev().take(60).find(|(_, e)| e.kind as usize == m).map_or(0.0, |(t, _)| (1.0 - (self.ui.time - t) * 5.0).max(0.0));
            let click = self.ui.button(id("strip", m), r, if on && (m < MASTER || sel) { col } else { BLACK }, sel, |c, f, ink| {
                c.small_mid(f.cx(), f.y + 14, SHORT[m], if on { ink } else { HAZE });
                if m < MASTER {
                    // A lamp as wide as the button: the whole top half is the switch.
                    let l = rect(f.x + 4, f.y + 4, f.w - 8, 6);
                    c.frame(l, if on { ink } else { DUST });
                    if on {
                        c.fill(l.inset(if act > 0.5 { 1 } else { 2 }), ink);
                    }
                } else {
                    c.sparkle(f.cx(), f.y + 7, 2, ink);
                }
            });
            if click && lifted.is_none() && self.strip.is_none_or(|(_, a)| (was - a).abs() < 7.0) {
                match on_p {
                    Some(p) if lamp.has(self.ui.i.x, self.ui.i.y) => self.ui.commit(p, 1.0 - on as i32 as f32),
                    _ => {
                        self.module = m;
                        self.page = Page::Fx;
                    }
                }
            }
        }
        if let Some((from, to)) = lifted {
            let c = cell(to);
            self.ui.c.fill(rect(if to > from { c.x + c.w } else { c.x - 1 }, y0 - 2, 1, 32), WHITE);
            let m = order[from];
            let r = rect(self.ui.i.x as i32 - 16, y0 - 6, 32, 28);
            self.ui.modal = true;
            self.ui.button(id("lifted", m), r, module_color(m), false, |c, f, ink| {
                c.small_mid(f.cx(), f.y + 14, SHORT[m], ink);
            });
        }
    }
}

fn u_time(u: &Ui) -> f32 {
    u.time
}

/// Applies the matrix the way the engine does, for the moving marks on the knobs.
fn live(v: &Values, view: &View) -> Values {
    let mut out = *v;
    let get = |i: usize, f: usize| SPECS[slot(i, f)].plain(v[slot(i, f)]);
    for i in 0..N_SLOT {
        let (s, d, via) = (get(i, 0) as usize, get(i, 1) as usize, get(i, 3) as usize);
        if s == 0 || d == 0 {
            continue;
        }
        let by = match via {
            0 => 1.0,
            x if Modulation::bipolar(x) => view.src[x] * 0.5 + 0.5,
            x => view.src[x],
        };
        out[DESTS[d]] += view.src[s] * get(i, 2) * by;
    }
    out.map(|x| x.clamp(0.0, 1.0))
}
