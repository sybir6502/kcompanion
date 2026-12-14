//! kcompanion: an analog-style synthesizer played from a MIDI keyboard.
//!
//! The library holds everything that makes sound and the presets, without JACK or a
//! window, so it can be tested offline; `main.rs` connects it to JACK and `gui.rs`
//! (in the binary) draws the window. Building blocks (oscillators, filters,
//! envelopes, LFO) come from `dsp::synth` in the recorder repository.

#![warn(missing_docs)]

pub mod engine;
pub mod fx;
pub mod learn;
pub mod midi;
pub mod patch;
pub mod presets;
pub mod synth;
pub mod voice;

pub use midi::MidiMessage;
pub use patch::Patch;
pub use synth::Synth;

#[cfg(test)]
mod tests;
