//! The audio side and its remote control: the window sends patch changes and notes
//! played on screen through a lock-free queue, the audio thread answers with its status.
//! [`Engine::process`] is what the JACK callback calls.

use rtrb::{Consumer, Producer, RingBuffer};

use crate::midi::{self, MidiMessage};
use crate::patch::Patch;
use crate::synth::Synth;

/// Queue lengths: commands are rare, status comes once per period.
const COMMANDS: usize = 256;
const STATUSES: usize = 64;

/// From the window to the audio thread.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    /// Use this patch.
    Patch(Patch),
    /// A message as if from the keyboard (the on-screen keys, "panic").
    Midi(MidiMessage),
}

/// From the audio thread to the window, once per processed block.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Status {
    /// Voices sounding.
    pub voices: u8,
    /// Highest absolute sample of the block.
    pub peak: f32,
    /// MIDI messages received from the hardware so far (wraps).
    pub midi: u32,
}

/// The audio thread's half.
pub struct Engine {
    synth: Synth,
    commands: Consumer<Command>,
    status: Producer<Status>,
    midi: u32,
}

/// The window's half.
pub struct Remote {
    commands: Producer<Command>,
    status: Consumer<Status>,
}

/// A synth playing `patch` at `sample_rate`, and the remote control for it.
pub fn engine(sample_rate: u32, patch: &Patch) -> (Engine, Remote) {
    let (cp, cc) = RingBuffer::new(COMMANDS);
    let (sp, sc) = RingBuffer::new(STATUSES);
    let mut synth = Synth::new(sample_rate);
    synth.set_patch(patch);
    (
        Engine {
            synth,
            commands: cc,
            status: sp,
            midi: 0,
        },
        Remote {
            commands: cp,
            status: sc,
        },
    )
}

impl Engine {
    /// The synth (for tests and inspection).
    pub fn synth(&self) -> &Synth {
        &self.synth
    }

    /// Fills `out` (overwriting it). `events` are the block's raw MIDI events with their
    /// sample offsets, in order; each takes effect on its own sample. Real-time safe.
    pub fn process<'a>(
        &mut self,
        events: impl IntoIterator<Item = (usize, &'a [u8])>,
        out: &mut [f32],
    ) {
        while let Ok(command) = self.commands.pop() {
            match command {
                Command::Patch(p) => self.synth.set_patch(&p),
                Command::Midi(m) => self.synth.handle(m),
            }
        }
        out.fill(0.0);
        let mut pos = 0;
        for (time, bytes) in events {
            let at = time.clamp(pos, out.len());
            self.synth.render(&mut out[pos..at]);
            pos = at;
            if let Some(msg) = midi::parse(bytes) {
                self.midi = self.midi.wrapping_add(1);
                self.synth.handle(msg);
            }
        }
        self.synth.render(&mut out[pos..]);
        let peak = out.iter().fold(0.0f32, |a, v| a.max(v.abs()));
        // A full queue (window not reading) just drops the status.
        let _ = self.status.push(Status {
            voices: self.synth.active_voices() as u8,
            peak,
            midi: self.midi,
        });
    }
}

impl Remote {
    /// Sends a command; `false` if the queue is full (the audio thread is not running).
    pub fn send(&mut self, command: Command) -> bool {
        self.commands.push(command).is_ok()
    }

    /// The statuses since the last call, merged: latest voices and MIDI count, highest peak.
    pub fn poll(&mut self) -> Option<Status> {
        let mut merged: Option<Status> = None;
        while let Ok(s) = self.status.pop() {
            merged = Some(match merged {
                Some(m) => Status {
                    peak: m.peak.max(s.peak),
                    ..s
                },
                None => s,
            });
        }
        merged
    }
}
