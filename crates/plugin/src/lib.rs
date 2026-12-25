//! PHOTIC as a VST3 and CLAP plugin.
mod editor;
mod shared;
#[doc(hidden)]
pub mod window;
#[cfg(target_os = "macos")]
mod mac;

use nih_plug::prelude::*;
use photic_core::engine::{Engine, Midi, Transport};
use shared::{HostParams, Shared};
use std::sync::atomic::Ordering::*;
use std::sync::Arc;

pub struct Photic {
    shared: Arc<Shared>,
    params: Arc<HostParams>,
    engine: Option<Engine>,
    sr: f32,
    epoch: usize,
    quiet: u32,
}

impl Default for Photic {
    fn default() -> Self {
        let shared = Shared::new();
        Photic {
            params: Arc::new(HostParams::new(shared.clone())),
            shared,
            engine: None,
            sr: 0.0,
            epoch: 0,
            quiet: 0,
        }
    }
}

impl Drop for Photic {
    fn drop(&mut self) {
        // The host may unload our code right after this.
        let jobs = self.shared.jobs.lock().map(|mut j| std::mem::take(&mut *j)).unwrap_or_default();
        for j in jobs {
            let _ = j.join();
        }
    }
}

impl Plugin for Photic {
    const NAME: &'static str = "PHOTIC";
    const VENDOR: &'static str = "Photic";
    const URL: &'static str = "";
    const EMAIL: &'static str = "";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");
    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[
        AudioIOLayout {
            main_input_channels: NonZeroU32::new(2),
            main_output_channels: NonZeroU32::new(2),
            ..AudioIOLayout::const_default()
        },
    ];
    const MIDI_INPUT: MidiConfig = MidiConfig::Basic;
    const SAMPLE_ACCURATE_AUTOMATION: bool = true;
    type SysExMessage = ();
    type BackgroundTask = ();

    fn params(&self) -> Arc<dyn Params> {
        self.params.clone()
    }

    fn editor(&mut self, _: AsyncExecutor<Self>) -> Option<Box<dyn Editor>> {
        Some(Box::new(editor::PhoticEditor::new(self.params.clone())))
    }

    fn initialize(&mut self, _: &AudioIOLayout, config: &BufferConfig, _: &mut impl InitContext<Self>) -> bool {
        if self.engine.is_none() || self.sr != config.sample_rate {
            self.sr = config.sample_rate;
            self.engine = Some(Engine::new(self.sr));
            self.shared.sr.set(self.sr);
        }
        true
    }

    fn reset(&mut self) {
        if let Some(e) = &mut self.engine {
            e.reset();
        }
    }

    fn process(&mut self, buffer: &mut Buffer, _: &mut AuxiliaryBuffers, ctx: &mut impl ProcessContext<Self>) -> ProcessStatus {
        let Some(engine) = &mut self.engine else {
            return ProcessStatus::Error("not initialized");
        };
        let s = &self.shared;
        s.follow_host(&self.params);
        engine.midi = Midi::from_index(s.midi.load(Relaxed) as usize);
        let mut played = false;
        while let Some(e) = ctx.next_event() {
            match e {
                NoteEvent::NoteOn { note, .. } => engine.note(note, true),
                NoteEvent::NoteOff { note, .. } => engine.note(note, false),
                _ => continue,
            }
            played = true;
        }
        if let (true, Some(k)) = (played, engine.played_key()) {
            s.play_key(k);
        }
        // Values first, epoch second: new values are then never seen without the new epoch.
        let values = s.values();
        let epoch = s.epoch.load(SeqCst);
        if epoch != self.epoch {
            self.epoch = epoch;
            engine.switch();
        }
        if s.panic.swap(false, Relaxed) {
            engine.reset();
        }
        let t = ctx.transport();
        let transport = Transport { playing: t.playing, bpm: t.tempo.unwrap_or(120.0), beat: t.pos_beats() };
        s.bpm.set(transport.bpm as f32);
        s.playing.store(t.playing, Relaxed);

        let [l, r] = buffer.as_slice() else {
            return ProcessStatus::Normal;
        };
        let peak = |x: &[f32]| x.iter().fold(0.0f32, |a, v| a.max(v.abs()));
        let inp = [peak(l), peak(r)];
        // Stop recording after half a second of silence, so there is always something to audition.
        self.quiet = if inp[0].max(inp[1]) > 0.001 { 0 } else { self.quiet.saturating_add(l.len() as u32) };
        if (self.quiet as f32) < self.sr * 0.5 {
            s.remember(l, r);
        }
        engine.process(l, r, &values, transport);
        let out = [peak(l), peak(r)];
        for (m, x) in s.meters.iter().zip(inp.into_iter().chain(out)) {
            if x > m.get() {
                m.set(x);
            }
        }
        for e in engine.events.drain(..) {
            s.push_event(&e);
        }
        s.set_view(&engine.view());
        s.played.store(engine.played() as u32, Relaxed);
        ProcessStatus::Tail((self.sr * 20.0) as u32)
    }
}

impl ClapPlugin for Photic {
    const CLAP_ID: &'static str = "com.photic.glitch";
    const CLAP_DESCRIPTION: Option<&'static str> = Some("Turns simple sounds into evolving glitches");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] =
        &[ClapFeature::AudioEffect, ClapFeature::Stereo, ClapFeature::Glitch, ClapFeature::Granular, ClapFeature::MultiEffects];
}

impl Vst3Plugin for Photic {
    const VST3_CLASS_ID: [u8; 16] = *b"PhoticGlitchGen1";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[Vst3SubCategory::Fx, Vst3SubCategory::Delay, Vst3SubCategory::Modulation];
}

nih_export_clap!(Photic);
nih_export_vst3!(Photic);
