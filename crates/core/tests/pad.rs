//! Randomised sounds: the pad must matter, and DIRT must never lose the music.
use photic_core::audition::randomise;
use photic_core::dsp::util::Rng;
use photic_core::engine::{Engine, Transport};
use photic_core::judge::{measure, Audio};
use photic_core::pad;
use photic_core::params::*;
use photic_core::presets::FACTORY;

const SR: f32 = 48_000.0;

fn music(gain: f32) -> Audio {
    let x: Vec<f32> = (0..(SR * 2.0) as usize)
        .map(|i| {
            let t = i as f32 / SR;
            let f = [220.0, 261.6, 329.6, 392.0][(t * 4.0) as usize % 4];
            let saw = (1..12).map(|h| (t * f * h as f32 * std::f32::consts::TAU).sin() / h as f32).sum::<f32>();
            saw * (-(t % 0.25) * 9.0).exp() * 0.3 * gain
        })
        .collect();
    [x.clone(), x]
}
fn render(v: &Values, src: &Audio) -> Audio {
    let mut e = Engine::new(SR);
    let mut a = src.clone();
    let [l, r] = &mut a;
    for (i, (l, r)) in l.chunks_mut(512).zip(r.chunks_mut(512)).enumerate() {
        e.process(l, r, v, Transport { playing: true, bpm: 120.0, beat: Some((i * 512) as f64 / SR as f64 * 2.0) });
        e.events.clear();
    }
    a
}
fn with(v: &Values, set: &[(P, f32)]) -> Values {
    let mut v = *v;
    set.iter().for_each(|(p, x)| v[*p as usize] = *x);
    v
}

/// Where the pad alone puts every parameter whose module is on.
fn resting(v: &Values) -> Vec<f32> {
    let read = |i: usize, f: usize| SPECS[slot(i, f)].plain(v[slot(i, f)]);
    let mut out = v.to_vec();
    for i in 0..N_SLOT {
        let (s, d) = (read(i, 0) as usize, read(i, 1) as usize);
        if matches!(s, 13 | 14) && d > 0 && read(i, 3) == 0.0 {
            out[DESTS[d]] += (v[if s == 13 { P::X } else { P::Y } as usize] * 2.0 - 1.0) * read(i, 2);
        }
    }
    (0..SLOT_BASE)
        .map(|i| {
            let m = SPECS[i].module;
            let off = CHAIN.contains(&m) && v[on_param(m)] < 0.5;
            if off || i == P::X as usize || i == P::Y as usize { 0.0 } else { out[i].clamp(0.0, 1.0) }
        })
        .collect()
}
fn same(a: &Values, b: &Values, what: &str) {
    for (i, (x, y)) in resting(a).iter().zip(resting(b)).enumerate() {
        assert!((x - y).abs() < 1e-4, "{what}: {} went from {x} to {y}", SPECS[i].id);
    }
}

#[test]
fn moving_the_pad_to_other_controls_keeps_the_sound() {
    let src = music(1.0);
    for (k, p) in FACTORY.iter().enumerate() {
        // Away from the middle, where the pad is at work.
        let v = with(&p.values, &[(P::X, 0.7), (P::Y, 0.35)]);
        let mut w = v;
        pad::clear(&mut w);
        same(&v, &w, &p.name);
        if k % 70 == 0 {
            same(&v, &pad::assign(&v, &src, SR, 120.0), &p.name);
        }
    }
}

#[test]
fn both_axes_shape_a_randomised_sound() {
    let src = music(1.0);
    let mut weak = 0;
    for s in 0..6 {
        let v = randomise(&defaults(), &src, SR, 120.0, &mut Rng::new(900 + s));
        for p in [P::X, P::Y] {
            assert!((0.09..=0.91).contains(&v[p as usize]), "the pad rests at an edge");
            let (a, b) = (render(&with(&v, &[(p, 0.0)]), &src), render(&with(&v, &[(p, 1.0)]), &src));
            weak += (measure(&a, &b, SR).change < 0.12) as u32;
        }
    }
    assert!(weak <= 1, "{weak} of 12 axes do next to nothing");
}

#[test]
fn dirt_keeps_quiet_music() {
    for gain in [1.0, 0.03, 0.003] {
        let src = music(gain);
        let clean = measure(&src, &render(&defaults(), &src), SR);
        for m in [0.3, 0.7, 1.0] {
            let st = measure(&src, &render(&with(&defaults(), &[(P::M1, m)]), &src), SR);
            assert!((st.loud - clean.loud).abs() < 4.0, "DIRT {m} on music at {gain}: {:+.1} dB", st.loud - clean.loud);
        }
    }
}
