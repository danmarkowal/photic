# PHOTIC

A glitch effect that turns simple sounds into evolving ones, from fully in key to fully atonal.
VST3 and CLAP, written in Rust with [NIH-plug](https://github.com/robbert-vdh/nih-plug).

## Download and install (macOS)

1. Download [photic-macos.zip](https://github.com/danmarkowal/photic/releases/latest/download/photic-macos.zip),
   the latest build for Apple Silicon and Intel Macs. Earlier builds are on the
   [Releases page](https://github.com/danmarkowal/photic/releases).
2. Double-click the zip if your browser has not unpacked it already. You get a folder with
   `PHOTIC.vst3` and `PHOTIC.clap`. Ableton Live uses the VST3.
3. Quit your DAW. In Finder, choose Go > Go to Folder, enter `~/Library/Audio/Plug-Ins/VST3`, and
   move `PHOTIC.vst3` there, replacing any older copy. The CLAP goes in `~/Library/Audio/Plug-Ins/CLAP`.
4. The plugin is not notarised by Apple, so macOS blocks a downloaded copy. Allow it in Terminal:

       xattr -dr com.apple.quarantine ~/Library/Audio/Plug-Ins/VST3/PHOTIC.vst3

   For the CLAP, do the same with `~/Library/Audio/Plug-Ins/CLAP/PHOTIC.clap`.
5. In Ableton Live: Settings > Plug-Ins, switch on "Use VST3 Plug-In System Folders", rescan.

Every change to the plugin on `main` is built by GitHub Actions and published as a new release.

To build and install it yourself, for the current user:

    ./install.sh

## Using it

1. Put it on a track and press play.
2. Press a character on the left (TONAL, DELAY, WIDE...) for a random preset of that kind, or
   **RANDOMISE** for a new sound. Randomise invents 12 candidates, renders each on the audio it has
   just heard, throws out the broken ones and picks among the best.
3. Nudge it: drag the star, turn DIRT / SPACE / DRIFT / BREAK, or press **MUTATE** (a variation)
   or **REROLL** (same sound, new random pattern).

- **TONALITY**: 100% locks pitches to the key, 50% is chromatic, 0% is free.
- **CHAOS**: scales all randomness.
- On a randomised sound the pad is wired by ear: PHOTIC tries every control that is in use at both
  ends and gives X and Y to the ones that change the sound most. The labels name them.
- **RANDOM LOOP**: ENDLESS never repeats; SONG or a number of bars makes the randomness repeat.
- **KEY**: guessed from the audio until you set it or press FIND. It is a guess, so check it.
- Right click a knob to modulate it. Double click resets. Shift drags finely. The wheel works too.
- In the bottom strip, the lamp switches a module, the name opens it, dragging reorders it.
- **COLOR** moves every partial of the sound onto a chord in your key. Feed it a growl, drums or
  noise. NOTES keeps harmonics natural, COLOR forces all of them, PRISM fans out left and right,
  SWARM keeps changing, INVERT flips high and low, BLOOM adds a chord on top. FOCUS trades speed
  for clean tuning. Start from the CHROMATIC presets.
- **FX 1 to FX 4** each hold any of 89 effects. Click the name for the list. The first knob has its
  own envelope, which can snap to the scale or chord.
- **GRID** decides which modules play on which step, with four patterns. Click a row's name for
  ready-made steps. In MIDI mode the lowest C, C#, D and D# choose the pattern.
- The piano button next to the key says what MIDI notes do: nothing, set the key (the lowest note),
  play the notes that the resonators, COLOR and chord effects are tuned to, or play and latch them
  until the next chord. Presets and Randomise leave this choice alone.
- On a Mac, a window that holds only PHOTIC loses its title bar. Drag it by the button with four arrows,
  the wordmark or any gap in the top bar, and close it with the X.
- The eye button opens the view menu: window sizes that fit your screen, and calm mode, which has
  much less flashing. NEW starts a new, empty sound.
- Point at anything for two lines of help at the bottom right.
- SAVE asks for a name and then writes to `~/Library/Application Support/PHOTIC/presets`, as plain
  text. Delete your own presets with the bin beside them under PRESETS, MINE.

## Undo and the host

Presets, Randomise, Mutate, Reroll and Dice never send parameter changes to the host, so its undo
history stays clean. The plugin has its own undo and redo: the arrow
buttons, or Cmd+Z and Shift+Cmd+Z (Ctrl on Windows and Linux) after a click in its window. Knobs you turn yourself do go to the
host, so they can be automated.

The cost: after Randomise, the host's own parameter list shows old values until you touch that
knob, and host undo of a knob turn returns to the host's old value. Saved projects always restore
what you heard.

## What it covers

| Idea | From | Here |
|---|---|---|
| Buffer 1 ms to 1 s, 1 to 128 repeats, ratio -2 to 2 | Fracture | BUFFER |
| Stuttering delay with modulated opposite channel, separation, panic | Hysteresis | DELAY, PANIC |
| Shape / Fold / Gorgon / Creeper, bias, ring, FM, digitiser, gate, comp, EQ, noise | Subvert | CRUSH, RING, MASTER |
| Segment scanning, cross modulation, stepped effects, morphing | Cataract | SHATTER, lanes and A/B MORPH, sequences |
| Granular chaos, windows, vowels, jitter, XY morph | Polygon, Palindrome | GRAIN, FILTER, the star |
| Freeze, comb, resonator, waveguide | Quadrant | GRAIN and SPECTRAL freeze, RESON |
| Per-step chance, directions, shuffle | Tactic | SHATTER steps |
| 15 LFO shapes, followers, random, sequences, macros | several | MOD |
| Scale-locked grains, density, grain delay, XY pad | Portal | GRAIN, DELAY, the star |

| 60 or so distortion, filter, pitch, delay, loop, spectral and level effects, each with its own envelope; pitch snap; MIDI switching | Infiltrator | FX 1 to FX 4, GRID |
| Tape stop, retrigger, shuffler, reverser, stretcher, gater, modulator, scenes from MIDI, randomise and mutate | Glitch 2 | SHATTER, FX slots, GRID patterns |
| Effects painted per step, loops, scratch, vinyl | Effectrix | GRID, FX slots |
| Remapping the pitches inside a mix, purify, electrify, glide, feel, threshold | PitchMap | COLOR |

Added: spectral freeze / smear / scramble, tuned resonators that hop round the chord, shimmer
reverb, repeatable randomness, level matching, auditioned randomising, key guessing.

COLOR and the spectral effects work on 40 to 190 ms of sound, so they come out late by up to that
much. Dry signal inside the plugin is lined up with them, but the delay is not reported to the host.

Not covered: Glitch 2 stores every setting per scene (up to 128), here four grid patterns share the
settings, and the PATTERN source in MOD can change them. No MIDI CC output. No loading of your own sample files, and no patching with free cables.

## Developing

| Folder | What |
|---|---|
| `crates/core` | sound engine, parameters, presets, randomiser; `lab` measures them offline |
| `crates/ui` | the interface, drawn on a 576 x 360 canvas; `shots DIR` renders it offline |
| `crates/plugin` | host glue, window, saved state |

    cargo test --release --workspace
    cargo run --release -p photic_core --bin lab -- check      # measure every preset
    cargo run --release -p photic_core --bin lab -- randomise  # measure the Randomise button
    cargo run --release -p photic_core --bin lab -- fx         # measure every rack effect
    cargo run --release -p photic_core --bin lab -- color      # measure how well COLOR tunes

Factory presets are text in `crates/core/presets/`. Randomise breeds from `factory.txt` only, so
adding to `more.txt` leaves it as it is.

## Licence note

NIH-plug's VST3 bindings are GPLv3, so a VST3 build given to other people has to be under a
compatible licence. The CLAP build does not have that restriction.
