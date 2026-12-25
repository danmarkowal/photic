//! Keeps pitches as tonal or as atonal as the user wants.
use super::util::{lerp, smoothstep, Rng};

/// Pitch classes of each entry in [`crate::params::SCALES`].
const MASKS: [&[u8]; 16] = [
    &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11],
    &[0, 2, 4, 5, 7, 9, 11],
    &[0, 2, 3, 5, 7, 8, 10],
    &[0, 2, 3, 5, 7, 9, 10],
    &[0, 1, 3, 5, 7, 8, 10],
    &[0, 2, 4, 6, 7, 9, 11],
    &[0, 2, 4, 5, 7, 9, 10],
    &[0, 2, 3, 5, 7, 8, 11],
    &[0, 2, 4, 7, 9],
    &[0, 3, 5, 7, 10],
    &[0, 3, 5, 6, 7, 10],
    &[0, 2, 4, 6, 8, 10],
    &[0, 2, 3, 5, 6, 8, 9, 11],
    &[0, 2, 3, 7, 8],
    &[0, 7],
    &[0],
];

/// Tonality 0 leaves pitches free, 0.5 pulls them to semitones and 1 locks them to the scale.
#[derive(Clone, Copy, Debug)]
pub struct Tune {
    pub key: f32,
    pub scale: usize,
    pub tonality: f32,
    /// Held MIDI notes override the chord.
    pub held: [u8; 8],
    pub n_held: usize,
}
impl Default for Tune {
    fn default() -> Self {
        Tune { key: 0.0, scale: 2, tonality: 1.0, held: [0; 8], n_held: 0 }
    }
}

pub fn hz(note: f32) -> f32 {
    440.0 * super::util::semi(note - 69.0)
}
pub fn note(hz: f32) -> f32 {
    69.0 + 12.0 * (hz.max(1e-3) / 440.0).log2()
}

impl Tune {
    fn nearest(&self, x: f32) -> f32 {
        let oct = (x / 12.0).floor();
        let pc = x - oct * 12.0;
        let mut best = (99.0, 0.0);
        for &d in MASKS[self.scale] {
            for w in [-12.0, 0.0, 12.0] {
                let n = d as f32 + w;
                let e = (n - pc).abs();
                if e < best.0 {
                    best = (e, n);
                }
            }
        }
        oct * 12.0 + best.1
    }
    /// `d`-th scale degree above the root, in semitones. Negative degrees go down.
    pub fn degree(&self, d: i32) -> f32 {
        let m = MASKS[self.scale];
        let n = m.len() as i32;
        d.div_euclid(n) as f32 * 12.0 + m[d.rem_euclid(n) as usize] as f32
    }
    /// Continuous version for knobs and glides. `x` is semitones relative to the key.
    pub fn snap(&self, x: f32) -> f32 {
        if self.tonality < 0.5 {
            lerp(x, x.round(), smoothstep(self.tonality * 2.0))
        } else {
            lerp(x.round(), self.nearest(x), smoothstep((self.tonality - 0.5) * 4.0))
        }
    }
    /// For random picks: decides per event whether the scale is respected, so half-way settings
    /// give a mix of right and wrong notes rather than all of them being slightly off.
    pub fn pick(&self, x: f32, rng: &mut Rng) -> f32 {
        let r = rng.uni();
        if self.tonality < 0.5 {
            if r < self.tonality * 2.0 { x.round() } else { x }
        } else if r <= (self.tonality - 0.5) * 2.0 {
            self.nearest(x)
        } else {
            x.round()
        }
    }
    pub fn snap_hz(&self, f: f32) -> f32 {
        hz(self.snap(note(f) - self.key) + self.key)
    }
    /// A random interval of up to `spread` semitones either way, following a
    /// [`crate::params::HARMONY`] mode.
    pub fn interval(&self, mode: usize, spread: f32, rng: &mut Rng) -> f32 {
        if spread < 0.05 {
            return 0.0;
        }
        let free = rng.bi() * spread;
        let table: &[f32] = match mode {
            0 => return self.pick(free, rng),
            // Triangular: stays closer to the source.
            1 => return self.pick((free + rng.bi() * spread) * 0.5, rng),
            4 => &[-24.0, -12.0, -5.0, 0.0, 7.0, 12.0, 19.0, 24.0],
            5 => &[-24.0, -12.0, 0.0, 12.0, 24.0],
            6 => &[-2.0, -1.0, 0.0, 1.0, 2.0, 3.0],
            m => {
                // Stacked thirds from the scale.
                let tones = if m == 2 { 3 } else { 4 };
                for _ in 0..8 {
                    let k = rng.below(tones * 5) as i32 - tones as i32 * 2;
                    let oct = k.div_euclid(tones as i32) as f32 * 12.0;
                    let x = oct + self.chord_tone(k.rem_euclid(tones as i32) as usize);
                    if x.abs() <= spread + 0.01 {
                        return self.loosen(x, rng);
                    }
                }
                return 0.0;
            }
        };
        for _ in 0..8 {
            let x = table[rng.below(table.len())];
            if x.abs() <= spread + 0.01 {
                return self.loosen(x, rng);
            }
        }
        0.0
    }
    /// Root, third, fifth, seventh. In scales without seven notes, the nearest scale tone.
    fn chord_tone(&self, i: usize) -> f32 {
        if MASKS[self.scale].len() == 7 {
            self.degree(i as i32 * 2)
        } else {
            self.nearest([0.0, 3.5, 7.0, 10.0][i])
        }
    }
    /// Detunes chord intervals when the tonality is low.
    fn loosen(&self, x: f32, rng: &mut Rng) -> f32 {
        let loose = 1.0 - (self.tonality * 2.0).min(1.0);
        x + rng.bi() * loose * 3.0
    }
    /// Note `i` of a chord voicing for the resonators, as a MIDI note.
    pub fn chord(&self, mode: usize, i: usize, octave: i32, rng: &mut Rng) -> f32 {
        if self.n_held > 0 {
            let up = (i / self.n_held) as f32 * 12.0;
            return self.held[i % self.n_held] as f32 + up;
        }
        let root = self.key + 12.0 * (octave as f32 + 1.0);
        let x = match mode {
            0 => rng.uni() * 30.0,
            1 => self.degree([0, 2, 4, 5, 7, 9][i % 6]),
            2 => [0.0, 7.0, 12.0, 12.0 + self.chord_tone(1), 19.0, 24.0][i % 6],
            3 => {
                let t = [0usize, 2, 3, 1, 2, 3][i % 6];
                self.chord_tone(t) + if i >= 3 { 12.0 } else { 0.0 }
            }
            4 => [0.0, 7.0, 12.0, 19.0, 24.0, 31.0][i % 6],
            5 => [0.0, 12.0, 24.0, 0.05, 12.05, 36.0][i % 6],
            _ => [0.0, 1.0, 2.0, 6.0, 11.0, 13.0][i % 6],
        };
        let x = if mode == 0 { self.pick(x, rng) } else { x };
        root + self.loosen(x, rng)
    }
    /// Pitch classes (C = bit 0) of a [`crate::params::COLOR_NOTES`] entry built on a scale degree.
    /// Held MIDI notes win.
    pub fn classes(&self, notes: usize, degree: i32) -> u16 {
        let pc = |x: f32| 1u16 << (x.round() as i32).rem_euclid(12);
        if self.n_held > 0 {
            return self.held[..self.n_held].iter().fold(0, |m, h| m | pc(*h as f32));
        }
        if notes == 0 {
            return MASKS[self.scale].iter().fold(0, |m, d| m | pc(self.key + *d as f32));
        }
        // Thirds of the scale, or their nearest relatives in scales that are not built on seven.
        let steps: &[i32] = [&[0][..], &[0, 4], &[0, 2, 4], &[0, 2, 4, 6], &[0, 2, 4, 6, 1], &[0, 2, 4, 6, 1, 3], &[0, 3, 4], &[0, 2, 4, 5, 1]][notes - 1];
        let seven = MASKS[self.scale].len() == 7;
        steps.iter().fold(0, |m, s| {
            let x = if seven {
                self.degree(degree + s)
            } else {
                self.nearest([0.0, 2.0, 3.5, 5.0, 7.0, 9.0, 10.0][*s as usize] + self.degree(degree))
            };
            m | pc(self.key + x)
        })
    }
    /// The note of a pitch class set that lies closest to `x`.
    pub fn nearest_in(classes: u16, x: f32) -> f32 {
        let base = x.round() as i32;
        for d in 0..=12 {
            let (a, b) = if x >= base as f32 { (base + d, base - d) } else { (base - d, base + d) };
            for n in [a, b] {
                if classes >> n.rem_euclid(12) & 1 == 1 {
                    return n as f32;
                }
            }
        }
        x
    }
    /// The next note of a pitch class set above (or below) `x`, `steps` times.
    pub fn walk(classes: u16, x: f32, steps: i32) -> f32 {
        let mut n = x.round() as i32;
        if classes == 0 {
            return x;
        }
        for _ in 0..steps.abs() {
            loop {
                n += steps.signum();
                if classes >> n.rem_euclid(12) & 1 == 1 {
                    break;
                }
            }
        }
        n as f32
    }
    /// Snapping for rack knobs: 0 leaves `x` alone, 1 uses the scale, 2 the chord.
    pub fn snap_note(&self, how: usize, x: f32) -> f32 {
        match how {
            0 => x,
            1 => self.snap(x - self.key) + self.key,
            _ => Self::nearest_in(self.classes(4, 0), x),
        }
    }
    /// A random chord or scale tone within `range` semitones above the root.
    pub fn hop(&self, mode: usize, octave: i32, rng: &mut Rng) -> f32 {
        let root = self.key + 12.0 * (octave as f32 + 1.0);
        if self.n_held > 0 {
            return self.held[rng.below(self.n_held)] as f32 + 12.0 * rng.below(3) as f32;
        }
        match mode {
            0 | 1 | 6 => root + self.pick(rng.uni() * 26.0, rng),
            _ => root + self.interval(mode, 24.0, rng).rem_euclid(36.0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn full_tonality_stays_in_scale() {
        let mut rng = Rng::new(4);
        for scale in 0..16 {
            let t = Tune { scale, ..Default::default() };
            for mode in [0, 1, 2, 3] {
                for _ in 0..500 {
                    let x = t.interval(mode, 24.0, &mut rng);
                    let pc = x.rem_euclid(12.0);
                    assert!(
                        MASKS[scale].iter().any(|d| (*d as f32 - pc).abs() < 1e-3),
                        "scale {scale} mode {mode} gave {x}"
                    );
                }
            }
        }
        assert!((t_snap(1.0, 1.3) - 2.0).abs() < 1e-4 || (t_snap(1.0, 1.3) - 0.0).abs() < 1e-4);
        assert!((t_snap(0.0, 1.3) - 1.3).abs() < 1e-6);
        assert!((t_snap(0.5, 1.3) - 1.0).abs() < 1e-6);
    }
    fn t_snap(tonality: f32, x: f32) -> f32 {
        Tune { tonality, ..Default::default() }.snap(x)
    }
}
