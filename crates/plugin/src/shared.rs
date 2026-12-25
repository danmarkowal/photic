//! State shared between the audio thread, the editor and the host-facing parameters.
//!
//! The *patch* held here is the truth. Host parameters are inputs: when one moves, its value is
//! copied into the patch. That lets presets, randomise and undo replace the whole patch without
//! sending hundreds of edits through the host, which would bury its undo history.
use nih_plug::prelude::*;
use photic_core::dsp::Event;
use photic_core::engine::{Midi, View};
use photic_core::params::*;
use photic_core::presets;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::*};
use std::sync::{Arc, Mutex};

pub struct Atom(AtomicU32);
impl Atom {
    pub fn new(x: f32) -> Self {
        Atom(AtomicU32::new(x.to_bits()))
    }
    pub fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Relaxed))
    }
    pub fn set(&self, x: f32) {
        self.0.store(x.to_bits(), Relaxed)
    }
    pub fn take(&self) -> f32 {
        f32::from_bits(self.0.swap(0, Relaxed))
    }
}

/// Seconds of input remembered for auditioning and key detection.
const MEMORY: usize = 8 * 48_000;
const EVENTS: usize = 256;

pub struct Shared {
    patch: Vec<Atom>,
    /// Host parameter values as last seen, to notice when the host moves one.
    seen: Vec<Atom>,
    /// Incremented before a whole new patch is written.
    pub epoch: AtomicUsize,
    pub panic: AtomicBool,
    pub sr: Atom,
    pub bpm: Atom,
    pub playing: AtomicBool,
    recent: [Vec<Atom>; 2],
    recent_pos: AtomicUsize,
    events: Vec<[AtomicU64; 2]>,
    events_pos: AtomicUsize,
    /// Input and output peaks since the editor last looked.
    pub meters: [Atom; 4],
    view: Vec<Atom>,
    /// Name and category of the loaded preset.
    pub title: Mutex<(String, String)>,
    /// Category and preset the arrows go on from. Nothing in projects from before it was kept.
    pub place: Mutex<Option<(String, String)>>,
    /// Editor size in units of the pixel canvas times ten.
    pub zoom: AtomicU32,
    /// The largest zoom that fits the screen.
    pub most_zoom: AtomicU32,
    pub calm: AtomicBool,
    /// What notes do to the harmony, an index into `Midi::ALL`, and the pitch classes they play.
    pub midi: AtomicU32,
    pub played: AtomicU32,
    /// Set once the person (or FIND) has chosen a key; until then it is guessed from the audio.
    pub key_known: AtomicBool,
    pub busy: AtomicBool,
    pub note: Mutex<String>,
    pub history: Mutex<History>,
    /// Background work that must finish before the plugin's code may be unloaded.
    pub jobs: Mutex<Vec<std::thread::JoinHandle<()>>>,
}

type Snapshot = (Values, (String, String));
/// The plugin's own undo, since the host never hears about whole-patch changes.
#[derive(Default)]
pub struct History {
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// Which control was last touched and when, so one gesture is one step.
    last: Option<(usize, std::time::Instant)>,
}

impl Shared {
    pub fn new() -> Arc<Self> {
        let d = defaults();
        // Make a sound from the first moment, one that fits any key.
        let first = &presets::FACTORY[0];
        let atoms = |n: usize| (0..n).map(|_| Atom::new(0.0)).collect::<Vec<_>>();
        Arc::new(Shared {
            patch: first.values.iter().map(|x| Atom::new(*x)).collect(),
            seen: d.iter().map(|x| Atom::new(*x)).collect(),
            epoch: AtomicUsize::new(0),
            panic: AtomicBool::new(false),
            sr: Atom::new(48_000.0),
            bpm: Atom::new(120.0),
            playing: AtomicBool::new(false),
            recent: [atoms(MEMORY), atoms(MEMORY)],
            recent_pos: AtomicUsize::new(0),
            events: (0..EVENTS).map(|_| [AtomicU64::new(0), AtomicU64::new(0)]).collect(),
            events_pos: AtomicUsize::new(0),
            meters: std::array::from_fn(|_| Atom::new(0.0)),
            view: atoms(48),
            place: Mutex::default(),
            title: Mutex::new((first.name.to_uppercase(), first.category.clone())),
            zoom: AtomicU32::new(20),
            most_zoom: AtomicU32::new(crate::window::ZOOMS.1),
            calm: AtomicBool::new(false),
            midi: AtomicU32::new(Midi::default() as u32),
            played: AtomicU32::new(0),
            key_known: AtomicBool::new(false),
            busy: AtomicBool::new(false),
            note: Mutex::new("PICK A CHARACTER, OR RANDOMISE".into()),
            history: Mutex::default(),
            jobs: Mutex::default(),
        })
    }
    pub fn values(&self) -> Values {
        std::array::from_fn(|i| self.patch[i].get())
    }
    pub fn set(&self, i: usize, v: f32) {
        self.patch[i].set(v.clamp(0.0, 1.0));
    }
    /// Replaces the whole patch. The host is deliberately not told.
    pub fn load(&self, v: &Values) {
        self.epoch.fetch_add(1, SeqCst);
        for (a, x) in self.patch.iter().zip(v) {
            a.set(*x);
        }
    }
    fn snapshot(&self) -> Snapshot {
        (self.values(), self.title.lock().map(|t| t.clone()).unwrap_or_default())
    }
    /// Call before changing something. `what` names the control for merging repeated nudges.
    pub fn checkpoint(&self, what: Option<usize>) {
        let now = std::time::Instant::now();
        let snap = self.snapshot();
        let Ok(mut h) = self.history.lock() else { return };
        let same = what.is_some() && h.last.is_some_and(|(p, t)| Some(p) == what && now - t < std::time::Duration::from_millis(700));
        h.last = what.map(|p| (p, now));
        if !same {
            h.redo.clear();
            h.undo.push(snap);
            if h.undo.len() > 100 {
                h.undo.remove(0);
            }
        }
    }
    /// Undo or redo. False if there was nothing to step to.
    pub fn step_history(&self, back: bool) -> bool {
        let now = self.snapshot();
        let Ok(mut h) = self.history.lock() else { return false };
        let h = &mut *h;
        let (from, to) = if back { (&mut h.undo, &mut h.redo) } else { (&mut h.redo, &mut h.undo) };
        let Some((v, title)) = from.pop() else { return false };
        to.push(now);
        h.last = None;
        self.load(&v);
        self.set_title(title);
        true
    }
    pub fn can_step(&self) -> (bool, bool) {
        self.history.lock().map(|h| (!h.undo.is_empty(), !h.redo.is_empty())).unwrap_or_default()
    }
    pub fn set_title(&self, t: (String, String)) {
        if let Ok(mut x) = self.title.lock() {
            *x = t;
        }
    }
    /// Puts a confident guess at the song's key into `v`, unless one has been chosen.
    pub fn guess_key(&self, v: &mut Values, audio: &[Vec<f32>; 2]) {
        if self.key_known.load(Relaxed) {
            return;
        }
        if let Some((k, scale, sure)) = photic_core::audition::find_key(audio, self.sr.get()) {
            if sure > 0.75 {
                v[P::Key as usize] = SPECS[P::Key as usize].norm(k as f32);
                v[P::Scale as usize] = SPECS[P::Scale as usize].norm(scale as f32);
            }
        }
    }
    /// Takes over a key played on a keyboard. The host is not told; safe on the audio thread.
    pub fn play_key(&self, k: f32) {
        self.set(P::Key as usize, SPECS[P::Key as usize].norm(k));
        self.key_known.store(true, Relaxed);
    }
    pub fn say(&self, s: impl Into<String>) {
        if let Ok(mut n) = self.note.lock() {
            *n = s.into();
        }
    }
    /// Copies host parameters that have moved since the last call into the patch.
    pub fn follow_host(&self, p: &HostParams) {
        for (i, h) in p.list.iter().enumerate() {
            let x = h.get();
            if x != self.seen[i].get() {
                self.seen[i].set(x);
                self.patch[i].set(x);
            }
        }
    }
    fn forget_host(&self, p: &HostParams) {
        for (i, h) in p.list.iter().enumerate() {
            self.seen[i].set(h.get());
        }
    }

    pub fn remember(&self, l: &[f32], r: &[f32]) {
        let mut at = self.recent_pos.load(Relaxed);
        for i in 0..l.len() {
            self.recent[0][at].set(l[i]);
            self.recent[1][at].set(r[i]);
            at = (at + 1) % MEMORY;
        }
        self.recent_pos.store(at, Release);
    }
    /// The last seconds of non-silent input, oldest first.
    pub fn recall(&self, seconds: f32) -> [Vec<f32>; 2] {
        let n = ((seconds * self.sr.get()) as usize).min(MEMORY);
        let at = self.recent_pos.load(Acquire);
        std::array::from_fn(|c| (0..n).map(|i| self.recent[c][(at + MEMORY - n + i) % MEMORY].get()).collect())
    }

    pub fn push_event(&self, e: &Event) {
        let at = self.events_pos.load(Relaxed);
        let a = (e.kind as u64) << 32 | e.pan.to_bits() as u64;
        let q = |x: f32, s: f32| ((x * s) as i32 as u16) as u64;
        let b = q(e.pitch, 256.0) | q(e.amp, 1000.0) << 16 | q(e.dur.min(30.0), 1000.0) << 32;
        self.events[at % EVENTS][0].store(a, Relaxed);
        self.events[at % EVENTS][1].store(b, Relaxed);
        self.events_pos.store(at + 1, Release);
    }
    pub fn events_seen(&self) -> usize {
        self.events_pos.load(Acquire)
    }
    /// Events since `from`, which is advanced.
    pub fn events_since(&self, from: &mut usize) -> Vec<Event> {
        let to = self.events_pos.load(Acquire);
        let start = (*from).max(to.saturating_sub(EVENTS / 2)).min(to);
        *from = to;
        (start..to)
            .map(|i| {
                let a = self.events[i % EVENTS][0].load(Relaxed);
                let b = self.events[i % EVENTS][1].load(Relaxed);
                Event {
                    kind: (a >> 32) as u8,
                    pan: f32::from_bits(a as u32),
                    pitch: (b as u16 as i16) as f32 / 256.0,
                    amp: ((b >> 16) as u16) as f32 / 1000.0,
                    dur: ((b >> 32) as u16) as f32 / 1000.0,
                }
            })
            .collect()
    }
    pub fn set_view(&self, v: &View) {
        for (i, x) in v.src.iter().enumerate() {
            self.view[i].set(*x);
        }
        let rest = [v.grains as f32, v.shatter_step as f32, v.seq_step[0] as f32, v.seq_step[1] as f32, (v.beat % 1024.0) as f32, v.gain_db, v.partials as f32, v.grid_step as f32, v.pattern as f32];
        for (i, x) in rest.iter().enumerate() {
            self.view[24 + i].set(*x);
        }
        for (i, x) in v.env.iter().flatten().enumerate() {
            self.view[36 + i].set(*x);
        }
    }
    pub fn view(&self) -> View {
        let g = |i: usize| self.view[i].get();
        View {
            src: std::array::from_fn(g),
            grains: g(24) as usize,
            shatter_step: g(25) as usize,
            seq_step: [g(26) as usize, g(27) as usize],
            beat: g(28) as f64,
            gain_db: g(29),
            partials: g(30) as usize,
            grid_step: g(31) as usize,
            pattern: g(32) as usize,
            env: std::array::from_fn(|i| [g(36 + 2 * i), g(37 + 2 * i)]),
        }
    }
}

pub enum HostParam {
    Float(FloatParam),
    Int(IntParam),
}
impl HostParam {
    pub fn get(&self) -> f32 {
        match self {
            HostParam::Float(p) => p.unmodulated_normalized_value(),
            HostParam::Int(p) => p.unmodulated_normalized_value(),
        }
    }
    pub fn ptr(&self) -> ParamPtr {
        match self {
            HostParam::Float(p) => p.as_ptr(),
            HostParam::Int(p) => p.as_ptr(),
        }
    }
}

pub struct HostParams {
    pub list: Vec<HostParam>,
    pub shared: Arc<Shared>,
}

impl HostParams {
    pub fn new(shared: Arc<Shared>) -> Self {
        let list = SPECS
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let show = move |n: f32| SPECS[i].show(n);
                // Structure is edited in the plugin; only sound parameters are worth automating.
                let hidden = s.id.starts_with("chain.")
                    || (GRID_BASE..SLOT_BASE).contains(&i)
                    || (s.id.starts_with("mod") && !s.id.ends_with(".amt"));
                if s.is_discrete() {
                    let (a, b) = s.int_range();
                    let p = IntParam::new(s.name.as_str(), s.default as i32, IntRange::Linear { min: a, max: b })
                        .with_value_to_string(Arc::new(move |v| show((v - a) as f32 / (b - a) as f32)))
                        .with_string_to_value(Arc::new(move |t| SPECS[i].parse(t).map(|n| a + (n * (b - a) as f32).round() as i32)));
                    HostParam::Int(if hidden { p.non_automatable() } else { p })
                } else {
                    HostParam::Float(
                        FloatParam::new(s.name.as_str(), s.default_norm(), FloatRange::Linear { min: 0.0, max: 1.0 })
                            .with_value_to_string(Arc::new(show))
                            .with_string_to_value(Arc::new(move |t| SPECS[i].parse(t))),
                    )
                }
            })
            .collect();
        HostParams { list, shared }
    }
}

// SAFETY: the pointers refer to `list`, which is never modified after construction and lives as
// long as the `Arc` the wrapper keeps.
unsafe impl Params for HostParams {
    fn param_map(&self) -> Vec<(String, ParamPtr, String)> {
        SPECS
            .iter()
            .zip(&self.list)
            .map(|(s, p)| (s.id.clone(), p.ptr(), format!("{:?}", s.module)))
            .collect()
    }
    fn serialize_fields(&self) -> BTreeMap<String, String> {
        let s = &self.shared;
        let (name, cat) = s.title.lock().map(|t| t.clone()).unwrap_or_default();
        let place = s.place.lock().ok().and_then(|p| p.clone());
        let mut f = BTreeMap::from([
            ("patch".into(), presets::to_text(&name, &cat, "saved with the project", &s.values())),
            ("zoom".into(), s.zoom.load(Relaxed).to_string()),
            ("key_known".into(), s.key_known.load(Relaxed).to_string()),
            ("midi".into(), s.midi.load(Relaxed).to_string()),
            ("calm".into(), s.calm.load(Relaxed).to_string()),
        ]);
        if let Some((cat, name)) = place {
            f.insert("place".into(), format!("{cat}|{name}"));
        }
        f
    }
    fn deserialize_fields(&self, f: &BTreeMap<String, String>) {
        let s = &self.shared;
        // Host parameters are restored before this is called and may be stale on purpose.
        self.shared.forget_host(self);
        let saved = f.get("patch").and_then(|t| presets::parse_saved(t).ok());
        match saved {
            Some(p) => {
                s.load(&p.values);
                if let Ok(mut t) = s.title.lock() {
                    *t = (p.name, p.category);
                }
            }
            None => s.load(&std::array::from_fn(|i| self.list[i].get())),
        }
        if let Ok(mut p) = s.place.lock() {
            *p = f.get("place").and_then(|p| p.split_once('|')).map(|(c, n)| (c.into(), n.into()));
        }
        if let Some(z) = f.get("zoom").and_then(|z| z.parse().ok()) {
            s.zoom.store(z, Relaxed);
        }
        s.key_known.store(f.get("key_known").is_some_and(|c| c == "true"), Relaxed);
        // Projects from before the choice existed played the notes.
        s.midi.store(f.get("midi").and_then(|m| m.parse().ok()).unwrap_or(Midi::default() as u32), Relaxed);
        s.calm.store(f.get("calm").is_some_and(|c| c == "true"), Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_patch_changes_stay_out_of_the_host_and_survive_saving() {
        let s = Shared::new();
        let p = HostParams::new(s.clone());
        let host = |p: &HostParams| p.list.iter().map(|h| h.get()).collect::<Vec<_>>();
        let before = host(&p);
        for preset in presets::FACTORY.iter() {
            s.checkpoint(None);
            s.load(&preset.values);
            s.set_title((preset.name.clone(), preset.category.clone()));
            s.follow_host(&p);
            assert_eq!(host(&p), before);
            assert_eq!(&s.values()[..], &preset.values[..], "{}", preset.name);

            // A saved project comes back the same although the host's values are stale.
            s.midi.store(1, Relaxed);
            let s2 = Shared::new();
            let p2 = HostParams::new(s2.clone());
            p2.deserialize_fields(&p.serialize_fields());
            s2.follow_host(&p2);
            for (i, (a, b)) in s.values().iter().zip(s2.values()).enumerate() {
                assert!((a - b).abs() < 2e-3, "{} {}: {a} {b}", preset.name, SPECS[i].id);
            }
            assert_eq!(s2.title.lock().unwrap().0, preset.name);
            assert_eq!(s2.midi.load(Relaxed), 1);
        }
        s.play_key(7.0);
        s.follow_host(&p);
        assert_eq!(SPECS[P::Key as usize].plain(s.values()[P::Key as usize]), 7.0);
        assert_eq!(host(&p), before);
        let last = s.values();
        s.step_history(true);
        assert_ne!(&s.values()[..], &last[..]);
        s.step_history(false);
        assert_eq!(&s.values()[..], &last[..]);
    }
}
