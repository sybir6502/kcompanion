//! The synth driven by MIDI messages, rendered offline inside `assert_no_alloc`.

use assert_no_alloc::assert_no_alloc;
use dsp::synth::Wave;

use crate::midi::{MidiMessage, cc};
use crate::patch::{FilterKind, MAX_VOICES, OscPatch, Patch, PlayMode};
use crate::synth::{NoteStack, Synth};

#[global_allocator]
static ALLOC: assert_no_alloc::AllocDisabler = assert_no_alloc::AllocDisabler;

const FS: u32 = 48_000;

/// A sine on oscillator 1 through an open filter: the output is easy to measure.
fn sine_patch() -> Patch {
    let mut p = Patch {
        osc: [
            OscPatch {
                wave: Wave::Sine,
                level: 1.0,
                ..OscPatch::default()
            },
            OscPatch::default(),
            OscPatch::default(),
        ],
        drift_cents: 0.0,
        velocity: 0.0,
        volume: 1.0,
        ..Patch::default()
    };
    p.filter.kind = FilterKind::LowPass;
    p.filter.cutoff_hz = 20_000.0;
    p.filter.env_octaves = 0.0;
    p.filter.key_track = 0.0;
    p.filter.velocity_octaves = 0.0;
    p.amp_env.sustain = 1.0;
    p
}

fn on(note: u8) -> MidiMessage {
    MidiMessage::NoteOn {
        note,
        velocity: 127,
    }
}

fn off(note: u8) -> MidiMessage {
    MidiMessage::NoteOff { note }
}

fn cc(controller: u8, value: u8) -> MidiMessage {
    MidiMessage::Control { controller, value }
}

/// `seconds` of output, in 64-sample blocks.
fn render(s: &mut Synth, seconds: f32) -> Vec<f32> {
    let mut out = vec![0.0; (seconds * FS as f32) as usize];
    assert_no_alloc(|| out.chunks_mut(64).for_each(|b| s.render(b)));
    out
}

/// Frequency from zero crossings.
fn pitch(x: &[f32]) -> f32 {
    let ups = x.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
    ups as f32 * FS as f32 / x.len() as f32
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
}

/// Amplitude of the `freq` component (correlation over whole seconds).
fn amplitude(x: &[f32], freq: f32) -> f32 {
    let (mut s, mut c) = (0.0f64, 0.0f64);
    for (i, &v) in x.iter().enumerate() {
        let ph = std::f64::consts::TAU * freq as f64 * i as f64 / FS as f64;
        s += v as f64 * ph.sin();
        c += v as f64 * ph.cos();
    }
    (2.0 * (s * s + c * c).sqrt() / x.len() as f64) as f32
}

fn near(a: f32, b: f32, tol: f32) -> bool {
    (a - b).abs() <= tol
}

#[test]
fn a_key_plays_its_pitch_and_stops_after_release() {
    let mut s = Synth::new(FS);
    s.set_patch(&sine_patch());
    assert_no_alloc(|| s.handle(on(69)));
    let y = render(&mut s, 1.0);
    assert!(near(pitch(&y[4800..]), 440.0, 3.0), "{}", pitch(&y[4800..]));
    assert!(near(rms(&y[4800..]), 0.707, 0.02), "{}", rms(&y[4800..]));
    s.handle(off(69));
    let tail = render(&mut s, 1.0);
    assert!(!s.is_active());
    assert!(rms(&tail[FS as usize / 2..]) == 0.0);
}

#[test]
fn oscillator_tuning_and_bend() {
    let mut p = sine_patch();
    p.osc[0].octave = -1;
    p.osc[0].semitones = 7;
    let mut s = Synth::new(FS);
    s.set_patch(&p);
    s.handle(on(69));
    // An octave down and a fifth up: 440 · 2^(−5/12) ≈ 329.6 Hz.
    let y = render(&mut s, 1.0);
    assert!(near(pitch(&y[4800..]), 329.6, 3.0), "{}", pitch(&y[4800..]));
    s.handle(MidiMessage::PitchBend(8191));
    let y = render(&mut s, 1.0);
    // Two semitones up.
    assert!(near(pitch(&y[4800..]), 370.0, 3.0), "{}", pitch(&y[4800..]));
}

#[test]
fn mono_legato_returns_to_the_held_key() {
    let mut s = Synth::new(FS);
    s.set_patch(&Patch {
        mode: PlayMode::Mono,
        ..sine_patch()
    });
    s.handle(on(57));
    render(&mut s, 0.5);
    s.handle(on(69));
    let y = render(&mut s, 0.5);
    assert!(near(pitch(&y[4800..]), 440.0, 3.0));
    // No new attack: the level stays up across the change.
    assert!(y[..480].iter().map(|v| v.abs()).fold(0.0, f32::max) > 0.9);
    s.handle(off(69));
    let y = render(&mut s, 0.5);
    assert!(near(pitch(&y[4800..]), 220.0, 3.0), "{}", pitch(&y[4800..]));
    // Releasing a key that is not sounding changes nothing.
    s.handle(on(60));
    s.handle(off(57));
    let y = render(&mut s, 0.5);
    assert!(near(pitch(&y[4800..]), 261.6, 3.0));
    s.handle(off(60));
    render(&mut s, 1.0);
    assert!(!s.is_active());
}

#[test]
fn sustain_pedal_holds_until_lifted() {
    let mut s = Synth::new(FS);
    s.set_patch(&sine_patch());
    s.handle(cc(cc::SUSTAIN, 127));
    s.handle(on(60));
    s.handle(off(60));
    let y = render(&mut s, 1.0);
    assert!(s.is_active() && rms(&y[FS as usize / 2..]) > 0.5);
    s.handle(cc(cc::SUSTAIN, 0));
    render(&mut s, 1.0);
    assert!(!s.is_active());
    // All sound off silences at once, even with the key held.
    s.handle(on(60));
    render(&mut s, 0.1);
    s.handle(cc(cc::ALL_SOUND_OFF, 0));
    render(&mut s, 0.01);
    assert!(!s.is_active());
}

#[test]
fn soft_keys_are_quieter_and_darker() {
    let level = |velocity: u8, sensitivity: f32| {
        let mut p = sine_patch();
        p.velocity = sensitivity;
        let mut s = Synth::new(FS);
        s.set_patch(&p);
        s.handle(MidiMessage::NoteOn { note: 69, velocity });
        rms(&render(&mut s, 0.5)[4800..])
    };
    assert!(near(level(127, 1.0), level(127, 0.0), 0.01));
    assert!(near(level(64, 1.0) / level(127, 1.0), 64.0 / 127.0, 0.02));
    assert!(near(level(1, 0.0), level(127, 0.0), 0.01));
}

#[test]
fn the_default_patch_sounds_and_stays_in_range() {
    // Every feature at once, with extreme knobs: must stay finite and bounded.
    let mut p = Patch::default();
    p.osc[2] = OscPatch {
        wave: Wave::Pulse,
        level: 1.0,
        octave: 3,
        ..OscPatch::default()
    };
    p.sync = true;
    p.fm = 1.0;
    p.sub_level = 1.0;
    p.noise_level = 1.0;
    p.filter.resonance = 1.0;
    p.filter.lfo_octaves = 4.0;
    p.lfo_pitch_cents = 1200.0;
    p.lfo_width = 0.45;
    p.glide_s = 0.2;
    p.volume = 1.0;
    for kind in [
        FilterKind::Ladder24,
        FilterKind::Ladder12,
        FilterKind::LowPass,
        FilterKind::BandPass,
        FilterKind::HighPass,
        FilterKind::Notch,
    ] {
        p.filter.kind = kind;
        let mut s = Synth::new(FS);
        s.set_patch(&p);
        for note in [0, 36, 60, 96, 127] {
            s.handle(on(note));
            let y = render(&mut s, 0.2);
            // Five sources at full level through a Q = 20 band peak, with release tails
            // of earlier notes: loud (the output limiter comes with the effects), but
            // never beyond the linear bound or broken.
            let top = y.iter().fold(0.0f32, |a, v| a.max(v.abs()));
            assert!(
                y.iter().all(|v| v.is_finite()) && top < 200.0,
                "{kind:?} {note}: {top}"
            );
            s.handle(off(note));
        }
    }
    let mut s = Synth::new(FS);
    s.handle(on(48));
    assert!(rms(&render(&mut s, 0.5)) > 0.01);
}

#[test]
fn bad_patch_values_are_clamped() {
    let mut p = Patch::default();
    p.osc[0].level = f32::NAN;
    p.osc[1].octave = 9;
    p.filter.cutoff_hz = -5.0;
    p.glide_s = f32::INFINITY;
    p.sub_octaves = 0;
    let c = p.clamped();
    assert_eq!(c.osc[0].level, OscPatch::default().level);
    assert_eq!(c.osc[1].octave, 3);
    assert_eq!(c.filter.cutoff_hz, 20.0);
    assert_eq!(c.glide_s, Patch::default().glide_s);
    assert_eq!(c.sub_octaves, 1);
    // A patch survives a round trip through JSON (presets).
    let json = serde_json::to_string(&Patch::default()).unwrap();
    assert_eq!(
        serde_json::from_str::<Patch>(&json).unwrap(),
        Patch::default()
    );
    assert_eq!(
        serde_json::from_str::<Patch>("{}").unwrap(),
        Patch::default()
    );
}

#[test]
fn note_stack_keeps_order_and_bounds() {
    let mut n = NoteStack::default();
    assert_eq!(n.top(), None);
    n.push(60);
    n.push(64);
    n.push(60);
    assert_eq!(n.top(), Some(60));
    assert!(n.remove(60));
    assert_eq!(n.top(), Some(64));
    assert!(!n.remove(60));
    for k in 0..40 {
        n.push(k);
    }
    assert_eq!(n.top(), Some(39));
    assert!(!n.remove(64), "the oldest are forgotten");
}

/// Notes with whole-hertz pitches, so a second of output measures them exactly:
/// 69 = 440 Hz, 81 = 880 Hz, 57 = 220 Hz, 45 = 110 Hz.
const A: [u8; 4] = [45, 57, 69, 81];

fn hz(note: u8) -> f32 {
    440.0 * 2f32.powf((note as f32 - 69.0) / 12.0)
}

/// Which of the notes in [`A`] sound in a second of output.
fn sounding(s: &mut Synth) -> Vec<u8> {
    let y = render(s, 1.0);
    A.into_iter()
        .filter(|&n| amplitude(&y, hz(n)) > 0.3)
        .collect()
}

#[test]
fn poly_plays_chords() {
    let mut s = Synth::new(FS);
    s.set_patch(&sine_patch());
    for n in [45, 69, 81] {
        s.handle(on(n));
    }
    assert_eq!(s.active_voices(), 3);
    assert_eq!(sounding(&mut s), [45, 69, 81]);
    // The same key again reuses its voice.
    s.handle(on(69));
    assert_eq!(s.active_voices(), 3);
    s.handle(off(69));
    render(&mut s, 1.0);
    assert_eq!(s.active_voices(), 2);
    assert_eq!(sounding(&mut s), [45, 81]);
}

#[test]
fn poly_steals_released_voices_first_then_the_oldest() {
    let mut s = Synth::new(FS);
    let mut p = sine_patch();
    p.polyphony = 2;
    p.amp_env.release_s = 5.0;
    s.set_patch(&p);
    s.handle(on(45));
    s.handle(on(57));
    render(&mut s, 0.1);
    // 45 is released (still sounding), 57 held: 69 takes 45's voice.
    s.handle(off(45));
    render(&mut s, 0.1);
    s.handle(on(69));
    assert_eq!(s.active_voices(), 2);
    assert_eq!(sounding(&mut s), [57, 69]);
    // Both held: the oldest key (57) gives way.
    s.handle(on(81));
    assert_eq!(sounding(&mut s), [69, 81]);
    // Fewer voices allowed: the extra one fades out.
    s.set_patch(&Patch { polyphony: 1, ..p });
    render(&mut s, 0.1);
    assert_eq!(s.active_voices(), 1);
}

#[test]
fn poly_sustain_holds_released_keys_only() {
    let mut s = Synth::new(FS);
    s.set_patch(&sine_patch());
    s.handle(on(45));
    s.handle(cc(cc::SUSTAIN, 127));
    s.handle(on(69));
    s.handle(off(45));
    s.handle(off(69));
    assert_eq!(sounding(&mut s), [45, 69]);
    s.handle(on(81));
    s.handle(cc(cc::SUSTAIN, 0));
    render(&mut s, 1.0);
    // The pedal released 45 and 69; 81 is still held by its key.
    assert_eq!(sounding(&mut s), [81]);
    s.handle(cc(cc::ALL_NOTES_OFF, 0));
    render(&mut s, 1.0);
    assert!(!s.is_active());
}

#[test]
fn unison_stacks_detuned_voices_on_one_key() {
    let mut s = Synth::new(FS);
    let p = Patch {
        mode: PlayMode::Unison,
        unison_voices: 4,
        unison_detune_cents: 20.0,
        ..sine_patch()
    };
    s.set_patch(&p);
    s.handle(on(69));
    assert_eq!(s.active_voices(), 4);
    let y = render(&mut s, 2.0);
    // Detuned copies beat: the level swings, unlike a single voice.
    let blocks: Vec<f32> = y[FS as usize / 2..].chunks(480).map(rms).collect();
    let (lo, hi) = blocks
        .iter()
        .fold((f32::MAX, 0.0f32), |(lo, hi), &v| (lo.min(v), hi.max(v)));
    assert!(hi > 2.0 * lo, "{lo} {hi}");
    assert!(near(pitch(&y[4800..]), 440.0, 3.0));
    // Legato like mono, then silence.
    s.handle(on(81));
    assert_eq!(s.active_voices(), 4);
    s.handle(off(81));
    s.handle(off(69));
    render(&mut s, 1.0);
    assert!(!s.is_active());
    // Changing the mode silences everything.
    s.handle(on(69));
    s.set_patch(&sine_patch());
    render(&mut s, 0.05);
    assert!(!s.is_active());
}

#[test]
fn all_voices_at_once_stay_bounded() {
    let mut s = Synth::new(FS);
    s.set_patch(&Patch {
        polyphony: MAX_VOICES as u8,
        ..Patch::default()
    });
    for n in 40..40 + MAX_VOICES as u8 + 4 {
        s.handle(on(n));
    }
    assert_eq!(s.active_voices(), MAX_VOICES);
    let y = render(&mut s, 0.5);
    assert!(y.iter().all(|v| v.is_finite() && v.abs() < 20.0));
}

#[test]
fn engine_applies_commands_and_events_on_their_sample() {
    use crate::engine::{Command, engine};
    let (mut e, mut remote) = engine(FS, &sine_patch());
    let mut out = vec![1.0; 256];
    let mut right = vec![1.0; 256];
    // A note from the window, then one from the hardware at sample 100.
    assert!(remote.send(Command::Midi(on(45))));
    let note_on = [0x90u8, 69, 127];
    assert_no_alloc(|| e.process([(100, &note_on[..])], &mut out, &mut right));
    assert_eq!(e.synth().active_voices(), 2);
    let status = remote.poll().unwrap();
    assert_eq!((status.voices, status.midi), (2, 1));
    assert!(status.peak > 0.0);
    // Junk and out-of-order times are tolerated.
    let junk = [0xF8u8];
    assert_no_alloc(|| e.process([(9999, &junk[..]), (3, &note_on[..])], &mut out, &mut right));
    assert!(out.iter().all(|v| v.is_finite()));
    // A new patch arrives at the next block.
    let quiet = Patch {
        volume: 0.0,
        ..sine_patch()
    };
    assert!(remote.send(Command::Patch(quiet)));
    assert_no_alloc(|| e.process([], &mut out, &mut right));
    assert_eq!(e.synth().patch().volume, 0.0);
    // The limiter delays the sound a little: the next block is silent.
    assert_no_alloc(|| e.process([], &mut out, &mut right));
    assert!(out.iter().chain(&right).all(|&v| v == 0.0));
    assert!(remote.poll().is_some() && remote.poll().is_none());
}

#[test]
fn factory_presets_sound() {
    for preset in crate::presets::factory() {
        let mut s = Synth::new(FS);
        s.set_patch(&preset.patch);
        s.handle(on(60));
        s.handle(on(64));
        let y = render(&mut s, 1.5);
        let level = rms(&y);
        let top = y.iter().fold(0.0f32, |a, v| a.max(v.abs()));
        assert!(
            level > 0.02 && top < 2.0,
            "{}: rms {level}, peak {top}",
            preset.name
        );
    }
}

/// `seconds` of the whole engine (synth and effects), left and right, in 128-sample
/// blocks; `script` may play notes or send commands before each block.
fn run_engine(
    e: &mut crate::engine::Engine,
    seconds: f32,
    mut script: impl FnMut(usize, &mut crate::engine::Engine),
) -> (Vec<f32>, Vec<f32>) {
    let n = (seconds * FS as f32) as usize;
    let (mut l, mut r) = (vec![0.0; n], vec![0.0; n]);
    for (k, (bl, br)) in l.chunks_mut(128).zip(r.chunks_mut(128)).enumerate() {
        script(k * 128, e);
        assert_no_alloc(|| e.process([], bl, br));
    }
    (l, r)
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0f32, |a, v| a.max(v.abs()))
}

#[test]
fn effects_off_give_the_dry_synth_on_both_sides() {
    use crate::engine::{Command, engine};
    // Quiet enough for the limiter to stay out of the way.
    let p = Patch {
        volume: 0.5,
        ..sine_patch()
    };
    let (mut e, mut remote) = engine(FS, &p);
    remote.send(Command::Midi(on(69)));
    let (l, r) = run_engine(&mut e, 0.5, |_, _| ());
    assert_eq!(l, r);
    let mut s = Synth::new(FS);
    s.set_patch(&p);
    s.handle(on(69));
    let dry = render(&mut s, 0.5);
    // Only the limiter's look-ahead delay in between.
    let lag = (dsp::limiter::LOOKAHEAD_S * FS as f32) as usize - 1;
    let worst = (0..dry.len() - lag)
        .map(|k| (l[k + lag] - dry[k]).abs())
        .fold(0.0, f32::max);
    assert!(worst < 1e-4, "{worst}");
}

#[test]
fn limiter_keeps_the_output_below_the_ceiling() {
    use crate::engine::{Command, engine};
    // A loud chord, with the bass boosted: about 4 times too loud.
    let mut p = sine_patch();
    p.fx.eq.low_db = 15.0;
    let (mut e, mut remote) = engine(FS, &p);
    for n in [40, 52, 64] {
        remote.send(Command::Midi(on(n)));
    }
    let mut limiter = 1.0f32;
    let (l, r) = run_engine(&mut e, 0.5, |_, _| {
        if let Some(s) = remote.poll() {
            limiter = limiter.min(s.limiter);
        }
    });
    let ceiling = dsp::db_to_gain(crate::fx::CEILING_DB);
    assert!(peak(&l).max(peak(&r)) <= ceiling + 1e-4);
    assert!(limiter < 0.5, "{limiter}");
}

#[test]
fn chorus_widens_and_fades_out_when_switched_off() {
    use crate::engine::{Command, engine};
    let mut p = sine_patch();
    p.fx.chorus_on = true;
    p.fx.chorus.mix = 0.5;
    let (mut e, mut remote) = engine(FS, &p);
    remote.send(Command::Midi(on(69)));
    let (l, r) = run_engine(&mut e, 0.5, |_, _| ());
    let diff = l
        .iter()
        .zip(&r)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f32::max);
    assert!(diff > 0.05, "{diff}");
    p.fx.chorus_on = false;
    remote.send(Command::Patch(p));
    let (l, r) = run_engine(&mut e, 0.2, |_, _| ());
    // No click while fading, then mono again.
    let jump = l
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0, f32::max);
    assert!(jump < 0.2, "{jump}");
    let tail = (0.1 * FS as f32) as usize;
    assert_eq!(l[tail..], r[tail..]);
}

#[test]
fn echo_repeats_the_note_and_rings_out_after_switching_off() {
    use crate::engine::{Command, engine};
    let mut p = sine_patch();
    p.amp_env.release_s = 0.01;
    p.fx.delay_on = true;
    p.fx.delay_mix = 1.0;
    p.fx.delay.time_ms = 200.0;
    p.fx.delay.feedback = 0.5;
    let (mut e, mut remote) = engine(FS, &p);
    let mut off_p = p;
    off_p.fx.delay_on = false;
    let (l, _) = run_engine(&mut e, 1.0, |t, _| {
        if t == 0 {
            remote.send(Command::Midi(on(69)));
        }
        if t == 2432 {
            // 50 ms note, then the echo is switched off: what is in it still rings.
            remote.send(Command::Midi(off(69)));
            remote.send(Command::Patch(off_p));
        }
    });
    let at = |ms: f32| {
        let k = (ms / 1000.0 * FS as f32) as usize;
        peak(&l[k..k + 960])
    };
    assert!(at(30.0) > 0.5);
    assert!(at(120.0) < 0.01, "{}", at(120.0));
    assert!(at(230.0) > 0.3, "{}", at(230.0));
    assert!(at(430.0) > 0.15, "{}", at(430.0));
}

#[test]
fn reverb_changes_travel_through_the_queues() {
    use crate::engine::{Command, engine};
    let mut p = sine_patch();
    p.fx.reverb_on = true;
    let (mut e, mut remote) = engine(FS, &p);
    remote.send(Command::Midi(on(69)));
    let (l, _) = run_engine(&mut e, 0.3, |_, _| ());
    assert!(peak(&l) > 0.5);
    for time_s in [3.0, 4.0] {
        p.fx.reverb.time_s = time_s;
        remote.send(Command::Patch(p));
        run_engine(&mut e, 0.5, |_, _| ());
        remote.poll();
        std::thread::sleep(std::time::Duration::from_millis(110));
        remote.poll();
    }
    run_engine(&mut e, 0.5, |_, _| ());
    remote.poll();
    assert_eq!(e.effects().reverb_settings().time_s, 4.0);
    // Off: the tail rings out, then the reverb stops.
    p.fx.reverb_on = false;
    remote.send(Command::Midi(off(69)));
    remote.send(Command::Patch(p));
    let (l, _) = run_engine(&mut e, 8.0, |_, _| ());
    let k = (0.2 * FS as f32) as usize;
    assert!(peak(&l[k..2 * k]) > 1e-3);
    assert!(peak(&l[l.len() - k..]) < 1e-4);
}

#[test]
fn factory_presets_with_effects_stay_below_the_ceiling() {
    use crate::engine::{Command, engine};
    let ceiling = dsp::db_to_gain(crate::fx::CEILING_DB);
    for preset in crate::presets::factory() {
        let (mut e, mut remote) = engine(FS, &preset.patch);
        let (l, r) = run_engine(&mut e, 1.0, |t, _| {
            if t == 0 {
                for n in [48, 55, 60, 64] {
                    remote.send(Command::Midi(on(n)));
                }
            }
        });
        let top = peak(&l).max(peak(&r));
        assert!(
            top <= ceiling + 1e-4 && rms(&l) > 0.02,
            "{}: peak {top}",
            preset.name
        );
    }
}

#[test]
fn presets_from_before_the_effects_load_with_effects_off() {
    let p: Patch = serde_json::from_str(r#"{"volume": 0.3}"#).unwrap();
    assert_eq!(p.fx, crate::fx::FxPatch::default());
    let mut odd = Patch::default();
    odd.fx.delay_mix = f32::NAN;
    odd.fx.eq.mid_hz = 1e9;
    let c = odd.clamped();
    assert_eq!(c.fx.delay_mix, crate::fx::FxPatch::default().delay_mix);
    assert_eq!(c.fx.eq.mid_hz, crate::fx::EQ_MID_HZ.1);
}

/// Real-time share of a full load: 16 voices, every effect on (`cargo test -- --ignored
/// engine_cost --nocapture`; the dev profile, so a pessimistic figure).
#[test]
#[ignore]
fn engine_cost() {
    use crate::engine::{Command, engine};
    let mut p = crate::presets::factory()
        .into_iter()
        .find(|p| p.name == "Strings")
        .unwrap()
        .patch;
    p.polyphony = MAX_VOICES as u8;
    p.fx.delay_on = true;
    p.fx.eq.mid_db = 3.0;
    let (mut e, mut remote) = engine(FS, &p);
    for n in 40..40 + MAX_VOICES as u8 {
        remote.send(Command::Midi(on(n)));
    }
    let seconds = 5.0;
    let start = std::time::Instant::now();
    run_engine(&mut e, seconds, |_, _| ());
    let share = start.elapsed().as_secs_f32() / seconds;
    println!("16 voices + effects: {:.1} % of one core", share * 100.0);
}

#[test]
fn locked_lfo_follows_the_tempo() {
    use crate::patch::LfoSync;
    let mut s = Synth::new(FS);
    let mut p = sine_patch();
    p.lfo.rate_hz = 5.0;
    p.lfo_sync = LfoSync::Eighth;
    s.set_patch(&p);
    assert!((s.lfo_rate_hz() - 4.0).abs() < 1e-4);
    s.set_tempo(90.0);
    assert!((s.lfo_rate_hz() - 3.0).abs() < 1e-4);
    s.handle(on(60));
    let _ = render(&mut s, 0.1);
    // Tempo changes reach sounding voices without allocating.
    assert_no_alloc(|| s.set_tempo(150.0));
    assert!((s.lfo_rate_hz() - 5.0).abs() < 1e-4);
    // Nonsense tempos are ignored or clamped.
    s.set_tempo(f32::NAN);
    s.set_tempo(1e6);
    assert_eq!(s.tempo(), crate::patch::TEMPO_RANGE.1);
    p.lfo_sync = LfoSync::Off;
    s.set_patch(&p);
    assert_eq!(s.lfo_rate_hz(), 5.0);
    for sync in LfoSync::ALL {
        let rate = sync.rate_hz(120.0).unwrap_or(1.0);
        assert!(rate > 0.0 && rate <= 16.0, "{sync:?}");
    }
}

#[test]
fn engine_follows_midi_clock_and_falls_back_to_the_set_tempo() {
    use crate::engine::{Command, TempoSource, engine};
    let (mut e, mut remote) = engine(FS, &sine_patch());
    remote.send(Command::Tempo(100.0));
    let (mut l, mut r) = (vec![0.0; 128], vec![0.0; 128]);
    e.process([], &mut l, &mut r);
    let s = remote.poll().unwrap();
    assert_eq!((s.tempo, s.source), (100.0, TempoSource::Window));
    // Clock at 140 BPM (with a jittery tick every now and then) for 2 s.
    let period = FS as f64 * 60.0 / (140.0 * 24.0);
    let mut next = 0.0f64;
    let mut sample = 128u64;
    let tick = [crate::midi::CLOCK];
    let mut last = crate::engine::Status::default();
    let cc = [0xB0u8, 74, 10];
    for block in 0..(2 * FS as u64 / 128) {
        let mut events: Vec<(usize, &[u8])> = Vec::new();
        while next < (sample + 128) as f64 {
            let jitter = if block % 7 == 0 { 40.0 } else { 0.0 };
            let at = ((next + jitter) as u64).clamp(sample, sample + 127);
            events.push(((at - sample) as usize, &tick[..]));
            next += period;
        }
        if block == 10 {
            events.push((127, &cc[..]));
        }
        assert_no_alloc(|| e.process(events.iter().copied(), &mut l, &mut r));
        sample += 128;
        last = remote.poll().unwrap_or(last);
    }
    let s = last;
    assert!(
        s.source == TempoSource::Clock && (s.tempo - 140.0).abs() < 1.0,
        "{}",
        s.tempo
    );
    assert_eq!(remote.next_control(), Some((74, 10)));
    assert_eq!(remote.next_control(), None);
    // A joined session wins over the clock, and lets go when left.
    remote.send(Command::SessionTempo(Some(96.0)));
    e.process([(0, &tick[..])], &mut l, &mut r);
    let s = remote.poll().unwrap();
    assert_eq!((s.tempo, s.source), (96.0, TempoSource::Session));
    remote.send(Command::SessionTempo(None));
    // The clock stops: back to the window's tempo.
    for _ in 0..(FS / 128) {
        e.process([], &mut l, &mut r);
        last = remote.poll().unwrap_or(last);
    }
    let s = last;
    assert_eq!((s.tempo, s.source), (100.0, TempoSource::Window));
}
