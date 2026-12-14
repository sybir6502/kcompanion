//! The JACK client: the MIDI input `midi_in` and headphone outputs `out_l` / `out_r`. It
//! lives as long as the program, so the synth plays before joining a recorder.
//!
//! The synth goes to the recorder (one or two channels) and, with the monitor mix that
//! comes back, to both ears. Joining hands the audio thread the network parts ([`Net`])
//! through a queue; parts it no longer uses come back through another queue, to be
//! dropped outside the audio thread. (The same scheme as gcompanion.)

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};

use anyhow::{Context, Result};
use kcompanion::engine::{Engine, Remote, engine};
use kcompanion::patch::Patch;
use netaudio::{AudioChunk, PlayoutHistory, Receiver, SendQueue, UNKNOWN};

/// Longest JACK block handled (longer ones are silent).
const MAX_FRAMES: usize = 8192;

/// Levels the window sets and the audio thread reads (f32 bits), and what the audio
/// thread reports (the meter is a peak since the last read).
pub struct Monitor {
    pub mix_gain: AtomicU32,
    pub self_gain: AtomicU32,
    pub mix_peak: AtomicU32,
    /// Output latency of this computer, frames (for `heard`: the synth's sound is made
    /// here, so only the way to the ears counts).
    pub latency: AtomicU64,
    pub xruns: AtomicU64,
}

impl Monitor {
    fn new() -> Monitor {
        Monitor {
            mix_gain: AtomicU32::new(1f32.to_bits()),
            self_gain: AtomicU32::new(1f32.to_bits()),
            mix_peak: AtomicU32::new(0),
            latency: AtomicU64::new(0),
            xruns: AtomicU64::new(0),
        }
    }

    pub fn set(a: &AtomicU32, v: f32) {
        a.store(v.to_bits(), Relaxed);
    }

    pub fn get(a: &AtomicU32) -> f32 {
        f32::from_bits(a.load(Relaxed))
    }

    pub fn take_peak(a: &AtomicU32) -> f32 {
        f32::from_bits(a.swap(0, Relaxed))
    }

    fn note_peak(a: &AtomicU32, v: f32) {
        a.fetch_max(v.to_bits(), Relaxed);
    }
}

/// What the audio thread needs to stream to a recorder and play its monitor mix.
pub struct Net {
    pub queue: SendQueue,
    pub incoming: rtrb::Consumer<AudioChunk>,
    pub receiver: Receiver,
    pub history: PlayoutHistory,
    /// Channels the stream carries (1 or 2).
    pub channels: usize,
}

enum ToAudio {
    Join(Box<Net>),
    Leave,
}

/// The running JACK client and the window's ends of its queues.
pub struct Audio {
    client: jack::AsyncClient<Notifications, Process>,
    pub monitor: Arc<Monitor>,
    pub sample_rate: u32,
    pub max_block: usize,
    /// Real-time priority for network threads: just below the audio thread (they feed it).
    pub net_priority: u8,
    commands: rtrb::Producer<ToAudio>,
    trash: rtrb::Consumer<Box<Net>>,
    midi_name: String,
    out_names: Vec<String>,
}

impl Audio {
    /// Starts the JACK client playing `patch`; returns it and the synth's remote control.
    pub fn start(patch: &Patch) -> Result<(Audio, Remote)> {
        let (client, _) = jack::Client::new("kcompanion", jack::ClientOptions::NO_START_SERVER)
            .context(
                "nie można połączyć się z serwerem dźwięku JACK/PipeWire \
                 (zainstaluj pipewire-jack i uruchom: pw-jack kcompanion)",
            )?;
        let sample_rate = client.sample_rate();
        let max_block = client.buffer_size() as usize;
        // SAFETY: the client pointer is valid while `client` lives.
        let audio_prio = unsafe { jack::jack_sys::jack_client_real_time_priority(client.raw()) };
        let net_priority = (audio_prio - 5).clamp(1, 99) as u8;
        let midi = client.register_port("midi_in", jack::MidiIn::default())?;
        let outs = [
            client.register_port("out_l", jack::AudioOut::default())?,
            client.register_port("out_r", jack::AudioOut::default())?,
        ];
        let midi_name = midi.name()?;
        let out_names: Vec<String> = outs.iter().filter_map(|p| p.name().ok()).collect();
        let monitor = Arc::new(Monitor::new());
        let (synth, remote) = engine(sample_rate, patch);
        let (commands, from_ui) = rtrb::RingBuffer::new(16);
        let (to_trash, trash) = rtrb::RingBuffer::new(4);
        let process = Process {
            midi,
            outs,
            monitor: monitor.clone(),
            commands: from_ui,
            trash: to_trash,
            net: None,
            synth,
            dry: [vec![0.0; MAX_FRAMES], vec![0.0; MAX_FRAMES]],
            clock: 0,
            last: None,
            gains: (1.0, 1.0),
        };
        let client = client.activate_async(
            Notifications {
                monitor: monitor.clone(),
            },
            process,
        )?;
        let audio = Audio {
            client,
            monitor,
            sample_rate,
            max_block,
            net_priority,
            commands,
            trash,
            midi_name,
            out_names,
        };
        Ok((audio, remote))
    }

    /// The sound buffer now, frames.
    pub fn buffer_size(&self) -> u32 {
        self.client.as_client().buffer_size()
    }

    /// Starts streaming with `net` (instead of what streamed before).
    pub fn join(&mut self, net: Net) {
        self.collect();
        let _ = self.commands.push(ToAudio::Join(Box::new(net)));
    }

    /// Stops streaming.
    pub fn leave(&mut self) {
        self.collect();
        let _ = self.commands.push(ToAudio::Leave);
    }

    /// Drops what the audio thread gave back; call now and then.
    pub fn collect(&mut self) {
        while self.trash.pop().is_ok() {}
    }

    /// Notes this computer's output latency (as JACK reports it for what is connected
    /// now); call about once a second.
    pub fn measure_latency(&self) {
        let client = self.client.as_client();
        let frames = self
            .out_names
            .first()
            .and_then(|n| client.port_by_name(n))
            .and_then(|p| p.get_latency_range(jack::LatencyType::Playback).ok())
            .map_or(0, |(_, max)| max);
        self.monitor.latency.store(frames as u64, Relaxed);
    }

    /// Connects the headphone outputs to the first playback ports.
    pub fn connect_headphones(&self) {
        let client = self.client.as_client();
        let flags = jack::PortFlags::IS_INPUT | jack::PortFlags::IS_PHYSICAL;
        let playback = client.ports(None, Some("audio"), flags);
        if !playback.is_empty() {
            for (src, dst) in self.out_names.iter().zip(playback.iter().cycle()) {
                let _ = client.connect_ports_by_name(src, dst);
            }
        }
    }

    /// Connects every MIDI device to the MIDI input (also ones plugged in later: call now
    /// and then).
    pub fn connect_midi(&self) {
        let client = self.client.as_client();
        let flags = jack::PortFlags::IS_OUTPUT | jack::PortFlags::IS_PHYSICAL;
        let Some(me) = client.port_by_name(&self.midi_name) else {
            return;
        };
        for src in client.ports(None, Some("midi"), flags) {
            if !me.is_connected_to(&src).unwrap_or(true) {
                let _ = client.connect_ports_by_name(&src, &self.midi_name);
            }
        }
    }
}

struct Notifications {
    monitor: Arc<Monitor>,
}

impl jack::NotificationHandler for Notifications {
    fn xrun(&mut self, _: &jack::Client) -> jack::Control {
        self.monitor.xruns.fetch_add(1, Relaxed);
        jack::Control::Continue
    }
}

struct Process {
    midi: jack::Port<jack::MidiIn>,
    outs: [jack::Port<jack::AudioOut>; 2],
    monitor: Arc<Monitor>,
    commands: rtrb::Consumer<ToAudio>,
    trash: rtrb::Producer<Box<Net>>,
    net: Option<Box<Net>>,
    synth: Engine,
    /// The synth's block (left, right).
    dry: [Vec<f32>; 2],
    /// Local frame clock: JACK's frame time extended to 64 bits. It keeps running through
    /// xruns, so lost cycles become gaps in the stream instead of shifting its clock.
    clock: u64,
    /// Frame time and length of the previous cycle.
    last: Option<(u32, u64)>,
    /// Mix and self gains at the end of the last block (they glide across a block).
    gains: (f32, f32),
}

impl jack::ProcessHandler for Process {
    fn process(&mut self, _: &jack::Client, ps: &jack::ProcessScope) -> jack::Control {
        let frames = ps.n_frames() as usize;
        let now = netaudio::net::now_ns();
        let frame_time = ps.last_frame_time();
        let mut skipped = 0;
        if let Some((prev, prev_len)) = self.last {
            let delta = frame_time.wrapping_sub(prev) as u64;
            self.clock += delta;
            skipped = delta.saturating_sub(prev_len);
        }
        self.last = Some((frame_time, frames as u64));
        assert_no_alloc::assert_no_alloc(|| self.take_commands());
        let [o1, o2] = &mut self.outs;
        let mut outs = [o1.as_mut_slice(ps), o2.as_mut_slice(ps)];
        if frames > MAX_FRAMES {
            outs.iter_mut().for_each(|o| o.fill(0.0));
            return jack::Control::Continue;
        }
        let [dl, dr] = &mut self.dry;
        let (dl, dr) = (&mut dl[..frames], &mut dr[..frames]);
        let (midi, synth) = (&self.midi, &mut self.synth);
        assert_no_alloc::assert_no_alloc(|| {
            synth.process(midi.iter(ps).map(|e| (e.time as usize, e.bytes)), dl, dr);
        });
        let dry: [&[f32]; 2] = [dl, dr];
        let (net, monitor, gains, clock) =
            (&mut self.net, &self.monitor, &mut self.gains, self.clock);
        assert_no_alloc::assert_no_alloc(|| {
            run_block(
                net,
                monitor,
                gains,
                (&dry, &mut outs),
                (clock, skipped, frames, now),
            );
        });
        jack::Control::Continue
    }
}

impl Process {
    /// Applies the window's commands. Parts replaced go to the trash; a command waits
    /// while the trash is full (dropping them here would free memory in the audio thread).
    fn take_commands(&mut self) {
        while self.commands.peek().is_ok() {
            if self.net.is_some() && self.trash.is_full() {
                return;
            }
            let Ok(cmd) = self.commands.pop() else {
                return;
            };
            let old = match cmd {
                ToAudio::Join(net) => self.net.replace(net),
                ToAudio::Leave => self.net.take(),
            };
            if let Some(old) = old {
                // Room was checked above.
                if let Err(rtrb::PushError::Full(old)) = self.trash.push(old) {
                    std::mem::forget(old);
                }
            }
        }
    }
}

/// One block: the synth (stereo) to the network and the headphones ("me" level), with
/// the monitor mix from the network ("mix" level).
fn run_block(
    net: &mut Option<Box<Net>>,
    m: &Monitor,
    gains: &mut (f32, f32),
    (dry, outs): (&[&[f32]; 2], &mut [&mut [f32]; 2]),
    (clock, skipped, frames, now): (u64, u64, usize, u64),
) {
    if dry.iter().any(|d| d.len() < frames) || outs.iter().any(|o| o.len() < frames) {
        for o in outs.iter_mut() {
            o.fill(0.0);
        }
        return;
    }
    let playout = match net.as_mut() {
        Some(n) => {
            while let Ok(chunk) = n.incoming.pop() {
                n.receiver.push(&chunk);
            }
            n.receiver.skip(skipped);
            n.receiver.process(&mut outs[..], frames, now)
        }
        None => {
            for o in outs.iter_mut() {
                o[..frames].fill(0.0);
            }
            None
        }
    };
    let (mix_to, self_to) = (Monitor::get(&m.mix_gain), Monitor::get(&m.self_gain));
    let (mix_was, self_was) = *gains;
    let step = |from: f32, to: f32, k: usize| from + (to - from) * (k + 1) as f32 / frames as f32;
    let mut mix_peak = 0.0f32;
    for (out, dry) in outs.iter_mut().zip(dry) {
        for (k, y) in out[..frames].iter_mut().enumerate() {
            let x = *y * step(mix_was, mix_to, k);
            mix_peak = mix_peak.max(x.abs());
            *y = x + dry[k] * step(self_was, self_to, k);
        }
    }
    Monitor::note_peak(&m.mix_peak, mix_peak);
    *gains = (mix_to, self_to);
    if let Some(n) = net.as_mut() {
        n.history.record(clock, playout);
        let heard = if playout.is_some() {
            n.history.heard(clock, m.latency.load(Relaxed))
        } else {
            UNKNOWN
        };
        // A recorder taking one channel gets the left side.
        let channels: [&[f32]; 2] = [&dry[0][..frames], &dry[1][..frames]];
        n.queue
            .push(clock, heard, &channels[..n.channels.clamp(1, 2)], frames);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_synth_goes_to_the_ears_at_the_self_level() {
        let m = Monitor::new();
        Monitor::set(&m.self_gain, 0.5);
        let dry: Vec<f32> = (0..64)
            .map(|k| 0.4 * (k as f32 * std::f32::consts::TAU / 64.0).sin())
            .collect();
        let (mut l, mut r) = (vec![1.0f32; 64], vec![1.0f32; 64]);
        let mut gains = (1.0, 0.5);
        let dry: [&[f32]; 2] = [&dry, &dry];
        assert_no_alloc::assert_no_alloc(|| {
            let mut outs: [&mut [f32]; 2] = [&mut l, &mut r];
            run_block(&mut None, &m, &mut gains, (&dry, &mut outs), (0, 0, 64, 0));
        });
        for (k, d) in dry[0].iter().enumerate() {
            assert!((l[k] - 0.5 * d).abs() < 1e-6 && (r[k] - 0.5 * d).abs() < 1e-6);
        }
        assert_eq!(Monitor::take_peak(&m.mix_peak), 0.0);
        // The gain glides to a new level across the block.
        Monitor::set(&m.self_gain, 1.0);
        let mut outs: [&mut [f32]; 2] = [&mut l, &mut r];
        run_block(&mut None, &m, &mut gains, (&dry, &mut outs), (64, 0, 64, 0));
        assert!((l[63] - dry[0][63]).abs() < 1e-6);
        assert!((l[16] - dry[0][16] * (0.5 + 0.5 * 17.0 / 64.0)).abs() < 1e-6);
        // A block too short for the buffers is silent, not a panic.
        let mut outs: [&mut [f32]; 2] = [&mut l, &mut r];
        run_block(&mut None, &m, &mut gains, (&dry, &mut outs), (0, 0, 128, 0));
        assert!(l.iter().all(|&v| v == 0.0));
    }
}
