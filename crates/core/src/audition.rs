//! Randomising by audition: invent several patches, render each one offline on audio the plugin
//! has just heard, and only hand over one that measures well. Also finds the key of that audio.
use crate::dsp::util::Rng;
use crate::engine::{Engine, Transport};
use crate::judge::{fingerprint, measure, Audio};
use crate::pad;
use crate::params::*;
use crate::presets::{Preset, FACTORY, PARENTS};
use crate::random;
use std::f32::consts::TAU;

/// Longest excerpt that candidates are tried on, in seconds.
const EXCERPT: f32 = 4.0;
/// Silence rendered after it, to catch patches that never stop.
const TAIL: f32 = 4.0;

/// The liveliest stretch of the recording, or a stand-in if there is nothing to hear.
fn excerpt(recent: &Audio, sr: f32) -> Audio {
    let want = (EXCERPT * sr) as usize;
    let n = recent[0].len().min(recent[1].len());
    let e = recent[0][..n].iter().map(|x| x * x).sum::<f32>() / n.max(1) as f32;
    if n > want / 4 && e > 1e-5 {
        let from = n.saturating_sub(want);
        return [recent[0][from..n].to_vec(), recent[1][from..n].to_vec()];
    }
    // Plucked minor chord tones over soft hits.
    let mut out = vec![0.0f32; want];
    let mut rng = Rng::new(1);
    let step = (sr * 0.25) as usize;
    for (s, note) in [48, 60, 63, 67, 55, 72, 63, 60, 51, 63, 67, 70, 55, 67, 62, 58].iter().enumerate() {
        let f = 440.0 * 2f32.powf((*note as f32 - 69.0) / 12.0);
        for i in 0..(step * 3).min(want.saturating_sub(s * step)) {
            let t = i as f32 / sr;
            let tone: f32 = (1..7).map(|h| (TAU * f * h as f32 * t).sin() * (-t * (3.0 + 3.0 * h as f32)).exp() / h as f32).sum();
            out[s * step + i] += (tone * 0.25 + rng.bi() * (-t * 70.0).exp() * 0.12) * (t * 900.0).min(1.0);
        }
    }
    [out.clone(), out]
}

pub(crate) fn render(v: &Values, src: &Audio, sr: f32, bpm: f64, tail: f32) -> Audio {
    let mut e = Engine::new(sr);
    let mut a = src.clone();
    let n = src[0].len() + (tail * sr) as usize;
    a[0].resize(n, 0.0);
    a[1].resize(n, 0.0);
    let [l, r] = &mut a;
    for (i, (l, r)) in l.chunks_mut(512).zip(r.chunks_mut(512)).enumerate() {
        let beat = (i * 512) as f64 / sr as f64 * bpm / 60.0;
        e.process(l, r, v, Transport { playing: true, bpm, beat: Some(beat) });
        e.events.clear();
    }
    a
}

pub(crate) struct Take {
    pub values: Values,
    score: f32,
    pub clean: bool,
    /// Nothing wrong, though maybe close to it.
    pub fine: bool,
    print: Vec<f32>,
}

pub(crate) fn judge(v: Values, src: &Audio, sr: f32, bpm: f64) -> Take {
    // Judge the full effect, whatever the mix knob says.
    let mut wet = v;
    wet[P::Mix as usize] = 1.0;
    wet[P::Out as usize] = SPECS[P::Out as usize].default_norm();
    let out = render(&wet, src, sr, bpm, TAIL);
    let st = measure(src, &out, sr);
    let bright = {
        let x = &src[0];
        let d = x.windows(2).map(|w| (w[1] - w[0]).powi(2)).sum::<f32>();
        (d / x.iter().map(|v| v * v).sum::<f32>().max(1e-9)).sqrt() * sr / TAU
    };
    // Stay clear of the limits, since the music will not be exactly this excerpt.
    let clean = st.flags().is_empty()
        && (-3.5..=3.2).contains(&st.loud)
        && st.gaps < 0.25
        && st.clicks < 5.0
        && st.tail_db < -30.0;
    Take { score: st.score(bright), clean, fine: st.flags().is_empty(), values: v, print: fingerprint(&out) }
}

/// Tries every idea on a few threads.
pub(crate) fn audition(ideas: Vec<Values>, src: &Audio, sr: f32, bpm: f64) -> Vec<Take> {
    spread(&ideas, |v| judge(*v, src, sr, bpm))
}

/// Works through a list on a few threads, leaving most of the machine to the music.
pub(crate) fn spread<T: Sync, R: Send>(list: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let threads = std::thread::available_parallelism().map_or(2, |n| (n.get() / 3).clamp(1, 4));
    let next = AtomicUsize::new(0);
    let mut out: Vec<(usize, R)> = std::thread::scope(|s| {
        let hs: Vec<_> = (0..threads)
            .map(|_| {
                s.spawn(|| {
                    let mut mine = vec![];
                    while let Some((i, x)) = Some(next.fetch_add(1, Ordering::Relaxed)).and_then(|i| list.get(i).map(|x| (i, x))) {
                        mine.push((i, f(x)));
                    }
                    mine
                })
            })
            .collect();
        hs.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
    });
    out.sort_by_key(|x| x.0);
    out.into_iter().map(|x| x.1).collect()
}

/// Picks among the best clean takes, favouring ones that sound unlike what is playing now.
fn choose(mut takes: Vec<Take>, now: &[f32], novelty: f32, rng: &mut Rng) -> Vec<Values> {
    takes.retain(|t| t.clean);
    for t in &mut takes {
        let d = t.print.iter().zip(now).map(|(a, b)| (a - b).powi(2)).sum::<f32>().sqrt();
        t.score += (d * 0.15).min(1.0) * novelty;
    }
    takes.sort_by(|a, b| b.score.total_cmp(&a.score));
    let n = takes.len().min(3);
    if n > 0 {
        takes[..n].rotate_left(rng.below(n));
    }
    takes[..n].iter().map(|t| t.values).collect()
}

/// A brand new patch. Key, scale, mix, output and the other mix-fitting controls stay put.
pub fn randomise(current: &Values, recent: &Audio, sr: f32, bpm: f64, rng: &mut Rng) -> Values {
    let src = excerpt(recent, sr);
    let now = fingerprint(&render(current, &src, sr, bpm, TAIL));
    let pick = |rng: &mut Rng| -> &'static Preset { &FACTORY[rng.below(PARENTS)] };
    for _ in 0..3 {
        let ideas = (0..12).map(|_| random::breed(pick(rng), pick(rng), current, rng)).collect();
        let mut best: Option<(f32, Values)> = None;
        for v in choose(audition(ideas, &src, sr, bpm), &now, 1.0, rng) {
            let v = pad::assign(&v, &src, sr, bpm);
            let s = pad::strength(&v, &src, sr, bpm);
            if best.as_ref().is_none_or(|b| s > b.0) {
                best = Some((s, v));
            }
            // Good enough; otherwise see whether the runner-up gives the pad more to do.
            if s > 0.15 {
                break;
            }
        }
        if let Some((_, v)) = best {
            return v;
        }
    }
    // Unusual material: fall back to whichever untouched preset suits it best.
    let ideas = (0..12).map(|_| keep_context(*pick(rng).values, current)).collect();
    let mut takes = audition(ideas, &src, sr, bpm);
    takes.sort_by(|a, b| b.score.total_cmp(&a.score));
    takes.first().map_or(*current, |t| pad::assign(&t.values, &src, sr, bpm))
}

/// A variation on the current patch.
pub fn mutate(current: &Values, amount: f32, recent: &Audio, sr: f32, bpm: f64, rng: &mut Rng) -> Values {
    let src = excerpt(recent, sr);
    let now = fingerprint(&render(current, &src, sr, bpm, TAIL));
    for round in 0..3 {
        let ideas = (0..8)
            .map(|_| {
                let mut v = *current;
                random::mutate(&mut v, amount / (1 + round) as f32, rng);
                v
            })
            .collect();
        if let Some(&v) = choose(audition(ideas, &src, sr, bpm), &now, 0.6, rng).first() {
            return v;
        }
    }
    // The current patch itself is extreme on purpose; just give it a new random pattern.
    let mut v = *current;
    v[P::Seed as usize] = rng.uni();
    v
}

/// Re-rolls one module, auditioned in the context of the whole patch.
pub fn dice(current: &Values, module: Module, recent: &Audio, sr: f32, bpm: f64, rng: &mut Rng) -> Values {
    let src = excerpt(recent, sr);
    let ideas: Vec<Values> = (0..8)
        .map(|_| {
            let mut v = *current;
            random::dice(&mut v, module, rng);
            v
        })
        .collect();
    let mut takes = audition(ideas, &src, sr, bpm);
    takes.sort_by(|a, b| (b.clean, b.score).partial_cmp(&(a.clean, a.score)).unwrap_or(std::cmp::Ordering::Equal));
    let n = takes.iter().filter(|t| t.clean).count().clamp(1, 4);
    takes.get(rng.below(n)).map_or(*current, |t| t.values)
}


/// Carries key, scale and output level over to a preset that is about to be loaded.
pub fn keep_context(mut v: Values, current: &Values) -> Values {
    for k in [P::Key, P::Scale, P::Out] {
        v[k as usize] = current[k as usize];
    }
    v
}

/// Estimates key and scale (major or minor) from a recording. Returns indices into [`KEYS`] and
/// [`SCALES`] and a confidence from 0 to 1, or nothing if the audio is silent or unpitched.
pub fn find_key(a: &Audio, sr: f32) -> Option<(usize, usize, f32)> {
    let n = 8192;
    let len = a[0].len().min(a[1].len());
    if len < n {
        return None;
    }
    let fft = realfft::RealFftPlanner::<f32>::new().plan_fft_forward(n);
    let mut time = fft.make_input_vec();
    let mut spec = fft.make_output_vec();
    let mut chroma = [0.0f32; 12];
    let mut at = 0;
    while at + n <= len {
        for i in 0..n {
            let w = 0.5 - 0.5 * (TAU * i as f32 / n as f32).cos();
            time[i] = (a[0][at + i] + a[1][at + i]) * w;
        }
        fft.process(&mut time, &mut spec).ok()?;
        let mag: Vec<f32> = spec.iter().map(|c| c.norm()).collect();
        for k in 2..mag.len() - 2 {
            // Spectral peaks only, so noise and transients count for little.
            if mag[k] > mag[k - 1] && mag[k] >= mag[k + 1] && mag[k] > 1.8 * mag[k - 2] && mag[k] > 1.8 * mag[k + 2] {
                let (x, y, z) = (mag[k - 1].max(1e-9).ln(), mag[k].ln(), mag[k + 1].max(1e-9).ln());
                let f = (k as f32 + 0.5 * (x - z) / (x - 2.0 * y + z)) * sr / n as f32;
                if (55.0..2200.0).contains(&f) {
                    let note = crate::dsp::tune::note(f);
                    let off = (note - note.round()).abs();
                    chroma[(note.round() as i32).rem_euclid(12) as usize] += mag[k].sqrt() * (1.0 - off * 1.5).max(0.0);
                }
            }
        }
        at += n / 2;
    }
    let total: f32 = chroma.iter().sum();
    if total < 1.0 {
        return None;
    }
    const MAJ: [f32; 12] = [6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88];
    const MIN: [f32; 12] = [6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17];
    let corr = |p: &[f32; 12], key: usize| {
        let (mp, mc) = (p.iter().sum::<f32>() / 12.0, total / 12.0);
        let (mut n, mut a, mut b) = (0.0, 1e-9f32, 1e-9f32);
        for i in 0..12 {
            let (x, y) = (p[i] - mp, chroma[(i + key) % 12] - mc);
            n += x * y;
            a += x * x;
            b += y * y;
        }
        n / (a * b).sqrt()
    };
    let mut all: Vec<(f32, usize, usize)> = (0..12).flat_map(|k| [(corr(&MAJ, k), k, 1), (corr(&MIN, k), k, 2)]).collect();
    all.sort_by(|a, b| b.0.total_cmp(&a.0));
    let (best, key, scale) = all[0];
    (best > 0.35).then_some((key, scale, best.clamp(0.0, 1.0)))
}
