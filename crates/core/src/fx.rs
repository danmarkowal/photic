//! The catalogue of effects a rack slot can load: what each knob means, where it starts and which
//! part of its range is worth rolling at random. The sound itself is in [`crate::dsp::rack`].
use crate::dsp::tune;
use crate::params::{DIVS, DIV_BEATS, SHAPERS};

/// How a rack knob's 0..1 turns into something meaningful.
#[derive(Clone, Copy, Debug)]
pub enum Unit {
    Unused,
    Pct,
    Bi,
    /// MIDI note 12 to 132, shown as a frequency.
    Note,
    /// Logarithmic from, to.
    Hz(f32, f32),
    Ms(f32, f32),
    Sec(f32, f32),
    X(f32, f32),
    /// Plus or minus this many semitones.
    Semi(f32),
    Db(f32, f32),
    Int(i32, i32),
    /// Musical divisions, long to short.
    Div,
    List(&'static [&'static str]),
}
/// Indices into [`DIVS`] offered by [`Unit::Div`].
pub const RACK_DIVS: [usize; 13] = [0, 1, 2, 4, 5, 7, 8, 10, 11, 13, 14, 15, 17];

impl Unit {
    /// `n` in 0..1. Divisions come out in beats, notes as MIDI notes, lists as an index.
    pub fn plain(&self, n: f32) -> f32 {
        let n = n.clamp(0.0, 1.0);
        match *self {
            Unit::Unused | Unit::Pct => n,
            Unit::Bi => n * 2.0 - 1.0,
            Unit::Note => 12.0 + n * 120.0,
            Unit::Hz(a, b) | Unit::Ms(a, b) | Unit::Sec(a, b) | Unit::X(a, b) => a * (b / a).powf(n),
            Unit::Semi(r) => (n * 2.0 - 1.0) * r,
            Unit::Db(a, b) => a + (b - a) * n,
            Unit::Int(a, b) => (a as f32 + (b - a) as f32 * n).round(),
            Unit::Div => DIV_BEATS[RACK_DIVS[(n * (RACK_DIVS.len() - 1) as f32).round() as usize]] as f32,
            Unit::List(l) => (n * (l.len() - 1) as f32).round(),
        }
    }
    pub fn show(&self, n: f32) -> String {
        let p = self.plain(n);
        let hz = |f: f32| if f >= 1000.0 { format!("{:.2}kHz", f / 1000.0) } else if f >= 100.0 { format!("{f:.0}Hz") } else { format!("{f:.1}Hz") };
        match *self {
            Unit::Unused => "--".into(),
            Unit::Pct => format!("{:.0}%", p * 100.0),
            Unit::Bi => format!("{:+.0}%", p * 100.0),
            Unit::Note => hz(tune::hz(p)),
            Unit::Hz(..) => hz(p),
            Unit::Ms(..) if p >= 100.0 => format!("{p:.0}ms"),
            Unit::Ms(..) => format!("{p:.1}ms"),
            Unit::Sec(..) => format!("{p:.2}s"),
            Unit::X(..) => format!("{p:.2}x"),
            Unit::Semi(_) => format!("{p:+.1}st"),
            Unit::Db(..) => format!("{p:+.1}dB"),
            Unit::Int(..) => format!("{p:.0}"),
            Unit::Div => DIVS[RACK_DIVS[(n.clamp(0.0, 1.0) * (RACK_DIVS.len() - 1) as f32).round() as usize]].into(),
            Unit::List(l) => l[(p as usize).min(l.len() - 1)].into(),
        }
    }
    /// The inverse of [`Unit::show`], for preset text: `f1.a:440`, `f1.b:1/8`, `f1.c:REVERSE`.
    pub fn parse(&self, s: &str) -> Option<f32> {
        let s = s.trim().replace('_', " ");
        let steps = match *self {
            Unit::List(l) => l.iter().position(|x| x.eq_ignore_ascii_case(&s)).map(|i| i as f32 / (l.len() - 1).max(1) as f32),
            Unit::Div => RACK_DIVS.iter().position(|i| DIVS[*i].eq_ignore_ascii_case(&s)).map(|i| i as f32 / (RACK_DIVS.len() - 1) as f32),
            _ => None,
        };
        if steps.is_some() {
            return steps;
        }
        let x: f32 = s.parse().ok()?;
        let n = match *self {
            Unit::Unused | Unit::Pct => x,
            Unit::Bi => x * 0.5 + 0.5,
            Unit::Note => (tune::note(x) - 12.0) / 120.0,
            Unit::Hz(a, b) | Unit::Ms(a, b) | Unit::Sec(a, b) | Unit::X(a, b) => (x.clamp(a.min(b), a.max(b)) / a).ln() / (b / a).ln(),
            Unit::Semi(r) => (x / r) * 0.5 + 0.5,
            Unit::Db(a, b) => (x - a) / (b - a),
            Unit::Int(a, b) => (x - a as f32) / (b - a) as f32,
            Unit::Div | Unit::List(_) => return None,
        };
        Some(n.clamp(0.0, 1.0))
    }
    /// Whether snapping to the scale means something here.
    pub fn pitched(&self) -> bool {
        matches!(self, Unit::Note | Unit::Semi(_))
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Knob {
    pub name: &'static str,
    pub unit: Unit,
    /// Start value and the range used when rolling, all 0..1.
    pub start: f32,
    pub lo: f32,
    pub hi: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Info {
    pub name: &'static str,
    pub group: Group,
    pub about: &'static str,
    /// Level correction in dB, measured with `lab fx`.
    pub trim: f32,
    pub knobs: [Knob; 3],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Filter,
    Pitch,
    Dirt,
    Time,
    Echo,
    Spectral,
    Level,
}
pub const GROUPS: [(Group, &str); 7] = [
    (Group::Filter, "FILTERS"), (Group::Pitch, "PITCH AND MOTION"), (Group::Dirt, "DIRT"), (Group::Time, "TIME"),
    (Group::Echo, "ECHO AND SPACE"), (Group::Spectral, "SPECTRAL"), (Group::Level, "LEVEL"),
];

pub const LOOP_PATTERNS: &[&str] = &[
    "REGULAR", "BACKWARD", "ONE REV", "TWO REV", "LONG REV", "GET FAST", "GET SLOW", "WONKY", "WONKY 2",
    "CLIMB", "FALL", "PING PONG", "HALVES", "TRIPLETS",
];
pub const RHYTHMS: &[&str] = &[
    "EIGHTHS", "OFFBEAT", "TRESILLO", "CLAVE", "GALLOP", "SIXTEENTHS", "FIVE", "SEVEN", "ELEVEN", "STUTTER", "HALVES",
    "TRANCE", "BROKEN", "SPARSE", "ROLL", "MORSE",
];
/// Steps of [`RHYTHMS`], first step in the lowest bit.
pub const RHYTHM_BITS: [u16; 16] = [
    0x5555, 0x4444, 0x4949, 0x2449, 0xDDDD, 0xFFFF, 0x1249, 0x5295, 0xDB6D, 0xF0F7, 0x0F0F, 0xB6DB, 0x9E25, 0x0441, 0xFE11, 0x2D17,
];
const CRUSH: &[&str] = &["FLAT", "PROGRESS", "MU LAW", "CLIPPED"];
const CHORDS: &[&str] = &["TRIAD", "SEVENTH", "FIFTHS", "OCTAVES", "CLUSTER", "WIDE"];
const SPREADS: &[&str] = &["RISING", "FALLING", "RANDOM", "ZIGZAG"];
const SCRATCHES: &[&str] = &["SMOOTH", "BABY", "CHIRP", "TEAR", "RANDOM"];
const PANS: &[&str] = &["BALANCE", "ROTATE", "SPIN MID"];
const SPEEDS: &[&str] = &["1/1", "3/4", "2/3", "1/2", "1/3", "1/4", "1/6", "1/8"];

const fn k(name: &'static str, unit: Unit, start: f32, lo: f32, hi: f32) -> Knob {
    Knob { name, unit, start, lo, hi }
}
const NONE: Knob = k("", Unit::Unused, 0.5, 0.5, 0.5);

macro_rules! catalogue {
    ($( $v:ident $g:ident $name:literal $trim:literal $about:literal [$a:expr, $b:expr, $c:expr]; )*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Fx { $($v,)* }
        pub const ALL: &[Fx] = &[$(Fx::$v,)*];
        pub const NAMES: &[&str] = &[$($name,)*];
        pub const FX: &[Info] = &[$( Info { name: $name, group: Group::$g, about: $about, trim: $trim, knobs: [$a, $b, $c] }, )*];
    };
}
use Unit::*;
catalogue! {
    LadderLp Filter "LADDER LP" 2.0 "WARM ANALOGUE LOW PASS THAT CAN SCREAM" [k("CUTOFF",Note,0.62,0.4,0.85), k("RESONANCE",Pct,0.5,0.1,0.9), k("DRIVE",Pct,0.2,0.0,0.7)];
    LadderHp Filter "LADDER HP" 0.5 "ANALOGUE HIGH PASS" [k("CUTOFF",Note,0.45,0.25,0.65), k("RESONANCE",Pct,0.4,0.0,0.8), k("DRIVE",Pct,0.2,0.0,0.7)];
    LadderBp Filter "LADDER BP" 1.5 "ANALOGUE BAND PASS" [k("CUTOFF",Note,0.55,0.4,0.75), k("RESONANCE",Pct,0.4,0.0,0.8), k("DRIVE",Pct,0.2,0.0,0.7)];
    Acid Filter "ACID" 0.0 "SQUELCHY SILVER BOX LOW PASS" [k("CUTOFF",Note,0.5,0.35,0.8), k("RESONANCE",Pct,0.75,0.4,0.95), k("DRIVE",Pct,0.4,0.0,0.9)];
    MsLp Filter "MS-20 LP" 0.5 "ROUGH LOW PASS THAT CLIPS ITS OWN RESONANCE" [k("CUTOFF",Note,0.6,0.4,0.85), k("RESONANCE",Pct,0.6,0.2,0.95), k("DRIVE",Pct,0.4,0.0,0.9)];
    MsHp Filter "MS-20 HP" 0.5 "ROUGH HIGH PASS THAT CLIPS ITS OWN RESONANCE" [k("CUTOFF",Note,0.45,0.25,0.65), k("RESONANCE",Pct,0.6,0.2,0.9), k("DRIVE",Pct,0.4,0.0,0.9)];
    SteepLp Filter "STEEP LP" 2.5 "DIGITAL LOW PASS, UP TO 48 DB" [k("CUTOFF",Note,0.65,0.45,0.9), k("RESONANCE",Pct,0.2,0.0,0.8), k("STAGES",Int(1,4),1.0,0.3,1.0)];
    SteepHp Filter "STEEP HP" 2.0 "DIGITAL HIGH PASS, UP TO 48 DB" [k("CUTOFF",Note,0.4,0.25,0.6), k("RESONANCE",Pct,0.2,0.0,0.8), k("STAGES",Int(1,4),1.0,0.3,1.0)];
    Notches Filter "NOTCHES" 2.5 "UP TO SIX HOLES THAT MOVE TOGETHER" [k("CENTRE",Note,0.55,0.4,0.75), k("SPACING",Pct,0.4,0.1,0.9), k("COUNT",Int(1,6),0.8,0.3,1.0)];
    Dual Filter "DUAL PEAK" -1.0 "TWO RESONANT EDGES AROUND A MOVING BAND" [k("CENTRE",Note,0.55,0.42,0.72), k("SPREAD",Pct,0.4,0.15,0.8), k("RESONANCE",Pct,0.6,0.2,0.9)];
    Formant Filter "FORMANT" 3.0 "A MOUTH THAT MORPHS THROUGH THE VOWELS" [k("VOWEL",Pct,0.3,0.0,1.0), k("SHARP",Pct,0.5,0.2,0.9), k("THROAT",Semi(12.0),0.5,0.2,0.85)];
    Comb Filter "COMB" 0.0 "A TUNED RESONANT TUBE" [k("PITCH",Note,0.35,0.2,0.6), k("FEEDBACK",Pct,0.8,0.5,0.97), k("BRIGHT",Pct,0.7,0.3,1.0)];
    CombNeg Filter "HOLLOW COMB" 0.0 "ODD HARMONICS ONLY, LIKE A CLARINET" [k("PITCH",Note,0.35,0.2,0.6), k("FEEDBACK",Pct,0.8,0.5,0.97), k("BRIGHT",Pct,0.7,0.3,1.0)];
    Bell Filter "BELL EQ" 0.0 "ONE MOVABLE BUMP OR DIP" [k("PITCH",Note,0.6,0.4,0.8), k("GAIN",Db(-30.0,30.0),0.8,0.1,0.95), k("SHARP",Pct,0.5,0.1,0.9)];
    Tilt Filter "TILT EQ" 0.0 "DARKER ONE WAY, BRIGHTER THE OTHER" [k("TILT",Db(-18.0,18.0),0.6,0.3,0.75), k("PIVOT",Note,0.6,0.5,0.7), NONE];

    Phaser Pitch "PHASER" 2.0 "TWELVE STAGES OF SWIRL" [k("CENTRE",Note,0.55,0.4,0.75), k("FEEDBACK",Bi,0.8,0.1,0.92), k("SPREAD",Pct,0.4,0.0,0.9)];
    PhaserDuo Pitch "PHASER DUO" 1.5 "TWO SOFT NOTCHES" [k("CENTRE",Note,0.55,0.4,0.75), k("FEEDBACK",Bi,0.75,0.1,0.92), k("SPREAD",Pct,0.4,0.0,0.9)];
    Barber Pitch "BARBER POLE" 0.0 "A FLANGER THAT RISES OR FALLS FOR EVER" [k("SPEED",Bi,0.7,0.1,0.9), k("FEEDBACK",Pct,0.7,0.4,0.92), k("WIDTH",Ms(0.3,12.0),0.5,0.1,0.9)];
    FreqShift Pitch "FREQ SHIFT" 0.0 "SLIDES EVERY FREQUENCY BY THE SAME AMOUNT" [k("SHIFT",Bi,0.6,0.2,0.8), k("FEEDBACK",Pct,0.3,0.0,0.85), k("LOOP TIME",Ms(1.0,400.0),0.5,0.1,0.95)];
    RingMod Pitch "RING MOD" -1.0 "MULTIPLIES YOUR SOUND WITH A TONE" [k("PITCH",Note,0.45,0.25,0.7), k("CHARACTER",Pct,0.2,0.0,0.9), k("STEREO",Pct,0.2,0.0,0.7)];
    Fm Pitch "FM" 0.0 "SHAKES THE PITCH AT AUDIO SPEED" [k("PITCH",Note,0.45,0.25,0.65), k("AMOUNT",Pct,0.4,0.15,0.75), k("CHARACTER",Pct,0.1,0.0,0.8)];
    SelfFm Pitch "SELF FM" 0.0 "YOUR SOUND BENDS ITSELF" [k("AMOUNT",Pct,0.5,0.2,0.9), k("SMOOTH",Hz(40.0,8000.0),0.5,0.2,0.8), k("FEEDBACK",Pct,0.2,0.0,0.7)];
    PitchShift Pitch "PITCH SHIFT" 0.5 "GRANULAR SHIFTER, ROUGH ON PURPOSE" [k("PITCH",Semi(24.0),0.75,0.1,0.95), k("GRAINS",Hz(2.0,120.0),0.5,0.15,0.9), k("JITTER",Pct,0.1,0.0,0.7)];
    Harmonise Pitch "HARMONISER" 0.5 "ADDS THREE VOICES FROM THE KEY" [k("CHORD",List(CHORDS),0.0,0.0,1.0), k("GRAINS",Hz(4.0,80.0),0.4,0.2,0.8), k("WIDTH",Pct,0.7,0.3,1.0)];
    Octaver Pitch "OCTAVER" 0.5 "SUB OCTAVES AND A BUZZING OCTAVE UP" [k("SUB 1",Pct,0.6,0.2,0.8), k("SUB 2",Pct,0.2,0.0,0.6), k("UP",Pct,0.2,0.0,0.7)];
    ChordFlange Pitch "CHORD FLANGER" -4.0 "FIVE FLANGERS TUNED TO THE CHORD: COLOUR BASS" [k("SWEEP",Pct,0.0,0.0,0.8), k("FEEDBACK",Pct,0.85,0.6,0.97), k("BRIGHT",Pct,0.8,0.5,1.0)];
    Tones Pitch "TONALISER" 5.0 "ONLY LETS THE NOTES OF THE CHORD THROUGH" [k("OCTAVE",Int(1,5),0.5,0.2,0.8), k("RING",Pct,0.6,0.3,0.9), k("BRIGHT",Pct,0.6,0.3,1.0)];
    Vocoder Pitch "VOCODER" -3.0 "YOUR SOUND SPEAKS THROUGH A SYNTH NOTE" [k("PITCH",Note,0.3,0.2,0.5), k("FORMANT",Semi(24.0),0.5,0.25,0.75), k("CHARACTER",Pct,0.2,0.0,0.9)];
    ChordVox Pitch "CHORD VOCODER" -5.5 "YOUR SOUND SPEAKS THROUGH A SYNTH CHORD" [k("OCTAVE",Int(1,5),0.5,0.2,0.8), k("FORMANT",Semi(24.0),0.5,0.25,0.75), k("CHARACTER",Pct,0.2,0.0,0.9)];
    Ensemble Pitch "ENSEMBLE" 0.5 "A LUSH STRING MACHINE CHORUS" [k("RATE",Hz(0.05,8.0),0.4,0.1,0.8), k("DEPTH",Pct,0.5,0.2,0.9), k("WIDTH",Pct,0.8,0.4,1.0)];
    Rotary Pitch "ROTARY" -0.5 "A SPEAKER SPINNING IN ITS BOX" [k("RATE",Hz(0.2,30.0),0.65,0.2,0.9), k("DEPTH",Pct,0.6,0.3,1.0), k("DRIVE",Pct,0.2,0.0,0.7)];

    Distort Dirt "DISTORT" -4.0 "EIGHTEEN WAYS TO BREAK A WAVE" [k("DRIVE",Db(0.0,48.0),0.4,0.15,0.85), k("MODEL",List(SHAPERS),0.0,0.0,1.0), k("TONE",Hz(300.0,20000.0),0.85,0.5,1.0)];
    Decimate Dirt "DECIMATE" 0.0 "A LOWER SAMPLE RATE, WITH DIRT" [k("RATE",Hz(200.0,40000.0),0.6,0.35,0.85), k("DIRT",Pct,0.1,0.0,0.7), k("SMOOTH",Pct,0.0,0.0,0.6)];
    Bits Dirt "BIT CRUSH" -1.0 "FEWER BITS, FOUR WAYS" [k("BITS",X(16.0,1.0),0.6,0.4,0.9), k("MODE",List(CRUSH),0.0,0.0,1.0), k("RATE",Hz(1000.0,48000.0),0.9,0.4,1.0)];
    Burn Dirt "NOISE BURN" -2.0 "HISS AND SPARKS THAT RIDE ON YOUR SOUND" [k("AMOUNT",Pct,0.5,0.2,0.8), k("COLOUR",Note,0.75,0.55,0.9), k("SPARKS",Pct,0.4,0.0,1.0)];
    Dropout Dirt "DROPOUT" 3.5 "A TAPE WITH PIECES MISSING" [k("CHANCE",Pct,0.4,0.2,0.65), k("LENGTH",Div,0.75,0.6,0.95), k("WEAR",Pct,0.4,0.1,0.9)];
    Bend Dirt "DATA BEND" 0.0 "SCRAMBLES THE BITS WITH AN OLD COPY OF THEM" [k("AMOUNT",Pct,0.4,0.15,0.7), k("BITS",Int(1,12),0.5,0.2,0.9), k("DELAY",Ms(0.1,60.0),0.4,0.0,1.0)];

    LoopFree Time "LOOP TONE" -0.5 "LOOPS SO SHORT THEY BECOME A NOTE" [k("PITCH",Note,0.25,0.05,0.5), k("GRAB",Div,0.58,0.4,0.8), k("SMOOTH",Pct,0.3,0.05,0.8)];
    LoopBeat Time "LOOP BEAT" -0.5 "CLASSIC BEAT REPEAT" [k("LENGTH",Div,0.75,0.5,1.0), k("GRAB",Div,0.33,0.16,0.6), k("SMOOTH",Pct,0.1,0.02,0.6)];
    Pattern Time "LOOP PATTERN" -0.5 "REPEATS THAT REVERSE, CLIMB OR SPEED UP" [k("PATTERN",List(LOOP_PATTERNS),0.4,0.0,1.0), k("LENGTH",Div,0.75,0.55,0.95), k("GRAB",Div,0.33,0.16,0.45)];
    Stretch Time "STRETCH" 1.0 "SLOWS TIME WITHOUT CHANGING PITCH" [k("SPEED",Pct,0.3,0.0,0.8), k("GRAB",Div,0.33,0.16,0.6), k("GRAINS",Hz(3.0,200.0),0.4,0.1,0.95)];
    Varispeed Time "VARISPEED" 2.5 "PLAYS AT ANY SPEED, EVEN BACKWARDS" [k("SPEED",Bi,0.75,0.0,0.95), k("GRAB",Div,0.33,0.16,0.6), k("GLIDE",Ms(1.0,400.0),0.3,0.0,0.8)];
    Slow Time "HALF TIME" 2.0 "SLOWS THE GROOVE TO A FRACTION" [k("SPEED",List(SPEEDS),0.43,0.14,0.86), k("GRAB",Div,0.16,0.08,0.45), k("SMOOTH",Pct,0.2,0.05,0.6)];
    Reverse Time "REVERSE" 1.0 "PLAYS EACH PIECE BACKWARDS" [k("GRAB",Div,0.42,0.16,0.75), k("SPEED",X(0.25,4.0),0.5,0.25,0.75), k("SMOOTH",Pct,0.2,0.05,0.6)];
    TapeStop Time "TAPE STOP" 4.0 "PULLS THE PLUG, OVER AND OVER" [k("TIME",Pct,0.7,0.3,1.0), k("GRAB",Div,0.33,0.16,0.6), k("CURVE",Pct,0.5,0.1,0.9)];
    SpinUp Time "SPIN UP" 1.0 "A RECORD COMING UP TO SPEED" [k("TIME",Pct,0.4,0.15,0.9), k("GRAB",Div,0.33,0.16,0.6), k("CURVE",Pct,0.5,0.1,0.9)];
    Scratch Time "SCRATCH" 0.0 "A HAND ON THE VINYL" [k("AMOUNT",Pct,0.4,0.1,0.8), k("SPEED",Div,0.42,0.25,0.75), k("STYLE",List(SCRATCHES),0.0,0.0,1.0)];
    Shuffle Time "SHUFFLE" 0.0 "SWAPS SLICES FOR OLDER ONES" [k("CHANCE",Pct,0.6,0.3,0.9), k("SLICE",Div,0.58,0.4,0.85), k("REACH",Int(1,16),0.4,0.1,0.8)];
    Skip Time "CD SKIP" -0.5 "A SCRATCHED DISC, STUCK FOR A MOMENT" [k("CHANCE",Pct,0.5,0.25,0.85), k("SIZE",Ms(8.0,300.0),0.5,0.1,0.9), k("CLICKS",Pct,0.2,0.0,0.6)];

    Delay Echo "DELAY" 1.0 "SYNCED ECHOES" [k("TIME",Div,0.58,0.4,0.85), k("FEEDBACK",Pct,0.5,0.25,0.8), k("TONE",Bi,0.45,0.2,0.75)];
    PingPong Echo "PING PONG" 1.5 "ECHOES THAT CROSS THE STEREO FIELD" [k("TIME",Div,0.66,0.45,0.85), k("FEEDBACK",Pct,0.55,0.3,0.82), k("TONE",Bi,0.45,0.2,0.75)];
    FreeDelay Echo "TAPE DELAY" 0.0 "BENDS IN PITCH WHEN THE TIME MOVES" [k("TIME",Ms(1.0,1500.0),0.6,0.1,0.95), k("FEEDBACK",Pct,0.5,0.25,0.85), k("TONE",Bi,0.4,0.2,0.7)];
    PitchDelay Echo "CLIMB DELAY" 0.5 "EVERY ECHO MOVES TO A NEW NOTE" [k("PITCH",Semi(24.0),0.75,0.1,0.95), k("FEEDBACK",Pct,0.6,0.35,0.85), k("TIME",Div,0.66,0.45,0.9)];
    GhostDelay Echo "GHOST DELAY" 1.5 "ECHOES THAT ARRIVE BACKWARDS" [k("TIME",Div,0.42,0.25,0.7), k("FEEDBACK",Pct,0.4,0.2,0.75), k("TONE",Bi,0.45,0.2,0.75)];
    BandDelay Echo "PRISM DELAY" 0.0 "SPLITS THE SPECTRUM AND DELAYS EACH COLOUR" [k("SPACING",Ms(2.0,400.0),0.6,0.15,1.0), k("FEEDBACK",Pct,0.4,0.1,0.8), k("ORDER",List(SPREADS),0.0,0.0,1.0)];
    Reflect Echo "REFLECT" 0.5 "BOUNCES OFF NEARBY WALLS" [k("SIZE",Ms(4.0,300.0),0.5,0.1,0.95), k("DENSITY",Pct,0.6,0.3,1.0), k("TONE",Bi,0.45,0.2,0.8)];
    Hall Echo "HALL" 4.5 "A SMOOTH ROOM" [k("TIME",Sec(0.2,20.0),0.5,0.2,0.75), k("TONE",Pct,0.6,0.3,0.9), k("LOW CUT",Hz(20.0,1200.0),0.5,0.3,0.8)];
    LofiVerb Echo "LOFI VERB" 2.5 "A CHEAP REVERB CHIP YOU CAN BEND" [k("SIZE",X(0.25,3.0),0.5,0.1,0.95), k("DECAY",Pct,0.6,0.3,0.88), k("GRIT",Pct,0.4,0.1,0.9)];
    Void Echo "VOID" 3.0 "A SLOW, ENDLESS CLOUD" [k("TIME",Sec(1.0,60.0),0.5,0.2,0.8), k("TONE",Pct,0.4,0.15,0.8), k("BLOOM",Pct,0.7,0.3,1.0)];
    Spring Echo "SPRING" -2.0 "LASER CHIRPS FROM A SHAKEN SPRING" [k("TENSION",Pct,0.5,0.1,0.95), k("DECAY",Pct,0.6,0.3,0.85), k("BOING",Pct,0.6,0.2,1.0)];

    SShift Spectral "SPEC SHIFT" 2.5 "SCALES AND SLIDES THE WHOLE SPECTRUM" [k("SCALE",Semi(24.0),0.65,0.15,0.85), k("SLIDE",Bi,0.5,0.35,0.65), NONE];
    SRotate Spectral "SPEC ROTATE" 0.5 "WHAT LEAVES AT THE TOP RETURNS AT THE BOTTOM" [k("ROTATE",Bi,0.6,0.1,0.9), k("RANGE",Hz(500.0,20000.0),0.7,0.3,1.0), NONE];
    STwist Spectral "SPEC TWIST" 3.0 "WRINGS THE SPECTRUM AROUND ONE NOTE" [k("CENTRE",Note,0.55,0.4,0.7), k("TWIST",Bi,0.75,0.05,0.95), k("BAND",X(0.5,8.0),0.7,0.4,1.0)];
    SMirror Spectral "SPEC MIRROR" 2.5 "TURNS PART OF THE SPECTRUM UPSIDE DOWN" [k("CENTRE",Note,0.5,0.4,0.65), k("BAND",X(0.5,10.0),0.7,0.3,1.0), NONE];
    SBand Spectral "BRICK BAND" 7.0 "A BAND WITH PERFECTLY STEEP EDGES" [k("CENTRE",Note,0.55,0.42,0.72), k("BAND",X(0.1,8.0),0.6,0.4,0.9), k("INVERT",Pct,0.0,0.0,1.0)];
    SStretch Spectral "SPEC STRETCH" 3.5 "SMOOTH STRETCHING, DOWN TO A FREEZE" [k("SPEED",Pct,0.25,0.0,0.7), k("GRAB",Div,0.33,0.16,0.6), k("CHAOS",Pct,0.2,0.0,0.9)];
    SScatter Spectral "SPEC SCATTER" 0.5 "EVERY HARMONIC ARRIVES AT ITS OWN TIME" [k("LENGTH",Ms(30.0,1800.0),0.6,0.2,1.0), k("FEEDBACK",Pct,0.4,0.0,0.8), k("RATE",Div,0.33,0.16,0.7)];
    SCascade Spectral "SPEC CASCADE" 0.5 "LASER SWEEPS FROM EVERY HIT" [k("LENGTH",Ms(30.0,1800.0),0.5,0.2,0.95), k("FEEDBACK",Pct,0.4,0.0,0.8), k("CENTRE",Note,0.8,0.1,0.95)];
    SSmear Spectral "SPEC SMEAR" 2.0 "MELTS NOTES INTO EACH OTHER" [k("LENGTH",Sec(0.05,8.0),0.5,0.2,0.85), k("CHAOS",Pct,0.4,0.0,1.0), NONE];
    SVerb Spectral "SPEC VERB" 2.5 "A REVERB MADE OF FROZEN HARMONICS" [k("TIME",Sec(0.3,30.0),0.5,0.2,0.8), k("TONE",Pct,0.5,0.2,0.8), k("WIDTH",Pct,0.8,0.4,1.0)];
    SComp Spectral "SPEC SQUASH" 7.0 "LEVELS EVERY HARMONIC" [k("AMOUNT",Pct,0.5,0.25,0.85), k("TONE",Bi,0.4,0.2,0.65), k("SPEED",Ms(5.0,400.0),0.4,0.1,0.8)];
    SCorrupt Spectral "SPEC CORRUPT" 0.0 "REMOVES THE QUIETEST OR THE LOUDEST HARMONICS" [k("AMOUNT",Bi,0.25,0.12,0.68), k("DECAY",Pct,0.3,0.0,0.9), NONE];
    SLofi Spectral "SPEC LOFI" 1.5 "A TERRIBLE INTERNET CONNECTION" [k("LOSS",Pct,0.5,0.25,0.85), k("RANDOM",Pct,0.5,0.1,1.0), k("SLOW",Ms(10.0,400.0),0.4,0.0,0.9)];
    SSpread Spectral "SPEC SPREAD" 3.0 "EVERY HARMONIC BECOMES A CLOUD" [k("AMOUNT",Pct,0.4,0.15,0.9), k("CHAOS",Pct,0.5,0.0,1.0), NONE];
    SVoice Spectral "ROBOT WHISPER" 7.0 "A MONOTONE ROBOT ONE WAY, A WHISPER THE OTHER" [k("CHARACTER",Bi,0.1,0.0,1.0), k("FORMANT",Semi(24.0),0.5,0.25,0.75), NONE];
    SPeaks Spectral "PARTIALS" 2.0 "KEEPS ONLY THE STRONGEST FEW HARMONICS" [k("COUNT",X(1.0,80.0),0.4,0.15,0.8), k("RING",Pct,0.3,0.0,0.85), NONE];
    SSplit Spectral "TONE OR HIT" 2.5 "SEPARATES WHAT RINGS FROM WHAT STRIKES" [k("BALANCE",Bi,0.1,0.0,1.0), k("SHARP",Pct,0.6,0.3,1.0), NONE];

    Rhythm Level "RHYTHM GATE" 0.0 "CHOPS A PATTERN INTO ANYTHING THAT RINGS" [k("RHYTHM",List(RHYTHMS),0.13,0.0,1.0), k("STEP",Div,0.75,0.66,0.92), k("LENGTH",Pct,0.5,0.25,1.0)];
    Tremolo Level "TREMOLO" 3.0 "LEVEL WOBBLE FROM SLOW TO BUZZING" [k("RATE",Hz(0.2,200.0),0.45,0.15,0.9), k("DEPTH",Pct,0.7,0.3,1.0), k("STEREO",Pct,0.3,0.0,1.0)];
    Gain Level "GAIN" 0.0 "LEVEL, READY FOR AN ENVELOPE" [k("GAIN",Db(-60.0,12.0),0.8333,0.75,0.9), NONE, NONE];
    Pan Level "PANNER" 0.0 "MOVES THE SOUND AROUND" [k("POSITION",Bi,0.5,0.2,0.8), k("WIDTH",Pct,0.5,0.3,0.9), k("MODE",List(PANS),0.0,0.0,1.0)];
    Widen Level "WIDENER" 0.0 "WIDER WITHOUT LOSING THE MIDDLE" [k("AMOUNT",Pct,0.6,0.3,1.0), k("TIME",Ms(1.0,40.0),0.6,0.3,1.0), k("MONO LOW",Hz(40.0,800.0),0.5,0.4,0.8)];
    Gate Level "GATE" 0.0 "SILENCES WHATEVER IS QUIET" [k("LEVEL",Db(-60.0,0.0),0.5,0.3,0.7), k("HOLD",Ms(1.0,500.0),0.4,0.1,0.8), k("LOW CUT",Hz(20.0,4000.0),0.2,0.0,0.6)];
    Squash Level "SQUASH" -2.5 "AGGRESSIVE COMPRESSION" [k("AMOUNT",Pct,0.5,0.25,0.9), k("SPEED",Ms(5.0,500.0),0.4,0.1,0.8), k("BITE",Pct,0.3,0.0,0.8)];
    Maximise Level "MAXIMISE" -3.5 "LOUD, THEN LOUDER" [k("PUSH",Db(0.0,30.0),0.4,0.2,0.8), k("RELEASE",Ms(5.0,500.0),0.4,0.1,0.8), NONE];
    Multiband Level "MULTIBAND" 0.5 "BRINGS UP EVERY HIDDEN DETAIL IN THREE BANDS" [k("AMOUNT",Pct,0.5,0.25,0.85), k("SPEED",Ms(5.0,500.0),0.4,0.1,0.8), k("TONE",Bi,0.5,0.3,0.7)];
    Overkill Level "OVERKILL" -2.0 "MULTIBAND AND FILTH" [k("AMOUNT",Pct,0.6,0.3,1.0), k("FILTH",Pct,0.5,0.2,1.0), k("TONE",Bi,0.45,0.25,0.65)];
    Transient Level "TRANSIENTS" 0.0 "MORE OR LESS ATTACK, MORE OR LESS TAIL" [k("ATTACK",Bi,0.85,0.0,1.0), k("TAIL",Bi,0.3,0.0,1.0), NONE];
    Pump Level "PUMP" 3.5 "DUCKS IN TIME, WITHOUT A KICK" [k("AMOUNT",Pct,0.8,0.4,1.0), k("STEP",Div,0.42,0.33,0.66), k("CURVE",Pct,0.4,0.1,0.8)];
}

pub fn index(name: &str) -> Option<usize> {
    NAMES.iter().position(|n| n.eq_ignore_ascii_case(name))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_effect_is_described() {
        assert_eq!(ALL.len(), FX.len());
        for (i, f) in FX.iter().enumerate() {
            assert_eq!(index(f.name), Some(i), "{} is listed twice", f.name);
            assert!(f.name.len() <= 13 && !f.about.is_empty(), "{}", f.name);
            for k in f.knobs {
                assert!(k.lo <= k.hi && k.name.len() <= 10, "{} {}", f.name, k.name);
                for i in 0..=20 {
                    let p = k.unit.plain(i as f32 / 20.0);
                    assert!(p.is_finite(), "{} {}", f.name, k.name);
                }
            }
        }
    }
    #[test]
    fn values_can_be_written_as_shown() {
        assert_eq!(Div.parse("1/8").map(|n| Div.show(n)), Some("1/8".into()));
        assert!((Note.plain(Note.parse("440").unwrap()) - 69.0).abs() < 1e-3);
        assert_eq!(List(RHYTHMS).parse("CLAVE").map(|n| List(RHYTHMS).plain(n)), Some(3.0));
        assert!((X(16.0, 1.0).plain(X(16.0, 1.0).parse("4").unwrap()) - 4.0).abs() < 1e-3);
    }
}
