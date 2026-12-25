//! What played notes do to the resonators, measured in the sound that comes out.
use photic_core::engine::{Engine, Midi, Transport};
use photic_core::params::*;
use photic_core::presets::parse_saved;

const SR: f32 = 48_000.0;

fn render(e: &mut Engine, v: &Values, seconds: f32) -> Vec<f32> {
    let mut seed = 7u32;
    let mut out = vec![];
    for _ in 0..(seconds * SR / 480.0) as usize {
        let mut l: Vec<f32> = (0..480)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 8) as f32 / (1 << 24) as f32 * 0.4 - 0.2
            })
            .collect();
        let mut r = l.clone();
        e.process(&mut l, &mut r, v, Transport::default());
        out.extend(l);
    }
    out
}
/// Strength of a note in the last second, added over the octaves the resonators use.
fn level(x: &[f32], class: usize) -> f32 {
    let x = &x[x.len() - SR as usize..];
    (3..6)
        .map(|oct| {
            let w = std::f32::consts::TAU * 440.0 * 2f32.powf((class as f32 + 12.0 * (oct as f32 + 1.0) - 69.0) / 12.0) / SR;
            let (a, b) = x.iter().enumerate().fold((0.0, 0.0), |(a, b), (i, s)| (a + s * (w * i as f32).cos(), b + s * (w * i as f32).sin()));
            a * a + b * b
        })
        .sum()
}
fn loudest(x: &[f32]) -> Vec<usize> {
    let mut n: Vec<usize> = (0..12).collect();
    n.sort_by(|a, b| level(x, *b).total_cmp(&level(x, *a)));
    let mut n = n[..3].to_vec();
    n.sort();
    n
}
fn patch() -> Values {
    *parse_saved("[T | TONAL | t]\nre.on=on\nre.mix=1\nre.chord=CHORD\nre.oct=3\nre.decay=6\nre.wide=0\nre.glide=5\ntonality=1\nmix=1").unwrap().values
}
fn set(v: &mut Values, p: P, x: f32) {
    v[p as usize] = SPECS[p as usize].norm(x);
}
fn play(e: &mut Engine, notes: &[u8], on: bool) {
    notes.iter().for_each(|n| e.note(*n, on));
}

#[test]
fn held_notes_tune_the_resonators() {
    let mut e = Engine::new(SR);
    let mut v = patch();
    set(&mut v, P::Key, 0.0);
    set(&mut v, P::Scale, 1.0);
    assert_eq!(loudest(&render(&mut e, &v, 2.0)), [0, 4, 7], "C major without MIDI");
    // F sharp, A sharp, C sharp: nothing in common with it.
    play(&mut e, &[54, 58, 61], true);
    assert_eq!(loudest(&render(&mut e, &v, 8.0)), [1, 6, 10], "the held chord");
    assert_eq!(e.played(), 1 << 1 | 1 << 6 | 1 << 10);
    play(&mut e, &[54, 58, 61], false);
    assert_eq!(loudest(&render(&mut e, &v, 8.0)), [0, 4, 7], "back to the key");

    e.midi = Midi::Latch;
    play(&mut e, &[54, 58, 61], true);
    play(&mut e, &[54, 58, 61], false);
    assert_eq!(loudest(&render(&mut e, &v, 8.0)), [1, 6, 10], "latched after release");
    play(&mut e, &[62, 65, 69], true);
    play(&mut e, &[62, 65, 69], false);
    assert_eq!(loudest(&render(&mut e, &v, 8.0)), [2, 5, 9], "the next chord replaces it");

    e.midi = Midi::Off;
    play(&mut e, &[54, 58, 61], true);
    assert_eq!(loudest(&render(&mut e, &v, 8.0)), [0, 4, 7], "ignored");
}

#[test]
fn a_note_sets_the_key() {
    let mut e = Engine::new(SR);
    let mut v = patch();
    set(&mut v, P::Scale, 1.0);
    assert_eq!(e.played_key(), None);
    e.midi = Midi::Key;
    play(&mut e, &[62, 50], true);
    assert_eq!(e.played_key(), Some(2.0), "the lowest note");
    play(&mut e, &[62, 50], false);
    play(&mut e, &[57], true);
    let k = e.played_key().unwrap();
    assert_eq!(k, 9.0);
    set(&mut v, P::Key, k);
    // A major: the scale's own chord on the new key, not just the one note.
    assert_eq!(loudest(&render(&mut e, &v, 3.0)), [1, 4, 9]);
    assert_eq!(e.played(), 0);
}
