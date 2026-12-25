//! Randomisation that stays musical: mutate, per-module dice and breeding two presets.
use crate::dsp::util::Rng;
use crate::fx::{Group, FX, GROUPS};
use crate::params::*;
use crate::presets::Preset;

/// Parameters that random edits leave alone: levels, key and safety controls.
pub(crate) fn protected(i: usize) -> bool {
    const KEEP: [P; 23] = [
        P::Mix, P::Out, P::Key, P::Scale, P::Tonality, P::Chaos, P::X, P::Y, P::M1, P::M2, P::M3, P::M4,
        P::Seed, P::Loop, P::LowKeep, P::Duck, P::Auto, P::MaMono, P::MaWidth, P::MaDyn, P::MaThr, P::SpaFreeze, P::GrFreeze,
    ];
    let s = &SPECS[i];
    KEEP.iter().any(|k| *k as usize == i)
        || s.id.starts_with("chain.")
        || s.id.ends_with(".on")
        || s.id.ends_with(".lane")
        || (s.id.starts_with("mod") && !s.id.ends_with(".amt"))
        || (RACK_BASE..GRID_BASE).contains(&i) && [3, 8].contains(&((i - RACK_BASE) % RACK_STRIDE))
        || matches!(s.module, Module::Master | Module::Grid)
}

/// Normalized range that gives usable results when rolling a parameter from scratch.
pub(crate) fn range(i: usize, v: &Values) -> (f32, f32) {
    let id = SPECS[i].id.as_str();
    let n = |x: f32| SPECS[i].norm(x);
    if (RACK_BASE..GRID_BASE).contains(&i) {
        let (s, f) = ((i - RACK_BASE) / RACK_STRIDE, (i - RACK_BASE) % RACK_STRIDE);
        let knob = |k: usize| {
            let k = FX[SPECS[rack(s, 3)].plain(v[rack(s, 3)]) as usize].knobs[k];
            (k.lo, k.hi)
        };
        return match f {
            1 => (0.5, 1.0),
            4..=6 => knob(f - 4),
            7 => (0.35, 0.68),
            9 => (0.35, 0.65),
            11 => (n(5.0), n(16.0)),
            12 => (n(0.1), n(8.0)),
            13 => (0.2, 0.8),
            _ => (0.0, 1.0),
        };
    }
    match id {
        _ if id.ends_with(".mix") => (0.45, 1.0),
        "de.feed" => (0.15, 0.78),
        "gr.feed" => (0.0, 0.6),
        "gr.rate" => (n(5.0), n(90.0)),
        "gr.size" => (n(15.0), n(450.0)),
        "gr.detune" => (0.0, 0.35),
        "bu.ratio" => (n(-1.5), n(1.5)),
        "bu.reps" => (0.0, n(32.0)),
        "bu.size" => (n(3.0), n(250.0)),
        "re.decay" => (n(0.15), n(6.0)),
        "re.oct" => (n(2.0), n(5.0)),
        "ri.freq" => (n(30.0), n(3000.0)),
        "ri.noise" => (0.0, 0.3),
        "cr.drive" => (0.0, 0.6),
        "cr.bits" => (n(5.0), 1.0),
        "cr.rate" => (0.0, n(8.0)),
        "cr.tone" => (n(3500.0), 1.0),
        "cr.bias" => (0.35, 0.65),
        "fi.cut" => (n(350.0), n(9000.0)),
        "fi.res" => (0.0, 0.75),
        "mo.rate" => (n(0.05), n(8.0)),
        "de.time" => (n(20.0), n(700.0)),
        "de.damp" => (n(1500.0), 1.0),
        "de.low" => (0.0, n(500.0)),
        "de.mod_depth" => (0.0, 0.4),
        "de.warp" => (0.0, 0.7),
        "rv.decay" => (n(0.8), n(14.0)),
        "rv.damp" => (n(2500.0), n(14000.0)),
        "rv.shim" => (0.0, 0.7),
        "sh.prob" => (0.4, 1.0),
        "sh.smooth" => (0.1, 0.6),
        "sh.stretch" | "sh.scratch" | "sh.spin" | "sh.flip" => (0.0, 0.7),
        "co.amt" => (0.75, 1.0),
        "co.thr" => (0.0, 0.0),
        "co.focus" => (0.0, 0.5),
        "co.glide" => (0.0, 0.5),
        "co.shift" => (n(-12.0), n(17.0)),
        "co.form" => (n(-9.0), n(12.0)),
        "co.gamma" => (0.35, 0.8),
        "co.sust" => (0.0, 0.7),
        "co.elec" => (0.0, 0.8),
        "co.floor" => (n(30.0), n(160.0)),
        "co.ceil" => (n(6000.0), 1.0),
        "co.feel" => (0.0, 0.4),
        "sp.shift" => (0.35, 0.65),
        "sp.crumble" => (0.0, 0.8),
        "sp.gate" => (0.0, 0.8),
        _ if id.ends_with("sync") || id.ends_with("rate") && SPECS[i].is_discrete() || id.ends_with("hop") => {
            // Between a half note and a 1/32.
            let (_, b) = SPECS[i].int_range();
            (5.0 / b as f32, 16.0 / b as f32)
        }
        _ => (0.0, 1.0),
    }
}

/// Nudges every active parameter by up to `amount`.
pub fn mutate(v: &mut Values, amount: f32, rng: &mut Rng) {
    for i in 0..N_PARAMS {
        let s = &SPECS[i];
        if protected(i) {
            continue;
        }
        if let Some(m) = CHAIN.iter().find(|m| **m == s.module) {
            if v[on_param(*m)] < 0.5 {
                continue;
            }
        }
        let (lo, hi) = range(i, v);
        if s.is_discrete() {
            if rng.chance(amount * 0.35) {
                let (a, b) = s.int_range();
                let x = lo + (hi - lo) * rng.uni();
                v[i] = (x * (b - a) as f32).round() / (b - a) as f32;
            }
        } else if rng.chance(0.25 + amount * 0.6) {
            let d = (rng.bi() + rng.bi()) * 0.5 * amount;
            // Values a preset set outside the range on purpose may stay there.
            let (lo, hi) = (lo.min(v[i]), hi.max(v[i]));
            v[i] = (v[i] + d).clamp(lo, hi);
        }
    }
    v[P::Seed as usize] = rng.uni();
}

/// Re-rolls one module from scratch.
pub fn dice(v: &mut Values, module: Module, rng: &mut Rng) {
    if let Some(slot) = CHAIN.iter().position(|m| *m == module).and_then(|m| m.checked_sub(FIRST_FX)) {
        return load_fx(v, slot, pick_fx(rng), rng);
    }
    if module == Module::Grid {
        return grid(v, rng);
    }
    for i in 0..N_PARAMS {
        let s = &SPECS[i];
        if s.module != module || (protected(i) && module != Module::Master) {
            continue;
        }
        let (lo, hi) = range(i, v);
        let x = lo + (hi - lo) * rng.uni();
        v[i] = if s.is_discrete() {
            let (a, b) = s.int_range();
            (x * (b - a) as f32).round() / (b - a) as f32
        } else if module == Module::Master {
            // Tone controls only move a little.
            s.default_norm() + (x - 0.5) * 0.3
        } else {
            x
        }
        .clamp(0.0, 1.0);
    }
}

/// Any effect, with each family equally likely.
pub fn pick_fx(rng: &mut Rng) -> usize {
    // Level tools are useful but rarely the star.
    let g = GROUPS[rng.below(GROUPS.len() * 2 - 1) % GROUPS.len()].0;
    let g = if g == Group::Level && rng.chance(0.4) { Group::Pitch } else { g };
    let all: Vec<usize> = (0..FX.len()).filter(|i| FX[*i].group == g).collect();
    all[rng.below(all.len())]
}

/// Puts an effect into a rack slot with rolled settings and, usually, a moving main knob.
pub fn load_fx(v: &mut Values, slot: usize, fx: usize, rng: &mut Rng) {
    let mut put = |f: usize, plain: f32| v[rack(slot, f)] = SPECS[rack(slot, f)].norm(plain);
    let info = &FX[fx];
    put(0, 1.0);
    put(3, fx as f32);
    put(1, if info.group == Group::Echo { 0.25 + 0.3 * rng.uni() } else { 0.55 + 0.45 * rng.uni() });
    for (i, k) in info.knobs.iter().enumerate() {
        put(4 + i, k.lo + (k.hi - k.lo) * rng.uni());
    }
    put(7, if rng.chance(0.3) { rng.bi() * 0.3 } else { 0.0 });
    put(8, 0.0);
    put(9, if rng.chance(0.2) { rng.bi() * 0.4 } else { 0.0 });
    // Grabbing the length of a loop in time gets messy when it also moves on its own.
    let moves = rng.chance(if matches!(info.group, Group::Time | Group::Echo) { 0.3 } else { 0.75 });
    put(13, if moves { (0.12 + 0.35 * rng.uni()) * if rng.chance(0.3) { -1.0 } else { 1.0 } } else { 0.0 });
    let shapes = SHAPES.len() - 1;
    put(10, rng.below(shapes) as f32);
    put(11, [3.0, 5.0, 5.0, 8.0, 8.0, 8.0, 10.0, 11.0, 11.0, 14.0][rng.below(10)]);
    put(14, if !info.knobs[0].unit.pitched() { 0.0 } else { [1.0, 1.0, 2.0, 0.0][rng.below(4)] });
}

/// A fresh set of four related patterns for the modules that are on.
pub fn grid(v: &mut Values, rng: &mut Rng) {
    let on: Vec<usize> = (0..CHAIN.len()).filter(|m| v[on_param(CHAIN[*m])] > 0.5).collect();
    let mut put = |p: P, x: f32| v[p as usize] = SPECS[p as usize].norm(x);
    put(P::GdOn, 1.0);
    put(P::GdRate, [13.0, 13.0, 13.0, 10.0, 11.0, 14.0][rng.below(6)]);
    put(P::GdLen, [16.0, 16.0, 32.0, 32.0, 12.0, 24.0][rng.below(6)]);
    put(P::GdMode, [0.0, 4.0, 4.0, 5.0][rng.below(4)]);
    put(P::GdHold, [2.0, 2.0, 1.0, 4.0][rng.below(4)]);
    let euclid = |hits: u32, n: u32, turn: u32| (0..32).filter(|i| ((i + turn) % n) * hits % n < hits).fold(0u32, |b, i| b | 1 << i);
    for m in 0..CHAIN.len() {
        // At least one module stays on throughout, so the character survives.
        let steady = !on.contains(&m) || (on.len() > 1 && m == on[rng.below(on.len())]);
        let base = if steady {
            u32::MAX
        } else {
            match rng.below(4) {
                0 => euclid(3 + rng.below(4) as u32, 8, rng.below(8) as u32),
                1 => euclid(5 + rng.below(6) as u32, 16, rng.below(16) as u32),
                // Whole beats on or off.
                2 => (0..8).filter(|_| rng.chance(0.55)).fold(0u32, |b, i| b | 0xF << (i * 4)),
                _ => (0..16).filter(|_| rng.chance(0.5)).fold(0u32, |b, i| b | 0x3 << (i * 2)),
            }
        };
        for p in 0..N_PAT {
            let mut bits = base;
            if !steady && p > 0 {
                // Variations turn the pattern round or change a quarter of it.
                bits = if rng.chance(0.4) { bits.rotate_left(4 * p as u32) } else { bits ^ (0xFF << (8 * rng.below(4))) };
            }
            set_grid_bits(v, p, m, bits);
        }
    }
}

/// Crosses two presets module by module and mutates the child a little. The result inherits
/// curated settings, so it is far more likely to be usable than uniform noise.
pub fn breed(a: &Preset, b: &Preset, current: &Values, rng: &mut Rng) -> Values {
    let mut v = *a.values;
    for m in CHAIN {
        if rng.chance(0.5) {
            for i in 0..N_PARAMS {
                if SPECS[i].module == m {
                    v[i] = b.values[i];
                }
            }
        }
    }
    let count = |v: &Values| CHAIN.iter().filter(|m| v[on_param(**m)] > 0.5).count();
    if count(&v) == 0 {
        v = *b.values;
    }
    // More than six modules at once usually turns to mush.
    let mut guard = 0;
    while count(&v) > 6 && guard < 200 {
        let m = CHAIN[rng.below(CHAIN.len())];
        v[on_param(m)] = 0.0;
        guard += 1;
    }
    // New blood from the rack, so no two presses are alike.
    for _ in 0..[0, 1, 1, 2][rng.below(4)] {
        if count(&v) < 7 {
            if let Some(s) = (0..N_FX).filter(|s| v[rack(*s, 0)] < 0.5).nth(rng.below(2)) {
                load_fx(&mut v, s, pick_fx(rng), rng);
            }
        }
    }
    if rng.chance(0.3) {
        grid(&mut v, rng);
    }
    mutate(&mut v, 0.12, rng);
    for k in [P::Key, P::Scale, P::Mix, P::Out, P::LowKeep, P::Duck] {
        v[k as usize] = current[k as usize];
    }
    // Leave headroom for DIRT to add to.
    let limit = |p: P, x: f32| SPECS[p as usize].norm(x);
    v[P::CrRate as usize] = v[P::CrRate as usize].min(limit(P::CrRate, 8.0));
    v[P::CrBits as usize] = v[P::CrBits as usize].max(limit(P::CrBits, 5.0));
    crate::pad::clear(&mut v);
    v
}

/// Two words, for naming saved patches without having to type.
pub fn name(rng: &mut Rng) -> String {
    const A: [&str; 24] = [
        "NEON", "HOLLOW", "BROKEN", "LUNAR", "PRISM", "STATIC", "VELVET", "TOXIC", "SILVER", "GHOST", "ACID", "ROSE",
        "BONE", "SOLAR", "PIXEL", "CHROME", "SUGAR", "VOID", "PALE", "ELECTRIC", "CRYSTAL", "MIDNIGHT", "RADIO", "ASTRAL",
    ];
    const B: [&str; 24] = [
        "BLADE", "MOTH", "HALO", "SKULL", "PETAL", "SIGNAL", "ORBIT", "TOOTH", "MIRROR", "WARNING", "SPARK", "TIDE",
        "THORN", "COMET", "GEM", "EYE", "SAUCER", "RELIC", "SWARM", "FLARE", "PORTAL", "CHOIR", "SHARD", "WINK",
    ];
    format!("{} {}", A[rng.below(24)], B[rng.below(24)])
}
