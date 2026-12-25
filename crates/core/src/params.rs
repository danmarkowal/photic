//! The single source of truth for every parameter.
//!
//! The engine, the host-facing parameters, the preset format and the UI are all driven from this
//! table. Values are stored normalized (0..1); [`Spec::plain`] converts to musical units.

use std::collections::HashMap;
use std::sync::LazyLock;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Lin(f32, f32),
    /// Exponential mapping, for frequencies and times. `min` must be > 0.
    Log(f32, f32),
    /// `min + (max-min) * n^exp`
    Pow(f32, f32, f32),
    Int(i32, i32),
    Choice(&'static [&'static str]),
    Bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    None,
    Pct,
    /// Percentage that is displayed with a sign.
    Bi,
    Hz,
    Ms,
    Sec,
    Db,
    Semi,
    X,
    Deg,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Module {
    Global,
    Shatter,
    Buffer,
    Grain,
    Spectral,
    Reson,
    Ring,
    Crush,
    Filter,
    Motion,
    Delay,
    Space,
    Color,
    Fx1,
    Fx2,
    Fx3,
    Fx4,
    Master,
    Mod,
    Grid,
}

/// The reorderable modules. The index is what the `chain.N` parameters store.
pub const CHAIN: [Module; 16] = [
    Module::Shatter,
    Module::Buffer,
    Module::Grain,
    Module::Spectral,
    Module::Reson,
    Module::Ring,
    Module::Crush,
    Module::Filter,
    Module::Motion,
    Module::Delay,
    Module::Space,
    Module::Color,
    Module::Fx1,
    Module::Fx2,
    Module::Fx3,
    Module::Fx4,
];
/// The order a new patch starts with.
pub const ORDER: [usize; 16] = [0, 1, 2, 12, 11, 3, 4, 5, 6, 13, 7, 8, 14, 9, 10, 15];
/// Where the four rack slots start in [`CHAIN`].
pub const FIRST_FX: usize = 12;
pub const N_FX: usize = 4;
pub const CHAIN_NAMES: [&str; 16] = [
    "SHATTER", "BUFFER", "GRAIN", "SPECTRAL", "RESON", "RING", "CRUSH", "FILTER", "MOTION",
    "DELAY", "SPACE", "COLOR", "FX 1", "FX 2", "FX 3", "FX 4",
];

#[derive(Clone, Debug)]
pub struct Spec {
    pub id: String,
    pub name: String,
    pub module: Module,
    pub kind: Kind,
    /// Default in plain units.
    pub default: f32,
    pub unit: Unit,
}

impl Spec {
    pub fn plain(&self, n: f32) -> f32 {
        let n = n.clamp(0.0, 1.0);
        match self.kind {
            Kind::Lin(a, b) => a + (b - a) * n,
            Kind::Log(a, b) => a * (b / a).powf(n),
            Kind::Pow(a, b, e) => a + (b - a) * n.powf(e),
            Kind::Int(a, b) => (a as f32 + (b - a) as f32 * n).round(),
            Kind::Choice(c) => (n * (c.len() - 1) as f32).round(),
            Kind::Bool => (n >= 0.5) as i32 as f32,
        }
    }
    pub fn norm(&self, p: f32) -> f32 {
        let n = match self.kind {
            Kind::Lin(a, b) => (p - a) / (b - a),
            Kind::Log(a, b) => (p.max(a) / a).ln() / (b / a).ln(),
            Kind::Pow(a, b, e) => ((p - a) / (b - a)).max(0.0).powf(1.0 / e),
            Kind::Int(a, b) => (p - a as f32) / (b - a) as f32,
            Kind::Choice(c) => p / (c.len() - 1) as f32,
            Kind::Bool => (p >= 0.5) as i32 as f32,
        };
        n.clamp(0.0, 1.0)
    }
    pub fn default_norm(&self) -> f32 {
        self.norm(self.default)
    }
    pub fn is_discrete(&self) -> bool {
        matches!(self.kind, Kind::Int(..) | Kind::Choice(_) | Kind::Bool)
    }
    pub fn int_range(&self) -> (i32, i32) {
        match self.kind {
            Kind::Int(a, b) => (a, b),
            Kind::Choice(c) => (0, c.len() as i32 - 1),
            Kind::Bool => (0, 1),
            _ => (0, 0),
        }
    }
    pub fn show(&self, n: f32) -> String {
        let p = self.plain(n);
        match self.kind {
            Kind::Choice(c) => return c[(p as usize).min(c.len() - 1)].to_string(),
            Kind::Bool => return if p > 0.5 { "ON" } else { "OFF" }.to_string(),
            _ => {}
        }
        let int = matches!(self.kind, Kind::Int(..));
        match self.unit {
            Unit::Pct => format!("{:.0}%", p * 100.0),
            Unit::Bi => format!("{:+.0}%", p * 100.0),
            Unit::Hz if p >= 1000.0 => format!("{:.2}kHz", p / 1000.0),
            Unit::Hz if p >= 100.0 => format!("{:.0}Hz", p),
            Unit::Hz => format!("{:.2}Hz", p),
            Unit::Ms if p >= 1000.0 => format!("{:.2}s", p / 1000.0),
            Unit::Ms if p >= 100.0 => format!("{:.0}ms", p),
            Unit::Ms => format!("{:.1}ms", p),
            Unit::Sec => format!("{:.2}s", p),
            Unit::Db => format!("{:+.1}dB", p),
            Unit::Semi if int => format!("{:+.0}st", p),
            Unit::Semi => format!("{:+.2}st", p),
            Unit::X => format!("{:.2}x", p),
            Unit::Deg => format!("{:.0}deg", p),
            Unit::None if int => format!("{:.0}", p),
            Unit::None => format!("{:.2}", p),
        }
    }
    /// Parses user or preset text: a choice name, on/off, or a number in the displayed unit.
    pub fn parse(&self, s: &str) -> Option<f32> {
        let s = s.trim();
        if let Kind::Choice(c) = self.kind {
            if let Some(i) = c.iter().position(|x| x.eq_ignore_ascii_case(s)) {
                return Some(self.norm(i as f32));
            }
            // Only a bare number may select by index; "HP_12" must not.
            s.parse::<f32>().ok()?;
        }
        if self.kind == Kind::Bool {
            match s.to_ascii_lowercase().as_str() {
                "on" | "1" | "true" => return Some(1.0),
                "off" | "0" | "false" => return Some(0.0),
                _ => return None,
            }
        }
        let low = s.to_ascii_lowercase();
        let cut = low
            .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == '+'))
            .unwrap_or(low.len());
        let v: f32 = low[..cut].parse().ok()?;
        let suffix = low[cut..].trim();
        let v = match (self.unit, suffix) {
            (Unit::Pct | Unit::Bi, "%") => v / 100.0,
            (Unit::Hz, "khz" | "k") => v * 1000.0,
            (Unit::Ms, "s") => v * 1000.0,
            _ => v,
        };
        Some(self.norm(v))
    }
}

pub const KEYS: &[&str] = &["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
pub const SCALES: &[&str] = &[
    "CHROMATIC", "MAJOR", "MINOR", "DORIAN", "PHRYGIAN", "LYDIAN", "MIXOLYD", "HARM MIN",
    "PENT MAJ", "PENT MIN", "BLUES", "WHOLE", "DIMIN", "HIRAJOSHI", "FIFTHS", "OCTAVES",
];
/// Note divisions; [`DIV_BEATS`] holds their lengths in quarter notes.
pub const DIVS: &[&str] = &[
    "4 BAR", "2 BAR", "1/1", "1/2D", "1/2", "1/2T", "1/4D", "1/4", "1/4T", "1/8D", "1/8", "1/8T",
    "1/16D", "1/16", "1/16T", "1/32", "1/32T", "1/64", "1/128",
];
pub const DIV_BEATS: &[f64] = &[
    16.0, 8.0, 4.0, 3.0, 2.0, 4.0 / 3.0, 1.5, 1.0, 2.0 / 3.0, 0.75, 0.5, 1.0 / 3.0, 0.375, 0.25,
    1.0 / 6.0, 0.125, 1.0 / 12.0, 0.0625, 0.03125,
];
/// `FREE` followed by every entry of [`DIVS`].
pub const SYNCS: &[&str] = &[
    "FREE", "4 BAR", "2 BAR", "1/1", "1/2D", "1/2", "1/2T", "1/4D", "1/4", "1/4T", "1/8D", "1/8",
    "1/8T", "1/16D", "1/16", "1/16T", "1/32", "1/32T", "1/64", "1/128",
];
/// Clocks for the random generators: `ONSET` re-rolls on every transient.
pub const RCLOCKS: &[&str] = &[
    "ONSET", "4 BAR", "2 BAR", "1/1", "1/2D", "1/2", "1/2T", "1/4D", "1/4", "1/4T", "1/8D", "1/8",
    "1/8T", "1/16D", "1/16", "1/16T", "1/32", "1/32T", "1/64", "1/128",
];
pub const LOOPS: &[&str] = &["ENDLESS", "SONG", "1/2 BAR", "1 BAR", "2 BARS", "4 BARS", "8 BARS"];
pub const LANES: &[&str] = &["A", "B", "SUM"];
pub const DIRS: &[&str] = &["FWD", "BACK", "PEND", "RAND"];
pub const WAVES: &[&str] = &[
    "SINE", "TRI", "RAMP", "FALL", "SQUARE", "STEP RND", "SMOOTH", "STAIR 4", "STAIR 8", "SIN DEC",
    "SIN ATK", "SNAP", "SNAP 2", "SIN FOLD", "TRI FOLD", "EUCLID 3", "EUCLID 5", "EUCLID 7", "RATCHET",
    "BOUNCE", "BUILD", "ZIGZAG", "ARP 8", "ARP 16", "SWEEP", "GATE 8",
];
/// Envelope shapes of the rack slots: every wave, then three that listen.
pub const SHAPES: &[&str] = &[
    "SINE", "TRI", "RAMP", "FALL", "SQUARE", "STEP RND", "SMOOTH", "STAIR 4", "STAIR 8", "SIN DEC",
    "SIN ATK", "SNAP", "SNAP 2", "SIN FOLD", "TRI FOLD", "EUCLID 3", "EUCLID 5", "EUCLID 7", "RATCHET",
    "BOUNCE", "BUILD", "ZIGZAG", "ARP 8", "ARP 16", "SWEEP", "GATE 8", "FOLLOW", "HIT", "NOTE",
];
pub const SNAPS: &[&str] = &["FREE", "SCALE", "CHORD"];
pub const PATTERNS: &[&str] = &["A", "B", "C", "D", "CYCLE", "RANDOM", "MIDI"];
pub const COLOR_MODES: &[&str] = &["NOTES", "COLOR", "PRISM", "SWARM", "INVERT", "BLOOM"];
pub const COLOR_NOTES: &[&str] = &["SCALE", "ROOT", "FIFTHS", "TRIAD", "SEVENTH", "NINTH", "ELEVENTH", "SUS", "SIX NINE"];
pub const FOCUS: &[&str] = &["FAST", "FINE", "LUSH"];
pub const SLOT_MODULES: &[&str] = &CHAIN_NAMES;
pub const HARMONY: &[&str] = &["SPREAD", "SCALE", "CHORD", "SEVENTH", "FIFTHS", "OCTAVES", "CLUSTER"];
pub const GRAIN_ENVS: &[&str] = &["HANN", "TRI", "PLUCK", "SWELL", "BLOCK"];
pub const SHAPERS: &[&str] = &["SHAPE", "FOLD", "GORGON", "CREEPER", "TUBE", "SHRED",
    "DIODE", "HARD", "FUZZ", "WRAP", "RECTIFY", "OCTAVE", "CHEBY", "STAIRS", "ZERO X", "PINCH", "BITWISE", "OVERKILL",
];
pub const RINGS: &[&str] = &["RING", "AM", "SHIFT", "FM SYNTH"];
pub const OSCS: &[&str] = &["SINE", "TRI", "SAW", "SQUARE"];
pub const FILTERS: &[&str] = &["LP 12", "LP 24", "BAND", "HP 12", "HP 24", "NOTCH", "VOWEL",
    "LADDER", "ACID", "MS-20", "COMB", "COMB -", "DUAL", "STEEP",
];
pub const MOTIONS: &[&str] = &["CHORUS", "FLANGER", "PHASER", "TAPE", "BARBER", "ENSEMBLE", "ROTARY", "TREMOLO", "CHORD FLG"];
pub const DYNS: &[&str] = &["OFF", "COMP", "GATE", "OTT", "SQUASH", "LIMIT", "OVERKILL"];
pub const ONOFF: &[&str] = &["OFF", "ON"];

pub const N_LFO: usize = 4;
pub const N_ENV: usize = 2;
pub const N_RND: usize = 4;
pub const N_SEQ: usize = 2;
pub const N_STEP: usize = 16;
pub const N_SLOT: usize = 12;

pub const SOURCES: &[&str] = &[
    "--", "LFO 1", "LFO 2", "LFO 3", "LFO 4", "ENV 1", "ENV 2", "RAND 1", "RAND 2", "RAND 3",
    "RAND 4", "SEQ 1", "SEQ 2", "X", "Y", "DIRT", "SPACE", "DRIFT", "BREAK", "ONSET",
    "KEYTRACK", "PATTERN", "GRID RND",
];

macro_rules! table {
    ($( $m:ident { $( $v:ident $id:literal $name:literal $k:expr, $d:expr, $u:ident; )* } )*) => {
        /// Fixed (non-array) parameters.
        #[allow(clippy::enum_variant_names)]
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        #[repr(usize)]
        pub enum P { $( $( $v, )* )* Count }
        fn fixed() -> Vec<Spec> {
            use Kind::*;
            vec![ $( $( Spec { id: $id.into(), name: $name.into(), module: Module::$m, kind: $k, default: $d, unit: Unit::$u }, )* )* ]
        }
    };
}

table! {
Global {
    Mix "mix" "Mix" Lin(0.0,1.0), 1.0, Pct;
    Out "out" "Output" Lin(-24.0,12.0), 0.0, Db;
    Key "key" "Key" Choice(KEYS), 0.0, None;
    Scale "scale" "Scale" Choice(SCALES), 2.0, None;
    Tonality "tonality" "Tonality" Lin(0.0,1.0), 1.0, Pct;
    Chaos "chaos" "Chaos" Lin(0.0,1.0), 0.5, Pct;
    X "x" "X" Lin(0.0,1.0), 0.5, Pct;
    Y "y" "Y" Lin(0.0,1.0), 0.5, Pct;
    M1 "m1" "Dirt" Lin(0.0,1.0), 0.0, Pct;
    M2 "m2" "Space" Lin(0.0,1.0), 0.0, Pct;
    M3 "m3" "Drift" Lin(0.0,1.0), 0.0, Pct;
    M4 "m4" "Break" Lin(0.0,1.0), 0.0, Pct;
    Seed "seed" "Seed" Int(0,999), 1.0, None;
    Loop "loop" "Random Loop" Choice(LOOPS), 0.0, None;
    Morph "morph" "A/B Morph" Lin(0.0,1.0), 0.0, Pct;
    LowKeep "lowkeep" "Keep Lows" Lin(0.0,400.0), 0.0, Hz;
    Duck "duck" "Duck" Lin(0.0,1.0), 0.0, Pct;
    Auto "autogain" "Auto Gain" Bool, 1.0, None;
}
Shatter {
    ShOn "sh.on" "Shatter On" Bool, 0.0, None;
    ShMix "sh.mix" "Shatter Mix" Lin(0.0,1.0), 1.0, Pct;
    ShLane "sh.lane" "Shatter Lane" Choice(LANES), 0.0, None;
    ShRate "sh.rate" "Step" Choice(DIVS), 10.0, None;
    ShProb "sh.prob" "Chance" Lin(0.0,1.0), 0.6, Pct;
    ShSize "sh.size" "Slice" Choice(DIVS), 15.0, None;
    ShVary "sh.vary" "Slice Vary" Lin(0.0,1.0), 0.5, Pct;
    ShPitch "sh.pitch" "Pitch Range" Lin(0.0,24.0), 12.0, Semi;
    ShDecay "sh.decay" "Fade" Lin(0.0,1.0), 0.2, Pct;
    ShPan "sh.pan" "Scatter" Lin(0.0,1.0), 0.3, Pct;
    ShSwing "sh.swing" "Shuffle" Lin(0.0,1.0), 0.0, Pct;
    ShSmooth "sh.smooth" "Smooth" Log(0.5,40.0), 3.0, Ms;
    ShRepeat "sh.repeat" "Repeat" Lin(0.0,1.0), 1.0, Pct;
    ShReverse "sh.reverse" "Reverse" Lin(0.0,1.0), 0.4, Pct;
    ShShift "sh.shift" "Shift" Lin(0.0,1.0), 0.4, Pct;
    ShStop "sh.stop" "Tape Stop" Lin(0.0,1.0), 0.15, Pct;
    ShJump "sh.jump" "Jump" Lin(0.0,1.0), 0.4, Pct;
    ShGate "sh.gate" "Chop" Lin(0.0,1.0), 0.2, Pct;
    ShZip "sh.zip" "Zip" Lin(0.0,1.0), 0.2, Pct;
    ShBuzz "sh.buzz" "Buzz" Lin(0.0,1.0), 0.0, Pct;
    ShStretch "sh.stretch" "Stretch" Lin(0.0,1.0), 0.0, Pct;
    ShScratch "sh.scratch" "Scratch" Lin(0.0,1.0), 0.0, Pct;
    ShSpin "sh.spin" "Spin Up" Lin(0.0,1.0), 0.0, Pct;
    ShFlip "sh.flip" "Pattern" Lin(0.0,1.0), 0.0, Pct;
    ShLen "sh.len" "Steps" Int(1,16), 16.0, None;
    ShDir "sh.dir" "Direction" Choice(DIRS), 0.0, None;
}
Buffer {
    BuOn "bu.on" "Buffer On" Bool, 0.0, None;
    BuMix "bu.mix" "Buffer Mix" Lin(0.0,1.0), 1.0, Pct;
    BuLane "bu.lane" "Buffer Lane" Choice(LANES), 0.0, None;
    BuSize "bu.size" "Size" Log(1.0,1000.0), 60.0, Ms;
    BuReps "bu.reps" "Repeats" Log(1.0,128.0), 4.0, None;
    BuRatio "bu.ratio" "Ratio" Lin(-2.0,2.0), 1.0, X;
    BuChaos "bu.chaos" "Size Chaos" Lin(0.0,1.0), 0.0, Pct;
    BuJump "bu.jump" "Pitch Chaos" Lin(0.0,24.0), 0.0, Semi;
    BuRev "bu.rev" "Reverse Odds" Lin(0.0,1.0), 0.0, Pct;
}
Grain {
    GrOn "gr.on" "Grain On" Bool, 0.0, None;
    GrMix "gr.mix" "Grain Mix" Lin(0.0,1.0), 1.0, Pct;
    GrLane "gr.lane" "Grain Lane" Choice(LANES), 0.0, None;
    GrSize "gr.size" "Size" Log(4.0,1000.0), 90.0, Ms;
    GrRate "gr.rate" "Density" Log(0.5,250.0), 24.0, Hz;
    GrSync "gr.sync" "Sync" Choice(SYNCS), 0.0, None;
    GrPos "gr.pos" "Offset" Pow(0.0,4000.0,2.0), 60.0, Ms;
    GrSpray "gr.spray" "Spray" Pow(0.0,4000.0,2.0), 200.0, Ms;
    GrPitch "gr.pitch" "Pitch" Lin(-24.0,24.0), 0.0, Semi;
    GrSpread "gr.spread" "Pitch Spread" Lin(0.0,24.0), 0.0, Semi;
    GrHarm "gr.harm" "Harmony" Choice(HARMONY), 1.0, None;
    GrDetune "gr.detune" "Detune" Lin(0.0,50.0), 4.0, None;
    GrRev "gr.rev" "Reverse" Lin(0.0,1.0), 0.0, Pct;
    GrWidth "gr.width" "Width" Lin(0.0,1.0), 0.8, Pct;
    GrEnv "gr.env" "Shape" Choice(GRAIN_ENVS), 0.0, None;
    GrStretch "gr.stretch" "Stretch" Lin(-1.0,2.0), 1.0, X;
    GrFreeze "gr.freeze" "Freeze" Bool, 0.0, None;
    GrFeed "gr.feed" "Feedback" Lin(0.0,0.95), 0.0, Pct;
    GrSizeC "gr.size_c" "Size Chaos" Lin(0.0,1.0), 0.2, Pct;
    GrTimeC "gr.time_c" "Time Chaos" Lin(0.0,1.0), 0.3, Pct;
    GrAmpC "gr.amp_c" "Level Chaos" Lin(0.0,1.0), 0.2, Pct;
}
Spectral {
    SpOn "sp.on" "Spectral On" Bool, 0.0, None;
    SpMix "sp.mix" "Spectral Mix" Lin(0.0,1.0), 1.0, Pct;
    SpLane "sp.lane" "Spectral Lane" Choice(LANES), 0.0, None;
    SpFreeze "sp.freeze" "Freeze" Lin(0.0,1.0), 0.0, Pct;
    SpSmear "sp.smear" "Smear" Lin(0.0,1.0), 0.0, Pct;
    SpGate "sp.gate" "Holes" Lin(0.0,1.0), 0.0, Pct;
    SpCrumble "sp.crumble" "Crumble" Lin(0.0,1.0), 0.0, Pct;
    SpScramble "sp.scramble" "Scramble" Lin(0.0,1.0), 0.0, Pct;
    SpShift "sp.shift" "Bin Shift" Lin(-1.0,1.0), 0.0, Bi;
    SpStretch "sp.stretch" "Bin Pitch" Lin(-24.0,24.0), 0.0, Semi;
    SpRate "sp.rate" "Clock" Choice(DIVS), 10.0, None;
}
Reson {
    ReOn "re.on" "Reson On" Bool, 0.0, None;
    ReMix "re.mix" "Reson Mix" Lin(0.0,1.0), 0.6, Pct;
    ReLane "re.lane" "Reson Lane" Choice(LANES), 0.0, None;
    ReOct "re.oct" "Octave" Int(1,6), 3.0, None;
    ReChord "re.chord" "Chord" Choice(HARMONY), 2.0, None;
    ReDecay "re.decay" "Decay" Log(0.03,12.0), 1.2, Sec;
    ReBright "re.bright" "Bright" Lin(0.0,1.0), 0.6, Pct;
    ReWide "re.wide" "Wide" Lin(0.0,1.0), 0.5, Pct;
    ReHop "re.hop" "Hop" Choice(SYNCS), 0.0, None;
    ReOdds "re.odds" "Hop Odds" Lin(0.0,1.0), 0.5, Pct;
    ReGlide "re.glide" "Glide" Log(1.0,2000.0), 8.0, Ms;
    ReOdd "re.odd" "Hollow" Lin(0.0,1.0), 0.0, Pct;
}
Ring {
    RiOn "ri.on" "Ring On" Bool, 0.0, None;
    RiMix "ri.mix" "Ring Mix" Lin(0.0,1.0), 0.6, Pct;
    RiLane "ri.lane" "Ring Lane" Choice(LANES), 0.0, None;
    RiMode "ri.mode" "Mode" Choice(RINGS), 0.0, None;
    RiFreq "ri.freq" "Carrier" Log(1.0,8000.0), 220.0, Hz;
    RiMod "ri.mod" "Mod Ratio" Log(0.125,16.0), 2.0, X;
    RiFm "ri.fm" "FM" Lin(0.0,1.0), 0.0, Pct;
    RiWave "ri.wave" "Wave" Choice(OSCS), 0.0, None;
    RiHop "ri.hop" "Hop" Choice(SYNCS), 0.0, None;
    RiRange "ri.range" "Hop Range" Lin(0.0,48.0), 12.0, Semi;
    RiNoise "ri.noise" "Noise" Lin(0.0,1.0), 0.0, Pct;
    RiWide "ri.wide" "Wide" Lin(0.0,1.0), 0.2, Pct;
}
Crush {
    CrOn "cr.on" "Crush On" Bool, 0.0, None;
    CrMix "cr.mix" "Crush Mix" Lin(0.0,1.0), 0.7, Pct;
    CrLane "cr.lane" "Crush Lane" Choice(LANES), 0.0, None;
    CrType "cr.type" "Type" Choice(SHAPERS), 0.0, None;
    CrDrive "cr.drive" "Drive" Lin(0.0,48.0), 0.0, Db;
    CrBias "cr.bias" "Bias" Lin(-1.0,1.0), 0.0, Bi;
    CrRate "cr.rate" "Downsample" Log(1.0,64.0), 1.0, X;
    CrBits "cr.bits" "Bits" Lin(1.0,16.0), 16.0, None;
    CrJit "cr.jit" "Clock Jitter" Lin(0.0,1.0), 0.0, Pct;
    CrTone "cr.tone" "Tone" Log(500.0,20000.0), 20000.0, Hz;
}
Filter {
    FiOn "fi.on" "Filter On" Bool, 0.0, None;
    FiMix "fi.mix" "Filter Mix" Lin(0.0,1.0), 1.0, Pct;
    FiLane "fi.lane" "Filter Lane" Choice(LANES), 0.0, None;
    FiType "fi.type" "Type" Choice(FILTERS), 1.0, None;
    FiCut "fi.cut" "Cutoff" Log(20.0,20000.0), 4000.0, Hz;
    FiRes "fi.res" "Resonance" Lin(0.0,1.0), 0.25, Pct;
    FiSplit "fi.split" "L/R Split" Lin(-1.0,1.0), 0.0, Bi;
    FiVow "fi.vow" "Vowel" Lin(0.0,4.0), 0.0, None;
}
Motion {
    MoOn "mo.on" "Motion On" Bool, 0.0, None;
    MoMix "mo.mix" "Motion Mix" Lin(0.0,1.0), 0.5, Pct;
    MoLane "mo.lane" "Motion Lane" Choice(LANES), 0.0, None;
    MoType "mo.type" "Type" Choice(MOTIONS), 0.0, None;
    MoRate "mo.rate" "Rate" Log(0.02,30.0), 0.4, Hz;
    MoDepth "mo.depth" "Depth" Lin(0.0,1.0), 0.5, Pct;
    MoFeed "mo.feed" "Feedback" Lin(-0.95,0.95), 0.0, Bi;
    MoCenter "mo.center" "Center" Lin(0.0,1.0), 0.4, Pct;
}
Delay {
    DeOn "de.on" "Delay On" Bool, 0.0, None;
    DeMix "de.mix" "Delay Mix" Lin(0.0,1.0), 0.4, Pct;
    DeLane "de.lane" "Delay Lane" Choice(LANES), 0.0, None;
    DeSync "de.sync" "Sync" Choice(SYNCS), 10.0, None;
    DeTime "de.time" "Time" Log(1.0,2000.0), 250.0, Ms;
    DeFeed "de.feed" "Feedback" Lin(0.0,1.05), 0.45, Pct;
    DeSep "de.sep" "Separation" Lin(0.0,1.0), 0.0, Pct;
    DePing "de.ping" "Ping Pong" Lin(0.0,1.0), 0.5, Pct;
    DeStut "de.stut" "Stutter" Lin(0.0,1.0), 0.0, Pct;
    DeStSize "de.st_size" "Stutter Size" Log(0.01,1.0), 0.25, Pct;
    DeStSpeed "de.st_speed" "Stutter Speed" Lin(0.0,4.0), 1.0, X;
    DeStRev "de.st_rev" "Stutter Rev" Bool, 0.0, None;
    DePitch "de.pitch" "Pitch" Lin(-24.0,24.0), 0.0, Semi;
    DePitchM "de.pitch_mix" "Pitch Mix" Lin(0.0,1.0), 0.0, Pct;
    DeDamp "de.damp" "Damp" Log(200.0,20000.0), 7000.0, Hz;
    DeLow "de.low" "Low Cut" Log(20.0,2000.0), 90.0, Hz;
    DeModR "de.mod_rate" "Mod Rate" Log(0.05,6000.0), 0.5, Hz;
    DeModD "de.mod_depth" "Mod Depth" Lin(0.0,1.0), 0.05, Pct;
    DeWarp "de.warp" "Time Warp" Lin(0.0,1.0), 0.0, Pct;
    DeWarpR "de.warp_rate" "Warp Clock" Choice(DIVS), 7.0, None;
}
Space {
    SpaOn "rv.on" "Space On" Bool, 0.0, None;
    SpaMix "rv.mix" "Space Mix" Lin(0.0,1.0), 0.3, Pct;
    SpaLane "rv.lane" "Space Lane" Choice(LANES), 0.0, None;
    SpaSize "rv.size" "Size" Lin(0.0,1.0), 0.6, Pct;
    SpaDecay "rv.decay" "Decay" Log(0.2,40.0), 3.0, Sec;
    SpaDamp "rv.damp" "Damp" Log(500.0,20000.0), 6500.0, Hz;
    SpaLow "rv.low" "Low Cut" Log(20.0,1500.0), 180.0, Hz;
    SpaPre "rv.pre" "Predelay" Lin(0.0,250.0), 10.0, Ms;
    SpaMod "rv.mod" "Drift" Lin(0.0,1.0), 0.3, Pct;
    SpaShim "rv.shim" "Shimmer" Lin(0.0,1.0), 0.0, Pct;
    SpaShimP "rv.shim_pitch" "Shimmer Pitch" Int(-24,24), 12.0, Semi;
    SpaWidth "rv.width" "Width" Lin(0.0,1.0), 1.0, Pct;
    SpaFreeze "rv.freeze" "Freeze" Bool, 0.0, None;
}
Color {
    CoOn "co.on" "Color On" Bool, 0.0, None;
    CoMix "co.mix" "Color Mix" Lin(0.0,1.0), 1.0, Pct;
    CoLane "co.lane" "Color Lane" Choice(LANES), 0.0, None;
    CoMode "co.mode" "Mode" Choice(COLOR_MODES), 1.0, None;
    CoNotes "co.notes" "Notes" Choice(COLOR_NOTES), 5.0, None;
    CoFocus "co.focus" "Focus" Choice(FOCUS), 1.0, None;
    CoAmt "co.amt" "Strength" Lin(0.0,1.0), 1.0, Pct;
    CoThr "co.thr" "Threshold" Lin(0.0,1.0), 0.0, Semi;
    CoFeel "co.feel" "Feel" Lin(0.0,1.0), 0.0, Pct;
    CoGlide "co.glide" "Glide" Pow(0.0,2000.0,2.0), 30.0, Ms;
    CoPure "co.pure" "Purify" Lin(0.0,1.0), 0.5, Pct;
    CoElec "co.elec" "Electrify" Lin(0.0,1.0), 0.0, Pct;
    CoShift "co.shift" "Shift" Lin(-24.0,24.0), 0.0, Semi;
    CoForm "co.form" "Formant" Lin(-24.0,24.0), 0.0, Semi;
    CoGamma "co.gamma" "Contrast" Lin(-1.0,1.0), 0.0, Bi;
    CoSust "co.sust" "Sustain" Lin(0.0,1.0), 0.0, Pct;
    CoWide "co.wide" "Wide" Lin(0.0,1.0), 0.4, Pct;
    CoTrans "co.trans" "Punch" Lin(0.0,1.0), 0.3, Pct;
    CoFloor "co.floor" "Floor" Log(20.0,1000.0), 60.0, Hz;
    CoCeil "co.ceil" "Ceiling" Log(1000.0,20000.0), 16000.0, Hz;
    CoHop "co.hop" "Chord Hop" Choice(SYNCS), 0.0, None;
    CoOdds "co.odds" "Hop Odds" Lin(0.0,1.0), 0.6, Pct;
}
Grid {
    GdOn "grid.on" "Grid On" Bool, 0.0, None;
    GdRate "grid.rate" "Grid Step" Choice(DIVS), 13.0, None;
    GdLen "grid.len" "Grid Steps" Int(1,32), 32.0, None;
    GdMode "grid.mode" "Grid Pattern" Choice(PATTERNS), 0.0, None;
    GdHold "grid.hold" "Pattern Length" Choice(DIVS), 2.0, None;
    GdSwing "grid.swing" "Grid Shuffle" Lin(0.0,1.0), 0.0, Pct;
    GdFade "grid.fade" "Grid Smooth" Log(0.5,60.0), 3.0, Ms;
}
Master {
    MaWidth "ma.width" "Stereo Width" Lin(0.0,2.0), 1.0, Pct;
    MaMono "ma.mono" "Mono Below" Lin(0.0,400.0), 100.0, Hz;
    MaLow "ma.low" "Low" Lin(-18.0,18.0), 0.0, Db;
    MaMid "ma.mid" "Mid" Lin(-18.0,18.0), 0.0, Db;
    MaMidF "ma.midf" "Mid Freq" Log(200.0,8000.0), 1000.0, Hz;
    MaHigh "ma.high" "High" Lin(-18.0,18.0), 0.0, Db;
    MaDyn "ma.dyn" "Dynamics" Choice(DYNS), 0.0, None;
    MaThr "ma.thr" "Threshold" Lin(-60.0,0.0), -24.0, Db;
    MaRatio "ma.ratio" "Ratio" Log(1.0,20.0), 4.0, X;
    MaAtt "ma.att" "Attack" Log(0.1,100.0), 5.0, Ms;
    MaRel "ma.rel" "Release" Log(5.0,1000.0), 90.0, Ms;
}
}

pub const F: usize = P::Count as usize;
pub const LFO_STRIDE: usize = 4;
pub const ENV_STRIDE: usize = 3;
pub const RND_STRIDE: usize = 3;
pub const SEQ_STRIDE: usize = 4 + N_STEP;
pub const SLOT_STRIDE: usize = 4;

pub const CHAIN_BASE: usize = F;
pub const STEP_BASE: usize = CHAIN_BASE + CHAIN.len();
pub const LFO_BASE: usize = STEP_BASE + N_STEP;
pub const ENV_BASE: usize = LFO_BASE + N_LFO * LFO_STRIDE;
pub const RND_BASE: usize = ENV_BASE + N_ENV * ENV_STRIDE;
pub const SEQ_BASE: usize = RND_BASE + N_RND * RND_STRIDE;
pub const RACK_BASE: usize = SEQ_BASE + N_SEQ * SEQ_STRIDE;
pub const GRID_BASE: usize = RACK_BASE + N_FX * RACK_STRIDE;
pub const SLOT_BASE: usize = GRID_BASE + N_PAT * CHAIN.len() * 2;
pub const N_PARAMS: usize = SLOT_BASE + N_SLOT * SLOT_STRIDE;
/// Fields of a rack slot; see [`rack`].
pub const RACK_STRIDE: usize = 15;
pub const N_PAT: usize = 4;
pub const N_GRID: usize = 32;

/// Which module the `chain.i` position holds.
pub const fn chain(i: usize) -> usize {
    CHAIN_BASE + i
}
/// Per-step chance multiplier of the Shatter trigger sequencer.
pub const fn step(i: usize) -> usize {
    STEP_BASE + i
}
/// field: 0 rate, 1 sync, 2 wave, 3 pulse width
pub const fn lfo(i: usize, field: usize) -> usize {
    LFO_BASE + i * LFO_STRIDE + field
}
/// field: 0 sensitivity, 1 attack, 2 release
pub const fn env(i: usize, field: usize) -> usize {
    ENV_BASE + i * ENV_STRIDE + field
}
/// field: 0 clock (ONSET = on transients), 1 smooth, 2 odds
pub const fn rnd(i: usize, field: usize) -> usize {
    RND_BASE + i * RND_STRIDE + field
}
/// field: 0 rate, 1 length, 2 direction, 3 glide, 4.. steps
pub const fn seq(i: usize, field: usize) -> usize {
    SEQ_BASE + i * SEQ_STRIDE + field
}
/// field: 0 source, 1 destination, 2 depth, 3 via
pub const fn slot(i: usize, field: usize) -> usize {
    SLOT_BASE + i * SLOT_STRIDE + field
}

/// field: 0 on, 1 mix, 2 lane, 3 type, 4 to 6 knobs, 7 tone, 8 level, 9 pan, 10 shape, 11 sync,
/// 12 rate, 13 envelope amount, 14 snap
pub const fn rack(i: usize, field: usize) -> usize {
    RACK_BASE + i * RACK_STRIDE + field
}
/// Sixteen steps of the effect grid as a bit mask; `half` 0 holds the first sixteen.
pub const fn grid(pattern: usize, module: usize, half: usize) -> usize {
    GRID_BASE + (pattern * CHAIN.len() + module) * 2 + half
}
pub fn grid_bits(v: &Values, pattern: usize, module: usize) -> u32 {
    let g = |h: usize| (v[grid(pattern, module, h)] * 65535.0).round() as u32;
    g(0) | g(1) << 16
}
pub fn set_grid_bits(v: &mut Values, pattern: usize, module: usize, bits: u32) {
    v[grid(pattern, module, 0)] = (bits & 0xffff) as f32 / 65535.0;
    v[grid(pattern, module, 1)] = (bits >> 16) as f32 / 65535.0;
}

/// The `on` parameter of a chain module; `mix` and `lane` directly follow it.
pub const fn on_param(m: Module) -> usize {
    (match m {
        Module::Shatter => P::ShOn,
        Module::Buffer => P::BuOn,
        Module::Grain => P::GrOn,
        Module::Spectral => P::SpOn,
        Module::Reson => P::ReOn,
        Module::Ring => P::RiOn,
        Module::Crush => P::CrOn,
        Module::Filter => P::FiOn,
        Module::Motion => P::MoOn,
        Module::Delay => P::DeOn,
        Module::Color => P::CoOn,
        Module::Fx1 => return rack(0, 0),
        Module::Fx2 => return rack(1, 0),
        Module::Fx3 => return rack(2, 0),
        Module::Fx4 => return rack(3, 0),
        _ => P::SpaOn,
    }) as usize
}

/// Parameters the modulation matrix can target, by index into [`SPECS`]. Position 0 is "none".
pub static DESTS: LazyLock<Vec<usize>> = LazyLock::new(|| {
    let mut v = vec![usize::MAX];
    let skip = [P::Out, P::X, P::Y, P::M1, P::M2, P::M3, P::M4, P::MaAtt, P::MaRel];
    v.extend((0..F).filter(|&i| {
        !specs_raw()[i].is_discrete() && !skip.iter().any(|s| *s as usize == i)
    }));
    v.extend((RACK_BASE..GRID_BASE).filter(|&i| !specs_raw()[i].is_discrete()));
    for i in 0..N_LFO {
        v.push(lfo(i, 0));
        v.push(lfo(i, 3));
    }
    v
});
static DEST_NAMES: LazyLock<&'static [&'static str]> = LazyLock::new(|| {
    let names: Vec<&'static str> = DESTS
        .iter()
        .map(|&i| {
            if i == usize::MAX {
                "--"
            } else {
                &*Box::leak(specs_raw()[i].id.clone().into_boxed_str())
            }
        })
        .collect();
    Box::leak(names.into_boxed_slice())
});

fn specs_raw() -> &'static Vec<Spec> {
    static RAW: LazyLock<Vec<Spec>> = LazyLock::new(|| {
        let mut v = fixed();
        let mut add = |id: String, name: String, module, kind, default, unit| {
            v.push(Spec { id, name, module, kind, default, unit })
        };
        use Kind::*;
        for i in 0..CHAIN.len() {
            add(format!("chain.{}", i + 1), format!("Chain Slot {}", i + 1), Module::Global, Choice(SLOT_MODULES), ORDER[i] as f32, Unit::None);
        }
        for i in 0..N_STEP {
            add(format!("sh.s{}", i + 1), format!("Shatter Step {}", i + 1), Module::Shatter, Lin(0.0, 1.0), 1.0, Unit::Pct);
        }
        for i in 1..=N_LFO {
            add(format!("lfo{i}.rate"), format!("LFO {i} Rate"), Module::Mod, Log(0.01, 40.0), 0.3 * i as f32, Unit::Hz);
            add(format!("lfo{i}.sync"), format!("LFO {i} Sync"), Module::Mod, Choice(SYNCS), 0.0, Unit::None);
            add(format!("lfo{i}.wave"), format!("LFO {i} Wave"), Module::Mod, Choice(WAVES), 0.0, Unit::None);
            add(format!("lfo{i}.pw"), format!("LFO {i} Width"), Module::Mod, Lin(0.02, 0.98), 0.5, Unit::Pct);
        }
        for i in 1..=N_ENV {
            add(format!("env{i}.sens"), format!("Env {i} Sensitivity"), Module::Mod, Lin(-12.0, 36.0), 9.0, Unit::Db);
            add(format!("env{i}.att"), format!("Env {i} Attack"), Module::Mod, Log(0.1, 500.0), 3.0, Unit::Ms);
            add(format!("env{i}.rel"), format!("Env {i} Release"), Module::Mod, Log(5.0, 4000.0), 150.0, Unit::Ms);
        }
        for i in 1..=N_RND {
            add(format!("rnd{i}.sync"), format!("Random {i} Clock"), Module::Mod, Choice(RCLOCKS), 8.0 + i as f32, Unit::None);
            add(format!("rnd{i}.smooth"), format!("Random {i} Smooth"), Module::Mod, Lin(0.0, 1.0), 0.1, Unit::Pct);
            add(format!("rnd{i}.odds"), format!("Random {i} Odds"), Module::Mod, Lin(0.0, 1.0), 1.0, Unit::Pct);
        }
        for i in 1..=N_SEQ {
            add(format!("seq{i}.rate"), format!("Seq {i} Rate"), Module::Mod, Choice(DIVS), 13.0, Unit::None);
            add(format!("seq{i}.len"), format!("Seq {i} Length"), Module::Mod, Int(1, 16), 16.0, Unit::None);
            add(format!("seq{i}.dir"), format!("Seq {i} Direction"), Module::Mod, Choice(DIRS), 0.0, Unit::None);
            add(format!("seq{i}.glide"), format!("Seq {i} Glide"), Module::Mod, Lin(0.0, 1.0), 0.0, Unit::Pct);
            for s in 1..=N_STEP {
                add(format!("seq{i}.{s}"), format!("Seq {i} Step {s}"), Module::Mod, Lin(0.0, 1.0), 0.0, Unit::Pct);
            }
        }
        use crate::fx::Fx;
        /// What the slots hold before anything is chosen.
        const START: [Fx; N_FX] = [Fx::Pattern, Fx::ChordFlange, Fx::SCascade, Fx::PingPong];
        for i in 0..N_FX {
            let m = CHAIN[FIRST_FX + i];
            let j = i + 1;
            let mut f = |id: &str, name: &str, kind, d, unit| add(format!("f{j}.{id}"), format!("FX {j} {name}"), m, kind, d, unit);
            f("on", "On", Bool, 0.0, Unit::None);
            f("mix", "Mix", Lin(0.0, 1.0), 1.0, Unit::Pct);
            f("lane", "Lane", Choice(LANES), 0.0, Unit::None);
            f("type", "Effect", Choice(crate::fx::NAMES), START[i] as usize as f32, Unit::None);
            let k = crate::fx::FX[START[i] as usize].knobs;
            f("a", "Knob A", Lin(0.0, 1.0), k[0].start, Unit::Pct);
            f("b", "Knob B", Lin(0.0, 1.0), k[1].start, Unit::Pct);
            f("c", "Knob C", Lin(0.0, 1.0), k[2].start, Unit::Pct);
            f("tone", "Tilt", Lin(-1.0, 1.0), 0.0, Unit::Bi);
            f("level", "Level", Lin(-24.0, 24.0), 0.0, Unit::Db);
            f("pan", "Pan", Lin(-1.0, 1.0), 0.0, Unit::Bi);
            f("shape", "Envelope", Choice(SHAPES), 3.0, Unit::None);
            f("sync", "Env Sync", Choice(SYNCS), 8.0, Unit::None);
            f("rate", "Env Rate", Log(0.05, 40.0), 1.0, Unit::Hz);
            f("amt", "Env Amount", Lin(-1.0, 1.0), 0.0, Unit::Bi);
            f("snap", "Snap", Choice(SNAPS), 0.0, Unit::None);
        }
        for p in 0..N_PAT {
            for m in 0..CHAIN.len() {
                for h in 0..2 {
                    let (l, n) = (["a", "b", "c", "d"][p], CHAIN_NAMES[m]);
                    let id = format!("grid.{l}.{}.{}", n.to_lowercase().replace(' ', ""), h + 1);
                    add(id, format!("Grid {} {n} {}", PATTERNS[p], h + 1), Module::Grid, Int(0, 65535), 65535.0, Unit::None);
                }
            }
        }
        v
    });
    &RAW
}

/// Every parameter, indexable with `P as usize` or the index helpers.
pub static SPECS: LazyLock<Vec<Spec>> = LazyLock::new(|| {
    let mut v = specs_raw().clone();
    for i in 1..=N_SLOT {
        let mut add = |f: &str, name: &str, kind, unit| {
            v.push(Spec { id: format!("mod{i}.{f}"), name: format!("Mod {i} {name}"), module: Module::Mod, kind, default: 0.0, unit })
        };
        add("src", "Source", Kind::Choice(SOURCES), Unit::None);
        add("dst", "Target", Kind::Choice(*DEST_NAMES), Unit::None);
        add("amt", "Amount", Kind::Lin(-1.0, 1.0), Unit::Bi);
        add("via", "Via", Kind::Choice(SOURCES), Unit::None);
    }
    assert_eq!(v.len(), N_PARAMS);
    v
});

pub static BY_ID: LazyLock<HashMap<&'static str, usize>> =
    LazyLock::new(|| SPECS.iter().enumerate().map(|(i, s)| (s.id.as_str(), i)).collect());

/// Normalized values for every parameter.
pub type Values = [f32; N_PARAMS];

pub fn defaults() -> Values {
    std::array::from_fn(|i| SPECS[i].default_norm())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_values_round_trip() {
        assert_eq!(BY_ID.len(), N_PARAMS);
        for s in SPECS.iter() {
            for i in 0..=20 {
                let n = i as f32 / 20.0;
                let p = s.plain(n);
                assert!((s.plain(s.norm(p)) - p).abs() <= 1e-3 * p.abs().max(1.0), "{}", s.id);
            }
            assert!(s.parse(&s.show(s.default_norm())).is_some(), "{} {}", s.id, s.show(s.default_norm()));
        }
        assert_eq!(SYNCS.len(), DIVS.len() + 1);
        assert_eq!(DIVS.len(), DIV_BEATS.len());
        assert_eq!(SPECS[seq(1, 4)].id, "seq2.1");
        assert_eq!(SPECS[slot(0, 0)].id, "mod1.src");
    }
}
