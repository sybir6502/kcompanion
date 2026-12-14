//! One voice: three oscillators, sub oscillator and noise into a mixer, a filter (VCF)
//! with its envelope, an amplifier (VCA) with its envelope, an LFO and pitch drift.
//!
//! ```text
//!  VCO3 ──FM──▶ VCO1 ──sync──▶ VCO2        LFO ─▶ pitch, pulse width, cutoff
//!  VCO1, VCO2, VCO3, sub, noise ─▶ mixer ─▶ VCF ─▶ VCA ─▶ out
//!                        filter EG ──────────┘      │
//!                        amp EG ────────────────────┘
//! ```

use dsp::synth::{
    Drift, Envelope, Ladder, LadderMode, Lfo, LfoSettings, Noise, NoiseColor, Oscillator, Stage,
    SubOscillator, Svf, SvfMode, Wave, note_to_hz,
};

use crate::patch::{FilterKind, OSCILLATORS, Patch};

/// Middle C: the cutoff knob is the cutoff for this note (key tracking pivots on it).
const KEY_TRACK_PIVOT: f32 = 60.0;

/// What the whole keyboard shares: wheels and pedals.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Controls {
    /// Pitch bend, −1..=1.
    pub bend: f32,
    /// Mod wheel, 0..=1.
    pub wheel: f32,
}

/// One voice.
pub struct Voice {
    sample_rate: f32,
    osc: [Oscillator; OSCILLATORS],
    sub: SubOscillator,
    noise: Noise,
    drift: [Drift; OSCILLATORS],
    ladder: Ladder,
    svf: Svf,
    filter_env: Envelope,
    amp_env: Envelope,
    lfo: Lfo,
    /// The note played, the note sounding (gliding to it), and the glide speed.
    note: u8,
    pitch: f32,
    glide: f32,
    velocity: f32,
    /// Oscillator 3's last output, for FM of oscillator 1.
    fm_source: f32,
    /// Starting phases of the oscillators: free-running analog oscillators are never in
    /// step, and voices started together (unison) must not be either.
    phases: [f32; OSCILLATORS],
    /// Pitch offset of this voice in a unison stack, semitones.
    detune: f32,
    /// Level of this voice in a unison stack.
    gain: f32,
}

impl Voice {
    /// A silent voice; `seed` (the voice's number) makes its noise, drift, random LFO and
    /// starting phases its own.
    pub fn new(sample_rate: u32, seed: u32) -> Voice {
        let sr = sample_rate.max(1) as f32;
        let index = (seed % 1024) as f32;
        let seed = seed.wrapping_mul(0x9E37_79B9).wrapping_add(1);
        let mut v = Voice {
            sample_rate: sr,
            osc: [Oscillator::new(Wave::Saw); OSCILLATORS],
            sub: SubOscillator::new(1),
            noise: Noise::new(NoiseColor::White, seed),
            drift: std::array::from_fn(|i| {
                Drift::new(sample_rate, seed.wrapping_add(i as u32 + 1))
            }),
            ladder: Ladder::new(sample_rate),
            svf: Svf::new(sample_rate),
            filter_env: Envelope::new(sample_rate),
            amp_env: Envelope::new(sample_rate),
            lfo: Lfo::new(sample_rate, seed.wrapping_add(17)),
            note: 60,
            pitch: 60.0,
            glide: 1.0,
            velocity: 1.0,
            fm_source: 0.0,
            // Golden-ratio steps spread any number of voices evenly over the cycle.
            phases: std::array::from_fn(|i| (index * 0.618_034 + i as f32 * 0.381_966).fract()),
            detune: 0.0,
            gain: 1.0,
        };
        v.set_patch(&Patch::default());
        v
    }

    /// Applies the parts of a (clamped) patch the voice keeps: waveforms, envelope and
    /// LFO settings, filter type. Levels and amounts are read while rendering.
    pub fn set_patch(&mut self, p: &Patch) {
        for (o, s) in self.osc.iter_mut().zip(&p.osc) {
            o.set_wave(s.wave);
        }
        self.sub.set_octaves(p.sub_octaves);
        self.noise.set_color(p.noise_color);
        self.filter_env.set(&p.filter_env);
        self.amp_env.set(&p.amp_env);
        self.lfo.set(&p.lfo);
        self.ladder.set_drive(p.filter.drive);
        match p.filter.kind {
            FilterKind::Ladder24 => self.ladder.set_mode(LadderMode::LowPass24),
            FilterKind::Ladder12 => self.ladder.set_mode(LadderMode::LowPass12),
            FilterKind::LowPass => self.svf.set_mode(SvfMode::LowPass),
            FilterKind::BandPass => self.svf.set_mode(SvfMode::BandPass),
            FilterKind::HighPass => self.svf.set_mode(SvfMode::HighPass),
            FilterKind::Notch => self.svf.set_mode(SvfMode::Notch),
        }
        // About 98 % of the way in the glide time (four time constants).
        self.glide = if p.glide_s > 0.0 {
            1.0 - (-4.0 / (p.glide_s * self.sample_rate)).exp()
        } else {
            1.0
        };
    }

    /// Replaces the LFO settings (a tempo change); the cycle goes on.
    pub fn set_lfo(&mut self, settings: &LfoSettings) {
        self.lfo.set(settings);
    }

    /// Starts `note` (velocity 0..=1). `legato`: the key is pressed while another is
    /// held in a monophonic part, so only the pitch moves (gliding if set), the
    /// envelopes go on.
    pub fn note_on(&mut self, note: u8, velocity: f32, legato: bool) {
        let starting = self.amp_env.is_idle();
        self.note = note;
        if legato && !starting {
            return;
        }
        self.velocity = velocity.clamp(0.0, 1.0);
        if starting {
            // A fresh voice: no glide from a forgotten note, oscillators in a known
            // phase relation (the drift spreads them later), filter from rest.
            self.pitch = note as f32;
            for (o, &phase) in self.osc.iter_mut().zip(&self.phases) {
                o.reset();
                o.set_phase(phase);
            }
            self.sub.reset();
            self.ladder.reset();
            self.svf.reset();
        } else if self.glide >= 1.0 {
            self.pitch = note as f32;
        }
        self.lfo.retrigger();
        self.filter_env.gate_on();
        self.amp_env.gate_on();
    }

    /// Pitch offset (semitones) and level of the voice within a unison stack; 0 and 1
    /// when it plays alone.
    pub fn set_unison(&mut self, detune: f32, gain: f32) {
        self.detune = if detune.is_finite() { detune } else { 0.0 };
        self.gain = if gain.is_finite() {
            gain.clamp(0.0, 1.0)
        } else {
            1.0
        };
    }

    /// Releases the key.
    pub fn note_off(&mut self) {
        self.filter_env.gate_off();
        self.amp_env.gate_off();
    }

    /// Fades out within a few milliseconds (to reuse the voice or on "all sound off").
    pub fn choke(&mut self) {
        self.filter_env.choke();
        self.amp_env.choke();
    }

    /// The note last started.
    pub fn note(&self) -> u8 {
        self.note
    }

    /// Whether the voice still sounds.
    pub fn is_active(&self) -> bool {
        !self.amp_env.is_idle()
    }

    /// Whether the key is still held (attack, decay or sustain).
    pub fn is_gated(&self) -> bool {
        matches!(
            self.amp_env.stage(),
            Stage::Attack | Stage::Decay | Stage::Sustain
        )
    }

    /// Current level of the amplifier envelope, 0..=1.
    pub fn level(&self) -> f32 {
        self.amp_env.level()
    }

    /// Adds the voice's next samples to `out`. `p` must be the (clamped) patch last given
    /// to [`Voice::set_patch`].
    pub fn render(&mut self, p: &Patch, ctl: &Controls, out: &mut [f32]) {
        if !self.is_active() {
            return;
        }
        let sr = self.sample_rate;
        let f = &p.filter;
        let vibrato = (p.lfo_pitch_cents + ctl.wheel * p.wheel_pitch_cents) / 100.0;
        let bend = ctl.bend * p.bend_semitones;
        let soft = 1.0 - self.velocity;
        let gain = self.gain * p.volume * (1.0 - p.velocity * soft);
        let base_octaves =
            f.key_track * (self.note as f32 - KEY_TRACK_PIVOT) / 12.0 - f.velocity_octaves * soft;
        let ladder = matches!(f.kind, FilterKind::Ladder24 | FilterKind::Ladder12);
        for o in out.iter_mut() {
            self.pitch += (self.note as f32 - self.pitch) * self.glide;
            let lfo = self.lfo.tick();
            let note = self.pitch + self.detune + bend + lfo * vibrato;
            let mut dt = [0.0; OSCILLATORS];
            for (i, dt) in dt.iter_mut().enumerate() {
                let drift = self.drift[i].tick() * p.drift_cents / 100.0;
                *dt = note_to_hz(note + p.osc[i].offset() + drift) / sr;
                self.osc[i].set_width(p.osc[i].width + lfo * p.lfo_width);
            }
            // Oscillator 3 (last sample) modulates oscillator 1, which syncs 2.
            let [o1, o2, o3] = &mut self.osc;
            let y1 = o1.tick(dt[0] * (1.0 + p.fm * 4.0 * self.fm_source));
            let wrapped = o1.wrapped();
            let y2 = o2.tick_synced(dt[1], if p.sync { wrapped } else { None });
            let y3 = o3.tick(dt[2]);
            self.fm_source = y3;
            let sub = self.sub.tick(wrapped);
            let mix = p.osc[0].level * y1
                + p.osc[1].level * y2
                + p.osc[2].level * y3
                + p.sub_level * sub
                + p.noise_level * self.noise.tick();
            let env = self.filter_env.tick();
            let octaves = base_octaves + f.env_octaves * env + f.lfo_octaves * lfo;
            let cutoff = f.cutoff_hz * octaves.exp2();
            let y = if ladder {
                self.ladder.process(mix, cutoff, f.resonance)
            } else {
                self.svf.process(mix, cutoff, f.resonance)
            };
            *o += y * self.amp_env.tick() * gain;
        }
        self.ladder.flush();
        self.svf.flush();
    }
}
