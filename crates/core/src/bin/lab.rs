//! Offline test bench: renders every preset over a set of source loops and measures the result.
//!
//! `lab check [--src DIR] [--only TEXT]`  table of measurements, exits 1 on hard failures
//! `lab render --out DIR [--src DIR] [--only TEXT]`  also writes WAV files
//! `lab stress`  random parameter torture test
use photic_core::dsp::util::{hash, Rng};
use photic_core::judge::{measure, Audio, Stats};
use photic_core::engine::{Engine, Transport};
use photic_core::params::*;
use photic_core::presets::{Preset, FACTORY};
use photic_core::random;
use std::f32::consts::TAU;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

const SR: f32 = 48000.0;
const BPM: f64 = 120.0;

fn read_wav(path: &std::path::Path) -> Option<Audio> {
    let b = std::fs::read(path).ok()?;
    let mut i = 12;
    let mut out = [vec![], vec![]];
    while i + 8 <= b.len() {
        let id = &b[i..i + 4];
        let n = u32::from_le_bytes(b[i + 4..i + 8].try_into().ok()?) as usize;
        if id == b"data" {
            for f in b[i + 8..(i + 8 + n).min(b.len())].chunks_exact(8) {
                out[0].push(f32::from_le_bytes(f[..4].try_into().ok()?));
                out[1].push(f32::from_le_bytes(f[4..].try_into().ok()?));
            }
        }
        i += 8 + n + (n & 1);
    }
    Some(out)
}
fn write_wav(path: &std::path::Path, a: &Audio) {
    let n = a[0].len() as u32 * 4;
    let mut b = vec![];
    b.extend(b"RIFF");
    b.extend((36 + n).to_le_bytes());
    b.extend(b"WAVEfmt ");
    b.extend(16u32.to_le_bytes());
    b.extend(1u16.to_le_bytes());
    b.extend(2u16.to_le_bytes());
    b.extend((SR as u32).to_le_bytes());
    b.extend((SR as u32 * 4).to_le_bytes());
    b.extend(4u16.to_le_bytes());
    b.extend(16u16.to_le_bytes());
    b.extend(b"data");
    b.extend(n.to_le_bytes());
    for i in 0..a[0].len() {
        for c in a {
            b.extend(((c[i].clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
        }
    }
    std::fs::write(path, b).expect("write wav");
}

/// Built-in sources: drums, a minor chord progression, a plucked line and a formant "voice".
fn sources() -> Vec<(String, Audio)> {
    let len = (SR * 8.0) as usize;
    let beat = (SR * 60.0 / BPM as f32) as usize;
    let mut drums = vec![0.0f32; len];
    let mut rng = Rng::new(1);
    for s in 0..64 {
        let at = s * beat / 4;
        let (kick, snare) = (matches!(s % 16, 0 | 6 | 10), s % 8 == 4);
        for i in 0..beat.min(len - at) {
            let t = i as f32 / SR;
            let mut x = rng.bi() * (-t * 90.0).exp() * 0.18;
            if kick {
                x += (TAU * (48.0 * t + 6.0 * (1.0 - (-t * 30.0).exp()))).sin() * (-t * 9.0).exp() * 0.8;
            }
            if snare {
                x += (rng.bi() * 0.5 + (TAU * 190.0 * t).sin() * 0.4) * (-t * 16.0).exp() * 0.7;
            }
            drums[at + i] += x;
        }
    }
    let chords = [[48, 55, 60, 63], [44, 51, 60, 63], [51, 58, 62, 67], [46, 53, 62, 65]];
    let mut pad = [vec![0.0f32; len], vec![0.0f32; len]];
    for i in 0..len {
        let bar = (i / (beat * 4)) % 4;
        let e = ((i % (beat * 4)) as f32 / (SR * 0.05)).min(1.0);
        for (k, n) in chords[bar].iter().enumerate() {
            let f = 440.0 * 2f32.powf((*n as f32 - 69.0) / 12.0);
            for ch in 0..2 {
                let d = 1.0 + (ch as f32 - 0.5) * 0.004 + k as f32 * 0.0007;
                let p = (i as f32 as f64 * (f * d) as f64 / SR as f64).fract() as f32;
                pad[ch][i] += (0..6).map(|h| (TAU * p * (h + 1) as f32).sin() / (h + 1) as f32).sum::<f32>() * 0.09 * e;
            }
        }
    }
    let mut pluck = vec![0.0f32; len];
    let line = [60, 63, 67, 72, 70, 67, 63, 62];
    for s in 0..32 {
        let at = s * beat / 2;
        let f = 440.0 * 2f32.powf((line[s % 8] as f32 - 69.0) / 12.0);
        for i in 0..(beat * 2).min(len - at) {
            let t = i as f32 / SR;
            pluck[at + i] += (0..8).map(|h| (TAU * f * (h + 1) as f32 * t).sin() * (-t * (4.0 + 5.0 * h as f32)).exp() / (h + 1) as f32).sum::<f32>() * 0.35 * (t * 800.0).min(1.0);
        }
    }
    let mut vox = vec![0.0f32; len];
    let mut z = [[0.0f32; 2]; 3];
    for i in 0..len {
        let t = i as f32 / SR;
        let syl = (t * 3.0).fract();
        let f = [130.8, 155.6, 146.8, 116.5][(t * 0.75) as usize % 4] * (1.0 + 0.01 * (TAU * 5.0 * t).sin());
        let src = (((t * f).fract() * 2.0 - 1.0) * 0.6 + rng.bi() * 0.05) * (syl * 20.0).min(1.0) * (1.0 - syl).powf(0.6);
        let v = [[700.0, 1220.0, 2600.0], [300.0, 2200.0, 3000.0], [500.0, 900.0, 2400.0]][(t * 3.0) as usize % 3];
        let mut y = 0.0;
        for k in 0..3 {
            let w = TAU * v[k] / SR;
            let r = 0.985;
            let o = src * 0.03 + 2.0 * r * w.cos() * z[k][0] - r * r * z[k][1];
            z[k] = [o, z[k][0]];
            y += o;
        }
        vox[i] = y * 0.35;
    }
    // A growling bass: two detuned saws through FM and a wobbling filter.
    let mut growl = vec![0.0f32; len];
    let (mut lp, mut bp) = (0.0f32, 0.0f32);
    for i in 0..len {
        let t = i as f32 / SR;
        let f = [65.4, 65.4, 51.9, 58.3][(t * 0.5) as usize % 4];
        let fm = (TAU * f * 2.0 * t).sin() * 0.25;
        let x: f32 = [0.997, 1.003, 0.5].iter().map(|d| (t * f * d + fm).rem_euclid(1.0) * 2.0 - 1.0).sum();
        let cut = 250.0 + 2600.0 * (0.5 - 0.5 * (TAU * t * 3.0).cos()).powi(2);
        let g = (TAU * cut / SR).min(0.9);
        lp += g * bp;
        bp += g * (x - lp - 0.35 * bp);
        growl[i] = (lp * 1.4).tanh() * ((t * 2.0).fract() * 60.0).min(1.0);
    }
    for x in [&mut drums, &mut pluck, &mut vox, &mut growl] {
        let peak = x.iter().fold(0.0f32, |a, v| a.max(v.abs()));
        x.iter_mut().for_each(|v| *v *= 0.7 / peak);
    }
    vec![
        ("drums".into(), [drums.clone(), drums]),
        ("pad".into(), pad),
        ("pluck".into(), [pluck.clone(), pluck]),
        ("vox".into(), [vox.clone(), vox]),
        ("growl".into(), [growl.clone(), growl]),
    ]
}

/// Renders `src` followed by seven seconds of silence. Returns audio and seconds of CPU time.
fn render(v: &Values, src: &Audio, block: usize) -> (Audio, f32) {
    let mut e = Engine::new(SR);
    let tail = (SR * 7.0) as usize;
    let mut a = src.clone();
    a[0].resize(src[0].len() + tail, 0.0);
    a[1].resize(src[1].len() + tail, 0.0);
    let t0 = std::time::Instant::now();
    let n = a[0].len();
    let [l, r] = &mut a;
    let mut i = 0;
    while i < n {
        let m = block.min(n - i);
        let beat = i as f64 / SR as f64 * BPM / 60.0;
        e.process(&mut l[i..i + m], &mut r[i..i + m], v, Transport { playing: true, bpm: BPM, beat: Some(beat) });
        e.events.clear();
        i += m;
    }
    (a, t0.elapsed().as_secs_f32())
}

fn par<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let out = Mutex::new((0..items.len()).map(|_| None).collect::<Vec<Option<R>>>());
    // Leave a few cores for whatever else the machine is doing.
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get().saturating_sub(6).max(2));
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= items.len() {
                    break;
                }
                let r = f(&items[i]);
                out.lock().unwrap()[i] = Some(r);
            });
        }
    });
    out.into_inner().unwrap().into_iter().map(|x| x.unwrap()).collect()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let opt = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let mode = args.get(1).map(String::as_str).unwrap_or("check");
    if mode == "stress" {
        return stress();
    }
    let mut srcs = sources();
    if let Some(d) = opt("--src") {
        let mut files: Vec<_> = std::fs::read_dir(d).expect("source folder").filter_map(|f| f.ok()).map(|f| f.path()).collect();
        files.sort();
        for f in files {
            if f.extension().is_some_and(|e| e == "wav") {
                if let Some(mut a) = read_wav(&f) {
                    a.iter_mut().for_each(|c| c.truncate((SR * 8.0) as usize));
                    srcs.push((f.file_stem().unwrap().to_string_lossy().into(), a));
                }
            }
        }
    }
    let only = opt("--only").map(|s| s.to_uppercase());
    let out_dir = opt("--out");
    if let Some(d) = &out_dir {
        std::fs::create_dir_all(d).expect("output folder");
        for (n, a) in &srcs {
            write_wav(&std::path::Path::new(d).join(format!("_dry {n}.wav")), a);
        }
    }
    match mode {
        "fx" => return fx(&srcs, only.as_deref(), out_dir.as_deref()),
        "color" => return color(&srcs, out_dir.as_deref()),
        "similar" => return similar(&srcs),
        "randomise" => return randomise(&srcs, opt("--n").and_then(|n| n.parse().ok()).unwrap_or(60)),
        "dirt" => return dirt(&srcs, opt("--n").and_then(|n| n.parse().ok()).unwrap_or(300)),
        "pad" => return pad(&srcs, opt("--n").and_then(|n| n.parse().ok()).unwrap_or(48)),
        "key" => {
            for (n, a) in &srcs {
                println!("{n:<12} {:?}", photic_core::audition::find_key(a, SR).map(|(k, s, c)| (KEYS[k], SCALES[s], c)));
            }
            return;
        }
        _ => {}
    }
    let list: Vec<&Preset> = FACTORY
        .iter()
        .filter(|p| only.as_ref().is_none_or(|o| p.name.to_uppercase().contains(o) || p.category.contains(o.as_str())))
        .collect();
    let jobs: Vec<(usize, usize)> = (0..list.len()).flat_map(|p| (0..srcs.len()).map(move |s| (p, s))).collect();
    let res = par(&jobs, |&(p, s)| {
        let (a, cpu) = render(&list[p].values, &srcs[s].1, 256);
        if let Some(d) = &out_dir {
            write_wav(&std::path::Path::new(d).join(format!("{} - {} - {}.wav", list[p].category, list[p].name, srcs[s].0)), &a);
        }
        let mut m = measure(&srcs[s].1, &a, SR);
        m.load = cpu / (a[0].len() as f32 / SR) * 100.0;
        m
    });
    println!("{:<10}{:<19}{:>13} {:>5} {:>5} {:>4} {:>5} {:>6} {:>5} {:>4} {:>4} {:>5} {:>5} {:>5} {:>6} {:>5}  flags", "category", "preset", "loud min/max", "peak", "lim%", "gap%", "side", "corr", "brt", "fz%", "lo%", "clk/s", "chg", "evo", "tail", "cpu%");
    let mut fail = 0;
    for (p, pr) in list.iter().enumerate() {
        let r = &res[p * srcs.len()..(p + 1) * srcs.len()];
        let mean = |f: &dyn Fn(&Stats) -> f32| r.iter().map(f).sum::<f32>() / r.len() as f32;
        let max = |f: &dyn Fn(&Stats) -> f32| r.iter().map(f).fold(f32::MIN, f32::max);
        let min = |f: &dyn Fn(&Stats) -> f32| r.iter().map(f).fold(f32::MAX, f32::min);
        let (lo, hi) = (min(&|s| s.loud), max(&|s| s.loud));
        let mut flags = String::new();
        for (st, (name, _)) in r.iter().zip(&srcs) {
            let f = st.flags();
            if !f.is_empty() {
                flags.push_str(&format!("{name}:{} ", f.join("+")));
            }
        }
        if mean(&|s| s.change) < 0.25 && pr.category != "SUBTLE" {
            flags.push_str("TAME");
        }
        fail += r.iter().any(|s| s.bad) as i32;
        println!("{:<10}{:<19}{:>6.1}/{:>6.1} {:>5.2} {:>5.2} {:>4.0} {:>5.1} {:>6.2} {:>5.0} {:>4.0} {:>4.0} {:>5.1} {:>5.2} {:>5.2} {:>6.0} {:>5.2}  {}",
            pr.category, pr.name, lo, hi, max(&|s| s.peak), max(&|s| s.limited) * 100.0, max(&|s| s.gaps) * 100.0,
            mean(&|s| s.side), min(&|s| s.corr), mean(&|s| s.bright), max(&|s| s.fizz) * 100.0, max(&|s| s.low) * 100.0,
            max(&|s| s.clicks), mean(&|s| s.change), mean(&|s| s.evolve), max(&|s| s.tail_db), mean(&|s| s.load), flags);
    }
    if fail > 0 {
        std::process::exit(1);
    }
}

/// Every rack effect alone: its start values and random rolls, on every source. Prints how loud it
/// is, so the catalogue's trims can be set, and anything that went wrong.
fn fx(srcs: &[(String, Audio)], only: Option<&str>, out: Option<&str>) {
    use photic_core::fx::{ALL, FX};
    const ROLLS: usize = 5;
    let list: Vec<usize> = (0..ALL.len()).filter(|i| only.is_none_or(|o| FX[*i].name.contains(o))).collect();
    let jobs: Vec<(usize, usize, usize)> =
        list.iter().flat_map(|f| (0..ROLLS).flat_map(move |r| (0..srcs.len()).map(move |s| (*f, r, s)))).collect();
    let res = par(&jobs, |&(f, roll, s)| {
        let mut v = defaults();
        v[P::Auto as usize] = 0.0;
        v[rack(0, 0)] = 1.0;
        v[rack(0, 3)] = SPECS[rack(0, 3)].norm(f as f32);
        let mut g = Rng::new(hash(f as u32, roll as u32));
        for (i, k) in FX[f].knobs.iter().enumerate() {
            v[rack(0, 4 + i)] = if roll == 0 { k.start } else { k.lo + (k.hi - k.lo) * g.uni() };
        }
        if roll > 2 {
            v[rack(0, 13)] = SPECS[rack(0, 13)].norm(g.bi() * 0.5);
            v[rack(0, 10)] = g.uni();
            v[rack(0, 14)] = g.uni();
        }
        let src = &srcs[s].1;
        let short = [src[0][..(SR * 4.0) as usize].to_vec(), src[1][..(SR * 4.0) as usize].to_vec()];
        let (a, cpu) = render(&v, &short, 256);
        if let (Some(d), 0) = (out, roll) {
            write_wav(&std::path::Path::new(d).join(format!("{} - {}.wav", FX[f].name, srcs[s].0)), &a);
        }
        let mut m = measure(&short, &a, SR);
        m.load = cpu / (a[0].len() as f32 / SR) * 100.0;
        m
    });
    println!("{:<15}{:>6} {:>6} {:>6} {:>5} {:>5} {:>5} {:>5} {:>6} {:>5}  flags", "effect", "start", "mean", "max", "peak", "chg", "clk/s", "gap%", "tail", "cpu%");
    let per = ROLLS * srcs.len();
    for (i, f) in list.iter().enumerate() {
        let r = &res[i * per..(i + 1) * per];
        let mean = |r: &[Stats], g: &dyn Fn(&Stats) -> f32| r.iter().map(g).sum::<f32>() / r.len() as f32;
        let max = |g: &dyn Fn(&Stats) -> f32| r.iter().map(g).fold(f32::MIN, f32::max);
        let mut count = std::collections::BTreeMap::new();
        for s in r {
            for x in s.flags() {
                *count.entry(x).or_insert(0) += 1;
            }
        }
        println!("{:<15}{:>6.1} {:>6.1} {:>6.1} {:>5.2} {:>5.2} {:>5.1} {:>5.0} {:>6.0} {:>5.2}  {}", FX[*f].name,
            mean(&r[..srcs.len()], &|s| s.loud), mean(r, &|s| s.loud), max(&|s| s.loud), max(&|s| s.peak), mean(r, &|s| s.change),
            max(&|s| s.clicks), max(&|s| s.gaps) * 100.0, max(&|s| s.tail_db), mean(r, &|s| s.load),
            count.iter().map(|(k, n)| format!("{k}:{n}")).collect::<Vec<_>>().join(" "));
        // Smooth sources must stay smooth.
        for (j, s) in r.iter().enumerate() {
            let name = &srcs[j % srcs.len()].0;
            if s.clicks > 4.0 && ["pad", "growl"].contains(&name.as_str()) {
                println!("{:>20} clicks {:.1} on {name}, roll {}", "", s.clicks, j / srcs.len());
            }
        }
    }
}

/// Share of the spectral peaks' energy that lies within a quarter tone of the given notes.
fn in_tune(a: &Audio, classes: u16) -> f32 {
    const N: usize = 8192;
    let mut st = photic_core::dsp::stft::Stft::new(N);
    let (mut l, mut r) = (a[0].clone(), a[1].clone());
    let (mut good, mut all) = (0.0f32, 1e-9f32);
    st.process(&mut l, &mut r, |s| {
        let m: Vec<f32> = (0..N / 2).map(|k| s[0][k].norm_sqr() + s[1][k].norm_sqr()).collect();
        for k in 12..(6000.0 / SR * N as f32) as usize {
            if m[k] > m[k - 1] && m[k] >= m[k + 1] && m[k] > 4.0 * m[k - 3] && m[k] > 4.0 * m[k + 3] {
                let (x, y, z) = (m[k - 1].max(1e-20).ln(), m[k].ln(), m[k + 1].max(1e-20).ln());
                let f = (k as f32 + 0.5 * (x - z) / (x - 2.0 * y + z)) * SR / N as f32;
                let note = photic_core::dsp::tune::note(f);
                let near = photic_core::dsp::tune::Tune::nearest_in(classes, note);
                all += m[k].sqrt();
                if (note - near).abs() < 0.3 {
                    good += m[k].sqrt();
                }
            }
        }
    });
    good / all
}

/// How well COLOR forces each source onto a C minor ninth, for every mode and focus.
fn color(srcs: &[(String, Audio)], out: Option<&str>) {
    let tune = photic_core::dsp::tune::Tune::default();
    let classes = tune.classes(5, 0);
    println!("share of partials on the chord (random would be about {:.0}%)", classes.count_ones() as f32 / 12.0 * 60.0);
    print!("{:<22}", "");
    for (n, _) in srcs {
        print!("{:>9}", &n[..n.len().min(8)]);
    }
    println!("   loud  clk  cpu%");
    let short: Vec<Audio> = srcs.iter().map(|(_, a)| [a[0][..(SR * 4.0) as usize].to_vec(), a[1][..(SR * 4.0) as usize].to_vec()]).collect();
    let dry = par(&short, |a| in_tune(a, classes));
    print!("{:<22}", "dry");
    dry.iter().for_each(|x| print!("{:>8.0}%", x * 100.0));
    println!();
    let mut rows = vec![];
    for (m, name) in COLOR_MODES.iter().enumerate() {
        rows.push((name.to_string(), format!("co.mode={m} co.glide=0")));
    }
    for f in FOCUS {
        rows.push((format!("COLOR {f}"), format!("co.focus={f} co.glide=0")));
    }
    for (n, t) in [("PURE", "co.pure=1"), ("ROUGH", "co.pure=0"), ("ELECTRIFY", "co.elec=1"), ("SUSTAIN", "co.sust=0.7"), ("SHIFT +7", "co.shift=7"), ("FORMANT -12", "co.form=-12"), ("PUNCH", "co.trans=1"), ("EVERYTHING", "co.elec=1 co.sust=1 co.wide=1 co.gamma=1 co.mode=BLOOM")] {
        rows.push((n.into(), t.into()));
    }
    let jobs: Vec<(usize, usize)> = (0..rows.len()).flat_map(|r| (0..srcs.len()).map(move |s| (r, s))).collect();
    let res = par(&jobs, |&(r, s)| {
        let mut v = defaults();
        photic_core::presets::apply(&format!("autogain=off ma.mono=0 co.floor=20 co.trans=0 {}", rows[r].1), &mut v).expect("valid");
        let (a, cpu) = render(&v, &short[s], 256);
        if let Some(d) = out {
            write_wav(&std::path::Path::new(d).join(format!("color {} - {}.wav", rows[r].0, srcs[s].0)), &a);
        }
        (in_tune(&a, classes), measure(&short[s], &a, SR), cpu / (a[0].len() as f32 / SR) * 100.0)
    });
    for (r, row) in rows.iter().enumerate() {
        let q = &res[r * srcs.len()..(r + 1) * srcs.len()];
        print!("{:<22}", row.0);
        q.iter().for_each(|x| print!("{:>8.0}%", x.0 * 100.0));
        let n = q.len() as f32;
        println!(" {:>6.1} {:>4.1} {:>5.2}  {}", q.iter().map(|x| x.1.loud).sum::<f32>() / n, q.iter().map(|x| x.1.clicks).fold(0.0, f32::max), q.iter().map(|x| x.2).sum::<f32>() / n,
            q.iter().flat_map(|x| x.1.flags()).collect::<Vec<_>>().join(" "));
    }
}

/// Random patches, block sizes and sudden value jumps must never produce broken audio.
fn stress() {
    let srcs = sources();
    let seeds: Vec<u32> = (0..240).collect();
    let bad: Vec<String> = par(&seeds, |&seed| {
        let mut g = Rng::new(hash(seed, 99));
        let sr = [44100.0, 48000.0, 96000.0][g.below(3)];
        let mut e = Engine::new(sr);
        let mut v = defaults();
        let mut peak = 0.0f32;
        let src = &srcs[seed as usize % srcs.len()].1;
        let mut i = 0;
        let mut round = 0;
        while i + 1024 < (SR * 5.0) as usize {
            if round % 40 == 0 {
                for x in v.iter_mut() {
                    if g.chance(0.6) {
                        *x = [0.0, 1.0, g.uni(), g.uni()][g.below(4)];
                    }
                }
                v[P::Out as usize] = SPECS[P::Out as usize].norm(0.0);
            }
            round += 1;
            let m = 1 + g.below(1024);
            let mut l = src[0][i..i + m].to_vec();
            let mut r = src[1][i..i + m].to_vec();
            if g.chance(0.002) {
                l[0] = f32::NAN;
            }
            let bpm = 30.0 + g.uni() as f64 * 250.0;
            e.process(&mut l, &mut r, &v, Transport { playing: g.chance(0.5), bpm, beat: Some(g.uni() as f64 * 100.0 - 4.0) });
            e.events.clear();
            for x in l.iter().chain(&r) {
                if !x.is_finite() {
                    return format!("seed {seed}: non-finite at {i}");
                }
                peak = peak.max(x.abs());
            }
            i += m;
        }
        if peak > 2.5 { format!("seed {seed}: peak {peak}") } else { String::new() }
    });
    let mut rng = Rng::new(3);
    for i in 0..40 {
        let (a, b) = (&FACTORY[rng.below(FACTORY.len())], &FACTORY[rng.below(FACTORY.len())]);
        let v = random::breed(a, b, &defaults(), &mut rng);
        assert!(v.iter().all(|x| (0.0..=1.0).contains(x)), "breed {i}");
    }
    let bad: Vec<_> = bad.into_iter().filter(|b| !b.is_empty()).collect();
    println!("{} of {} random patches misbehaved", bad.len(), seeds.len());
    for b in &bad {
        println!("  {b}");
    }
    if !bad.is_empty() {
        std::process::exit(1);
    }
}

/// Finds presets that sound nearly the same as another one.
fn similar(srcs: &[(String, Audio)]) {
    let use_ = [&srcs[0].1, &srcs[srcs.len() - 1].1];
    let prints = par(&FACTORY, |p| {
        use_.iter().flat_map(|s| {
            let short = [s[0][..(SR * 4.0) as usize].to_vec(), s[1][..(SR * 4.0) as usize].to_vec()];
            photic_core::judge::fingerprint(&render(&p.values, &short, 256).0)
        }).collect::<Vec<f32>>()
    });
    let mut rows = vec![];
    for i in 0..prints.len() {
        let near = (0..prints.len()).filter(|j| *j != i).map(|j| {
            let d = prints[i].iter().zip(&prints[j]).map(|(a, b)| (a - b).powi(2)).sum::<f32>().sqrt();
            (d, j)
        }).min_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
        rows.push((near.0, i, near.1));
    }
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    println!("closest pairs (distance; median {:.2})", rows[rows.len() / 2].0);
    for (d, i, j) in rows.iter().take(12) {
        println!("  {d:.2}  {} ~ {}", FACTORY[*i].name, FACTORY[*j].name);
    }
}

/// Presses the randomise button many times and judges the winners on audio the audition did not
/// use.
fn randomise(srcs: &[(String, Audio)], n: u32) {
    let seeds: Vec<u32> = (0..n).collect();
    // Each press uses several threads itself, so run these one after another.
    let mut bad = 0;
    let mut raw_bad = 0;
    let (mut time, mut worst) = (0.0f32, 0.0f32);
    let mut wins = vec![];
    for &s in &seeds {
        let mut rng = Rng::new(hash(s, 5));
        let src = &srcs[s as usize % srcs.len()];
        let half = (SR * 4.0) as usize;
        let heard = [src.1[0][..half].to_vec(), src.1[1][..half].to_vec()];
        let t = std::time::Instant::now();
        let v = photic_core::audition::randomise(&defaults(), &heard, SR, BPM, &mut rng);
        let e = t.elapsed().as_secs_f32();
        time += e;
        worst = worst.max(e);
        let raw = random::breed(&FACTORY[rng.below(FACTORY.len())], &FACTORY[rng.below(FACTORY.len())], &defaults(), &mut rng);
        wins.push((src.0.clone(), src.1.clone(), v, raw));
    }
    let res = par(&wins, |(_, a, v, raw)| {
        (measure(a, &render(v, a, 256).0, SR), measure(a, &render(raw, a, 256).0, SR))
    });
    for ((name, ..), (st, raw)) in wins.iter().zip(&res) {
        raw_bad += !raw.flags().is_empty() as u32;
        if !st.flags().is_empty() {
            bad += 1;
            println!("  {name}: {} loud {:.1} gaps {:.2} clicks {:.1} tail {:.0}", st.flags().join("+"), st.loud, st.gaps, st.clicks, st.tail_db);
        }
    }
    let m = |f: &dyn Fn(&Stats) -> f32| res.iter().map(|(s, _)| f(s)).sum::<f32>() / res.len() as f32;
    println!("{n} presses: {bad} flagged after audition ({raw_bad} without it); change {:.2}, loudness {:+.1} dB; {:.0} ms per press, worst {:.0} ms",
        m(&|s| s.change), m(&|s| s.loud), time / n as f32 * 1000.0, worst * 1000.0);
}

/// How much the pad and DIRT do on randomised sounds: change between the two ends of each axis
/// (0 = nothing, 1 = unrelated), problems at the edges of the pad, and level against DIRT.
fn pad(srcs: &[(String, Audio)], n: u32) {
    let short: Vec<(String, Audio)> =
        srcs.iter().map(|(n, a)| (n.clone(), [a[0][..(SR * 4.0) as usize].to_vec(), a[1][..(SR * 4.0) as usize].to_vec()])).collect();
    let mut wins = vec![];
    let t = std::time::Instant::now();
    for s in 0..n {
        let mut rng = Rng::new(hash(s, 5));
        let src = &short[s as usize % short.len()];
        wins.push((src, photic_core::audition::randomise(&defaults(), &src.1, SR, BPM, &mut rng)));
    }
    println!("{:.0} ms per press", t.elapsed().as_secs_f32() * 1000.0 / n as f32);
    const DIRT: [f32; 4] = [0.25, 0.5, 0.75, 1.0];
    let res = par(&wins, |((_, src), v)| {
        let go = |set: &[(P, f32)], gain: f32| {
            let mut v = *v;
            set.iter().for_each(|(p, x)| v[*p as usize] = *x);
            let mut a = src.clone();
            a.iter_mut().flatten().for_each(|x| *x *= gain);
            let out = render(&v, &a, 256).0;
            (measure(&a, &out, SR), out)
        };
        let base = go(&[], 1.0);
        let ends = [P::X, P::Y].map(|p| [go(&[(p, 0.0)], 1.0), go(&[(p, 1.0)], 1.0)]);
        let moves = [0, 1].map(|i| measure(&ends[i][0].1, &ends[i][1].1, SR).change);
        let edge: Vec<_> = ends.iter().flatten().map(|e| &e.0).filter(|s| !s.flags().is_empty()).map(|s| s.flags().join("+")).collect();
        // DIRT on the music as it is, and 24 dB quieter.
        let dirt = [1.0, 0.063].map(|g| {
            let b = go(&[], g).0;
            DIRT.map(|m| { let s = go(&[(P::M1, m)], g).0; (s.loud - b.loud, s.gaps - b.gaps, s.fizz) })
        });
        (base.0, moves, edge, dirt)
    });
    let routes = |v: &Values| (0..N_SLOT).filter_map(|i| {
        let (s, d) = (SPECS[slot(i, 0)].plain(v[slot(i, 0)]) as usize, SPECS[slot(i, 1)].plain(v[slot(i, 1)]) as usize);
        (matches!(s, 13 | 14) && d > 0).then(|| format!("{}>{}", if s == 13 { "X" } else { "Y" }, SPECS[DESTS[d]].id))
    }).collect::<Vec<_>>().join(" ");
    for (((name, _), v), r) in wins.iter().zip(&res) {
        let d = |k: usize| r.3[k].iter().map(|x| format!("{:+.0}{}", x.0, if x.1 > 0.2 { "!" } else { "" })).collect::<Vec<_>>().join(" ");
        println!("{name:<8} x {:.2} y {:.2} | dirt {:<18} quiet {:<18} | {} | {}", r.1[0], r.1[1], d(0), d(1), r.2.join(","), routes(v));
    }
    let count = |f: &dyn Fn(&(Stats, [f32; 2], Vec<String>, [[(f32, f32, f32); 4]; 2])) -> bool| res.iter().filter(|r| f(r)).count();
    let mean = |i: usize| res.iter().map(|r| r.1[i]).sum::<f32>() / res.len() as f32;
    println!("mean change x {:.2} y {:.2}; nearly dead (<0.15): x {} y {}, both {}; trouble at an edge {}; dirt drops >6 dB: {} (quiet music {}), rises >6 dB: {}, opens gaps: {} of {n}",
        mean(0), mean(1), count(&|r| r.1[0] < 0.15), count(&|r| r.1[1] < 0.15), count(&|r| r.1[0] < 0.15 && r.1[1] < 0.15), count(&|r| !r.2.is_empty()),
        count(&|r| r.3[0].iter().any(|d| d.0 < -6.0)), count(&|r| r.3[1].iter().any(|d| d.0 < -6.0)),
        count(&|r| r.3.iter().flatten().any(|d| d.0 > 6.0)), count(&|r| r.3.iter().flatten().any(|d| d.1 > 0.2)));
}

/// Turns DIRT up on many bred sounds with music at several levels, looking for sound that is lost.
fn dirt(srcs: &[(String, Audio)], n: u32) {
    let jobs: Vec<u32> = (0..n).collect();
    let res = par(&jobs, |&s| {
        let mut rng = Rng::new(hash(s, 77));
        let v = random::breed(&FACTORY[rng.below(FACTORY.len())], &FACTORY[rng.below(FACTORY.len())], &defaults(), &mut rng);
        let (name, src) = &srcs[s as usize % srcs.len()];
        let gain = [0.0f32, -20.0, -35.0, -50.0][(s / srcs.len() as u32) as usize % 4];
        let n = (SR * 2.5) as usize;
        let a: Audio = [0, 1].map(|c| src[c][..n].iter().map(|x| x * 10f32.powf(gain / 20.0)).collect());
        let go = |m: f32| {
            let mut v = v;
            v[P::M1 as usize] = m;
            measure(&a, &render(&v, &a, 256).0, SR)
        };
        let base = go(0.0);
        let r = [0.35, 0.7, 1.0].map(|m| { let s = go(m); (s.loud - base.loud, s.gaps - base.gaps, s.bright / base.bright.max(1.0), s.fizz) });
        (name.clone(), gain, v, base, r)
    });
    for g in [0.0f32, -20.0, -35.0, -50.0] {
        for had in [false, true] {
            let l: Vec<_> = res.iter().filter(|r| r.1 == g && (r.2[P::CrOn as usize] > 0.5) == had).collect();
            let worst = l.iter().map(|r| r.4.iter().map(|x| x.0).fold(0.0f32, f32::min)).fold(0.0f32, f32::min);
            let k = |f: &dyn Fn(f32) -> bool| l.iter().filter(|r| r.4.iter().any(|x| f(x.0))).count();
            println!("music {g:>4} dB, crusher {}: {:>3} sounds, lose >6 dB {:>3}, >20 dB {:>3}, gain >6 dB {:>3}, worst {worst:.0} dB", if had { "in use" } else { "off   " }, l.len(), k(&|x| x < -6.0), k(&|x| x < -20.0), k(&|x| x > 6.0));
        }
    }
    let mut l: Vec<_> = res.iter().collect();
    l.sort_by(|a, b| a.4[2].0.total_cmp(&b.4[2].0));
    for r in l.iter().take(14) {
        let p = |p: P| SPECS[p as usize].plain(r.2[p as usize]);
        println!("{:<8} {:>4} dB | {} | on {} type {} drive {:.0} bits {:.1} rate {:.1} mix {:.2} auto {:.2} base {:.0}", r.0, r.1, r.4.iter().map(|x| format!("{:+.0}/{:.2}", x.0, x.1)).collect::<Vec<_>>().join(" "),
            p(P::CrOn), p(P::CrType), p(P::CrDrive), p(P::CrBits), p(P::CrRate), p(P::CrMix), p(P::Auto), r.3.loud);
    }
}
