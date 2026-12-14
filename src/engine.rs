//! The audio side and its remote control: the window sends patch changes and notes
//! played on screen through a lock-free queue, the audio thread answers with its status.
//! [`Engine::process`] is what the JACK callback calls.
//!
//! A new reverb is built by [`Remote`] (building allocates) and travels to the audio
//! thread through its own queue; replaced units come back to be dropped by the window.

use std::time::{Duration, Instant};

use dsp::{ReverbSettings, ReverbUnit};
use rtrb::{Consumer, Producer, RingBuffer};

use crate::fx::Effects;
use crate::midi::{self, MidiMessage};
use crate::patch::Patch;
use crate::patch::TEMPO_RANGE;
use crate::synth::Synth;

/// Queue lengths: commands are rare, status comes once per period.
const COMMANDS: usize = 256;
const STATUSES: usize = 64;
/// Controller changes waiting for the window (MIDI learn).
const CONTROLS: usize = 512;
/// MIDI clock: ticks per beat.
const CLOCK_PPQ: f32 = 24.0;
/// Without a clock tick for this long, the window's tempo is used again, seconds.
const CLOCK_TIMEOUT_S: f32 = 0.5;
/// Reverb units on their way (both directions).
const UNITS: usize = 8;
/// Fewest time between two reverb rebuilds (while a knob is being dragged).
const REBUILD_EVERY: Duration = Duration::from_millis(100);

/// From the window to the audio thread.
#[derive(Clone, Copy, Debug, PartialEq)]
// Patches travel by value: a box would be freed in the audio thread.
#[allow(clippy::large_enum_variant)]
pub enum Command {
    /// Use this patch.
    Patch(Patch),
    /// A message as if from the keyboard (the on-screen keys, "panic").
    Midi(MidiMessage),
    /// The tempo set in the window, BPM (used while no MIDI clock comes in).
    Tempo(f32),
    /// The tempo of the recorder's session, BPM, while joined (`None`: not joined). It
    /// wins over MIDI clock: the recorder is the band's clock.
    SessionTempo(Option<f32>),
}

/// Where the tempo in use comes from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TempoSource {
    /// Set in the window.
    #[default]
    Window,
    /// MIDI clock from the keyboard or another program.
    Clock,
    /// The recorder's session.
    Session,
}

/// From the audio thread to the window, once per processed block.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Status {
    /// Voices sounding.
    pub voices: u8,
    /// Highest absolute sample of the block (after the limiter).
    pub peak: f32,
    /// Lowest limiter gain in the block (1 = not limiting).
    pub limiter: f32,
    /// MIDI messages received from the hardware so far (wraps).
    pub midi: u32,
    /// Tempo in use, BPM.
    pub tempo: f32,
    /// Where the tempo comes from.
    pub source: TempoSource,
}

impl Default for Status {
    fn default() -> Self {
        Status {
            voices: 0,
            peak: 0.0,
            limiter: 1.0,
            midi: 0,
            tempo: crate::patch::DEFAULT_TEMPO,
            source: TempoSource::Window,
        }
    }
}

/// The audio thread's half.
pub struct Engine {
    synth: Synth,
    fx: Effects,
    commands: Consumer<Command>,
    status: Producer<Status>,
    units: Consumer<Box<ReverbUnit>>,
    spent: Producer<Box<ReverbUnit>>,
    controls: Producer<(u8, u8)>,
    sample_rate: f32,
    midi: u32,
    /// Samples processed so far.
    now: u64,
    /// Tempo set in the window.
    tempo: f32,
    clock: Clock,
    /// The recorder's tempo, while joined.
    session_tempo: Option<f32>,
}

/// Tempo measured from MIDI clock ticks (24 per beat): the mean tick interval over the
/// last beat, so JACK's jitter averages out and a new tempo is right within a beat.
#[derive(Default)]
struct Clock {
    /// Sample of the last tick.
    last: Option<u64>,
    /// Recent intervals, samples (a ring).
    intervals: [f32; CLOCK_PPQ as usize],
    /// Intervals in the ring (up to its length) and where the next one goes.
    count: usize,
    next: usize,
}

impl Clock {
    /// A tick at sample `at`.
    fn tick(&mut self, at: u64, sample_rate: f32) {
        if let Some(last) = self.last {
            let d = at.saturating_sub(last) as f32;
            // Ticks for 20..=300 BPM; anything else (a stop, a jump) starts over.
            let (lo, hi) = (
                sample_rate * 60.0 / (TEMPO_RANGE.1 * CLOCK_PPQ),
                sample_rate * 60.0 / (TEMPO_RANGE.0 * CLOCK_PPQ),
            );
            if (lo * 0.9..=hi * 1.1).contains(&d) {
                self.intervals[self.next] = d;
                self.next = (self.next + 1) % self.intervals.len();
                self.count = (self.count + 1).min(self.intervals.len());
            } else {
                self.count = 0;
            }
        }
        self.last = Some(at);
    }

    /// The clock's tempo, if ticks come in.
    fn bpm(&self, now: u64, sample_rate: f32) -> Option<f32> {
        let last = self.last?;
        if now.saturating_sub(last) as f32 > CLOCK_TIMEOUT_S * sample_rate {
            return None;
        }
        // A few ticks are enough to start; the window keeps its tempo until then.
        if self.count < 6 {
            return None;
        }
        let mean = self.intervals[..self.count].iter().sum::<f32>() / self.count as f32;
        Some(sample_rate * 60.0 / (mean * CLOCK_PPQ))
    }
}

/// The window's half.
pub struct Remote {
    sample_rate: u32,
    commands: Producer<Command>,
    status: Consumer<Status>,
    units: Producer<Box<ReverbUnit>>,
    spent: Consumer<Box<ReverbUnit>>,
    controls: Consumer<(u8, u8)>,
    /// Reverb settings last built.
    reverb: ReverbSettings,
    /// Settings waiting for their turn to be built.
    pending: Option<ReverbSettings>,
    built_at: Option<Instant>,
}

/// A synth playing `patch` at `sample_rate`, and the remote control for it.
pub fn engine(sample_rate: u32, patch: &Patch) -> (Engine, Remote) {
    let (cp, cc) = RingBuffer::new(COMMANDS);
    let (sp, sc) = RingBuffer::new(STATUSES);
    let (up, uc) = RingBuffer::new(UNITS);
    let (xp, xc) = RingBuffer::new(UNITS);
    let (kp, kc) = RingBuffer::new(CONTROLS);
    let patch = patch.clamped();
    let mut synth = Synth::new(sample_rate);
    synth.set_patch(&patch);
    let fx = Effects::new(sample_rate, &patch.fx);
    (
        Engine {
            synth,
            fx,
            commands: cc,
            status: sp,
            units: uc,
            spent: xp,
            controls: kp,
            sample_rate: sample_rate.max(1) as f32,
            midi: 0,
            now: 0,
            tempo: crate::patch::DEFAULT_TEMPO,
            clock: Clock::default(),
            session_tempo: None,
        },
        Remote {
            sample_rate,
            commands: cp,
            status: sc,
            units: up,
            spent: xc,
            controls: kc,
            reverb: patch.fx.reverb,
            pending: None,
            built_at: None,
        },
    )
}

impl Engine {
    /// The synth (for tests and inspection).
    pub fn synth(&self) -> &Synth {
        &self.synth
    }

    /// The effects (for tests and inspection).
    pub fn effects(&self) -> &Effects {
        &self.fx
    }

    /// Fills `left` and `right` (overwriting them; the shorter length is used). `events`
    /// are the block's raw MIDI events with their sample offsets, in order; each takes
    /// effect on its own sample. Real-time safe.
    pub fn process<'a>(
        &mut self,
        events: impl IntoIterator<Item = (usize, &'a [u8])>,
        left: &mut [f32],
        right: &mut [f32],
    ) {
        while let Ok(command) = self.commands.pop() {
            match command {
                Command::Patch(p) => {
                    self.synth.set_patch(&p);
                    self.fx.set(&p.fx);
                }
                Command::Midi(m) => self.synth.handle(m),
                Command::Tempo(bpm) => self.tempo = bpm,
                Command::SessionTempo(bpm) => self.session_tempo = bpm,
            }
        }
        // A unit is taken only when there is room to send back the one it replaces
        // (dropping it here would free memory in the audio thread).
        while !self.spent.is_full() {
            let Ok(unit) = self.units.pop() else { break };
            if let Some(old) = self.fx.swap_reverb(unit) {
                self.give_back(old);
            }
        }
        if !self.spent.is_full()
            && let Some(old) = self.fx.finished_reverb()
        {
            self.give_back(old);
        }
        let n = left.len().min(right.len());
        let (out, right) = (&mut left[..n], &mut right[..n]);
        out.fill(0.0);
        let mut pos = 0;
        let sr = self.sample_rate;
        self.follow_tempo(sr);
        for (time, bytes) in events {
            let at = time.clamp(pos, out.len());
            self.synth.render(&mut out[pos..at]);
            pos = at;
            if bytes == [midi::CLOCK] {
                self.clock.tick(self.now + at as u64, sr);
                self.follow_tempo(sr);
            } else if let Some(msg) = midi::parse(bytes) {
                self.midi = self.midi.wrapping_add(1);
                if let MidiMessage::Control { controller, value } = msg {
                    // For MIDI learn; a full queue (window not reading) drops it.
                    let _ = self.controls.push((controller, value));
                }
                self.synth.handle(msg);
            }
        }
        self.synth.render(&mut out[pos..]);
        self.now += n as u64;
        self.fx.process(out, right);
        let peak = out
            .iter()
            .chain(right.iter())
            .fold(0.0f32, |a, v| a.max(v.abs()));
        // A full queue (window not reading) just drops the status.
        let _ = self.status.push(Status {
            voices: self.synth.active_voices() as u8,
            peak,
            limiter: self.fx.take_reduction(),
            midi: self.midi,
            tempo: self.synth.tempo(),
            source: self.tempo_source(sr).1,
        });
    }

    /// The tempo to use and where it comes from: the session's while joined, else the
    /// clock's while it ticks, else the window's.
    fn tempo_source(&self, sample_rate: f32) -> (f32, TempoSource) {
        if let Some(bpm) = self.session_tempo {
            (bpm, TempoSource::Session)
        } else if let Some(bpm) = self.clock.bpm(self.now, sample_rate) {
            (bpm, TempoSource::Clock)
        } else {
            (self.tempo, TempoSource::Window)
        }
    }

    fn follow_tempo(&mut self, sample_rate: f32) {
        let (bpm, _) = self.tempo_source(sample_rate);
        self.synth.set_tempo(bpm);
    }

    fn give_back(&mut self, unit: Box<ReverbUnit>) {
        // Room was checked by the caller; should it be gone, leak rather than free here.
        if let Err(rtrb::PushError::Full(unit)) = self.spent.push(unit) {
            std::mem::forget(unit);
        }
    }
}

impl Remote {
    /// Sends a command; `false` if the queue is full (the audio thread is not running).
    /// A patch with new reverb knobs also gets a new reverb (built now, or by a later
    /// [`Remote::poll`] if one was built very recently).
    pub fn send(&mut self, command: Command) -> bool {
        if let Command::Patch(p) = &command {
            let r = p.fx.reverb.clamped();
            if r != self.reverb {
                self.pending = Some(r);
                self.build_reverb();
            }
        }
        self.commands.push(command).is_ok()
    }

    fn build_reverb(&mut self) {
        let Some(settings) = self.pending else { return };
        if self.built_at.is_some_and(|t| t.elapsed() < REBUILD_EVERY) || self.units.is_full() {
            return;
        }
        let unit = ReverbUnit::new(self.sample_rate, &settings);
        if self.units.push(unit).is_ok() {
            self.reverb = settings;
            self.pending = None;
            self.built_at = Some(Instant::now());
        }
    }

    /// The next controller change from the hardware (number, value), for MIDI learn.
    pub fn next_control(&mut self) -> Option<(u8, u8)> {
        self.controls.pop().ok()
    }

    /// The statuses since the last call, merged: latest voices and MIDI count, highest
    /// peak, strongest limiting. Also drops replaced reverbs and builds a waiting one.
    pub fn poll(&mut self) -> Option<Status> {
        while let Ok(unit) = self.spent.pop() {
            drop(unit);
        }
        self.build_reverb();
        let mut merged: Option<Status> = None;
        while let Ok(s) = self.status.pop() {
            merged = Some(match merged {
                Some(m) => Status {
                    peak: m.peak.max(s.peak),
                    limiter: m.limiter.min(s.limiter),
                    ..s
                },
                None => s,
            });
        }
        merged
    }
}
