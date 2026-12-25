//! Connects the interface to the patch, the host and the background work.
use crate::shared::{HostParam, HostParams, Shared};
use crate::window::{self, Screen};
use nih_plug::prelude::*;
use photic_core::audition;
use photic_core::dsp::util::Rng;
use photic_core::params::*;
use photic_core::presets::{self, Preset};
use photic_core::random;
use photic_ui::canvas::{H, W};
use photic_ui::{Action, App, Feed, Input};
use std::path::PathBuf;
use std::sync::atomic::Ordering::*;
use std::sync::{Arc, Mutex};

pub struct PhoticEditor {
    params: Arc<HostParams>,
    scale: Mutex<Option<f32>>,
}
impl PhoticEditor {
    pub fn new(params: Arc<HostParams>) -> Self {
        PhoticEditor { params, scale: Mutex::new(if cfg!(target_os = "macos") { None } else { Some(1.0) }) }
    }
}

fn size(s: &Shared) -> (u32, u32) {
    let z = s.zoom.load(Relaxed).min(s.most_zoom.load(Relaxed)).max(window::ZOOMS.0);
    (W as u32 * z / 10, H as u32 * z / 10)
}

impl Editor for PhoticEditor {
    fn spawn(&self, parent: ParentWindowHandle, context: Arc<dyn GuiContext>) -> Box<dyn std::any::Any + Send> {
        let shared = self.params.shared.clone();
        shared.most_zoom.store(window::largest_zoom(), Relaxed);
        let from = shared.events_seen();
        let gui = Gui { app: App::new(), params: self.params.clone(), user: load_user(), shared, context, from, bare: false, closing: false };
        Box::new(window::open(parent, gui, self.scale.lock().ok().and_then(|s| *s)))
    }
    fn size(&self) -> (u32, u32) {
        let s = &self.params.shared;
        s.most_zoom.fetch_min(window::largest_zoom(), Relaxed);
        size(s)
    }
    fn set_scale_factor(&self, f: f32) -> bool {
        if cfg!(target_os = "macos") {
            return false;
        }
        if let Ok(mut s) = self.scale.lock() {
            *s = Some(f);
        }
        true
    }
    fn param_value_changed(&self, _: &str, _: f32) {}
    fn param_modulation_changed(&self, _: &str, _: f32) {}
    fn param_values_changed(&self) {}
}

struct Gui {
    app: App,
    params: Arc<HostParams>,
    shared: Arc<Shared>,
    context: Arc<dyn GuiContext>,
    user: Vec<Preset>,
    from: usize,
    bare: bool,
    closing: bool,
}

impl Screen for Gui {
    fn frame(&mut self, input: Input) -> &[u8] {
        let s = self.shared.clone();
        s.follow_host(&self.params);
        let (can_undo, can_redo) = s.can_step();
        let feed = Feed {
            values: s.values(),
            view: s.view(),
            events: s.events_since(&mut self.from),
            levels: std::array::from_fn(|i| s.meters[i].take()),
            title: s.title.lock().map(|t| t.clone()).unwrap_or_default(),
            busy: s.busy.load(Relaxed),
            can_undo,
            can_redo,
            user: &self.user,
            calm: s.calm.load(Relaxed),
            zoom: s.zoom.load(Relaxed).min(s.most_zoom.load(Relaxed)),
            most_zoom: s.most_zoom.load(Relaxed),
            bare: self.bare,
            midi: s.midi.load(Relaxed) as usize,
            played: s.played.load(Relaxed) as u16,
            note: s.note.lock().map(|n| n.clone()).unwrap_or_default(),
        };
        // Another place than the one we left there comes from an earlier window or the project.
        let place = s.place.lock().ok().and_then(|p| p.clone());
        if let Some(p) = place.clone().filter(|p| *p != self.app.place()) {
            self.app.set_place(p);
        }
        for a in self.app.frame(input, &feed) {
            self.act(a);
        }
        let now = Some(self.app.place());
        if let (true, Ok(mut p)) = (now != place, s.place.lock()) {
            // Unless a project was opened meanwhile.
            if *p == place {
                *p = now;
            }
        }
        &self.app.ui.c.px
    }
    fn typing(&self) -> bool {
        self.app.typing()
    }
    fn step(&mut self, back: bool) -> bool {
        // While a name is typed the key does nothing, here or in the song.
        if self.app.typing() {
            return true;
        }
        let s = &self.shared;
        // Once PHOTIC has been changed, one press too many must not undo something in the song.
        if s.can_step() == (false, false) {
            return false;
        }
        if !s.step_history(back) {
            s.say(if back { "NOTHING LEFT TO TAKE BACK" } else { "NOTHING LEFT TO DO AGAIN" });
        }
        true
    }
    fn size(&self) -> (u32, u32) {
        size(&self.shared)
    }
    fn ask_resize(&mut self) -> bool {
        self.context.request_resize()
    }
    fn fits(&mut self, zoom: u32, first: bool) {
        // Shrinks a window that is too big for the screen when it opens, but never while in use.
        if first || size(&self.shared).1 <= H as u32 * zoom / 10 {
            self.shared.most_zoom.store(zoom, Relaxed);
        }
    }
    fn bare(&mut self, bare: bool) {
        self.bare = bare;
    }
    fn grab(&self, x: f32, y: f32) -> bool {
        self.app.grab(x, y)
    }
    fn closing(&mut self) -> bool {
        std::mem::take(&mut self.closing)
    }
    fn refused(&mut self) {
        self.shared.say("REOPEN THIS WINDOW FOR THE NEW SIZE");
    }
}

impl Gui {
    fn act(&mut self, a: Action) {
        let s = &self.shared;
        let set = ParamSetter::new(self.context.as_ref());
        match a {
            Action::Begin(i) => {
                s.checkpoint(Some(i));
                match &self.params.list[i] {
                    HostParam::Float(p) => set.begin_set_parameter(p),
                    HostParam::Int(p) => set.begin_set_parameter(p),
                }
            }
            Action::Set(i, v) => {
                s.set(i, v);
                if i == P::Key as usize || i == P::Scale as usize {
                    s.key_known.store(true, Relaxed);
                }
                match &self.params.list[i] {
                    HostParam::Float(p) => set.set_parameter_normalized(p, v),
                    HostParam::Int(p) => set.set_parameter_normalized(p, v),
                }
            }
            Action::End(i) => match &self.params.list[i] {
                HostParam::Float(p) => set.end_set_parameter(p),
                HostParam::Int(p) => set.end_set_parameter(p),
            },
            Action::Quiet(e) => {
                s.checkpoint(e.first().map(|x| x.0));
                for (i, v) in e {
                    s.set(i, v);
                }
            }
            Action::Load { values, name, category } => {
                s.checkpoint(None);
                let mut now = s.values();
                s.guess_key(&mut now, &s.recall(8.0));
                s.load(&audition::keep_context(*values, &now));
                s.set_title((name, category));
            }
            Action::Reroll => {
                s.checkpoint(None);
                let mut v = s.values();
                v[P::Seed as usize] = SPECS[P::Seed as usize].norm(rng().below(1000) as f32);
                s.load(&v);
                s.say("NEW PATTERN");
            }
            Action::Randomise => self.work(|v, a, sr, bpm, r| (audition::randomise(v, a, sr, bpm, r), Some((random::name(r), "RANDOM".into())), "A NEW SOUND")),
            Action::Mutate => self.work(|v, a, sr, bpm, r| (audition::mutate(v, 0.5, a, sr, bpm, r), None, "MUTATED")),
            Action::Dice(m) => self.work(move |v, a, sr, bpm, r| (audition::dice(v, m, a, sr, bpm, r), None, "NEW SETTINGS")),
            Action::FindKey => {
                let sr = s.sr.get();
                match audition::find_key(&s.recall(8.0), sr) {
                    Some((k, scale, sure)) => {
                        s.checkpoint(None);
                        for (p, x) in [(P::Key, k), (P::Scale, scale)] {
                            let v = SPECS[p as usize].norm(x as f32);
                            s.set(p as usize, v);
                        }
                        s.key_known.store(true, Relaxed);
                        let word = if sure > 0.75 { "SOUNDS LIKE" } else { "MAYBE" };
                        s.say(format!("{word} {} {}", KEYS[k], SCALES[scale]));
                    }
                    None => s.say("PLAY SOMETHING FIRST, THEN PRESS FIND"),
                }
            }
            Action::Undo => {
                s.step_history(true);
            }
            Action::Redo => {
                s.step_history(false);
            }
            Action::Save(name) => match save_user(&name, &s.values(), &self.user) {
                Ok(name) => {
                    s.say(format!("SAVED {name}\nDELETE IT UNDER PRESETS, MINE"));
                    s.set_title((name, "MINE".into()));
                    self.user = load_user();
                }
                Err(e) => s.say(format!("NOT SAVED: {e}")),
            },
            Action::Delete(name) => match folder().ok_or("NO HOME FOLDER".into()).and_then(|d| delete_user(&d, &name)) {
                Ok(()) => {
                    s.say(format!("DELETED {name}\n{}", if cfg!(target_os = "macos") { "IT IS IN THE TRASH" } else { "" }));
                    self.user = load_user();
                }
                Err(e) => s.say(format!("NOT DELETED\n{}", e.to_uppercase())),
            },
            Action::Panic => s.panic.store(true, Relaxed),
            Action::Zoom(z) => s.zoom.store(z, Relaxed),
            Action::Calm(c) => s.calm.store(c, Relaxed),
            Action::Midi(m) => s.midi.store(m as u32, Relaxed),
            Action::Close => self.closing = true,
        }
    }

    /// Runs an auditioned change on its own thread. Nothing here reaches the host.
    fn work<F>(&self, f: F)
    where
        F: FnOnce(&Values, &[Vec<f32>; 2], f32, f64, &mut Rng) -> (Values, Option<(String, String)>, &'static str) + Send + 'static,
    {
        let s = self.shared.clone();
        if s.busy.swap(true, SeqCst) {
            return;
        }
        s.say("LISTENING TO SOME IDEAS");
        let job = std::thread::spawn({
            let s = s.clone();
            move || {
                let audio = s.recall(8.0);
                let mut before = s.values();
                s.guess_key(&mut before, &audio);
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&before, &audio, s.sr.get(), s.bpm.get() as f64, &mut rng())));
                match r {
                    Ok((v, title, note)) => {
                        s.checkpoint(None);
                        s.load(&v);
                        if let Some(t) = title {
                            s.set_title(t);
                        }
                        s.say(note);
                    }
                    Err(_) => s.say("THAT DID NOT WORK, TRY AGAIN"),
                }
                s.busy.store(false, SeqCst);
            }
        });
        if let Ok(mut j) = s.jobs.lock() {
            j.retain(|x| !x.is_finished());
            j.push(job);
        };
    }
}

fn rng() -> Rng {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64);
    Rng::new((t ^ (t >> 32)) as u32)
}

fn folder() -> Option<PathBuf> {
    let var = |k: &str| std::env::var_os(k).map(PathBuf::from);
    let base = if cfg!(target_os = "macos") {
        var("HOME")?.join("Library/Application Support")
    } else if cfg!(windows) {
        var("APPDATA")?
    } else {
        var("XDG_DATA_HOME").or_else(|| Some(var("HOME")?.join(".local/share")))?
    };
    Some(base.join("PHOTIC/presets"))
}
fn load_user() -> Vec<Preset> {
    let Some(files) = folder().and_then(|d| std::fs::read_dir(d).ok()) else { return vec![] };
    let mut v: Vec<Preset> = files
        .flatten()
        .filter(|f| f.path().extension().is_some_and(|e| e == "txt"))
        .filter_map(|f| presets::parse_saved(&std::fs::read_to_string(f.path()).ok()?).ok())
        .collect();
    v.sort_by(|a, b| a.name.cmp(&b.name));
    v
}
/// Removes the file that holds the preset called `name`, and nothing else.
fn delete_user(dir: &std::path::Path, name: &str) -> Result<(), String> {
    let file = std::fs::read_dir(dir)
        .map_err(|e| e.to_string())?
        .flatten()
        .map(|f| f.path())
        .filter(|f| f.extension().is_some_and(|e| e == "txt"))
        .find(|f| std::fs::read_to_string(f).ok().and_then(|t| presets::parse_saved(&t).ok()).is_some_and(|p| p.name == name))
        .ok_or("ITS FILE IS GONE")?;
    #[cfg(target_os = "macos")]
    return crate::mac::trash(&file).map(|_| ());
    #[cfg(not(target_os = "macos"))]
    std::fs::remove_file(&file).map_err(|e| e.to_string())
}
/// Never overwrites: a taken name gets a number.
fn save_user(name: &str, v: &Values, have: &[Preset]) -> Result<String, String> {
    let dir = folder().ok_or("NO HOME FOLDER")?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file = |n: &str| dir.join(n.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect::<String>() + ".txt");
    let mut n = name.to_string();
    let mut k = 2;
    while have.iter().any(|p| p.name == n) || file(&n).exists() {
        n = format!("{name} {k}");
        k += 1;
    }
    std::fs::write(file(&n), presets::to_text(&n, "MINE", "MADE BY YOU", v)).map_err(|e| e.to_string())?;
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    /// A host that only counts what it is told.
    #[derive(Default)]
    struct Host(AtomicUsize);
    impl GuiContext for Host {
        fn plugin_api(&self) -> PluginApi {
            PluginApi::Vst3
        }
        fn request_resize(&self) -> bool {
            false
        }
        unsafe fn raw_begin_set_parameter(&self, _: ParamPtr) {
            self.0.fetch_add(1, SeqCst);
        }
        unsafe fn raw_set_parameter_normalized(&self, _: ParamPtr, _: f32) {
            self.0.fetch_add(1, SeqCst);
        }
        unsafe fn raw_end_set_parameter(&self, _: ParamPtr) {
            self.0.fetch_add(1, SeqCst);
        }
        fn get_state(&self) -> nih_plug::wrapper::state::PluginState {
            unimplemented!()
        }
        fn set_state(&self, _: nih_plug::wrapper::state::PluginState) {
            panic!("the patch must not go through the host");
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn deleting_takes_one_file_and_only_to_the_trash() {
        let dir = std::env::temp_dir().join(format!("photic-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let write = |file: &str, name: &str| std::fs::write(dir.join(file), presets::to_text(name, "MINE", "MADE BY YOU", &defaults())).unwrap();
        write("a.txt", "PHOTIC TEST A");
        write("b.txt", "PHOTIC TEST B");
        std::fs::write(dir.join("notes.txt"), "not a preset").unwrap();
        assert!(delete_user(&dir, "PHOTIC TEST C").is_err());
        delete_user(&dir, "PHOTIC TEST A").unwrap();
        let mut left: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|f| f.file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, ["b.txt", "notes.txt"]);
        // Where it went, and that it is whole. This also cleans up after the test.
        write("a.txt", "PHOTIC TEST A");
        let bin = crate::mac::trash(&dir.join("a.txt")).unwrap();
        assert!(std::fs::read_to_string(&bin).unwrap().contains("PHOTIC TEST A"));
        std::fs::remove_file(&bin).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_undo_key_goes_back_through_presets() {
        let shared = Shared::new();
        let params = Arc::new(HostParams::new(shared.clone()));
        let host = Arc::new(Host::default());
        let mut g = Gui { app: App::new(), params, user: vec![], shared: shared.clone(), context: host.clone(), from: 0, bare: true, closing: false };
        assert!(!g.step(true), "an untouched plugin leaves the key to the host");
        let mut heard = vec![];
        for p in &presets::FACTORY[1..4] {
            heard.push((shared.values(), shared.title.lock().unwrap().clone()));
            g.act(Action::Load { values: p.values.clone(), name: p.name.clone(), category: p.category.clone() });
        }
        let last = (shared.values(), shared.title.lock().unwrap().clone());
        for want in heard.iter().rev() {
            assert!(g.step(true));
            g.frame(Input { x: -99.0, y: -99.0, dt: 0.016, ..Default::default() });
            assert_eq!((shared.values(), shared.title.lock().unwrap().clone()), *want);
        }
        assert!(g.step(true), "one press too many must not reach the song");
        for _ in 0..3 {
            assert!(g.step(false));
        }
        assert_eq!((shared.values(), shared.title.lock().unwrap().clone()), last);
        assert_eq!(host.0.load(SeqCst), 0);
    }

    #[test]
    fn a_new_window_goes_on_where_the_last_one_was() {
        let press = |g: &mut Gui, x: f32| {
            for (pressed, down, released) in [(true, true, false), (false, false, true), (false, false, false)] {
                g.frame(Input { x, y: 14.0, pressed, down, released, dt: 0.016, ..Default::default() });
            }
        };
        let title = |s: &Shared| s.title.lock().unwrap().0.clone();
        let blorp = || ("BLORP".to_string(), "RANDOM".to_string());
        let (back, next) = (280.0, 411.0);
        let mine: Vec<Preset> = ["ONE", "TWO", "THREE"].map(|n| Preset { name: n.into(), category: "MINE".into(), ..presets::FACTORY[0].clone() }).into();
        let delay: Vec<_> = presets::FACTORY.iter().filter(|p| p.category == "DELAY").cloned().collect();
        let open = |shared: &Arc<Shared>| {
            let mut g = Gui { app: App::new(), params: Arc::new(HostParams::new(shared.clone())), user: mine.clone(), shared: shared.clone(), context: Arc::new(Host::default()), from: 0, bare: true, closing: false };
            g.frame(Input { x: -99.0, y: -99.0, dt: 0.016, ..Default::default() });
            g
        };
        for list in [&mine, &delay] {
            for (random, reload) in [(false, false), (true, false), (false, true), (true, true)] {
                let what = format!("{} random {random} reload {reload}", list[0].category);
                let mut shared = Shared::new();
                let mut g = open(&shared);
                let p = &list[1];
                g.act(Action::Load { values: p.values.clone(), name: p.name.to_uppercase(), category: p.category.clone() });
                g.frame(Input { x: -99.0, y: -99.0, dt: 0.016, ..Default::default() });
                if random {
                    shared.set_title(blorp());
                    g.frame(Input { x: -99.0, y: -99.0, dt: 0.016, ..Default::default() });
                }
                drop(g);
                if reload {
                    let f = HostParams::new(shared.clone()).serialize_fields();
                    shared = Shared::new();
                    HostParams::new(shared.clone()).deserialize_fields(&f);
                }
                press(&mut open(&shared), next);
                assert_eq!(title(&shared), list[2].name.to_uppercase(), "{what}");
                press(&mut open(&shared), back);
                assert_eq!(title(&shared), list[1].name.to_uppercase(), "{what}");
                shared.set_title(blorp());
                press(&mut open(&shared), back);
                assert_eq!(title(&shared), list[1].name.to_uppercase(), "back from a random sound");
            }
        }
    }

    #[test]
    fn only_knobs_talk_to_the_host() {
        let shared = Shared::new();
        let params = Arc::new(HostParams::new(shared.clone()));
        let host = Arc::new(Host::default());
        let mut g = Gui { app: App::new(), params, user: vec![], shared: shared.clone(), context: host.clone(), from: 0, bare: true, closing: false };
        let mut at = |g: &mut Gui, x: f32, y: f32, frames: usize| {
            let i = |pressed, down, released| Input { x, y, pressed, down, released, dt: 0.016, ..Default::default() };
            g.frame(i(false, false, false));
            g.frame(i(true, true, false));
            g.frame(i(false, false, true));
            for _ in 0..frames {
                g.frame(i(false, false, false));
            }
        };
        // Characters, preset arrows, RANDOMISE, MUTATE, REROLL, undo, redo.
        for (name, x, y) in [
            ("character", 40.0, 90.0),
            ("next", 411.0, 14.0),
            ("randomise", 480.0, 50.0),
            ("mutate", 430.0, 85.0),
            ("reroll", 520.0, 85.0),
            ("new sound", 432.0, 14.0),
            ("undo", 478.0, 14.0),
            ("redo", 497.0, 14.0),
        ] {
            let before = shared.values();
            at(&mut g, x, y, 2);
            let t = std::time::Instant::now();
            while shared.busy.load(SeqCst) && t.elapsed().as_secs() < 30 {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert_ne!(&before[..], &shared.values()[..], "{name} changed nothing");
            assert_eq!(host.0.load(SeqCst), 0, "{name} told the host");
        }
        // The close button closes and nothing else; the wordmark moves the window, buttons do not.
        assert!(!g.closing);
        at(&mut g, 558.0, 14.0, 0);
        assert!(g.closing());
        assert_eq!(host.0.load(SeqCst), 0);
        for (x, y, moves) in [(40.0, 14.0, true), (528.0, 6.0, true), (544.0, 24.0, true), (516.0, 14.0, false), (300.0, 2.0, true), (-3.0, 90.0, true), (100.0, 14.0, false), (350.0, 14.0, false), (558.0, 14.0, false), (231.0, 180.0, false)] {
            assert_eq!(g.grab(x, y), moves, "at {x} {y}");
        }
        // The MIDI button and the first two lines of its menu.
        for (line, mode) in [(1.0, 1), (0.0, 0)] {
            at(&mut g, 561.0, 160.0, 1);
            at(&mut g, 540.0, 178.0 + line * 10.0, 1);
            assert_eq!(shared.midi.load(SeqCst), mode);
        }
        assert_eq!(host.0.load(SeqCst), 0);
        // A knob does tell the host, so it can be automated.
        at(&mut g, 416.0, 172.0, 1);
        assert!(host.0.load(SeqCst) >= 2);
    }
}
