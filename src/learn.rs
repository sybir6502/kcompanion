//! MIDI learn: knobs of the patch that a controller (CC) can turn, and the map from
//! controller numbers to them.
//!
//! Each [`Param`] knows its name, range and scale, so a controller value 0..=127 sweeps
//! it the way its slider does. The map belongs to the controller keyboard, not to a
//! preset, so it is kept in the configuration. One controller turns one knob, and a
//! knob listens to one controller.

use serde::{Deserialize, Deserializer, Serialize};

use crate::patch::Patch;

/// How a knob is shown and swept.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Info {
    /// Full name, for messages ("Filtr: odcięcie").
    pub name: &'static str,
    /// Lowest value.
    pub lo: f32,
    /// Highest value.
    pub hi: f32,
    /// Unit after the number (with a leading space), or "".
    pub suffix: &'static str,
    /// Logarithmic sweep (frequencies, times).
    pub log: bool,
}

impl Info {
    /// The value at `t` (0..=1) along the sweep.
    pub fn at(&self, t: f32) -> f32 {
        let t = if t.is_finite() {
            t.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if !self.log {
            self.lo + (self.hi - self.lo) * t
        } else if self.lo > 0.0 {
            self.lo * (self.hi / self.lo).powf(t)
        } else {
            // From zero: a cubic curve gives the small values room.
            self.lo + (self.hi - self.lo) * t * t * t
        }
    }
}

macro_rules! params {
    ($($id:ident => $name:literal, [$($field:tt)+], $lo:expr, $hi:expr, $suffix:literal, $log:literal;)*) => {
        /// A knob a controller can turn.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum Param {
            $(
                #[doc = $name]
                $id,
            )*
        }

        impl Param {
            /// Every knob.
            pub const ALL: &[Param] = &[$(Param::$id),*];

            /// Name, range and scale.
            pub fn info(self) -> Info {
                match self {
                    $(Param::$id => Info {
                        name: $name,
                        lo: $lo,
                        hi: $hi,
                        suffix: $suffix,
                        log: $log,
                    },)*
                }
            }

            /// The knob's value in `p`.
            pub fn value_mut(self, p: &mut Patch) -> &mut f32 {
                match self {
                    $(Param::$id => &mut p.$($field)+,)*
                }
            }
        }
    };
}

use dsp::synth::envelope::{ATTACK_RANGE, DECAY_RANGE};
use dsp::synth::lfo::{MAX_DELAY_S, RATE_RANGE};

params! {
    Osc1Cents => "VCO 1: centy", [osc[0].cents], -100.0, 100.0, "", false;
    Osc1Level => "VCO 1: poziom", [osc[0].level], 0.0, 1.0, "", false;
    Osc1Width => "VCO 1: szerokość", [osc[0].width], 0.05, 0.95, "", false;
    Osc2Cents => "VCO 2: centy", [osc[1].cents], -100.0, 100.0, "", false;
    Osc2Level => "VCO 2: poziom", [osc[1].level], 0.0, 1.0, "", false;
    Osc2Width => "VCO 2: szerokość", [osc[1].width], 0.05, 0.95, "", false;
    Osc3Cents => "VCO 3: centy", [osc[2].cents], -100.0, 100.0, "", false;
    Osc3Level => "VCO 3: poziom", [osc[2].level], 0.0, 1.0, "", false;
    Osc3Width => "VCO 3: szerokość", [osc[2].width], 0.05, 0.95, "", false;
    Sub => "Sub", [sub_level], 0.0, 1.0, "", false;
    Noise => "Szum", [noise_level], 0.0, 1.0, "", false;
    Fm => "FM z VCO 3", [fm], 0.0, 1.0, "", false;
    Cutoff => "Filtr: odcięcie", [filter.cutoff_hz], 20.0, 20_000.0, " Hz", true;
    Resonance => "Filtr: rezonans", [filter.resonance], 0.0, 1.0, "", false;
    Drive => "Filtr: przester", [filter.drive], 0.1, 10.0, "", true;
    FilterEnv => "Filtr: obwiednia", [filter.env_octaves], -8.0, 8.0, " okt.", false;
    KeyTrack => "Filtr: klawiatura", [filter.key_track], 0.0, 1.0, "", false;
    FilterLfo => "Filtr: LFO", [filter.lfo_octaves], 0.0, 4.0, " okt.", false;
    FilterVelocity => "Filtr: dynamika", [filter.velocity_octaves], 0.0, 4.0, " okt.", false;
    FilterAttack => "Obwiednia filtra: atak", [filter_env.attack_s], ATTACK_RANGE.0, ATTACK_RANGE.1, " s", true;
    FilterDecay => "Obwiednia filtra: opadanie", [filter_env.decay_s], DECAY_RANGE.0, DECAY_RANGE.1, " s", true;
    FilterSustain => "Obwiednia filtra: podtrzymanie", [filter_env.sustain], 0.0, 1.0, "", false;
    FilterRelease => "Obwiednia filtra: wybrzmienie", [filter_env.release_s], DECAY_RANGE.0, DECAY_RANGE.1, " s", true;
    AmpAttack => "VCA: atak", [amp_env.attack_s], ATTACK_RANGE.0, ATTACK_RANGE.1, " s", true;
    AmpDecay => "VCA: opadanie", [amp_env.decay_s], DECAY_RANGE.0, DECAY_RANGE.1, " s", true;
    AmpSustain => "VCA: podtrzymanie", [amp_env.sustain], 0.0, 1.0, "", false;
    AmpRelease => "VCA: wybrzmienie", [amp_env.release_s], DECAY_RANGE.0, DECAY_RANGE.1, " s", true;
    Velocity => "VCA: dynamika", [velocity], 0.0, 1.0, "", false;
    LfoRate => "LFO: tempo", [lfo.rate_hz], RATE_RANGE.0, RATE_RANGE.1, " Hz", true;
    LfoDelay => "LFO: wejście", [lfo.delay_s], 0.0, MAX_DELAY_S, " s", false;
    Vibrato => "LFO: vibrato", [lfo_pitch_cents], 0.0, 1200.0, " ct", true;
    WheelVibrato => "LFO: kółko", [wheel_pitch_cents], 0.0, 1200.0, " ct", true;
    Pwm => "LFO: PWM", [lfo_width], 0.0, 0.45, "", false;
    UnisonDetune => "Unison: rozstrojenie", [unison_detune_cents], 0.0, 100.0, " ct", false;
    Glide => "Portamento", [glide_s], 0.0, 5.0, " s", false;
    Bend => "Pitch bend", [bend_semitones], 0.0, 24.0, " pt", false;
    Drift => "Dryf", [drift_cents], 0.0, 20.0, " ct", false;
    Volume => "Głośność", [volume], 0.0, 1.0, "", false;
    EqLow => "Korektor: bas", [fx.eq.low_db], -crate::fx::EQ_MAX_DB, crate::fx::EQ_MAX_DB, " dB", false;
    EqMid => "Korektor: środek", [fx.eq.mid_db], -crate::fx::EQ_MAX_DB, crate::fx::EQ_MAX_DB, " dB", false;
    EqMidHz => "Korektor: częstotliwość środka", [fx.eq.mid_hz], crate::fx::EQ_MID_HZ.0, crate::fx::EQ_MID_HZ.1, " Hz", true;
    EqHigh => "Korektor: góra", [fx.eq.high_db], -crate::fx::EQ_MAX_DB, crate::fx::EQ_MAX_DB, " dB", false;
    ChorusRate => "Chorus: tempo", [fx.chorus.rate_hz], dsp::modulation::MIN_RATE_HZ, dsp::modulation::MAX_RATE_HZ, " Hz", true;
    ChorusDepth => "Chorus: głębokość", [fx.chorus.depth], 0.0, 1.0, "", false;
    ChorusMix => "Chorus: mieszanie", [fx.chorus.mix], 0.0, 1.0, "", false;
    DelayTime => "Echo: czas", [fx.delay.time_ms], dsp::delay::MIN_TIME_MS, dsp::delay::MAX_TIME_MS, " ms", true;
    DelayFeedback => "Echo: powtórzenia", [fx.delay.feedback], 0.0, dsp::delay::MAX_FEEDBACK, "", false;
    DelayDamping => "Echo: tłumienie", [fx.delay.damping_hz], dsp::delay::MIN_DAMPING_HZ, dsp::delay::MAX_DAMPING_HZ, " Hz", true;
    DelayMix => "Echo: poziom", [fx.delay_mix], 0.0, 1.0, "", false;
    ReverbRoom => "Pogłos: sala", [fx.reverb.room_m], dsp::reverb::MIN_ROOM_M, dsp::reverb::MAX_ROOM_M, " m", false;
    ReverbTime => "Pogłos: czas", [fx.reverb.time_s], dsp::reverb::MIN_TIME_S, dsp::reverb::MAX_TIME_S, " s", true;
    ReverbDamping => "Pogłos: tłumienie", [fx.reverb.damping], 0.0, 1.0, "", false;
    ReverbMix => "Pogłos: poziom", [fx.reverb_mix], 0.0, 1.0, "", false;
}

impl Param {
    /// Sets the knob in `p` from a controller value (0..=127).
    pub fn set_from_cc(self, p: &mut Patch, value: u8) {
        *self.value_mut(p) = self.info().at(value.min(127) as f32 / 127.0);
    }
}

/// One controller turning one knob.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mapping {
    /// Controller number, 0..=127.
    pub cc: u8,
    /// The knob.
    pub param: Param,
}

/// Which controller turns which knob.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MidiMap {
    /// The mappings, in the order they were made.
    #[serde(deserialize_with = "known_mappings")]
    pub mappings: Vec<Mapping>,
}

/// Reads the mappings, skipping ones a newer or older version wrote that this one does
/// not know (instead of failing the whole configuration).
fn known_mappings<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Mapping>, D::Error> {
    let raw = Vec::<serde_json::Value>::deserialize(d)?;
    let mut map = MidiMap::default();
    for m in raw
        .into_iter()
        .filter_map(|v| serde_json::from_value::<Mapping>(v).ok())
    {
        if m.cc < 128 {
            map.assign(m.cc, m.param);
        }
    }
    Ok(map.mappings)
}

impl MidiMap {
    /// Makes controller `cc` turn `param`, replacing whatever either did before.
    pub fn assign(&mut self, cc: u8, param: Param) {
        self.mappings.retain(|m| m.cc != cc && m.param != param);
        self.mappings.push(Mapping { cc, param });
    }

    /// Stops `param` listening to its controller.
    pub fn forget(&mut self, param: Param) {
        self.mappings.retain(|m| m.param != param);
    }

    /// The controller turning `param`.
    pub fn cc(&self, param: Param) -> Option<u8> {
        self.mappings
            .iter()
            .find(|m| m.param == param)
            .map(|m| m.cc)
    }

    /// Applies a controller change to `p`; the knob it turned, if any.
    pub fn apply(&self, p: &mut Patch, cc: u8, value: u8) -> Option<Param> {
        let m = self.mappings.iter().find(|m| m.cc == cc)?;
        m.param.set_from_cc(p, value);
        Some(m.param)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_knob_sweeps_its_whole_range_within_the_patch_limits() {
        for &param in Param::ALL {
            let info = param.info();
            assert!(info.lo < info.hi, "{param:?}");
            let mut p = Patch::default();
            for (value, want) in [(0, info.lo), (127, info.hi)] {
                param.set_from_cc(&mut p, value);
                let got = *param.value_mut(&mut p);
                assert!(
                    (got - want).abs() <= 1e-3 * want.abs().max(1.0),
                    "{param:?}"
                );
                // The patch accepts it as it is.
                let clamped = *param.value_mut(&mut p.clamped());
                assert!(
                    (clamped - got).abs() <= 1e-3 * got.abs().max(1.0),
                    "{param:?}"
                );
            }
            param.set_from_cc(&mut p, 64);
            let mid = *param.value_mut(&mut p);
            assert!(mid > info.lo && mid < info.hi, "{param:?}");
        }
    }

    #[test]
    fn log_knobs_sweep_evenly_in_octaves() {
        let cutoff = Param::Cutoff.info();
        let half = cutoff.at(0.5);
        assert!((half - (20.0f32 * 20_000.0).sqrt()).abs() < 1.0);
        let vibrato = Param::Vibrato.info();
        assert!(vibrato.at(0.5) < 200.0 && vibrato.at(0.0) == 0.0);
    }

    #[test]
    fn one_controller_one_knob() {
        let mut map = MidiMap::default();
        map.assign(74, Param::Cutoff);
        map.assign(71, Param::Resonance);
        assert_eq!(map.cc(Param::Cutoff), Some(74));
        // The controller moves to another knob, the knob to another controller.
        map.assign(74, Param::Volume);
        assert_eq!(map.cc(Param::Cutoff), None);
        map.assign(20, Param::Volume);
        assert_eq!(map.mappings.len(), 2);
        let mut p = Patch::default();
        assert_eq!(map.apply(&mut p, 20, 0), Some(Param::Volume));
        assert_eq!(p.volume, 0.0);
        assert_eq!(map.apply(&mut p, 74, 0), None);
        map.forget(Param::Volume);
        assert_eq!(map.apply(&mut p, 20, 127), None);
    }

    #[test]
    fn unknown_or_bad_mappings_are_skipped_when_loading() {
        let map: MidiMap = serde_json::from_str(
            r#"{"mappings": [
                {"cc": 74, "param": "Cutoff"},
                {"cc": 75, "param": "SomethingNew"},
                {"cc": 200, "param": "Volume"},
                {"cc": 71, "param": "Cutoff"},
                "junk"
            ]}"#,
        )
        .unwrap();
        assert_eq!(
            map.mappings,
            [Mapping {
                cc: 71,
                param: Param::Cutoff
            }]
        );
    }
}
