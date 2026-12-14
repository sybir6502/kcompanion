//! kcompanion: an analog-style synthesizer played from a MIDI keyboard.
//!
//! The library holds everything that makes sound, without JACK, so it can be tested
//! offline; `main.rs` connects it to JACK. Building blocks (oscillators, filters,
//! envelopes, LFO) come from `dsp::synth` in the recorder repository.

#![warn(missing_docs)]

pub mod midi;
pub mod patch;
pub mod synth;
pub mod voice;

pub use midi::MidiMessage;
pub use patch::Patch;
pub use synth::Synth;

#[cfg(test)]
mod tests;
