//! Wires the pad of a randomised sound to what shapes it most. Every control that is in use is
//! tried at both ends of its useful range on the audio at hand, and the ones that change the
//! sound most, in different ways, get the two axes.
use crate::audition::{judge, render, spread};
use crate::fx::{Unit, FX};
use crate::judge::{fingerprint, measure, Audio};
use crate::params::*;
use crate::random::{protected, range};
use std::f32::consts::TAU;

const PAD: [P; 2] = [P::X, P::Y];
/// Position of X and Y among the modulation sources.
const SRC: [usize; 2] = [13, 14];
/// How many controls are worth trying, and on how much audio.
const TRIES: usize = 26;
const LISTEN: f32 = 2.0;

fn read(v: &Values, i: usize, field: usize) -> usize {
    SPECS[slot(i, field)].plain(v[slot(i, field)]) as usize
}
fn write(v: &mut Values, i: usize, set: [f32; 4]) {
    for (f, x) in set.into_iter().enumerate() {
        v[slot(i, f)] = SPECS[slot(i, f)].norm(x);
    }
}
/// Whether the module a parameter belongs to is switched on.
fn live(v: &Values, i: usize) -> bool {
    let m = SPECS[i].module;
    !CHAIN.contains(&m) || v[on_param(m)] > 0.5
}

/// Takes the pad off a patch without changing how it sounds, and drops modulation that goes
/// nowhere. Leaves at least four slots free.
pub fn clear(v: &mut Values) {
    let at = PAD.map(|p| v[p as usize] * 2.0 - 1.0);
    for i in 0..N_SLOT {
        let (s, d, via) = (read(v, i, 0), read(v, i, 1), read(v, i, 3));
        if s == 0 || d == 0 {
            continue;
        }
        let amt = SPECS[slot(i, 2)].plain(v[slot(i, 2)]);
        let pad = |s: usize| SRC.iter().position(|x| *x == s);
        let by = pad(via).map_or(1.0, |k| at[k] * 0.5 + 0.5);
        if !live(v, DESTS[d]) {
            write(v, i, [0.0; 4]);
        } else if let Some(k) = pad(s) {
            if via == 0 || pad(via).is_some() {
                v[DESTS[d]] = (v[DESTS[d]] + at[k] * amt * by).clamp(0.0, 1.0);
            }
            write(v, i, [0.0; 4]);
        } else if pad(via).is_some() {
            write(v, i, [s as f32, d as f32, amt * by, 0.0]);
        }
    }
    let free = |v: &Values| (0..N_SLOT).filter(|i| read(v, *i, 0) == 0 || read(v, *i, 1) == 0).count();
    while free(v) < 4 {
        let size = |i: usize| if read(v, i, 0) == 0 || read(v, i, 1) == 0 { 9.0 } else { SPECS[slot(i, 2)].plain(v[slot(i, 2)]).abs() };
        let least = (0..N_SLOT).min_by(|a, b| size(*a).total_cmp(&size(*b))).unwrap_or(0);
        write(v, least, [0.0; 4]);
    }
    for p in PAD {
        v[p as usize] = 0.5;
    }
}

/// How likely a control is to be the interesting one. Zero for what a pad should leave alone.
fn promise(v: &Values, i: usize) -> f32 {
    if (RACK_BASE..GRID_BASE).contains(&i) {
        let (s, f) = ((i - RACK_BASE) / RACK_STRIDE, (i - RACK_BASE) % RACK_STRIDE);
        let knob = |k: usize| FX[read_fx(v, s)].knobs[k].unit;
        return match f {
            4..=6 if matches!(knob(f - 4), Unit::Unused | Unit::List(_)) => 0.0,
            4..=6 => [1.0, 0.9, 0.75][f - 4],
            7 => 0.8,
            13 => 0.7,
            _ => 0.0,
        };
    }
    let id = SPECS[i].id.as_str();
    // Blending the lanes is only worth it if both of them do something.
    let lane = |want: usize| CHAIN.iter().any(|m| { let on = on_param(*m); v[on] > 0.5 && SPECS[on + 2].plain(v[on + 2]) as usize == want });
    match id {
        "morph" if !(lane(0) && lane(1)) => 0.0,
        _ if [".mix", ".width", ".wide", ".low", ".pre", ".swing", ".jit", ".floor", ".damp"].iter().any(|e| id.ends_with(e)) => 0.0,
        "fi.cut" | "gr.size" | "gr.pitch" | "ri.freq" | "co.form" | "co.shift" | "sp.stretch" | "sp.smear" | "bu.size" | "sh.pitch" | "re.decay" | "cr.drive" => 1.0,
        "gr.pos" | "gr.spray" | "gr.rate" | "gr.spread" | "gr.stretch" | "re.bright" | "ri.fm" | "de.feed" | "rv.shim" | "sh.prob" | "sp.scramble" | "co.gamma" | "bu.ratio" => 0.9,
        _ => 0.7,
    }
}
fn read_fx(v: &Values, s: usize) -> usize {
    SPECS[rack(s, 3)].plain(v[rack(s, 3)]) as usize
}

/// The average spectrum in quarter octaves, in dB against its own mean, so level is left out.
fn colour(a: &Audio, sr: f32) -> Vec<f32> {
    const N: usize = 4096;
    let fft = realfft::RealFftPlanner::<f32>::new().plan_fft_forward(N);
    let (mut time, mut spec) = (fft.make_input_vec(), fft.make_output_vec());
    let mut e = [1e-9f32; 32];
    for at in (0..a[0].len().saturating_sub(N)).step_by(N / 2) {
        for i in 0..N {
            time[i] = (a[0][at + i] + a[1][at + i]) * (0.5 - 0.5 * (TAU * i as f32 / N as f32).cos());
        }
        if fft.process(&mut time, &mut spec).is_ok() {
            for (k, c) in spec.iter().enumerate().skip(1) {
                let b = (k as f32 * sr / N as f32 / 70.0).log2() * 4.0;
                if (0.0..32.0).contains(&b) {
                    e[b as usize] += c.norm_sqr();
                }
            }
        }
    }
    let top = e.iter().copied().fold(0.0, f32::max);
    let l = e.map(|x| 10.0 * (x / top).max(1e-5).log10());
    let mean = l.iter().sum::<f32>() / 32.0;
    l.iter().map(|x| x - mean).collect()
}

/// What a take sounds like: its colour, then how it moves.
fn sound(out: &Audio, sr: f32) -> Vec<f32> {
    let mut f: Vec<f32> = colour(out, sr).iter().map(|x| x / 40.0).collect();
    f.extend(fingerprint(out).iter().map(|x| x * 0.25));
    f
}
fn gap(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| (x - y).powi(2)).sum::<f32>().sqrt()
}

/// One control and what it did.
struct Knob {
    i: usize,
    lo: f32,
    hi: f32,
    /// How far apart the two ends sound, less if one of them has problems.
    reach: f32,
    way: Vec<f32>,
    /// Whether turning it up makes things brighter.
    brighter: bool,
}

/// A control on an axis: it rests at `base` when the pad is at `s` (-1 to 1).
#[derive(Clone, Copy)]
struct Route {
    axis: usize,
    i: usize,
    base: f32,
    half: f32,
    s: f32,
}

fn wire(v: &Values, routes: &[Route], scale: [f32; 2]) -> Values {
    let mut v = *v;
    let mut free = (0..N_SLOT).filter(|i| read(&v, *i, 0) == 0 || read(&v, *i, 1) == 0).collect::<Vec<_>>().into_iter();
    for r in routes {
        let (Some(at), Some(d)) = (free.next(), DESTS.iter().position(|d| *d == r.i)) else { break };
        let h = r.half * scale[r.axis];
        // At rest the pad adds back exactly what is taken off here.
        v[r.i] = r.base - r.s * h;
        write(&mut v, at, [SRC[r.axis] as f32, d as f32, h, 0.0]);
        v[PAD[r.axis] as usize] = r.s * 0.5 + 0.5;
    }
    v
}

/// The loudest stretch of `LISTEN` seconds.
fn stretch(src: &Audio, sr: f32) -> Audio {
    let n = ((LISTEN * sr) as usize).min(src[0].len());
    let e = |at: usize| src[0][at..at + n].iter().step_by(7).map(|x| x * x).sum::<f32>();
    let at = (0..=src[0].len() - n).step_by((sr * 0.25) as usize).max_by(|a, b| e(*a).total_cmp(&e(*b))).unwrap_or(0);
    [0, 1].map(|c| src[c][at..at + n].to_vec())
}

/// The weaker of the two axes: how different its ends sound, from 0 to 1.
pub fn strength(v: &Values, src: &Audio, sr: f32, bpm: f64) -> f32 {
    let short = stretch(src, sr);
    let spots = [(P::X, 0.0), (P::X, 1.0), (P::Y, 0.0), (P::Y, 1.0)];
    let out = spread(&spots, |(p, x)| {
        let mut v = *v;
        v[*p as usize] = *x;
        v[P::Mix as usize] = 1.0;
        render(&v, &short, sr, bpm, 0.0)
    });
    out.chunks_exact(2).map(|e| measure(&e[0], &e[1], sr).change).fold(1.0, f32::min)
}

/// Gives X and Y to the controls that matter most here. With the pad left where this puts it, the
/// patch sounds just as it did.
pub fn assign(v: &Values, src: &Audio, sr: f32, bpm: f64) -> Values {
    let mut v = *v;
    clear(&mut v);
    let short = stretch(src, sr);
    let listen = |v: &Values| {
        let mut wet = *v;
        wet[P::Mix as usize] = 1.0;
        let mut out = render(&wet, &short, sr, bpm, 0.0);
        out.iter_mut().for_each(|c| c.truncate(short[0].len()));
        out
    };
    let mut list: Vec<(f32, usize)> = DESTS[1..].iter().filter(|i| live(&v, **i) && !protected(**i)).map(|i| (promise(&v, *i), *i)).filter(|x| x.0 > 0.0).collect();
    list.sort_by(|a, b| b.0.total_cmp(&a.0));
    list.truncate(TRIES);
    let ends = |i: usize| {
        let (lo, hi) = range(i, &v);
        (lo.min(hi).min(v[i]), hi.max(lo).max(v[i]))
    };
    let jobs: Vec<(usize, f32)> = list.iter().flat_map(|(_, i)| { let (lo, hi) = ends(*i); [(*i, lo), (*i, hi)] }).collect();
    let heard = spread(&jobs, |(i, x)| {
        let mut v = v;
        v[*i] = *x;
        let out = listen(&v);
        let st = measure(&short, &out, sr);
        (sound(&out, sr), st.bright, st.flags().is_empty())
    });
    let mut knobs: Vec<Knob> = list
        .iter()
        .zip(heard.chunks_exact(2))
        .map(|((w, i), e)| {
            let (lo, hi) = ends(*i);
            let fit = match (e[0].2, e[1].2) { (true, true) => 1.0, (false, false) => 0.3, _ => 0.6 };
            Knob { i: *i, lo, hi, reach: gap(&e[0].0, &e[1].0) * fit * (0.6 + 0.4 * w), way: e[0].0.iter().zip(&e[1].0).map(|(a, b)| b - a).collect(), brighter: e[1].1 > e[0].1 }
        })
        .collect();
    knobs.sort_by(|a, b| b.reach.total_cmp(&a.reach));

    // X takes the strongest, Y the strongest that does something else. Then a helper for each.
    let mut routes: Vec<Route> = vec![];
    let mut used: Vec<usize> = vec![];
    let alike = |a: &Knob, b: &Knob| {
        let dot: f32 = a.way.iter().zip(&b.way).map(|(x, y)| x * y).sum();
        let len = |k: &Knob| k.way.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-6);
        (dot / (len(a) * len(b))).abs()
    };
    let leads: Vec<usize> = {
        let first = (!knobs.is_empty()).then_some(0);
        let second = first.and_then(|f| {
            let worth = |k: usize| knobs[k].reach * (1.0 - 0.6 * alike(&knobs[f], &knobs[k])) * if SPECS[knobs[k].i].module == SPECS[knobs[f].i].module { 0.75 } else { 1.0 };
            (0..knobs.len()).filter(|k| *k != f).max_by(|a, b| worth(*a).total_cmp(&worth(*b)))
        });
        first.into_iter().chain(second).collect()
    };
    for (axis, k) in leads.iter().enumerate() {
        let k = &knobs[*k];
        let (c, h) = ((k.lo + k.hi) * 0.5, ((k.hi - k.lo) * 0.5).max(1e-3));
        let way = if k.brighter { 1.0 } else { -1.0 };
        // Never rest right at the edge: there has to be somewhere to go both ways.
        let s = ((v[k.i] - c) / h * way).clamp(-0.8, 0.8);
        let up = s * way;
        let half = ((k.hi - v[k.i]) / (1.0 - up)).max((v[k.i] - k.lo) / (1.0 + up));
        routes.push(Route { axis, i: k.i, base: v[k.i], half: half.min(1.0) * way, s });
        used.push(k.i);
    }
    for axis in 0..leads.len() {
        let s = routes[axis].s;
        let lead = &knobs[leads[axis]];
        // The way each helper has more room to move without leaving its range.
        let room = |k: &Knob, g: f32| ((k.hi - v[k.i]) / (1.0 - s * g)).min((v[k.i] - k.lo) / (1.0 + s * g));
        let pick = knobs.iter().filter(|k| !used.contains(&k.i) && SPECS[k.i].module != SPECS[lead.i].module).find_map(|k| {
            let g = if room(k, 1.0) >= room(k, -1.0) { 1.0 } else { -1.0 };
            let h = room(k, g).min(0.5) * 0.8;
            (h > 0.1 && k.reach > 0.25 * lead.reach).then_some(Route { axis, i: k.i, base: v[k.i], half: h * g, s })
        });
        if let Some(r) = pick {
            used.push(r.i);
            routes.push(r);
        }
    }

    // Walk round the edge of the pad; rein in an axis that breaks something out there.
    let mut scale = [1.0f32; 2];
    for _ in 0..4 {
        let wired = wire(&v, &routes, scale);
        let spots = [(Some(0.0), None), (Some(1.0), None), (None, Some(0.0)), (None, Some(1.0)), (Some(0.0), Some(0.0)), (Some(1.0), Some(0.0)), (Some(0.0), Some(1.0)), (Some(1.0), Some(1.0))];
        let fine = spread(&spots, |(x, y)| {
            let mut v = wired;
            for (p, to) in PAD.into_iter().zip([x, y]) {
                if let Some(to) = to {
                    v[p as usize] = *to;
                }
            }
            judge(v, src, sr, bpm).fine
        });
        if fine.iter().all(|f| *f) {
            return wired;
        }
        let edge = [fine[0] && fine[1], fine[2] && fine[3]];
        for axis in 0..2 {
            // Only a corner is off: both give a little.
            scale[axis] *= if !edge[axis] { 0.6 } else if edge[0] && edge[1] { 0.8 } else { 1.0 };
        }
    }
    wire(&v, &routes, scale)
}
