//! The instrument: MIDI in, samples out, with a fixed pool of voices.
//!
//! - Poly: a voice per key. A new key takes, in this order: the voice already playing
//!   that key, the voice silent longest, the quietest voice in its release, the oldest
//!   voice held by the sustain pedal, the oldest held key. A taken voice starts its
//!   attack from its current level, so stealing does not click.
//! - Mono and unison: the last pressed key wins; releasing it returns to a key still
//!   held without a new attack (legato, gliding if set). Unison plays the key on several
//!   detuned voices.

use crate::midi::{MidiMessage, cc};
use dsp::synth::LfoSettings;

use crate::patch::{DEFAULT_TEMPO, LfoSync, MAX_VOICES, Patch, PlayMode, TEMPO_RANGE};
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

/// A voice and what the keyboard is doing with it.
struct Slot {
    voice: Voice,
    /// Its key is down.
    key_down: bool,
    /// Its key is up but the sustain pedal holds it.
    sustained: bool,
    /// When it was last started or went silent (a counter of notes).
    age: u64,
}

/// The synthesizer. Every method except [`Synth::new`] is real-time safe (no
/// allocation, locks or I/O).
pub struct Synth {
    patch: Patch,
    controls: Controls,
    slots: Box<[Slot]>,
    /// Keys held in mono and unison modes.
    held: NoteStack,
    sustain: bool,
    clock: u64,
    /// BPM, for a locked LFO.
    tempo: f32,
}

impl Synth {
    /// A synth with the default patch.
    pub fn new(sample_rate: u32) -> Synth {
        let slots = (0..MAX_VOICES)
            .map(|i| Slot {
                voice: Voice::new(sample_rate, i as u32),
                key_down: false,
                sustained: false,
                age: 0,
            })
            .collect();
        let mut s = Synth {
            patch: Patch::default(),
            controls: Controls::default(),
            slots,
            held: NoteStack::default(),
            sustain: false,
            clock: 0,
            tempo: DEFAULT_TEMPO,
        };
        s.set_patch(&Patch::default());
        s
    }

    /// Tempo in BPM (for an LFO locked to it).
    pub fn tempo(&self) -> f32 {
        self.tempo
    }

    /// Sets the tempo (clamped to [`TEMPO_RANGE`]); a locked LFO follows at once, without
    /// a jump in its phase. Real-time safe.
    pub fn set_tempo(&mut self, bpm: f32) {
        let bpm = crate::patch::fix(bpm, self.tempo, TEMPO_RANGE.0, TEMPO_RANGE.1);
        if (bpm - self.tempo).abs() < 1e-3 {
            return;
        }
        self.tempo = bpm;
        if self.patch.lfo_sync != LfoSync::Off {
            let lfo = self.lfo_settings();
            for slot in self.slots.iter_mut() {
                slot.voice.set_lfo(&lfo);
            }
        }
    }

    /// Rate the voices' LFO runs at, Hz.
    pub fn lfo_rate_hz(&self) -> f32 {
        self.lfo_settings().rate_hz
    }

    /// The LFO settings the voices use: the patch's, with the rate from the tempo when
    /// locked.
    fn lfo_settings(&self) -> LfoSettings {
        let mut lfo = self.patch.lfo;
        if let Some(rate) = self.patch.lfo_sync.rate_hz(self.tempo) {
            lfo.rate_hz = rate;
        }
        lfo
    }

    /// Current patch (clamped).
    pub fn patch(&self) -> &Patch {
        &self.patch
    }

    /// Applies a patch (values out of range are clamped). A new play mode silences
    /// everything; fewer voices fade out the ones no longer allowed.
    pub fn set_patch(&mut self, patch: &Patch) {
        let old_mode = self.patch.mode;
        self.patch = patch.clamped();
        let p = self.patch;
        if p.mode != old_mode {
            self.silence();
        }
        let used = self.voices_in_use();
        let unison = p.mode == PlayMode::Unison;
        let lfo = self.lfo_settings();
        for (i, slot) in self.slots.iter_mut().enumerate() {
            slot.voice.set_patch(&p);
            slot.voice.set_lfo(&lfo);
            if unison {
                let spread = i as f32 / (used - 1) as f32 - 0.5;
                let gain = 1.0 / (used as f32).sqrt();
                slot.voice
                    .set_unison(spread * p.unison_detune_cents / 100.0, gain);
            } else {
                slot.voice.set_unison(0.0, 1.0);
            }
            if i >= used && slot.voice.is_active() {
                slot.voice.choke();
                slot.key_down = false;
                slot.sustained = false;
            }
        }
    }

    /// Wheels and pedals.
    pub fn controls(&self) -> Controls {
        self.controls
    }

    /// Whether anything still sounds.
    pub fn is_active(&self) -> bool {
        self.slots.iter().any(|s| s.voice.is_active())
    }

    /// How many voices sound.
    pub fn active_voices(&self) -> usize {
        self.slots.iter().filter(|s| s.voice.is_active()).count()
    }

    /// Voices the current mode plays on.
    fn voices_in_use(&self) -> usize {
        match self.patch.mode {
            PlayMode::Poly => self.patch.polyphony as usize,
            PlayMode::Mono => 1,
            PlayMode::Unison => self.patch.unison_voices as usize,
        }
    }

    /// Reacts to one MIDI message.
    pub fn handle(&mut self, msg: MidiMessage) {
        match msg {
            MidiMessage::NoteOn { note, velocity } => {
                let velocity = velocity as f32 / 127.0;
                self.clock += 1;
                match self.patch.mode {
                    PlayMode::Poly => self.poly_on(note, velocity),
                    PlayMode::Mono | PlayMode::Unison => self.mono_on(note, velocity),
                }
            }
            MidiMessage::NoteOff { note } => match self.patch.mode {
                PlayMode::Poly => self.poly_off(note),
                PlayMode::Mono | PlayMode::Unison => self.mono_off(note),
            },
            MidiMessage::Control { controller, value } => self.control(controller, value),
            MidiMessage::PitchBend(v) => self.controls.bend = (v as f32 / 8192.0).clamp(-1.0, 1.0),
            MidiMessage::Pressure(_) => {}
        }
    }

    fn poly_on(&mut self, note: u8, velocity: f32) {
        let used = self.voices_in_use();
        // Lower is better: (preference, tie-break).
        let score = |s: &Slot| -> (u8, f32) {
            let v = &s.voice;
            if v.is_active() && v.note() == note {
                (0, 0.0)
            } else if !v.is_active() {
                (1, s.age as f32)
            } else if !v.is_gated() {
                (2, v.level())
            } else if s.sustained {
                (3, s.age as f32)
            } else {
                (4, s.age as f32)
            }
        };
        let Some(slot) = self.slots[..used].iter_mut().min_by(|a, b| {
            let (a, b) = (score(a), score(b));
            a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))
        }) else {
            return;
        };
        slot.voice.note_on(note, velocity, false);
        slot.key_down = true;
        slot.sustained = false;
        slot.age = self.clock;
    }

    fn poly_off(&mut self, note: u8) {
        let sustain = self.sustain;
        for slot in self.slots.iter_mut() {
            if slot.key_down && slot.voice.note() == note {
                Self::key_up(slot, sustain);
            }
        }
    }

    fn key_up(slot: &mut Slot, sustain: bool) {
        slot.key_down = false;
        if sustain {
            slot.sustained = true;
        } else {
            slot.voice.note_off();
        }
    }

    fn mono_on(&mut self, note: u8, velocity: f32) {
        let used = self.voices_in_use();
        let legato = !self.held.is_empty() && self.slots[0].voice.is_gated();
        self.held.push(note);
        for slot in &mut self.slots[..used] {
            slot.voice.note_on(note, velocity, legato);
            slot.key_down = true;
            slot.sustained = false;
            slot.age = self.clock;
        }
    }

    fn mono_off(&mut self, note: u8) {
        let was_top = self.held.top() == Some(note);
        if !self.held.remove(note) || !was_top {
            return;
        }
        let used = self.voices_in_use();
        let sustain = self.sustain;
        let previous = self.held.top();
        for slot in &mut self.slots[..used] {
            match previous {
                // Back to the key still held, without a new attack.
                Some(previous) => slot.voice.note_on(previous, 0.0, true),
                None => Self::key_up(slot, sustain),
            }
        }
    }

    /// Releases every voice the pedal held.
    fn pedal_up(&mut self) {
        self.sustain = false;
        for slot in self.slots.iter_mut().filter(|s| s.sustained) {
            slot.sustained = false;
            slot.voice.note_off();
        }
    }

    /// Fades every voice out at once and forgets the keys.
    fn silence(&mut self) {
        self.held.clear();
        for slot in self.slots.iter_mut() {
            slot.voice.choke();
            slot.key_down = false;
            slot.sustained = false;
        }
    }

    fn control(&mut self, controller: u8, value: u8) {
        match controller {
            cc::MOD_WHEEL => self.controls.wheel = value as f32 / 127.0,
            cc::SUSTAIN if value >= 64 => self.sustain = true,
            cc::SUSTAIN => self.pedal_up(),
            cc::ALL_SOUND_OFF => self.silence(),
            cc::RESET_CONTROLLERS => {
                self.controls = Controls::default();
                self.pedal_up();
            }
            cc::ALL_NOTES_OFF => {
                self.held.clear();
                let sustain = self.sustain;
                for slot in self.slots.iter_mut().filter(|s| s.key_down) {
                    Self::key_up(slot, sustain);
                }
            }
            _ => {}
        }
    }

    /// Adds the next samples to `out` (mono).
    pub fn render(&mut self, out: &mut [f32]) {
        for slot in self.slots.iter_mut() {
            let was_active = slot.voice.is_active();
            slot.voice.render(&self.patch, &self.controls, out);
            if was_active && !slot.voice.is_active() {
                // Silent since now: the free voice silent longest is reused first.
                slot.age = self.clock;
            }
        }
    }
}
