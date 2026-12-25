//! Renders the interface offline, driven by the real engine, and saves pictures of it.
//! `shots OUT_DIR` writes one raw RGBA frame (576x360) per scene.
use photic_core::engine::{Engine, Transport};
use photic_core::params::*;
use photic_core::presets::FACTORY;
use photic_ui::app::{Page, MASTER};
use photic_ui::canvas::{H, W};
use photic_ui::{Action, App, Feed, Input};

struct Rig {
    app: App,
    engine: Engine,
    values: Values,
    title: (String, String),
    n: usize,
    calm: bool,
    actions: usize,
    busy: bool,
    midi: usize,
    user: Vec<photic_core::presets::Preset>,
}
impl Rig {
    fn step(&mut self, mut input: Input) {
        input.dt = 1.0 / 60.0;
        let (mut l, mut r) = ([0.0f32; 800], [0.0f32; 800]);
        for i in 0..800 {
            let t = (self.n * 800 + i) as f32 / 48_000.0;
            let k = t % 0.25;
            let f = [220.0, 261.6, 329.6, 392.0][(t / 0.25) as usize % 4];
            l[i] = (t * f * std::f32::consts::TAU).sin() * (-k * 9.0).exp() * 0.5;
            r[i] = l[i];
        }
        let beat = self.n as f64 / 60.0 * 2.0;
        let peak = |x: &[f32]| x.iter().fold(0.0f32, |a, b| a.max(b.abs()));
        let inp = [peak(&l), peak(&r)];
        self.engine.process(&mut l, &mut r, &self.values, Transport { playing: true, bpm: 120.0, beat: Some(beat) });
        self.n += 1;
        let feed = Feed {
            values: self.values,
            view: self.engine.view(),
            events: self.engine.events.drain(..).collect(),
            levels: [inp[0], inp[1], peak(&l), peak(&r)],
            title: self.title.clone(),
            busy: self.busy,
            can_undo: true,
            can_redo: false,
            user: &self.user,
            calm: self.calm,
            zoom: 20,
            most_zoom: 30,
            bare: true,
            midi: self.midi,
            played: self.engine.played(),
            note: "PICK A CHARACTER, OR RANDOMISE".into(),
        };
        for a in self.app.frame(input, &feed) {
            self.actions += 1;
            match a {
                Action::Set(i, v) => self.values[i] = v,
                Action::Quiet(e) => e.iter().for_each(|(i, v)| self.values[*i] = *v),
                Action::Load { values, name, category } => {
                    self.values = *values;
                    self.title = (name, category);
                }
                _ => {}
            }
        }
    }
    fn run(&mut self, frames: usize, x: f32, y: f32) {
        for _ in 0..frames {
            self.step(Input { x, y, ..Default::default() });
        }
    }
    fn click(&mut self, x: f32, y: f32) {
        self.step(Input { x, y, down: true, pressed: true, ..Default::default() });
        self.step(Input { x, y, down: true, ..Default::default() });
        self.step(Input { x, y, released: true, ..Default::default() });
    }
}

fn main() {
    let dir = std::env::args().nth(1).expect("output folder");
    std::fs::create_dir_all(&dir).unwrap();
    let shot = |r: &Rig, name: &str| std::fs::write(format!("{dir}/{name}.rgba"), &r.app.ui.c.px).unwrap();
    let p = FACTORY.iter().find(|p| p.category == "GRANULAR").unwrap();
    let mut r = Rig { app: App::new(), engine: Engine::new(48_000.0), values: *p.values, title: (p.name.to_uppercase(), p.category.clone()), n: 0, calm: false, actions: 0, busy: false, midi: 2, user: FACTORY[3..6].to_vec() };
    r.run(200, 0.0, 0.0);
    shot(&r, "play");
    // Pads of randomised sounds, to see their labels fit.
    let before = r.values;
    for k in 0..4 {
        let quiet = [vec![], vec![]];
        r.values = photic_core::audition::randomise(&defaults(), &quiet, 48_000.0, 120.0, &mut photic_core::dsp::util::Rng::new(40 + k));
        r.run(30, 0.0, 0.0);
        shot(&r, &format!("pad{k}"));
    }
    r.values = before;
    // A roll, start to finish. The new sound arrives after a second.
    r.click(480.0, 50.0);
    r.busy = true;
    for k in 0..24 {
        r.run(6, 480.0, 50.0);
        if k == 9 {
            r.busy = false;
            r.title = ("VOID COMET".into(), "RANDOM".into());
        }
        shot(&r, &format!("roll{k:02}"));
    }
    r.click(40.0, 45.0);
    r.run(14, 480.0, 118.0);
    shot(&r, "load");
    for _ in 0..3 {
        r.click(355.0, 62.0);
        r.run(12, 355.0, 62.0);
    }
    for k in 0..4 {
        r.run([50, 90, 200, 320][k], 0.0, 0.0);
        shot(&r, &format!("hole{k}"));
    }
    r.click(231.0, 100.0);
    r.run(38, 558.0, 14.0);
    shot(&r, "home");
    r.run(30, 455.0, 14.0);
    shot(&r, "tip");
    r.run(30, 535.0, 14.0);
    shot(&r, "move");
    r.click(455.0, 14.0);
    r.run(20, 0.0, 0.0);
    shot(&r, "save");
    r.step(Input { escape: true, ..Default::default() });
    r.app.page = Page::Presets;
    r.click(40.0, 308.0);
    r.run(30, 360.0, 68.0);
    shot(&r, "mine");
    r.click(360.0, 68.0);
    r.run(20, 0.0, 0.0);
    shot(&r, "delete");
    r.click(400.0, 180.0);
    r.app.page = Page::Play;
    [48, 51, 55, 58].iter().for_each(|n| r.engine.note(*n, true));
    r.run(8, 0.0, 0.0);
    shot(&r, "midi");
    r.click(561.0, 160.0);
    r.run(4, 540.0, 185.0);
    shot(&r, "midimenu");
    r.step(Input { escape: true, ..Default::default() });
    [48, 51, 55, 58].iter().for_each(|n| r.engine.note(*n, false));
    // A button held down, to see the press.
    for _ in 0..6 {
        r.step(Input { x: 480.0, y: 50.0, down: true, pressed: r.n % 6 == 0, ..Default::default() });
    }
    shot(&r, "press");
    r.run(30, 0.0, 0.0);
    for m in [0, 2, 7, 9, 6, 11, 12, 13, 16] {
        r.app.page = Page::Fx;
        r.app.module = m;
        r.values[on_param(CHAIN[m.min(MASTER - 1)])] = 1.0;
        r.run(100, 32.0, 96.0);
        shot(&r, &format!("fx{m}"));
    }
    r.app.module = 13;
    r.run(10, 0.0, 0.0);
    r.click(80.0, 44.0);
    r.run(4, 250.0, 120.0);
    shot(&r, "picker");
    r.step(Input { escape: true, ..Default::default() });
    let g = FACTORY.iter().find(|p| p.name.eq_ignore_ascii_case("Grid Runner")).unwrap();
    r.values = *g.values;
    r.app.page = Page::Grid;
    r.run(60, 200.0, 150.0);
    shot(&r, "grid");
    r.app.page = Page::Mod;
    r.run(20, 0.0, 0.0);
    shot(&r, "mod0");
    r.click(110.0, 44.0);
    r.run(20, 0.0, 0.0);
    shot(&r, "mod1");
    r.click(182.0, 44.0);
    r.run(20, 0.0, 0.0);
    r.click(212.0, 74.0);
    r.run(4, 250.0, 120.0);
    shot(&r, "mod2");
    r.step(Input { escape: true, ..Default::default() });
    r.app.page = Page::Presets;
    r.run(20, 200.0, 100.0);
    shot(&r, "presets");
    r.click(516.0, 14.0);
    r.run(4, 520.0, 50.0);
    shot(&r, "size");
    r.step(Input { escape: true, ..Default::default() });
    let t = std::time::Instant::now();
    r.app.page = Page::Play;
    r.run(300, 0.0, 0.0);
    r.step(Input { escape: true, ..Default::default() });
    println!("{:.2} ms per frame including audio, {} actions", t.elapsed().as_secs_f32() * 1000.0 / 300.0, r.actions);
    assert_eq!(r.app.ui.c.px.len(), (W * H * 4) as usize);
}
