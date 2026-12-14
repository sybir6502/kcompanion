//! A patch: every knob of the synth. Plain `Copy` data, so it can be sent to the audio
//! thread through a queue and saved as JSON (presets).

use dsp::synth::{EnvelopeSettings, LfoSettings, NoiseColor, Wave};
use serde::{Deserialize, Serialize};

use crate::fx::FxPatch;

/// Number of oscillators per voice.
pub const OSCILLATORS: usize = 3;
/// Most voices sounding at once.
pub const MAX_VOICES: usize = 16;
/// Most voices stacked on one key in unison.
pub const MAX_UNISON: usize = 8;

/// `v` within `lo..=hi`, or `def` if it is not a number.
pub(crate) fn fix(v: f32, def: f32, lo: f32, hi: f32) -> f32 {
    if v.is_finite() { v.clamp(lo, hi) } else { def }
}

/// One oscillator (VCO).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OscPatch {
    /// Waveform.
    pub wave: Wave,
    /// Octave shift, −3..=3.
    pub octave: i8,
    /// Semitone shift, −12..=12.
    pub semitones: i8,
    /// Fine tuning, cents, −100..=100.
    pub cents: f32,
    /// Level in the mixer, 0..=1.
    pub level: f32,
    /// Pulse width, 0.05..=0.95 (pulse wave only).
    pub width: f32,
}

impl Default for OscPatch {
    fn default() -> Self {
        OscPatch {
            wave: Wave::Saw,
            octave: 0,
            semitones: 0,
            cents: 0.0,
            level: 0.0,
            width: 0.5,
        }
    }
}

impl OscPatch {
    fn clamped(&self) -> OscPatch {
        let d = OscPatch::default();
        OscPatch {
            wave: self.wave,
            octave: self.octave.clamp(-3, 3),
            semitones: self.semitones.clamp(-12, 12),
            cents: fix(self.cents, d.cents, -100.0, 100.0),
            level: fix(self.level, d.level, 0.0, 1.0),
            width: fix(self.width, d.width, 0.05, 0.95),
        }
    }

    /// Pitch offset from the played note, semitones.
    pub fn offset(&self) -> f32 {
        12.0 * self.octave as f32 + self.semitones as f32 + self.cents / 100.0
    }
}

/// How keys are given voices.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlayMode {
    /// A voice per key, up to [`Patch::polyphony`]; the oldest is taken when all play.
    #[default]
    Poly,
    /// One voice; the last key pressed wins, releasing it returns to a key still held
    /// without a new attack (legato).
    Mono,
    /// Like mono, with [`Patch::unison_voices`] detuned voices on the one key.
    Unison,
}

/// LFO rate locked to the tempo: one cycle per note value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LfoSync {
    /// Free: the rate knob in Hz.
    #[default]
    Off,
    /// Four bars (16 beats).
    Bars4,
    /// Two bars.
    Bars2,
    /// One bar (whole note).
    Whole,
    /// Half note.
    Half,
    /// Half-note triplet.
    HalfTriplet,
    /// Quarter note (one beat).
    Quarter,
    /// Dotted eighth.
    EighthDotted,
    /// Quarter-note triplet.
    QuarterTriplet,
    /// Eighth note.
    Eighth,
    /// Eighth-note triplet.
    EighthTriplet,
    /// Sixteenth note.
    Sixteenth,
    /// Sixteenth-note triplet.
    SixteenthTriplet,
    /// Thirty-second note.
    ThirtySecond,
}

impl LfoSync {
    /// Every value, slowest first.
    pub const ALL: [LfoSync; 14] = [
        LfoSync::Off,
        LfoSync::Bars4,
        LfoSync::Bars2,
        LfoSync::Whole,
        LfoSync::Half,
        LfoSync::HalfTriplet,
        LfoSync::Quarter,
        LfoSync::EighthDotted,
        LfoSync::QuarterTriplet,
        LfoSync::Eighth,
        LfoSync::EighthTriplet,
        LfoSync::Sixteenth,
        LfoSync::SixteenthTriplet,
        LfoSync::ThirtySecond,
    ];

    /// Length of one cycle in beats (quarter notes); `None` when free.
    pub fn beats(self) -> Option<f32> {
        Some(match self {
            LfoSync::Off => return None,
            LfoSync::Bars4 => 16.0,
            LfoSync::Bars2 => 8.0,
            LfoSync::Whole => 4.0,
            LfoSync::Half => 2.0,
            LfoSync::HalfTriplet => 4.0 / 3.0,
            LfoSync::Quarter => 1.0,
            LfoSync::EighthDotted => 0.75,
            LfoSync::QuarterTriplet => 2.0 / 3.0,
            LfoSync::Eighth => 0.5,
            LfoSync::EighthTriplet => 1.0 / 3.0,
            LfoSync::Sixteenth => 0.25,
            LfoSync::SixteenthTriplet => 1.0 / 6.0,
            LfoSync::ThirtySecond => 0.125,
        })
    }

    /// Rate in Hz at `bpm`; `None` when free.
    pub fn rate_hz(self, bpm: f32) -> Option<f32> {
        self.beats().map(|beats| bpm / 60.0 / beats)
    }

    /// As musicians write it.
    pub fn label(self) -> &'static str {
        match self {
            LfoSync::Off => "wolne (Hz)",
            LfoSync::Bars4 => "4 takty",
            LfoSync::Bars2 => "2 takty",
            LfoSync::Whole => "1/1",
            LfoSync::Half => "1/2",
            LfoSync::HalfTriplet => "1/2 T",
            LfoSync::Quarter => "1/4",
            LfoSync::EighthDotted => "1/8 .",
            LfoSync::QuarterTriplet => "1/4 T",
            LfoSync::Eighth => "1/8",
            LfoSync::EighthTriplet => "1/8 T",
            LfoSync::Sixteenth => "1/16",
            LfoSync::SixteenthTriplet => "1/16 T",
            LfoSync::ThirtySecond => "1/32",
        }
    }
}

/// Slowest and fastest tempo, BPM.
pub const TEMPO_RANGE: (f32, f32) = (20.0, 300.0);
/// Tempo when nothing else is known, BPM.
pub const DEFAULT_TEMPO: f32 = 120.0;

/// Filter type.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FilterKind {
    /// Transistor ladder, 24 dB/octave.
    #[default]
    Ladder24,
    /// Transistor ladder, 12 dB/octave.
    Ladder12,
    /// State-variable low-pass, 12 dB/octave.
    LowPass,
    /// State-variable band-pass.
    BandPass,
    /// State-variable high-pass.
    HighPass,
    /// State-variable notch.
    Notch,
}

/// The filter (VCF) and what moves its cutoff.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FilterPatch {
    /// Type.
    pub kind: FilterKind,
    /// Cutoff with the envelope at 0, for middle C, Hz, 20..=20000.
    pub cutoff_hz: f32,
    /// Resonance, 0..=1.
    pub resonance: f32,
    /// Ladder input saturation, 0.1..=10.
    pub drive: f32,
    /// How far the filter envelope moves the cutoff, octaves, −8..=8.
    pub env_octaves: f32,
    /// How much the cutoff follows the keyboard, 0 (not) ..= 1 (exactly).
    pub key_track: f32,
    /// How far the LFO moves the cutoff, octaves, 0..=4.
    pub lfo_octaves: f32,
    /// How far a soft key lowers the cutoff, octaves at velocity 0, 0..=4.
    pub velocity_octaves: f32,
}

impl Default for FilterPatch {
    fn default() -> Self {
        FilterPatch {
            kind: FilterKind::Ladder24,
            cutoff_hz: 800.0,
            resonance: 0.3,
            drive: 1.0,
            env_octaves: 3.0,
            key_track: 0.5,
            lfo_octaves: 0.0,
            velocity_octaves: 1.0,
        }
    }
}

impl FilterPatch {
    fn clamped(&self) -> FilterPatch {
        let d = FilterPatch::default();
        FilterPatch {
            kind: self.kind,
            cutoff_hz: fix(self.cutoff_hz, d.cutoff_hz, 20.0, 20_000.0),
            resonance: fix(self.resonance, d.resonance, 0.0, 1.0),
            drive: fix(self.drive, d.drive, 0.1, 10.0),
            env_octaves: fix(self.env_octaves, d.env_octaves, -8.0, 8.0),
            key_track: fix(self.key_track, d.key_track, 0.0, 1.0),
            lfo_octaves: fix(self.lfo_octaves, d.lfo_octaves, 0.0, 4.0),
            velocity_octaves: fix(self.velocity_octaves, d.velocity_octaves, 0.0, 4.0),
        }
    }
}

/// Every knob of the synth.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Patch {
    /// How keys are given voices.
    pub mode: PlayMode,
    /// Most voices at once in poly mode, 1..=[`MAX_VOICES`].
    pub polyphony: u8,
    /// Voices on the key in unison mode, 2..=[`MAX_UNISON`].
    pub unison_voices: u8,
    /// Spread of the unison voices, cents between the lowest and the highest, 0..=100.
    pub unison_detune_cents: f32,
    /// The oscillators.
    pub osc: [OscPatch; OSCILLATORS],
    /// Hard sync of oscillator 2 to oscillator 1.
    pub sync: bool,
    /// Frequency modulation of oscillator 1 by oscillator 3, 0..=1.
    pub fm: f32,
    /// Sub oscillator level, 0..=1.
    pub sub_level: f32,
    /// Sub oscillator: 1 or 2 octaves below oscillator 1.
    pub sub_octaves: u8,
    /// Noise level, 0..=1.
    pub noise_level: f32,
    /// Noise colour.
    pub noise_color: NoiseColor,
    /// The filter.
    pub filter: FilterPatch,
    /// Filter envelope.
    pub filter_env: EnvelopeSettings,
    /// Amplifier (VCA) envelope.
    pub amp_env: EnvelopeSettings,
    /// How much softer a soft key plays, 0 (not at all) ..= 1 (silent at velocity 0).
    pub velocity: f32,
    /// The LFO (one per voice, restarted at each note).
    pub lfo: LfoSettings,
    /// LFO rate locked to the tempo (then `lfo.rate_hz` is not used).
    pub lfo_sync: LfoSync,
    /// Vibrato by the LFO, cents, 0..=1200.
    pub lfo_pitch_cents: f32,
    /// Vibrato added by the mod wheel at full, cents, 0..=1200.
    pub wheel_pitch_cents: f32,
    /// Pulse-width modulation by the LFO, 0..=0.45.
    pub lfo_width: f32,
    /// Pitch bend range, semitones, 0..=24.
    pub bend_semitones: f32,
    /// Glide (portamento) time, seconds, 0..=5.
    pub glide_s: f32,
    /// Analog pitch drift, cents, 0..=20.
    pub drift_cents: f32,
    /// Output level, 0..=1.
    pub volume: f32,
    /// Effects (EQ, chorus, echo, reverb).
    pub fx: FxPatch,
}

impl Default for Patch {
    fn default() -> Self {
        let saw = OscPatch {
            level: 0.6,
            ..OscPatch::default()
        };
        Patch {
            mode: PlayMode::Poly,
            polyphony: 8,
            unison_voices: 4,
            unison_detune_cents: 20.0,
            osc: [saw, OscPatch { cents: 7.0, ..saw }, OscPatch::default()],
            sync: false,
            fm: 0.0,
            sub_level: 0.0,
            sub_octaves: 1,
            noise_level: 0.0,
            noise_color: NoiseColor::White,
            filter: FilterPatch::default(),
            filter_env: EnvelopeSettings {
                attack_s: 0.005,
                decay_s: 0.6,
                sustain: 0.2,
                release_s: 0.4,
            },
            amp_env: EnvelopeSettings {
                attack_s: 0.003,
                decay_s: 0.5,
                sustain: 0.8,
                release_s: 0.3,
            },
            velocity: 0.5,
            lfo: LfoSettings {
                delay_s: 0.3,
                ..LfoSettings::default()
            },
            lfo_sync: LfoSync::Off,
            lfo_pitch_cents: 0.0,
            wheel_pitch_cents: 30.0,
            lfo_width: 0.0,
            bend_semitones: 2.0,
            glide_s: 0.0,
            drift_cents: 3.0,
            volume: 0.5,
            fx: FxPatch::default(),
        }
    }
}

impl Patch {
    /// The patch with every value in range (non-finite values become defaults).
    pub fn clamped(&self) -> Patch {
        let d = Patch::default();
        Patch {
            mode: self.mode,
            polyphony: self.polyphony.clamp(1, MAX_VOICES as u8),
            unison_voices: self.unison_voices.clamp(2, MAX_UNISON as u8),
            unison_detune_cents: fix(self.unison_detune_cents, d.unison_detune_cents, 0.0, 100.0),
            osc: self.osc.map(|o| o.clamped()),
            sync: self.sync,
            fm: fix(self.fm, d.fm, 0.0, 1.0),
            sub_level: fix(self.sub_level, d.sub_level, 0.0, 1.0),
            sub_octaves: self.sub_octaves.clamp(1, 2),
            noise_level: fix(self.noise_level, d.noise_level, 0.0, 1.0),
            noise_color: self.noise_color,
            filter: self.filter.clamped(),
            filter_env: self.filter_env.clamped(),
            amp_env: self.amp_env.clamped(),
            velocity: fix(self.velocity, d.velocity, 0.0, 1.0),
            lfo: self.lfo.clamped(),
            lfo_sync: self.lfo_sync,
            lfo_pitch_cents: fix(self.lfo_pitch_cents, d.lfo_pitch_cents, 0.0, 1200.0),
            wheel_pitch_cents: fix(self.wheel_pitch_cents, d.wheel_pitch_cents, 0.0, 1200.0),
            lfo_width: fix(self.lfo_width, d.lfo_width, 0.0, 0.45),
            bend_semitones: fix(self.bend_semitones, d.bend_semitones, 0.0, 24.0),
            glide_s: fix(self.glide_s, d.glide_s, 0.0, 5.0),
            drift_cents: fix(self.drift_cents, d.drift_cents, 0.0, 20.0),
            volume: fix(self.volume, d.volume, 0.0, 1.0),
            fx: self.fx.clamped(),
        }
    }
}
