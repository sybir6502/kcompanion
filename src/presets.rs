//! Presets: factory patches built into the program, the user's own saved as JSON files
//! (`~/.config/kcompanion/presets/<name>.json`), and the state remembered between runs
//! (`~/.config/kcompanion/config.json`: the last patch and the preset it came from).
//!
//! Patch files use `serde(default)` throughout, so presets saved by an older version
//! still load: knobs it did not have take their default.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use dsp::synth::{EnvelopeSettings, LfoSettings, LfoShape, NoiseColor, Wave};
use dsp::{ChorusSettings, DelaySettings, ReverbSettings};
use serde::{Deserialize, Serialize};

use crate::fx::{EqPatch, FxPatch};
use crate::learn::MidiMap;
use crate::patch::{
    DEFAULT_TEMPO, FilterKind, FilterPatch, OscPatch, Patch, PlayMode, TEMPO_RANGE,
};

/// Longest preset name, characters.
pub const MAX_NAME: usize = 48;

/// A named patch.
#[derive(Clone, Debug, PartialEq)]
pub struct Preset {
    /// Name shown in the list.
    pub name: String,
    /// The patch.
    pub patch: Patch,
}

/// `~/.config/kcompanion` (or under `$XDG_CONFIG_HOME`).
pub fn config_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .map(|base| base.join("kcompanion"))
}

/// Whether `name` can be a preset (and a file) name: not empty, not too long, no path
/// separators, control characters or leading dot.
pub fn valid_name(name: &str) -> bool {
    let n = name.trim();
    !n.is_empty()
        && n == name
        && n.chars().count() <= MAX_NAME
        && !n.starts_with('.')
        && !n.chars().any(|c| c == '/' || c == '\\' || c.is_control())
}

/// The user's presets: one JSON file each in a directory.
#[derive(Clone, Debug)]
pub struct Store {
    dir: PathBuf,
}

impl Store {
    /// Presets in `dir` (created when the first one is saved).
    pub fn new(dir: impl Into<PathBuf>) -> Store {
        Store { dir: dir.into() }
    }

    /// The user's preset directory, if there is a home directory.
    pub fn user() -> Option<Store> {
        config_dir().map(|d| Store::new(d.join("presets")))
    }

    /// Where the presets are.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn file(&self, name: &str) -> Result<PathBuf> {
        if !valid_name(name) {
            bail!("niepoprawna nazwa presetu: {name:?}");
        }
        Ok(self.dir.join(format!("{name}.json")))
    }

    /// Names of the saved presets, sorted (case-insensitive).
    pub fn list(&self) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut names: Vec<String> = entries
            .filter_map(|e| {
                let path = e.ok()?.path();
                if path.extension()? != "json" {
                    return None;
                }
                let name = path.file_stem()?.to_str()?.to_owned();
                valid_name(&name).then_some(name)
            })
            .collect();
        names.sort_by_key(|n| n.to_lowercase());
        names
    }

    /// Reads a preset (clamped to valid ranges).
    pub fn load(&self, name: &str) -> Result<Patch> {
        let path = self.file(name)?;
        let text = std::fs::read_to_string(&path).with_context(|| format!("{path:?}"))?;
        let patch: Patch = serde_json::from_str(&text).with_context(|| format!("{path:?}"))?;
        Ok(patch.clamped())
    }

    /// Saves (or overwrites) a preset.
    pub fn save(&self, name: &str, patch: &Patch) -> Result<()> {
        let path = self.file(name)?;
        std::fs::create_dir_all(&self.dir).with_context(|| format!("{:?}", self.dir))?;
        let text = serde_json::to_string_pretty(patch)?;
        // Write next to it and rename, so a crash never leaves half a preset.
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, text).with_context(|| format!("{tmp:?}"))?;
        std::fs::rename(&tmp, &path).with_context(|| format!("{path:?}"))
    }

    /// Deletes a preset.
    pub fn delete(&self, name: &str) -> Result<()> {
        let path = self.file(name)?;
        std::fs::remove_file(&path).with_context(|| format!("{path:?}"))
    }
}

/// Smallest and largest sound buffer, frames.
pub const MIN_BUFFER: u32 = 32;
/// See [`MIN_BUFFER`].
pub const MAX_BUFFER: u32 = 1024;

/// What the program remembers between runs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// The patch as it was when the program closed.
    pub patch: Patch,
    /// The preset it was loaded from (it may have been changed since).
    pub preset: Option<String>,
    /// The player's name, shown in the recorder (empty: the computer's name).
    pub name: String,
    /// The recorder's project joined last: joined again by itself when it is found.
    pub last_session: Option<String>,
    /// Headphone levels: the monitor mix from the recorder and the synth itself, dB.
    pub mix_db: f32,
    /// See [`Config::mix_db`].
    pub self_db: f32,
    /// Sound buffer asked of PipeWire, frames: small = little delay between the keys and
    /// the sound. Doubled by itself when the computer cannot keep up.
    pub buffer: u32,
    /// Tempo for an LFO locked to it, BPM (MIDI clock overrides it while it ticks).
    pub tempo_bpm: f32,
    /// Controllers of the keyboard and the knobs they turn (MIDI learn).
    pub midi_map: MidiMap,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            patch: Patch::default(),
            preset: None,
            name: String::new(),
            last_session: None,
            mix_db: 0.0,
            self_db: 0.0,
            buffer: 128,
            tempo_bpm: DEFAULT_TEMPO,
            midi_map: MidiMap::default(),
        }
    }
}

impl Config {
    /// Reads the configuration from `dir`; default when missing or unreadable.
    pub fn load(dir: &Path) -> Config {
        std::fs::read_to_string(dir.join("config.json"))
            .ok()
            .and_then(|t| serde_json::from_str::<Config>(&t).ok())
            .map(|c| c.clamped())
            .unwrap_or_default()
    }

    /// The configuration with every value in range.
    pub fn clamped(&self) -> Config {
        let level = |db: f32| {
            if db.is_finite() {
                db.clamp(-60.0, 10.0)
            } else {
                0.0
            }
        };
        Config {
            patch: self.patch.clamped(),
            preset: self.preset.clone().filter(|p| valid_name(p)),
            name: self.name.trim().chars().take(24).collect(),
            last_session: self.last_session.clone(),
            mix_db: level(self.mix_db),
            self_db: level(self.self_db),
            buffer: self
                .buffer
                .clamp(MIN_BUFFER, MAX_BUFFER)
                .next_power_of_two(),
            tempo_bpm: crate::patch::fix(
                self.tempo_bpm,
                DEFAULT_TEMPO,
                TEMPO_RANGE.0,
                TEMPO_RANGE.1,
            ),
            midi_map: self.midi_map.clone(),
        }
    }

    /// Writes the configuration to `dir`.
    pub fn save(&self, dir: &Path) -> Result<()> {
        std::fs::create_dir_all(dir).with_context(|| format!("{dir:?}"))?;
        let path = dir.join("config.json");
        let text = serde_json::to_string_pretty(self)?;
        std::fs::write(&path, text).with_context(|| format!("{path:?}"))
    }
}

fn osc(wave: Wave, level: f32) -> OscPatch {
    OscPatch {
        wave,
        level,
        ..OscPatch::default()
    }
}

fn env(attack_s: f32, decay_s: f32, sustain: f32, release_s: f32) -> EnvelopeSettings {
    EnvelopeSettings {
        attack_s,
        decay_s,
        sustain,
        release_s,
    }
}

fn filter(kind: FilterKind, cutoff_hz: f32, resonance: f32, env_octaves: f32) -> FilterPatch {
    FilterPatch {
        kind,
        cutoff_hz,
        resonance,
        env_octaves,
        ..FilterPatch::default()
    }
}

/// The presets built into the program.
pub fn factory() -> Vec<Preset> {
    let base = Patch::default();
    let off = OscPatch::default();
    let list = [
        ("Init", base),
        (
            "Brass",
            Patch {
                osc: [
                    osc(Wave::Saw, 0.6),
                    OscPatch {
                        cents: 9.0,
                        ..osc(Wave::Saw, 0.6)
                    },
                    off,
                ],
                filter: filter(FilterKind::Ladder24, 450.0, 0.15, 3.5),
                filter_env: env(0.08, 0.5, 0.45, 0.25),
                amp_env: env(0.03, 0.4, 0.9, 0.2),
                ..base
            },
        ),
        (
            "Strings",
            Patch {
                osc: [
                    OscPatch {
                        cents: -8.0,
                        ..osc(Wave::Saw, 0.5)
                    },
                    OscPatch {
                        cents: 8.0,
                        ..osc(Wave::Saw, 0.5)
                    },
                    OscPatch {
                        octave: 1,
                        ..osc(Wave::Saw, 0.25)
                    },
                ],
                filter: filter(FilterKind::Ladder12, 1600.0, 0.1, 0.8),
                filter_env: env(0.8, 1.5, 0.6, 1.2),
                amp_env: env(0.6, 1.0, 0.9, 1.2),
                lfo: LfoSettings {
                    shape: LfoShape::Sine,
                    rate_hz: 5.5,
                    delay_s: 0.8,
                },
                lfo_pitch_cents: 8.0,
                drift_cents: 5.0,
                volume: 0.4,
                ..base
            },
        ),
        (
            "Bass",
            Patch {
                mode: PlayMode::Mono,
                osc: [
                    osc(Wave::Saw, 0.7),
                    OscPatch {
                        width: 0.3,
                        ..osc(Wave::Pulse, 0.4)
                    },
                    off,
                ],
                sub_level: 0.6,
                filter: FilterPatch {
                    key_track: 0.3,
                    ..filter(FilterKind::Ladder24, 180.0, 0.5, 4.0)
                },
                filter_env: env(0.002, 0.25, 0.0, 0.1),
                amp_env: env(0.002, 0.3, 0.8, 0.08),
                velocity: 0.6,
                glide_s: 0.04,
                volume: 0.6,
                ..base
            },
        ),
        (
            "Sync lead",
            Patch {
                mode: PlayMode::Mono,
                osc: [
                    osc(Wave::Saw, 0.3),
                    OscPatch {
                        octave: 1,
                        semitones: 5,
                        ..osc(Wave::Saw, 0.8)
                    },
                    off,
                ],
                sync: true,
                filter: filter(FilterKind::Ladder24, 2500.0, 0.25, 2.0),
                filter_env: env(0.01, 0.8, 0.5, 0.3),
                glide_s: 0.08,
                wheel_pitch_cents: 40.0,
                ..base
            },
        ),
        (
            "Pluck",
            Patch {
                osc: [
                    OscPatch {
                        width: 0.3,
                        ..osc(Wave::Pulse, 0.6)
                    },
                    OscPatch {
                        octave: 1,
                        ..osc(Wave::Saw, 0.3)
                    },
                    off,
                ],
                filter: filter(FilterKind::Ladder24, 300.0, 0.35, 5.0),
                filter_env: env(0.001, 0.2, 0.0, 0.3),
                amp_env: env(0.001, 0.6, 0.0, 0.4),
                velocity: 0.7,
                ..base
            },
        ),
        (
            "PWM pad",
            Patch {
                osc: [
                    OscPatch {
                        width: 0.5,
                        ..osc(Wave::Pulse, 0.5)
                    },
                    OscPatch {
                        width: 0.5,
                        cents: 6.0,
                        ..osc(Wave::Pulse, 0.5)
                    },
                    off,
                ],
                filter: filter(FilterKind::LowPass, 2000.0, 0.2, 0.5),
                filter_env: env(1.0, 2.0, 0.7, 1.5),
                amp_env: env(0.8, 1.0, 0.9, 1.8),
                lfo: LfoSettings {
                    shape: LfoShape::Triangle,
                    rate_hz: 0.6,
                    delay_s: 0.0,
                },
                lfo_width: 0.35,
                volume: 0.4,
                ..base
            },
        ),
        (
            "Unison lead",
            Patch {
                mode: PlayMode::Unison,
                unison_voices: 6,
                unison_detune_cents: 25.0,
                osc: [
                    osc(Wave::Saw, 0.7),
                    OscPatch {
                        octave: -1,
                        ..osc(Wave::Saw, 0.4)
                    },
                    off,
                ],
                filter: filter(FilterKind::Ladder24, 2200.0, 0.2, 1.5),
                filter_env: env(0.005, 0.6, 0.6, 0.3),
                glide_s: 0.05,
                ..base
            },
        ),
        (
            "Wind",
            Patch {
                osc: [off, off, off],
                noise_level: 1.0,
                noise_color: NoiseColor::Pink,
                filter: FilterPatch {
                    key_track: 1.0,
                    lfo_octaves: 1.5,
                    ..filter(FilterKind::BandPass, 800.0, 0.85, 0.0)
                },
                amp_env: env(1.0, 1.0, 1.0, 2.0),
                lfo: LfoSettings {
                    shape: LfoShape::Smooth,
                    rate_hz: 0.4,
                    delay_s: 0.0,
                },
                volume: 0.8,
                ..base
            },
        ),
    ];
    list.into_iter()
        .map(|(name, patch)| Preset {
            name: name.to_owned(),
            patch: Patch {
                fx: factory_fx(name),
                ..patch
            }
            .clamped(),
        })
        .collect()
}

/// Effects of a factory preset.
fn factory_fx(name: &str) -> FxPatch {
    let off = FxPatch::default();
    let chorus = |rate_hz, depth, mix| ChorusSettings {
        rate_hz,
        depth,
        mix,
    };
    let echo = |time_ms, feedback, ping_pong| DelaySettings {
        time_ms,
        feedback,
        ping_pong,
        damping_hz: 4000.0,
    };
    let room = |room_m, time_s, damping| ReverbSettings {
        room_m,
        time_s,
        damping,
    };
    match name {
        "Brass" => FxPatch {
            reverb_on: true,
            reverb: room(20.0, 1.5, 0.5),
            reverb_mix: 0.2,
            ..off
        },
        "Strings" => FxPatch {
            chorus_on: true,
            chorus: chorus(0.5, 0.7, 0.5),
            reverb_on: true,
            reverb: room(25.0, 2.5, 0.5),
            reverb_mix: 0.3,
            ..off
        },
        "Bass" => FxPatch {
            eq: EqPatch {
                low_db: 3.0,
                ..EqPatch::default()
            },
            ..off
        },
        "Sync lead" | "Unison lead" => FxPatch {
            delay_on: true,
            delay: echo(375.0, 0.3, false),
            delay_mix: 0.2,
            reverb_on: true,
            reverb: room(20.0, 1.8, 0.5),
            reverb_mix: 0.15,
            ..off
        },
        "Pluck" => FxPatch {
            delay_on: true,
            delay: echo(300.0, 0.4, true),
            delay_mix: 0.3,
            reverb_on: true,
            reverb: room(20.0, 1.5, 0.6),
            reverb_mix: 0.2,
            ..off
        },
        "PWM pad" => FxPatch {
            chorus_on: true,
            chorus: chorus(0.3, 0.6, 0.5),
            reverb_on: true,
            reverb: room(30.0, 3.5, 0.5),
            reverb_mix: 0.35,
            ..off
        },
        "Wind" => FxPatch {
            reverb_on: true,
            reverb: room(30.0, 4.0, 0.4),
            reverb_mix: 0.4,
            ..off
        },
        _ => off,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("kcompanion-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn names_are_checked() {
        for good in ["Bass 2", "Ciepły pad", "a-b_c (x)"] {
            assert!(valid_name(good), "{good}");
        }
        let long = "x".repeat(MAX_NAME + 1);
        for bad in [
            "",
            " pad",
            "pad ",
            ".hidden",
            "a/b",
            "a\\b",
            "a\nb",
            long.as_str(),
        ] {
            assert!(!valid_name(bad), "{bad:?}");
        }
    }

    #[test]
    fn store_saves_lists_loads_and_deletes() {
        let dir = temp_dir("store");
        let store = Store::new(&dir);
        assert!(store.list().is_empty());
        let patch = Patch {
            volume: 0.25,
            ..Patch::default()
        };
        store.save("pad", &patch).unwrap();
        store.save("Bass", &Patch::default()).unwrap();
        assert!(store.save("../evil", &patch).is_err());
        // Foreign files are ignored.
        std::fs::write(dir.join("notes.txt"), "x").unwrap();
        assert_eq!(store.list(), ["Bass", "pad"]);
        assert_eq!(store.load("pad").unwrap(), patch);
        // A broken file is an error, an old one with missing knobs loads with defaults.
        std::fs::write(dir.join("broken.json"), "{").unwrap();
        assert!(store.load("broken").is_err());
        std::fs::write(dir.join("old.json"), r#"{"volume": 9.0}"#).unwrap();
        let old = store.load("old").unwrap();
        assert_eq!(old.volume, 1.0);
        assert_eq!(old.filter, Patch::default().filter);
        store.delete("pad").unwrap();
        assert!(!store.list().contains(&"pad".to_owned()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn config_round_trip() {
        let dir = temp_dir("config");
        assert_eq!(Config::load(&dir), Config::default());
        let c = Config {
            patch: factory()[3].patch,
            preset: Some("Bass".into()),
            name: "Ania".into(),
            last_session: Some("Próba".into()),
            mix_db: -6.0,
            buffer: 256,
            ..Config::default()
        };
        c.save(&dir).unwrap();
        assert_eq!(Config::load(&dir), c);
        // Out of range values from a hand-edited file are brought back in.
        std::fs::write(dir.join("config.json"), r#"{"buffer": 100, "mix_db": 99}"#).unwrap();
        let c = Config::load(&dir);
        assert_eq!((c.buffer, c.mix_db), (128, 10.0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn factory_presets_are_valid_and_distinct() {
        let f = factory();
        for (i, p) in f.iter().enumerate() {
            assert!(valid_name(&p.name));
            assert_eq!(p.patch, p.patch.clamped(), "{}", p.name);
            for q in &f[i + 1..] {
                assert_ne!(p.name, q.name);
                assert_ne!(p.patch, q.patch, "{} = {}", p.name, q.name);
            }
        }
    }
}
