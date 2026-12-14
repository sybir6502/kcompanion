//! The instrument: MIDI in, samples out. For now monophonic: one voice, the last
//! pressed key wins, and releasing it returns to a key still held (legato, gliding if
//! set). Polyphony (a pool of voices) comes next and keeps this interface.

use crate::midi::{MidiMessage, cc};
use crate::patch::Patch;
use crate::voice::{Controls, Voice};

/// How many held keys a monophonic part remembers.
const STACK: usize = 16;

/// Held keys, oldest first; no allocation.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoteStack {
    notes: [u8; STACK],
    len: usize,
}

impl NoteStack {
    /// Adds a key on top (moving it there if already held); when full, the oldest is
    /// forgotten.
    pub fn push(&mut self, note: u8) {
        self.remove(note);
        if self.len == STACK {
            self.notes.copy_within(1.., 0);
            self.len -= 1;
        }
        self.notes[self.len] = note;
        self.len += 1;
    }

    /// Removes a key; returns whether it was held.
    pub fn remove(&mut self, note: u8) -> bool {
        match self.notes[..self.len].iter().position(|&n| n == note) {
            Some(i) => {
                self.notes.copy_within(i + 1..self.len, i);
                self.len -= 1;
                true
            }
            None => false,
        }
    }

    /// The last pressed key still held.
    pub fn top(&self) -> Option<u8> {
        self.len.checked_sub(1).map(|i| self.notes[i])
    }

    /// Forgets every key.
    pub fn clear(&mut self) {
        self.len = 0;
    }

    /// Whether no key is held.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

/// The synthesizer. Every method is real-time safe (no allocation, locks or I/O).
pub struct Synth {
    patch: Patch,
    controls: Controls,
    voice: Voice,
    held: NoteStack,
    sustain: bool,
}

impl Synth {
    /// A synth with the default patch.
    pub fn new(sample_rate: u32) -> Synth {
        let mut s = Synth {
            patch: Patch::default(),
            controls: Controls::default(),
            voice: Voice::new(sample_rate, 0),
            held: NoteStack::default(),
            sustain: false,
        };
        s.set_patch(&Patch::default());
        s
    }

    /// Current patch (clamped).
    pub fn patch(&self) -> &Patch {
        &self.patch
    }

    /// Applies a patch (values out of range are clamped).
    pub fn set_patch(&mut self, patch: &Patch) {
        self.patch = patch.clamped();
        self.voice.set_patch(&self.patch);
    }

    /// Wheels and pedals.
    pub fn controls(&self) -> Controls {
        self.controls
    }

    /// Whether anything still sounds.
    pub fn is_active(&self) -> bool {
        self.voice.is_active()
    }

    /// Reacts to one MIDI message.
    pub fn handle(&mut self, msg: MidiMessage) {
        match msg {
            MidiMessage::NoteOn { note, velocity } => {
                let legato = !self.held.is_empty() && self.voice.is_gated();
                self.held.push(note);
                self.voice.note_on(note, velocity as f32 / 127.0, legato);
            }
            MidiMessage::NoteOff { note } => {
                let was_top = self.held.top() == Some(note);
                if !self.held.remove(note) || !was_top {
                    return;
                }
                match self.held.top() {
                    // Back to the key still held, without a new attack.
                    Some(previous) => self.voice.note_on(previous, 0.0, true),
                    None if !self.sustain => self.voice.note_off(),
                    None => {}
                }
            }
            MidiMessage::Control { controller, value } => self.control(controller, value),
            MidiMessage::PitchBend(v) => self.controls.bend = (v as f32 / 8192.0).clamp(-1.0, 1.0),
            MidiMessage::Pressure(_) => {}
        }
    }

    fn control(&mut self, controller: u8, value: u8) {
        match controller {
            cc::MOD_WHEEL => self.controls.wheel = value as f32 / 127.0,
            cc::SUSTAIN => {
                self.sustain = value >= 64;
                if !self.sustain && self.held.is_empty() {
                    self.voice.note_off();
                }
            }
            cc::ALL_SOUND_OFF => {
                self.held.clear();
                self.voice.choke();
            }
            cc::RESET_CONTROLLERS => {
                self.controls = Controls::default();
                self.sustain = false;
                if self.held.is_empty() {
                    self.voice.note_off();
                }
            }
            cc::ALL_NOTES_OFF => {
                self.held.clear();
                if !self.sustain {
                    self.voice.note_off();
                }
            }
            _ => {}
        }
    }

    /// Adds the next samples to `out` (mono).
    pub fn render(&mut self, out: &mut [f32]) {
        self.voice.render(&self.patch, &self.controls, out);
    }
}
