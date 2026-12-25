//! The module, modulation and preset pages.
use crate::app::*;
use crate::canvas::*;
use crate::ui::*;
use photic_core::fx::Unit;
use photic_core::modulation::{preview, Modulation};
use photic_core::params::*;
use photic_core::presets::CATEGORIES;
use photic_core::random;
use std::f32::consts::TAU;

const ABOUT: [&str; MASTER + 1] = [
    "CUTS THE BEAT INTO STEPS AND REPEATS, REVERSES OR SHIFTS THEM",
    "A SHORT LOOP THAT KEEPS GRABBING, FROM STUTTER TO BUZZ",
    "A CLOUD OF TINY COPIES, IN KEY OR NOT",
    "FREEZES, SMEARS AND SCRAMBLES THE SPECTRUM",
    "TUNED STRINGS THAT RING WITH YOUR SOUND",
    "RING AND FREQUENCY MODULATION, FROM BELLS TO ROBOTS",
    "DISTORTION, FOLDING, BITS AND SAMPLE RATE",
    "FILTERS AND VOWELS, SPLIT ACROSS LEFT AND RIGHT",
    "CHORUS, FLANGER, PHASER AND WOBBLY TAPE",
    "ECHOES THAT STUTTER, WARP AND CHANGE PITCH",
    "A DRIFTING REVERB WITH SHIMMER AND FREEZE",
    "MOVES EVERY PARTIAL ONTO A CHORD: INSTANT COLOUR BASS",
    "",
    "",
    "",
    "",
    "WIDTH, TONE AND LEVEL OF THE FINAL SOUND",
];

impl App {
    pub(crate) fn fx(&mut self, feed: &Feed) {
        let m = self.module;
        if (FIRST_FX..MASTER).contains(&m) {
            return self.rack(m, feed);
        }
        let col = module_color(m);
        self.ui.c.big(AREA.x, AREA.y + 4, module_name(m), col);
        self.ui.c.small(AREA.x, AREA.y + 25, ABOUT[m], HAZE);
        let module = CHAIN.get(m).copied().unwrap_or(Module::Master);
        let mut params: Vec<usize> = (0..CHAIN_BASE).filter(|i| SPECS[*i].module == module).collect();
        if m < MASTER {
            params.drain(..3);
            self.head(m, feed);
        } else {
            params.extend([P::Morph as usize, P::Auto as usize]);
            let right = AREA.x + 372;
            let version = concat!("PHOTIC ", env!("CARGO_PKG_VERSION"));
            self.ui.c.small(right - small_w(version), AREA.y + 6, version, HAZE);
            let by = "MADE BY DANMARKOWAL";
            self.ui.c.small(right - small_w(by), AREA.y + 15, by, WHITE);
        }

        let wide = params.len() <= 12;
        let (cols, pitch, r, row) = if wide { (6, 62, 14, 54) } else { (7, 53, 11, 46) };
        let y0 = AREA.y + 62;
        let mut bottom = y0;
        for (k, p) in params.iter().enumerate() {
            let cx = AREA.x + pitch / 2 + (k as i32 % cols) * pitch;
            let cy = y0 + (k as i32 / cols) * row;
            bottom = cy + r + 18;
            let s = &SPECS[*p];
            let mut name = s.name.to_uppercase();
            if let Some(n) = name.strip_prefix("STUTTER ") {
                name = format!("ST {n}");
            }
            let name = fit(&name, pitch, true).to_string();
            match s.kind {
                Kind::Choice(_) => {
                    self.ui.choice(*p, rect(cx - pitch / 2 + 3, cy - 6, pitch - 6, 13), "");
                    self.ui.c.small_mid(cx, cy + r + 7, &name, HAZE);
                }
                Kind::Bool => {
                    let on = self.ui.values[*p] > 0.5;
                    self.ui.toggle(*p, rect(cx - 17, cy - 9, 34, 20), if on { "ON" } else { "OFF" }, col);
                    self.ui.c.small_mid(cx, cy + r + 7, &name, HAZE);
                }
                _ => self.ui.knob(*p, cx, cy, r, &name),
            }
        }
        if m == 0 {
            let len = SPECS[P::ShLen as usize].plain(self.ui.values[P::ShLen as usize]) as usize;
            let r = rect(AREA.x, bottom + 2, 368, 38);
            if self.ui.over(r) {
                self.ui.hint = "CHANCE OF A GLITCH ON EACH STEP".into();
            }
            self.ui.bars(step(0), N_STEP, len, feed.view.shatter_step, r);
            bottom += 44;
        }
        let r = rect(AREA.x, bottom + 2, 372, AREA.y + AREA.h - bottom - 6);
        if r.h >= 18 {
            self.scope(m, r);
        }
    }

    /// Switch, dice, lane and mix, the same for every module.
    fn head(&mut self, m: usize, feed: &Feed) {
        let on = on_param(CHAIN[m]);
        let y = AREA.y + 1;
        let lit = self.ui.values[on] > 0.5;
        self.ui.toggle(on, rect(182, y, 34, 21), if lit { "ON" } else { "OFF" }, module_color(m));
        let r = rect(218, y, 56, 21);
        if self.ui.over(r) {
            self.ui.hint = if m < FIRST_FX { "NEW SETTINGS FOR THIS MODULE ONLY" } else { "A RANDOM EFFECT IN THIS SLOT" }.into();
        }
        if self.ui.text_button("DICE", r, BLACK, false) && !feed.busy {
            self.ui.actions.push(Action::Dice(CHAIN[m]));
        }
        self.ui.choice(on + 2, rect(280, y + 3, 40, 13), "");
        if self.ui.over(rect(280, y + 3, 40, 13)) {
            self.ui.hint = "A AND B RUN IN PARALLEL, THEN SUM".into();
        }
        self.ui.knob(on + 1, 354, y + 13, 11, "MIX");
    }

    /// A rack slot: any effect, its three knobs, and the envelope that plays the first of them.
    fn rack(&mut self, m: usize, feed: &Feed) {
        let s = m - FIRST_FX;
        let col = module_color(m);
        let info = effect(&self.ui.values, s);
        self.head(m, feed);
        let r = rect(AREA.x, AREA.y + 1, 170, 21);
        let over = self.ui.over(r);
        if over {
            self.ui.hint = "CHOOSE FROM EVERY EFFECT".into();
            let k = SPECS[rack(s, 3)].plain(self.ui.values[rack(s, 3)]) as i32;
            if self.ui.i.scroll != 0.0 {
                let k = (k - self.ui.i.scroll.signum() as i32).rem_euclid(photic_core::fx::FX.len() as i32);
                self.ui.i.scroll = 0.0;
                self.ui.load_effect(s, k as usize);
            }
        }
        if self.ui.button(id("effect", s), r, BLACK, false, |c, f, _| {
            if text_w(info.name) * 2 < f.w - 18 {
                c.big(f.x + 5, f.y + 2, info.name, col);
            } else {
                c.text(f.x + 5, f.cy() - 3, info.name, col);
            }
            let (x, y) = (f.x + f.w - 11, f.cy() - 1);
            c.fill(rect(x, y, 5, 1), WHITE);
            c.fill(rect(x + 1, y + 1, 3, 1), WHITE);
            c.dot(x + 2, y + 2, WHITE);
        }) {
            self.ui.open_effects(s);
        }
        self.ui.c.small(AREA.x, AREA.y + 27, info.about, HAZE);

        let y = AREA.y + 66;
        for (k, knob) in info.knobs.iter().enumerate() {
            if matches!(knob.unit, Unit::Unused) {
                continue;
            }
            let (p, cx) = (rack(s, 4 + k), AREA.x + 32 + k as i32 * 66);
            self.ui.knob(p, cx, y, 18, knob.name);
            let now = show(&self.ui.values, p, self.ui.live[p]);
            self.ui.c.small_mid(cx, y + 33, &now, col);
        }
        for (k, (f, name)) in [(7, "TILT"), (8, "LEVEL"), (9, "PAN")].into_iter().enumerate() {
            self.ui.knob(rack(s, f), AREA.x + 240 + k as i32 * 52, y + 3, 13, name);
        }

        // The envelope of the first knob.
        let y = AREA.y + 114;
        self.ui.c.small(AREA.x, y, &format!("ENVELOPE ON {}", info.knobs[0].name), WHITE);
        let r = rect(AREA.x, y + 9, 372, 62);
        self.ui.field(r, false);
        let q = r.inset(2);
        let kind = SPECS[rack(s, 10)].plain(self.ui.values[rack(s, 10)]) as usize;
        let amt = SPECS[rack(s, 13)].plain(self.ui.live[rack(s, 13)]);
        let on = self.ui.values[rack(s, 0)] > 0.5;
        let [value, phase] = feed.view.env[s];
        self.ui.c.clip = q;
        self.ui.c.fill(rect(q.x, q.cy(), q.w, 1), DUST);
        let h = (q.h / 2 - 4) as f32;
        let listens = kind >= WAVES.len();
        let mut last = None;
        for x in 0..q.w {
            let v = if listens {
                let t = &self.traces[s];
                (t.len() + x as usize).checked_sub(q.w as usize).and_then(|i| t.get(i)).copied().unwrap_or(0.0)
            } else {
                preview(kind, x as f32 / q.w as f32, 0.5)
            };
            let (px, py) = ((q.x + x) as f32, q.cy() as f32 - v * h);
            let (a, b) = last.unwrap_or((px, py));
            // Filled from the middle, as strong as the amount.
            let (lo, hi) = (py.min(q.cy() as f32) as i32, py.max(q.cy() as f32) as i32);
            for k in lo..hi {
                if dither(q.x + x, k, amt.abs() * 0.7) {
                    self.ui.c.dot(q.x + x, k, band((x as f32 / q.w as f32).min(0.999)));
                }
            }
            self.ui.c.line(a, b, px, py, if amt == 0.0 { HAZE } else { WHITE });
            last = Some((px, py));
        }
        if on {
            let x = if listens { q.x + q.w - 2 } else { q.x + (phase.clamp(0.0, 1.0) * (q.w - 1) as f32) as i32 };
            self.ui.c.fill(rect(x, q.y, 1, q.h), HAZE);
            self.ui.c.sparkle(x, q.cy() - (value * h) as i32, 3, col);
        }
        self.ui.c.unclip();

        let y = y + 84;
        self.ui.choice(rack(s, 10), rect(AREA.x, y, 74, 13), "SHAPE");
        self.ui.choice(rack(s, 11), rect(AREA.x + 80, y, 58, 13), "LENGTH");
        if info.knobs[0].unit.pitched() {
            self.ui.choice(rack(s, 14), rect(AREA.x + 144, y, 58, 13), "SNAP TO KEY");
        }
        self.ui.knob(rack(s, 13), AREA.x + 240, y + 7, 12, "AMOUNT");
        if SPECS[rack(s, 11)].plain(self.ui.values[rack(s, 11)]) < 0.5 {
            self.ui.knob(rack(s, 12), AREA.x + 292, y + 7, 12, "RATE");
        }
        let y = y + 36;
        self.scope(m, rect(AREA.x, y, 372, AREA.y + AREA.h - y - 4));
    }

    /// The effect grid: which modules may play on which step.
    pub(crate) fn grid(&mut self, feed: &Feed) {
        let g = |ui: &Ui, p: P| SPECS[p as usize].plain(ui.values[p as usize]) as usize;
        let on = g(&self.ui, P::GdOn) == 1;
        let (x, y) = (AREA.x, AREA.y);
        self.ui.toggle(P::GdOn as usize, rect(x, y, 34, 21), if on { "ON" } else { "OFF" }, YELLOW);
        for (k, name) in PATTERNS[..N_PAT].iter().enumerate() {
            let r = rect(x + 42 + k as i32 * 25, y, 24, 21);
            if self.ui.over(r) {
                self.ui.hint = format!("EDIT PATTERN {name}");
            }
            if self.ui.text_button(name, r, if self.pat == k { STRIPES[k] } else { BLACK }, self.pat == k) {
                self.pat = k;
                // With a fixed pattern, look and listen at the same one.
                if g(&self.ui, P::GdMode) < N_PAT {
                    self.ui.commit(P::GdMode as usize, SPECS[P::GdMode as usize].norm(k as f32));
                }
            }
            if on && feed.view.pattern == k {
                self.ui.c.fill(rect(r.x + 8, r.y + 22, 8, 1), WHITE);
            }
        }
        let pat = self.pat;
        let r = rect(x + 148, y, 60, 21);
        if self.ui.over(r) {
            self.ui.hint = "NEW STEPS FOR ALL FOUR PATTERNS".into();
        }
        if self.ui.text_button("RANDOM", r, PINK, false) {
            let mut v = self.ui.values;
            random::grid(&mut v, &mut self.ui.rng);
            let e = (GRID_BASE..SLOT_BASE).chain([P::GdOn as usize]).filter(|i| v[*i] != self.ui.values[*i]).map(|i| (i, v[i])).collect();
            self.ui.quiet(e);
        }
        if self.ui.text_button("CLEAR", rect(x + 210, y, 50, 21), BLACK, false) {
            self.ui.set_rows((0..CHAIN.len()).map(|m| (pat, m, u32::MAX)).collect());
        }
        if self.ui.over(rect(x + 210, y, 50, 21)) {
            self.ui.hint = "EVERY STEP ON AGAIN IN THIS PATTERN".into();
        }
        self.ui.choice(P::GdMode as usize, rect(x + 268, y + 1, 48, 13), "PLAY");
        self.ui.choice(P::GdHold as usize, rect(x + 322, y + 1, 48, 13), "FOR");

        let (x0, y0) = (x + 38, y + 30);
        const CELL: (i32, i32) = (10, 13);
        let col_x = |k: usize| x0 + k as i32 * CELL.0 + k as i32 / 4 * 2;
        let len = g(&self.ui, P::GdLen);
        let order: Vec<usize> = (0..CHAIN.len()).map(|i| g_chain(&self.ui, i)).collect();
        let area = rect(x0, y0, col_x(31) + CELL.0 - x0, CELL.1 * CHAIN.len() as i32);
        if !self.ui.i.down {
            self.paint = None;
        }
        for (row, m) in order.iter().copied().enumerate() {
            let y = y0 + row as i32 * CELL.1;
            let lit = self.ui.values[on_param(CHAIN[m])] > 0.5;
            let name = rect(x, y, 36, CELL.1 - 1);
            let over = self.ui.over(name);
            if over {
                self.ui.hint = format!("{}: READY-MADE STEPS", if m < FIRST_FX { module_name(m) } else { effect(&self.ui.values, m - FIRST_FX).name });
                if self.ui.i.pressed {
                    self.ui.open(Menu::Row(pat, m), ROWS.iter().map(|s| s.to_string()).collect(), x + 34, y);
                }
            }
            self.ui.c.small(x, y + 4, SHORT[m], if over { WHITE } else if lit { module_color(m) } else { HAZE });
            let bits = grid_bits(&self.ui.values, pat, m);
            for k in 0..N_GRID {
                let q = rect(col_x(k), y, CELL.0 - 1, CELL.1 - 1);
                let set = bits >> k & 1 == 1;
                let here = on && k == feed.view.grid_step && feed.view.pattern == pat;
                let c = if k >= len {
                    [0x24, 0x22, 0x30]
                } else if here && set && lit {
                    WHITE
                } else if set && lit {
                    if on { module_color(m) } else { shade(module_color(m), 0.6) }
                } else if here || (set && lit) {
                    DUST
                } else {
                    [0x24, 0x22, 0x30]
                };
                if set && k < len {
                    self.ui.c.fill(q, c);
                    if lit {
                        self.ui.c.fill(rect(q.x, q.y + q.h - 2, q.w, 2), shade(c, 0.6));
                    }
                } else {
                    self.ui.c.frame(q, c);
                }
            }
        }
        if self.ui.over(area) {
            let (px, py) = (self.ui.i.x as i32, self.ui.i.y as i32);
            let m = order[((py - y0) / CELL.1).clamp(0, 15) as usize];
            let k = (0..N_GRID).rev().find(|k| px >= col_x(*k)).unwrap_or(0);
            let bits = grid_bits(&self.ui.values, pat, m);
            let set = bits >> k & 1 == 1;
            self.ui.hint = format!("{} STEP {}: {}", SHORT[m], k + 1, if set { "PLAYS" } else { "RESTS" });
            if self.ui.i.pressed {
                self.paint = Some(!set);
                self.ui.burst(px, py, 4, &[module_color(m), WHITE]);
            }
            if self.paint == Some(!set) {
                self.ui.set_rows(vec![(pat, m, bits ^ 1 << k)]);
            }
        }
        let y = y0 + area.h + 8;
        self.ui.choice(P::GdRate as usize, rect(x, y + 1, 56, 13), "STEP LENGTH");
        for (k, (p, name)) in [(P::GdLen, "STEPS"), (P::GdSwing, "SWING"), (P::GdFade, "SMOOTH")].into_iter().enumerate() {
            self.ui.knob(p as usize, x + 96 + k as i32 * 50, y + 8, 9, name);
        }
        self.ui.c.small(x + 232, y + 2, "ECHOES RING ON WHILE A STEP", HAZE);
        self.ui.c.small(x + 232, y + 10, "RESTS. LOW MIDI NOTES C TO D#", HAZE);
        self.ui.c.small(x + 232, y + 18, "PICK A PATTERN IN MIDI MODE.", HAZE);
    }

    /// A picture of what the module is doing.
    fn scope(&mut self, m: usize, r: Rect) {
        let t = self.ui.time;
        self.ui.field(r, false);
        let q = r.inset(2);
        self.ui.c.clip = q;
        let v = self.ui.live;
        let get = |p: P| SPECS[p as usize].plain(v[p as usize]);
        let curve: Option<Box<dyn Fn(f32) -> f32>> = match m {
            6 => {
                let gain = 1.0 + get(P::CrDrive) / 8.0;
                let hold = 1.0 + get(P::CrRate).ln() * 6.0;
                let lev = 2f32.powf(get(P::CrBits).min(7.0) - 1.0);
                Some(Box::new(move |x| {
                    let n = (240.0 / hold).max(4.0);
                    let x = (x * n).floor() / n;
                    let s = ((x * 3.0 + t * 0.15) * TAU).sin() * gain * 0.7;
                    let s = (s / (1.0 + s.abs() * 0.6)).clamp(-1.0, 1.0);
                    0.5 + 0.42 * (s * lev).round() / lev
                }))
            }
            7 => {
                let kind = get(P::FiType) as usize;
                let (cut, q) = (get(P::FiCut), 0.6 + get(P::FiRes) * 8.0);
                Some(Box::new(move |x| {
                    let f = 20.0 * 1000f32.powf(x) / cut;
                    let d = ((1.0 - f * f).powi(2) + (f / q).powi(2)).sqrt().max(1e-3);
                    let g = match kind {
                        0 => 1.0 / d,
                        1 => 1.0 / (d * (1.0 + f.powi(4)).sqrt()),
                        3 => f * f / d,
                        4 => f * f / d * (f * f / (1.0 + f.powi(4)).sqrt()),
                        5 => (1.0 - f * f).abs() / d,
                        7..=9 | 13 => 1.0 / (d * (1.0 + f.powi(4)).sqrt()),
                        10 | 11 => {
                            let turn = if kind == 10 { 0.0 } else { 0.5 };
                            0.9 / (1.05 + (TAU * (f * 4.0 + turn)).cos() * -0.95).sqrt()
                        }
                        12 => f / q / d + 0.8 * (f / 3.0) / q / ((1.0 - f * f / 9.0).powi(2) + (f / 3.0 / q).powi(2)).sqrt().max(1e-3),
                        _ => f / q / d,
                    };
                    ((20.0 * g.max(1e-4).log10() + 36.0) / 60.0).clamp(0.0, 1.0)
                }))
            }
            8 => {
                let (d, rate) = (get(P::MoDepth), get(P::MoRate).min(6.0));
                Some(Box::new(move |x| 0.5 + 0.4 * d * ((x * 2.0 + t * rate) * TAU).sin()))
            }
            10 => {
                let dec = get(P::SpaDecay);
                let pre = get(P::SpaPre) / 1000.0;
                Some(Box::new(move |x| {
                    let s = x * 4.0 - pre;
                    if s < 0.0 { 0.0 } else { (-6.9 * s / dec).exp().powf(0.45) * (0.82 + 0.18 * (x * 190.0 + t * 2.0).sin()) }
                }))
            }
            MASTER => {
                let g = [get(P::MaLow), get(P::MaMid), get(P::MaHigh)];
                let mf = get(P::MaMidF);
                Some(Box::new(move |x| {
                    let f = 20.0 * 1000f32.powf(x);
                    let low = g[0] / (1.0 + (f / 200.0).powi(2));
                    let high = g[2] / (1.0 + (4500.0 / f).powi(2));
                    let mid = g[1] / (1.0 + ((f / mf).log2() * 1.2).powi(2));
                    (0.5 + (low + mid + high) / 44.0).clamp(0.0, 1.0)
                }))
            }
            3 => {
                let (holes, smear, frz) = (get(P::SpGate), get(P::SpSmear), get(P::SpFreeze));
                let k = (t * 12.0 * (1.0 - frz).max(0.03)) as u32;
                let n = 90.0 - smear * 66.0;
                Some(Box::new(move |x| {
                    let i = (x * n) as u32;
                    let h = photic_core::dsp::util::hash(i, 5 + k / 2) & 0xffff;
                    let a = h as f32 / 65536.0;
                    if a < holes * 0.8 { 0.0 } else { (0.35 + 0.65 * a) * (1.0 - x * 0.6) }
                }))
            }
            4 => {
                let dec = get(P::ReDecay);
                let bright = get(P::ReBright);
                let hollow = get(P::ReOdd) > 0.5;
                Some(Box::new(move |x| {
                    let h = x * 14.0;
                    let n = (h.round()).max(1.0);
                    let odd = if hollow && n as i32 % 2 == 0 { 0.3 } else { 1.0 };
                    let sharp = 6.0 + dec * 40.0;
                    odd * 0.95 / (1.0 + (h - n).powi(2) * sharp * 4.0) * (-(n - 1.0) * 0.3 * (1.1 - bright)).exp()
                }))
            }
            5 => {
                let c = 2.0 + (get(P::RiFreq) / 40.0).max(1.0).ln() * 9.0;
                let (fm, ratio) = (get(P::RiFm), get(P::RiMod).min(6.0));
                Some(Box::new(move |x| {
                    let p = (x * c + t * 0.3) * TAU;
                    0.5 + 0.44 * (p + fm * 5.0 * (p * ratio).sin()).sin() * ((x * 1.5 + t * 0.1) * TAU).sin()
                }))
            }
            9 => {
                let sync = get(P::DeSync) as usize;
                let sec = if sync > 0 { DIV_BEATS[sync - 1] as f32 * 0.5 } else { get(P::DeTime) / 1000.0 };
                let (fb, pp) = (get(P::DeFeed).min(1.0), get(P::DePing));
                Some(Box::new(move |x| {
                    let s = x * 5.0 / sec.max(0.02);
                    let n = s.floor();
                    let w = if n as i32 % 2 == 1 { 1.0 - pp * 0.35 } else { 1.0 };
                    0.95 * fb.powf(n) * w * (-(s - n) * 4.0).exp()
                }))
            }
            _ => None,
        };
        if let Some(f) = curve {
            for i in 0..q.w {
                let h = (f(i as f32 / q.w as f32) * (q.h - 2) as f32) as i32;
                let y = q.y + q.h - 1 - h;
                for k in y..q.y + q.h {
                    let g = 1.0 - (k - y) as f32 / q.h as f32;
                    if dither(q.x + i, k, g * 0.55) {
                        self.ui.c.dot(q.x + i, k, band((i as f32 / q.w as f32).min(0.999)));
                    }
                }
                self.ui.c.fill(rect(q.x + i, y, 1, 2), WHITE);
            }
        } else {
            // Everything this module played in the last seconds: left at the top, right below.
            self.ui.c.fill(rect(q.x, q.cy(), q.w, 1), [0x24, 0x22, 0x30]);
            let mut any = false;
            for (at, e) in self.history.iter().filter(|(_, e)| e.kind as usize == m) {
                any = true;
                let px = 92.0;
                let x = q.x + q.w - ((t - at) * px) as i32;
                // COLOR moves pitches, so there height is where each partial went.
                let at_y = if m == 11 { -(e.pitch / 40.0).clamp(-1.0, 1.0) } else { e.pan };
                let y = q.cy() + (at_y * (q.h / 2 - 3) as f32) as i32;
                let w = ((e.dur * px) as i32).clamp(1, 60);
                let c = STRIPES[((e.pitch / 6.0).floor() as i32).rem_euclid(4) as usize];
                let h = 1 + (e.amp * 2.5) as i32;
                self.ui.c.fill(rect(x, y - h / 2, w, h), c);
                if t - at < 0.12 {
                    self.ui.c.sparkle(x, y, 3, WHITE);
                }
            }
            if !any {
                let s = if self.ui.values[on_param(CHAIN[m.min(MASTER - 1)])] > 0.5 { "PLAY SOMETHING TO SEE IT WORK" } else { "SWITCHED OFF" };
                self.ui.c.small_mid(q.cx(), q.cy() - 2, s, HAZE);
            }
        }
        self.ui.c.unclip();
    }

    pub(crate) fn modulation(&mut self, feed: &Feed) {
        for (i, name) in ["SOURCES", "SEQUENCES", "MATRIX"].into_iter().enumerate() {
            let on = self.sub == i;
            let about = ["LFOS AND ENVELOPES THAT MOVE KNOBS", "TWO ROWS OF STEPS TO MOVE KNOBS WITH", "WHICH SOURCE MOVES WHICH KNOB"][i];
            self.ui.explain(rect(AREA.x + i as i32 * 72, AREA.y, 70, 20), name, about, false);
            if self.ui.text_button(name, rect(AREA.x + i as i32 * 72, AREA.y, 70, 20), if on { WHITE } else { BLACK }, on) {
                self.sub = i;
            }
        }
        match self.sub {
            0 => self.sources(feed),
            1 => self.sequences(feed),
            _ => self.matrix(feed),
        }
    }

    fn card(&mut self, r: Rect, name: &str, value: f32, bipolar: bool) {
        self.ui.c.nine(r, PANEL, 4, |ch| (ch == '#').then_some(DUST));
        self.ui.c.small(r.x + 6, r.y + 5, name, WHITE);
        // The source's current output.
        let w = 34;
        let x = r.x + r.w - w - 6;
        self.ui.c.fill(rect(x, r.y + 6, w, 3), [0x24, 0x22, 0x30]);
        let v = value.clamp(-1.0, 1.0);
        let (a, b) = if bipolar { (0.5 + v.min(0.0) / 2.0, 0.5 + v.max(0.0) / 2.0) } else { (0.0, v.max(0.0)) };
        let (a, b) = ((a * w as f32) as i32, (b * w as f32) as i32);
        for i in a..b.max(a + 1) {
            self.ui.c.fill(rect(x + i, r.y + 6, 1, 3), band(i as f32 / w as f32));
        }
    }

    fn sources(&mut self, feed: &Feed) {
        let y = AREA.y + 24;
        for i in 0..N_LFO {
            let r = rect(AREA.x + i as i32 * 93, y, 91, 104);
            self.card(r, &format!("LFO {}", i + 1), feed.view.src[1 + i], true);
            let w = rect(r.x + 5, r.y + 14, r.w - 10, 22);
            self.ui.field(w, false);
            let kind = SPECS[lfo(i, 2)].plain(self.ui.values[lfo(i, 2)]) as usize;
            let pw = SPECS[lfo(i, 3)].plain(self.ui.live[lfo(i, 3)]);
            let mut last = None;
            for x in 0..w.w - 4 {
                let v = preview(kind, x as f32 / (w.w - 4) as f32, pw);
                let py = w.cy() as f32 - v * 8.0;
                let px = (w.x + 2 + x) as f32;
                let (a, b) = last.unwrap_or((px, py));
                self.ui.c.line(a, b, px, py, STRIPES[i]);
                last = Some((px, py));
            }
            self.ui.choice(lfo(i, 2), rect(r.x + 5, r.y + 39, 42, 13), "");
            self.ui.choice(lfo(i, 1), rect(r.x + 49, r.y + 39, 37, 13), "");
            self.ui.knob(lfo(i, 0), r.x + 25, r.y + 70, 11, "RATE");
            self.ui.knob(lfo(i, 3), r.x + 66, r.y + 70, 11, "WIDTH");
        }
        let y = y + 107;
        for i in 0..N_RND {
            let r = rect(AREA.x + i as i32 * 93, y, 91, 80);
            self.card(r, &format!("RAND {}", i + 1), feed.view.src[7 + i], true);
            self.ui.choice(rnd(i, 0), rect(r.x + 5, r.y + 15, r.w - 10, 13), "");
            self.ui.knob(rnd(i, 1), r.x + 25, r.y + 46, 11, "SMOOTH");
            self.ui.knob(rnd(i, 2), r.x + 66, r.y + 46, 11, "ODDS");
        }
        let y = y + 83;
        for i in 0..N_ENV {
            let r = rect(AREA.x + i as i32 * 186, y, 184, 72);
            self.card(r, &format!("FOLLOWER {}", i + 1), feed.view.src[5 + i], false);
            for (f, n) in ["SENSITIVITY", "ATTACK", "RELEASE"].into_iter().enumerate() {
                self.ui.knob(env(i, f), r.x + 34 + f as i32 * 58, r.y + 36, 13, n);
            }
        }
    }

    fn sequences(&mut self, feed: &Feed) {
        for i in 0..N_SEQ {
            let r = rect(AREA.x, AREA.y + 24 + i as i32 * 133, 372, 130);
            self.card(r, &format!("SEQ {}", i + 1), feed.view.src[11 + i], false);
            let len = SPECS[seq(i, 1)].plain(self.ui.values[seq(i, 1)]) as usize;
            let b = rect(r.x + 10, r.y + 16, 352, 58);
            if self.ui.over(b) {
                self.ui.hint = "DRAW THE STEPS".into();
            }
            self.ui.bars(seq(i, 4), N_STEP, len, feed.view.seq_step[i], b);
            self.ui.choice(seq(i, 0), rect(r.x + 10, r.y + 91, 54, 13), "RATE");
            self.ui.choice(seq(i, 2), rect(r.x + 70, r.y + 91, 54, 13), "DIRECTION");
            self.ui.knob(seq(i, 1), r.x + 152, r.y + 98, 11, "LENGTH");
            self.ui.knob(seq(i, 3), r.x + 198, r.y + 98, 11, "GLIDE");
            let fill = |ui: &mut Ui, f: &mut dyn FnMut(&mut Ui, usize) -> f32| {
                let e = (0..N_STEP).map(|s| (seq(i, 4 + s), f(ui, s).clamp(0.0, 1.0))).collect();
                ui.quiet(e);
            };
            self.ui.explain(rect(r.x + 226, r.y + 86, 66, 21), "RANDOM STEPS", "FOR THIS SEQUENCE ONLY", false);
            self.ui.explain(rect(r.x + 296, r.y + 86, 66, 21), "ALL STEPS TO ZERO", "THIS SEQUENCE THEN MOVES NOTHING", false);
            if self.ui.text_button("RANDOM", rect(r.x + 226, r.y + 86, 66, 21), YELLOW, false) {
                fill(&mut self.ui, &mut |ui, _| if ui.rng.chance(0.3) { 0.0 } else { ui.rng.uni() });
            }
            if self.ui.text_button("CLEAR", rect(r.x + 296, r.y + 86, 66, 21), BLACK, false) {
                fill(&mut self.ui, &mut |_, _| 0.0);
            }
        }
    }

    fn matrix(&mut self, feed: &Feed) {
        let y = AREA.y + 24;
        for (x, s) in [(0, "SOURCE"), (66, "AMOUNT"), (172, "TARGET"), (266, "SCALED BY")] {
            self.ui.c.small(AREA.x + x + 2, y, s, HAZE);
        }
        for i in 0..N_SLOT {
            let y = y + 9 + i as i32 * 21;
            let x = AREA.x;
            self.ui.choice(slot(i, 0), rect(x, y, 62, 15), "");
            self.ui.slider(slot(i, 2), rect(x + 66, y, 102, 15));
            self.ui.choice(slot(i, 1), rect(x + 172, y, 90, 15), "");
            self.ui.choice(slot(i, 3), rect(x + 266, y, 62, 15), "");
            // A moving mark for what the slot is adding right now.
            let s = SPECS[slot(i, 0)].plain(self.ui.values[slot(i, 0)]) as usize;
            if s > 0 {
                let v = feed.view.src[s];
                let v = if Modulation::bipolar(s) { v * 0.5 + 0.5 } else { v };
                let l = rect(x + 334, y + 6, 36, 3);
                self.ui.c.fill(l, [0x24, 0x22, 0x30]);
                self.ui.c.fill(rect(l.x + (v.clamp(0.0, 1.0) * 33.0) as i32, l.y - 1, 3, 5), WHITE);
            }
        }
    }

    pub(crate) fn browser(&mut self, feed: &Feed) {
        self.characters(feed, false);
        let list = self.listed(feed);
        let r = rect(AREA.x + 74, AREA.y + 1, 298, 286);
        const ROW: i32 = 22;
        if list.is_empty() {
            debug_assert_eq!(self.cat, CATEGORIES.len());
            crate::portal::planet(&mut self.ui.c, r.cx(), r.cy() - 34, if self.ui.calm { 0.0 } else { self.ui.time });
            self.ui.c.text_mid(r.cx(), r.cy() - 8, "NOTHING SAVED YET", WHITE);
            self.ui.c.small_mid(r.cx(), r.cy() + 6, "PRESS SAVE AT THE TOP TO KEEP A SOUND", HAZE);
            return;
        }
        let max = (list.len() as i32 * ROW - r.h).max(0) as f32;
        if self.ui.over(r) {
            self.scroll = (self.scroll - self.ui.i.scroll * 0.5).clamp(0.0, max);
        }
        let off = self.scroll as i32;
        self.ui.c.clip = r;
        for (k, p) in list.iter().enumerate() {
            let q = rect(r.x, r.y + k as i32 * ROW - off, r.w - 8, ROW - 1);
            if q.y + q.h < r.y || q.y > r.y + r.h {
                continue;
            }
            let over = self.ui.over(q) && self.ui.over(r);
            let on = self.current(p);
            if over || on {
                let c = if on { STRIPES[self.cat % 4] } else { WHITE };
                self.ui.c.nine(q, FACE, 3, |ch| (ch != '.').then_some(c));
            }
            let ink = if over || on { BLACK } else { WHITE };
            self.ui.c.text(q.x + 6, q.y + 3, &p.name, ink);
            let about = fit(&p.about, q.w - 12, true).to_string();
            self.ui.c.small(q.x + 6, q.y + 13, &about, if over || on { BLACK } else { HAZE });
            // Your own presets can go again. A row that is half out of view does not react.
            let modal = self.ui.modal;
            let bin = rect(q.x + q.w - 23, q.y, 20, 20);
            if self.cat == CATEGORIES.len() {
                self.ui.modal |= !over;
                if self.ui.icon_button("DELETE THIS PRESET", "ASKS BEFORE IT DOES", icons::TRASH, bin, if self.ui.over(bin) { PINK } else { BLACK }, true) {
                    self.deleting = Some(p.name.clone());
                }
                self.ui.modal = modal;
                if self.ui.over(bin) {
                    continue;
                }
            }
            if over {
                self.ui.explain(q, &p.name.to_uppercase(), if on { "PLAYING NOW" } else { "CLICK TO LOAD" }, false);
            }
            if over && self.ui.i.pressed {
                self.load(p);
                let (x, y) = (self.ui.i.x as i32, self.ui.i.y as i32);
                self.ui.burst(x, y, 12, &STRIPES);
            }
        }
        self.ui.c.unclip();
        if max > 0.0 {
            let h = (r.h as f32 * r.h as f32 / (list.len() as i32 * ROW) as f32) as i32;
            let y = r.y + ((r.h - h) as f32 * self.scroll / max) as i32;
            self.ui.c.fill(rect(r.x + r.w - 4, r.y, 3, r.h), [0x24, 0x22, 0x30]);
            self.ui.c.fill(rect(r.x + r.w - 4, y, 3, h), WHITE);
        }
    }
}

/// Which module sits at a position of the chain.
fn g_chain(ui: &Ui, i: usize) -> usize {
    SPECS[chain(i)].plain(ui.values[chain(i)]) as usize
}
