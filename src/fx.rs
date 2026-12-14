//! Effects after the voices: a three-band EQ on the mono synth, a stereo chorus that makes
//! it wide, echo (delay) and reverb as sends, and a look-ahead limiter on the output.
//!
//! Switching an effect on or off never clicks: the chorus fades its mix, the sends fade
//! what goes into the delay and the reverb, and their tails ring out. An effect that is
//! off and silent is not processed at all.
//!
//! The reverb cannot change its settings without allocating (see [`dsp::reverb`]), so
//! the remote control builds a new [`ReverbUnit`] outside the audio thread and hands it
//! over through a queue ([`Effects::swap_reverb`]).

use dsp::{
    ChorusSettings, Delay, DelaySettings, Eq, EqSettings, Limiter, Reverb, ReverbSettings,
    ReverbUnit, Shape, StereoChorus,
};
use serde::{Deserialize, Serialize};

use crate::patch::fix;

/// Largest EQ boost or cut, dB.
pub const EQ_MAX_DB: f32 = 15.0;
/// Range of the EQ's middle band, Hz.
pub const EQ_MID_HZ: (f32, f32) = (200.0, 5000.0);
/// Corner of the bass band, Hz.
const EQ_LOW_HZ: f32 = 120.0;
/// Corner of the treble band, Hz.
const EQ_HIGH_HZ: f32 = 6000.0;
/// Output ceiling of the limiter, dBFS.
pub const CEILING_DB: f32 = -1.0;
/// Time a chorus or send level change takes, s.
const FADE_S: f32 = 0.02;
/// Samples processed with one set of levels.
const CHUNK: usize = 64;

/// A simple equaliser: bass and treble shelves and a sweepable middle.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EqPatch {
    /// Bass, dB (±[`EQ_MAX_DB`]).
    pub low_db: f32,
    /// Middle, dB (±[`EQ_MAX_DB`]).
    pub mid_db: f32,
    /// Middle frequency, Hz ([`EQ_MID_HZ`]).
    pub mid_hz: f32,
    /// Treble, dB (±[`EQ_MAX_DB`]).
    pub high_db: f32,
}

impl Default for EqPatch {
    fn default() -> Self {
        EqPatch {
            low_db: 0.0,
            mid_db: 0.0,
            mid_hz: 1000.0,
            high_db: 0.0,
        }
    }
}

impl EqPatch {
    fn clamped(&self) -> EqPatch {
        let d = EqPatch::default();
        let db = |v: f32| fix(v, 0.0, -EQ_MAX_DB, EQ_MAX_DB);
        EqPatch {
            low_db: db(self.low_db),
            mid_db: db(self.mid_db),
            mid_hz: fix(self.mid_hz, d.mid_hz, EQ_MID_HZ.0, EQ_MID_HZ.1),
            high_db: db(self.high_db),
        }
    }

    /// The settings of the general equaliser that make this one.
    pub fn settings(&self) -> EqSettings {
        let mut s = EqSettings::default();
        let [low, mid, high, unused] = &mut s.bands;
        (low.shape, low.freq, low.gain_db, low.q) = (Shape::LowShelf, EQ_LOW_HZ, self.low_db, 0.7);
        (mid.shape, mid.freq, mid.gain_db, mid.q) = (Shape::Peak, self.mid_hz, self.mid_db, 0.9);
        (high.shape, high.freq, high.gain_db, high.q) =
            (Shape::HighShelf, EQ_HIGH_HZ, self.high_db, 0.7);
        unused.enabled = false;
        s
    }
}

/// Every effect knob; part of the patch.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FxPatch {
    /// The equaliser (always on; flat does nothing).
    pub eq: EqPatch,
    /// Chorus on.
    pub chorus_on: bool,
    /// Chorus knobs.
    pub chorus: ChorusSettings,
    /// Echo on.
    pub delay_on: bool,
    /// Echo knobs (the echo itself is 100 % wet).
    pub delay: DelaySettings,
    /// Echo level added to the sound, 0..=1.
    pub delay_mix: f32,
    /// Reverb on.
    pub reverb_on: bool,
    /// Reverb knobs (the reverb itself is 100 % wet).
    pub reverb: ReverbSettings,
    /// Reverb level added to the sound, 0..=1.
    pub reverb_mix: f32,
}

impl Default for FxPatch {
    /// Everything off and flat.
    fn default() -> Self {
        FxPatch {
            eq: EqPatch::default(),
            chorus_on: false,
            chorus: ChorusSettings::default(),
            delay_on: false,
            delay: DelaySettings::default(),
            delay_mix: 0.3,
            reverb_on: false,
            reverb: ReverbSettings::default(),
            reverb_mix: 0.25,
        }
    }
}

impl FxPatch {
    /// The settings with every value in range (non-finite values become defaults).
    pub fn clamped(&self) -> FxPatch {
        let d = FxPatch::default();
        FxPatch {
            eq: self.eq.clamped(),
            chorus_on: self.chorus_on,
            chorus: self.chorus.clamped(),
            delay_on: self.delay_on,
            delay: self.delay.clamped(),
            delay_mix: fix(self.delay_mix, d.delay_mix, 0.0, 1.0),
            reverb_on: self.reverb_on,
            reverb: self.reverb.clamped(),
            reverb_mix: fix(self.reverb_mix, d.reverb_mix, 0.0, 1.0),
        }
    }
}

/// A level that glides to its target, and how long the effect behind it still rings.
struct Level {
    now: f32,
    target: f32,
    /// Largest change per sample.
    step: f32,
    /// Samples the effect still has to run after the level reached 0.
    ringing: usize,
}

impl Level {
    fn new(sample_rate: f32) -> Level {
        Level {
            now: 0.0,
            target: 0.0,
            step: 1.0 / (FADE_S * sample_rate),
            ringing: 0,
        }
    }

    /// Levels at the start and the end of a chunk of `n` samples.
    fn advance(&mut self, n: usize) -> (f32, f32) {
        let from = self.now;
        let max = self.step * n as f32;
        self.now += (self.target - self.now).clamp(-max, max);
        (from, self.now)
    }

    /// Whether the effect has to run for the next `n` samples (`tail`: how long it rings
    /// after its input stops). `false` once it is off and silent.
    fn active(&mut self, n: usize, tail: usize) -> bool {
        if self.now > 0.0 || self.target > 0.0 {
            self.ringing = tail;
            true
        } else if self.ringing > 0 {
            self.ringing = self.ringing.saturating_sub(n);
            true
        } else {
            false
        }
    }
}

/// Copies `x` scaled by a gain gliding from `from` to `to`.
fn scaled(x: &[f32], out: &mut [f32], (from, to): (f32, f32)) {
    let n = x.len() as f32;
    for (k, (y, v)) in out.iter_mut().zip(x).enumerate() {
        *y = v * (from + (to - from) * (k + 1) as f32 / n);
    }
}

/// The effects of one synth (audio-thread side).
pub struct Effects {
    sample_rate: f32,
    patch: FxPatch,
    eq: Eq,
    chorus: StereoChorus,
    chorus_mix: Level,
    delay: Delay,
    delay_send: Level,
    /// The echo line may hold sound.
    delay_dirty: bool,
    reverb: Reverb,
    reverb_send: Level,
    limiter: Limiter,
    /// Lowest limiter gain since the last [`Effects::take_reduction`].
    reduction: f32,
}

impl Effects {
    /// Effects with `patch` (allocates: build them outside the audio thread).
    pub fn new(sample_rate: u32, patch: &FxPatch) -> Effects {
        let sr = sample_rate.max(1) as f32;
        let mut limiter = Limiter::new(sample_rate);
        limiter.set_ceiling_db(CEILING_DB);
        let mut fx = Effects {
            sample_rate: sr,
            patch: FxPatch::default(),
            eq: Eq::new(sample_rate),
            chorus: StereoChorus::new(sample_rate),
            chorus_mix: Level::new(sr),
            delay: Delay::new(sample_rate),
            delay_send: Level::new(sr),
            delay_dirty: false,
            reverb: Reverb::new(sample_rate, &patch.reverb),
            reverb_send: Level::new(sr),
            limiter,
            reduction: 1.0,
        };
        fx.set(patch);
        fx
    }

    /// Current settings (clamped).
    pub fn patch(&self) -> FxPatch {
        self.patch
    }

    /// Applies new settings, except the reverb's own knobs (they come with a new unit:
    /// [`Effects::swap_reverb`]). Real-time safe.
    pub fn set(&mut self, patch: &FxPatch) {
        let p = patch.clamped();
        self.eq.set(&p.eq.settings());
        self.chorus.set(&ChorusSettings {
            mix: 1.0,
            ..p.chorus
        });
        self.chorus_mix.target = if p.chorus_on { p.chorus.mix } else { 0.0 };
        self.delay.set(&p.delay);
        self.delay_send.target = if p.delay_on { p.delay_mix } else { 0.0 };
        self.reverb_send.target = if p.reverb_on { p.reverb_mix } else { 0.0 };
        self.patch = p;
    }

    /// Makes `unit` the reverb; returns a unit to drop outside the audio thread, if any.
    pub fn swap_reverb(&mut self, unit: Box<ReverbUnit>) -> Option<Box<ReverbUnit>> {
        self.reverb.swap(unit)
    }

    /// A reverb unit that finished fading out, to drop outside the audio thread.
    pub fn finished_reverb(&mut self) -> Option<Box<ReverbUnit>> {
        self.reverb.finished()
    }

    /// Settings of the reverb unit in use.
    pub fn reverb_settings(&self) -> ReverbSettings {
        self.reverb.settings()
    }

    /// The lowest limiter gain since the last call (1 = it did nothing).
    pub fn take_reduction(&mut self) -> f32 {
        std::mem::replace(&mut self.reduction, 1.0)
    }

    /// Samples the echo rings after its input stops (to about −80 dB).
    fn delay_tail(&self) -> usize {
        let d = self.patch.delay;
        let repeats = if d.feedback > 0.01 {
            (-4.0 / d.feedback.log10()).min(60.0)
        } else {
            1.0
        };
        (d.time_ms / 1000.0 * (repeats + 1.0) * self.sample_rate) as usize
    }

    /// Samples the reverb rings after its input stops.
    fn reverb_tail(&self) -> usize {
        ((self.reverb.settings().time_s * 1.5 + 0.5) * self.sample_rate) as usize
    }

    /// Takes the mono synth in `l` and puts the stereo result in `l` and `r` (the shorter
    /// length is used). Real-time safe.
    pub fn process(&mut self, l: &mut [f32], r: &mut [f32]) {
        let n = l.len().min(r.len());
        let (l, r) = (&mut l[..n], &mut r[..n]);
        self.eq.process(l);
        r.copy_from_slice(l);
        let (delay_tail, reverb_tail) = (self.delay_tail(), self.reverb_tail());
        for (l, r) in l.chunks_mut(CHUNK).zip(r.chunks_mut(CHUNK)) {
            let len = l.len();
            if self.chorus_mix.active(len, 0) {
                let (from, to) = self.chorus_mix.advance(len);
                if from == 0.0 {
                    // Coming back from off: no stale sound in the line.
                    self.chorus.reset();
                }
                let (dl, dr) = (l.to_owned_array(), r.to_owned_array());
                self.chorus.process(l, r);
                // Crossfade dry to chorused by the gliding mix.
                let s = (from, to);
                mix_into(l, &dl[..len], s);
                mix_into(r, &dr[..len], s);
            }
            let mut wl = [0.0f32; CHUNK];
            let mut wr = [0.0f32; CHUNK];
            let (wl, wr) = (&mut wl[..len], &mut wr[..len]);
            if self.delay_send.active(len, delay_tail) {
                let gains = self.delay_send.advance(len);
                scaled(l, wl, gains);
                scaled(r, wr, gains);
                self.delay.process(wl, wr);
                add(l, wl);
                add(r, wr);
                self.delay_dirty = true;
            } else if self.delay_dirty {
                // Off and rung out: clear the leftovers, so turning it on starts clean.
                self.delay.reset();
                self.delay_dirty = false;
            }
            if self.reverb_send.active(len, reverb_tail) {
                let gains = self.reverb_send.advance(len);
                scaled(l, wl, gains);
                scaled(r, wr, gains);
                self.reverb.process(wl, wr);
                add(l, wl);
                add(r, wr);
            }
        }
        for x in l.iter_mut().chain(r.iter_mut()) {
            if !x.is_finite() {
                *x = 0.0;
            }
        }
        self.limiter.process(l, r);
        self.reduction = self.reduction.min(self.limiter.gain());
    }
}

/// `y` = `dry` crossfaded to `y` by a mix gliding over the chunk.
fn mix_into(y: &mut [f32], dry: &[f32], (from, to): (f32, f32)) {
    let n = y.len() as f32;
    for (k, (y, d)) in y.iter_mut().zip(dry).enumerate() {
        let m = from + (to - from) * (k + 1) as f32 / n;
        *y = d + (*y - d) * m;
    }
}

fn add(y: &mut [f32], x: &[f32]) {
    for (y, x) in y.iter_mut().zip(x) {
        *y += x;
    }
}

/// A chunk copied to a stack array (no allocation).
trait ToArray {
    fn to_owned_array(&self) -> [f32; CHUNK];
}

impl ToArray for [f32] {
    fn to_owned_array(&self) -> [f32; CHUNK] {
        let mut a = [0.0; CHUNK];
        let n = self.len().min(CHUNK);
        a[..n].copy_from_slice(&self[..n]);
        a
    }
}
