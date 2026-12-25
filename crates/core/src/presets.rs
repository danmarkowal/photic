//! Preset text format, the factory library and user files.
//!
//! ```text
//! [Name | CATEGORY | what it does]
//! gr.size=90 gr.spread=12 lfo1>gr.pos:0.3*env1 chain=GRAIN,RESON seq1=0,.5,1
//! ```
//! Setting any parameter of a module switches it on. Values are in musical units.
use crate::params::*;
use std::sync::LazyLock;

pub const CATEGORIES: &[&str] = &[
    "TONAL", "CHROMATIC", "ATONAL", "DELAY", "WIDE", "GRANULAR", "RHYTHMIC", "STUTTER", "SPECTRAL",
    "TEXTURE", "DESTROY", "SUBTLE",
];

#[derive(Clone, Debug)]
pub struct Preset {
    pub name: String,
    pub category: String,
    pub about: String,
    pub values: Box<Values>,
}

/// Name prefixes of each module's parameters, with its index in [`CHAIN`].
const PREFIXES: [&str; 16] = [
    "sh.", "bu.", "gr.", "sp.", "re.", "ri.", "cr.", "fi.", "mo.", "de.", "rv.", "co.", "f1.", "f2.", "f3.", "f4.",
];

/// A module as written in presets, without spaces.
fn module(s: &str) -> Option<usize> {
    CHAIN_NAMES.iter().position(|x| x.replace(' ', "").eq_ignore_ascii_case(s))
}

fn source(s: &str) -> Option<usize> {
    let s = s.replace('_', " ").to_uppercase();
    let alias = match s.as_str() {
        "KEY" => "KEYTRACK".to_string(),
        x => {
            // lfo1 -> LFO 1
            let cut = x.len().saturating_sub(1);
            if x.len() > 2 && x.is_char_boundary(cut) && x[cut..].chars().all(|c| c.is_ascii_digit()) && !x.contains(' ') {
                format!("{} {}", x[..cut].replace("RND", "RAND"), &x[cut..])
            } else {
                x.to_string()
            }
        }
    };
    SOURCES.iter().position(|x| *x == alias)
}

/// Applies preset tokens on top of `v`.
pub fn apply(text: &str, v: &mut Values) -> Result<(), String> {
    let mut n_slot = 0;
    let mut off = vec![];
    for tok in text.split_whitespace() {
        if let Some((src, rest)) = tok.split_once('>') {
            let (dst, amt) = rest.split_once(':').ok_or(format!("bad modulation {tok}"))?;
            let (amt, via) = amt.split_once('*').map_or((amt, None), |(a, b)| (a, Some(b)));
            let s = source(src).ok_or(format!("unknown source in {tok}"))?;
            let id = *BY_ID.get(dst).ok_or(format!("unknown target in {tok}"))?;
            let d = DESTS.iter().position(|x| *x == id).ok_or(format!("{dst} cannot be modulated"))?;
            if n_slot >= N_SLOT {
                return Err(format!("too many modulations at {tok}"));
            }
            let mut put = |f: usize, x: f32| v[slot(n_slot, f)] = SPECS[slot(n_slot, f)].norm(x);
            put(0, s as f32);
            put(1, d as f32);
            put(2, amt.parse::<f32>().map_err(|_| format!("bad amount in {tok}"))?);
            put(3, match via {
                Some(x) => source(x).ok_or(format!("unknown via in {tok}"))? as f32,
                None => 0.0,
            });
            n_slot += 1;
            continue;
        }
        let (id, val) = tok.split_once('=').ok_or(format!("expected id=value, got {tok}"))?;
        if id == "chain" {
            let mut order: Vec<usize> = vec![];
            for m in val.split(',') {
                let i = module(m).ok_or(format!("unknown module {m}"))?;
                order.push(i);
            }
            for i in ORDER {
                if !order.contains(&i) {
                    order.push(i);
                }
            }
            for (i, m) in order.iter().enumerate() {
                v[chain(i)] = SPECS[chain(i)].norm(*m as f32);
            }
            continue;
        }
        if matches!(id, "seq1" | "seq2" | "sh.steps") {
            let steps: Result<Vec<f32>, _> = val.split(',').map(str::parse::<f32>).collect();
            let steps = steps.map_err(|_| format!("bad steps in {tok}"))?;
            if steps.is_empty() || steps.len() > N_STEP {
                return Err(format!("1 to {N_STEP} steps allowed in {tok}"));
            }
            for (i, s) in steps.iter().enumerate() {
                let k = match id {
                    "seq1" => seq(0, 4 + i),
                    "seq2" => seq(1, 4 + i),
                    _ => step(i),
                };
                v[k] = SPECS[k].norm(*s);
            }
            let k = match id {
                "seq1" => seq(0, 1),
                "seq2" => seq(1, 1),
                _ => P::ShLen as usize,
            };
            v[k] = SPECS[k].norm(steps.len() as f32);
            continue;
        }
        // grid.grain=x..x..x. or, for the other patterns, grid.b.grain=...
        if let Some(rest) = id.strip_prefix("grid.").filter(|_| val.chars().all(|c| "xX.".contains(c)) && !val.is_empty()) {
            let (pat, name) = match rest.split_once('.') {
                Some((p, m)) => (["a", "b", "c", "d"].iter().position(|x| *x == p), m),
                None => (Some(0), rest),
            };
            let (pat, m) = pat.zip(module(name)).ok_or(format!("unknown pattern in {tok}"))?;
            let steps: Vec<bool> = val.chars().map(|c| c != '.').collect();
            let bits = (0..N_GRID).filter(|i| steps[i % steps.len()]).fold(0u32, |b, i| b | 1 << i);
            set_grid_bits(v, pat, m, bits);
            v[P::GdOn as usize] = 1.0;
            continue;
        }
        let i = *BY_ID.get(id).ok_or(format!("unknown parameter {id}"))?;
        if (RACK_BASE..GRID_BASE).contains(&i) {
            let (s, field) = ((i - RACK_BASE) / RACK_STRIDE, (i - RACK_BASE) % RACK_STRIDE);
            let kind = |v: &Values| &crate::fx::FX[SPECS[rack(s, 3)].plain(v[rack(s, 3)]) as usize];
            if (4..7).contains(&field) {
                // In the units of whichever effect is loaded, or as a percentage of the knob.
                v[i] = match val.strip_suffix('%') {
                    Some(x) => x.parse::<f32>().ok().map(|x| (x / 100.0).clamp(0.0, 1.0)),
                    None => kind(v).knobs[field - 4].unit.parse(val),
                }
                .ok_or(format!("bad value in {tok}"))?;
                v[rack(s, 0)] = 1.0;
                continue;
            }
            if field == 3 {
                v[i] = SPECS[i].parse(&val.replace('_', " ")).ok_or(format!("unknown effect in {tok}"))?;
                for k in 0..3 {
                    v[rack(s, 4 + k)] = kind(v).knobs[k].start;
                }
                v[rack(s, 0)] = 1.0;
                continue;
            }
        }
        v[i] = SPECS[i].parse(val).or_else(|| SPECS[i].parse(&val.replace('_', " "))).ok_or(format!("bad value in {tok}"))?;
        for (m, pre) in PREFIXES.iter().enumerate() {
            if id.starts_with(pre) {
                let on = on_param(CHAIN[m]);
                if id.ends_with(".on") && v[i] < 0.5 {
                    off.push(on);
                } else {
                    v[on] = 1.0;
                }
            }
        }
    }
    for i in off {
        v[i] = 0.0;
    }
    Ok(())
}

/// Gives the XY pad something useful to do when a preset does not assign it.
fn assign_pad(v: &mut Values) {
    let used = |v: &Values, s: usize| (0..N_SLOT).any(|i| SPECS[slot(i, 0)].plain(v[slot(i, 0)]) as usize == s);
    let on = |v: &Values, p: P| v[p as usize] > 0.5;
    let xs = [
        (P::CoOn, P::CoShift, 0.25), (P::GrOn, P::GrSize, 0.3), (P::ShOn, P::ShProb, 0.4), (P::BuOn, P::BuSize, 0.3),
        (P::SpOn, P::SpSmear, 0.4), (P::ReOn, P::ReDecay, 0.3), (P::DeOn, P::DeFeed, 0.25),
        (P::RiOn, P::RiFreq, 0.2), (P::CrOn, P::CrDrive, 0.3), (P::FiOn, P::FiCut, 0.25), (P::MoOn, P::MoDepth, 0.4),
    ];
    let ys = [
        (P::CoOn, P::CoForm, 0.2), (P::ReOn, P::ReBright, 0.35), (P::GrOn, P::GrSpray, 0.35), (P::DeOn, P::DeDamp, 0.3),
        (P::ShOn, P::ShPitch, 0.4), (P::SpOn, P::SpCrumble, 0.4), (P::RiOn, P::RiFm, 0.4),
        (P::CrOn, P::CrRate, 0.35), (P::FiOn, P::FiRes, 0.3), (P::MoOn, P::MoRate, 0.25), (P::BuOn, P::BuChaos, 0.4),
    ];
    for (src, table) in [(13usize, &xs), (14, &ys)] {
        if used(v, src) {
            continue;
        }
        let free = (0..N_SLOT).find(|i| SPECS[slot(*i, 0)].plain(v[slot(*i, 0)]) as usize == 0);
        let pick = table.iter().find(|(m, _, _)| on(v, *m));
        if let (Some(i), Some((_, p, amt))) = (free, pick) {
            let d = DESTS.iter().position(|x| *x == *p as usize).unwrap_or(0);
            v[slot(i, 0)] = SPECS[slot(i, 0)].norm(src as f32);
            v[slot(i, 1)] = SPECS[slot(i, 1)].norm(d as f32);
            v[slot(i, 2)] = SPECS[slot(i, 2)].norm(*amt);
        }
    }
}

pub fn parse_file(text: &str) -> Result<Vec<Preset>, String> {
    let mut out: Vec<Preset> = vec![];
    let mut head: Option<(String, String, String)> = None;
    let mut body = String::new();
    let mut flush = |head: &mut Option<(String, String, String)>, body: &mut String| -> Result<(), String> {
        if let Some((name, category, about)) = head.take() {
            let mut v = defaults();
            apply(body, &mut v).map_err(|e| format!("{name}: {e}"))?;
            assign_pad(&mut v);
            out.push(Preset { name, category, about, values: Box::new(v) });
        }
        body.clear();
        Ok(())
    };
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        if let Some(h) = line.strip_prefix('[').and_then(|x| x.strip_suffix(']')) {
            flush(&mut head, &mut body)?;
            let mut it = h.split('|').map(|x| x.trim().to_string());
            head = Some((it.next().unwrap_or_default(), it.next().unwrap_or_default(), it.next().unwrap_or_default()));
        } else {
            body.push_str(line);
            body.push(' ');
        }
    }
    flush(&mut head, &mut body)?;
    Ok(out)
}

/// Reads one patch exactly as it was saved, without filling in the XY pad. Parameters this version
/// does not know are skipped, so newer projects still open.
pub fn parse_saved(text: &str) -> Result<Preset, String> {
    let mut lines = text.lines();
    let h = lines.next().and_then(|l| l.trim().strip_prefix('[')?.strip_suffix(']')).ok_or("missing header")?;
    let mut it = h.split('|').map(|x| x.trim().to_string());
    let mut v = defaults();
    let mut known: Vec<String> = vec![];
    let mut old: Option<Vec<usize>> = None;
    for t in lines.flat_map(str::split_whitespace) {
        let Some((k, x)) = t.split_once('=') else { continue };
        if let Some(i) = k.strip_prefix("chain.").and_then(|i| i.parse::<usize>().ok()) {
            // The first version had eleven modules and saved only those that had moved.
            let o = old.get_or_insert_with(|| (0..11).collect());
            if let (Some(m), true) = (module(&x.replace('_', "")), (1..=o.len()).contains(&i)) {
                o[i - 1] = m;
            }
        } else if k == "chain" || BY_ID.contains_key(k) {
            known.push(t.to_string());
        }
    }
    if let Some(o) = old {
        let o: Vec<String> = o.iter().map(|m| CHAIN_NAMES[*m].replace(' ', "")).collect();
        known.push(format!("chain={}", o.join(",")));
    }
    apply(&known.join(" "), &mut v)?;
    Ok(Preset {
        name: it.next().unwrap_or_default(),
        category: it.next().unwrap_or_default(),
        about: it.next().unwrap_or_default(),
        values: Box::new(v),
    })
}

/// Writes the parameters that differ from their defaults.
pub fn to_text(name: &str, category: &str, about: &str, v: &Values) -> String {
    let mut s = format!("[{name} | {category} | {about}]\n");
    let order: Vec<usize> = (0..CHAIN.len()).map(|i| SPECS[chain(i)].plain(v[chain(i)]) as usize).collect();
    if order != ORDER {
        let o: Vec<String> = order.iter().map(|m| CHAIN_NAMES[*m].replace(' ', "")).collect();
        s.push_str(&format!("chain={}\n", o.join(",")));
    }
    for (i, spec) in SPECS.iter().enumerate() {
        if spec.id.starts_with("chain.") {
            continue;
        }
        if (RACK_BASE..GRID_BASE).contains(&i) && (3..7).contains(&((i - RACK_BASE) % RACK_STRIDE)) {
            // Always written, since choosing an effect resets its knobs.
            let x = match spec.kind {
                Kind::Choice(c) => c[spec.plain(v[i]) as usize].replace(' ', "_"),
                _ => format!("{}%", v[i] * 100.0),
            };
            s.push_str(&format!("{}={x}\n", spec.id));
            continue;
        }
        if (v[i] - spec.default_norm()).abs() < 1e-5 {
            continue;
        }
        let p = spec.plain(v[i]);
        let val = match spec.kind {
            Kind::Choice(c) => c[p as usize].replace(' ', "_"),
            Kind::Bool => if p > 0.5 { "on" } else { "off" }.to_string(),
            _ => format!("{p}"),
        };
        s.push_str(&format!("{}={}\n", spec.id, val));
    }
    // Settings switch their module on when read back, so say so if it is meant to be off.
    for m in CHAIN {
        let on = on_param(m);
        if v[on] < 0.5 {
            s.push_str(&format!("{}=off\n", SPECS[on].id));
        }
    }
    s
}

pub static FACTORY: LazyLock<Vec<Preset>> = LazyLock::new(|| {
    let mut all = parse_file(include_str!("../presets/factory.txt")).expect("the factory library is covered by tests");
    all.extend(parse_file(include_str!("../presets/more.txt")).expect("the factory library is covered by tests"));
    all
});
/// How many of [`FACTORY`], from the start, Randomise breeds from.
pub const PARENTS: usize = 206;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn factory_parses_and_is_complete() {
        let first = parse_file(include_str!("../presets/factory.txt")).unwrap();
        assert_eq!(first.len(), PARENTS, "this changes what Randomise does");
        let mut f = first;
        f.extend(parse_file(include_str!("../presets/more.txt")).unwrap());
        let mut names: Vec<_> = f.iter().map(|p| p.name.clone()).collect();
        for p in &f {
            assert!(CATEGORIES.contains(&p.category.as_str()), "{}: {}", p.name, p.category);
            assert!(p.name.len() <= 18, "{} is too long for the display", p.name);
            assert!(!p.about.is_empty(), "{}", p.name);
        }
        names.sort();
        let n = names.len();
        names.dedup();
        assert_eq!(n, names.len(), "duplicate names");
    }
    #[test]
    fn first_version_patches_keep_their_order() {
        let p = parse_saved("[X | TONAL | y]\nchain.1=GRAIN\nchain.2=SHATTER\nchain.3=BUFFER\ngr.size=50").unwrap();
        let order: Vec<_> = (0..4).map(|i| SPECS[chain(i)].plain(p.values[chain(i)]) as usize).collect();
        assert_eq!(order, [2, 0, 1, 3]);
    }
    #[test]
    fn racks_and_grids_read_as_written() {
        let mut v = defaults();
        apply("f2.type=DELAY f2.a=1/8 f2.b=40% grid.b.fx2=x..x chain=FX2,GRAIN", &mut v).unwrap();
        let k = crate::fx::FX[SPECS[rack(1, 3)].plain(v[rack(1, 3)]) as usize].knobs;
        assert_eq!(k[0].unit.show(v[rack(1, 4)]), "1/8");
        assert!((v[rack(1, 5)] - 0.4).abs() < 1e-6 && v[rack(1, 0)] == 1.0 && v[P::GdOn as usize] == 1.0);
        assert_eq!(grid_bits(&v, 1, 13), 0x9999_9999);
        assert_eq!(grid_bits(&v, 0, 13), u32::MAX);
        assert_eq!(SPECS[chain(0)].plain(v[chain(0)]), 13.0);
    }
    #[test]
    fn text_round_trips() {
        let mut off = FACTORY[0].clone();
        off.values[P::GrOn as usize] = 0.0;
        for p in FACTORY.iter().chain([&off]) {
            let t = to_text(&p.name, &p.category, &p.about, &p.values);
            let q = parse_saved(&t).unwrap();
            for i in 0..N_PARAMS {
                let (a, b) = (SPECS[i].plain(p.values[i]), SPECS[i].plain(q.values[i]));
                assert!((a - b).abs() <= 1e-3 * a.abs().max(1.0), "{} {}: {a} {b}", p.name, SPECS[i].id);
            }
        }
    }
}
