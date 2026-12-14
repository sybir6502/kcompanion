//! kcompanion: JACK client with a MIDI input and a stereo output.

use std::io::BufRead;

use anyhow::Context;
use kcompanion::{Synth, midi};

struct Notifications;

impl jack::NotificationHandler for Notifications {}

fn main() -> anyhow::Result<()> {
    let (client, _) = jack::Client::new("kcompanion", jack::ClientOptions::NO_START_SERVER)
        .context("cannot connect to JACK (is PipeWire with pipewire-jack running?)")?;
    let sample_rate = client.sample_rate();
    let midi_in = client.register_port("midi_in", jack::MidiIn::default())?;
    let mut out_l = client.register_port("out_l", jack::AudioOut::default())?;
    let mut out_r = client.register_port("out_r", jack::AudioOut::default())?;
    let midi_name = midi_in.name()?;
    let out_names = [out_l.name()?, out_r.name()?];

    let mut synth = Synth::new(sample_rate);
    let process = jack::contrib::ClosureProcessHandler::new(
        move |_: &jack::Client, ps: &jack::ProcessScope| {
            let left = out_l.as_mut_slice(ps);
            left.fill(0.0);
            // Render up to each event, so notes start on their own sample.
            let mut pos = 0;
            for event in midi_in.iter(ps) {
                let at = (event.time as usize).clamp(pos, left.len());
                synth.render(&mut left[pos..at]);
                pos = at;
                if let Some(msg) = midi::parse(event.bytes) {
                    synth.handle(msg);
                }
            }
            synth.render(&mut left[pos..]);
            out_r.as_mut_slice(ps).copy_from_slice(left);
            jack::Control::Continue
        },
    );
    let active = client.activate_async(Notifications, process)?;
    connect(active.as_client(), &midi_name, &out_names);

    println!("kcompanion: {sample_rate} Hz. Enter quits.");
    let mut line = String::new();
    if std::io::stdin().lock().read_line(&mut line)? == 0 {
        // No terminal (started from a desktop file): run until killed.
        loop {
            std::thread::park();
        }
    }
    active.deactivate()?;
    Ok(())
}

/// Connects every hardware MIDI source to the input and the outputs to the first two
/// playback channels.
fn connect(client: &jack::Client, midi_in: &str, outs: &[String; 2]) {
    let physical = |kind, flag| client.ports(None, Some(kind), flag | jack::PortFlags::IS_PHYSICAL);
    for src in physical("midi", jack::PortFlags::IS_OUTPUT) {
        report(client.connect_ports_by_name(&src, midi_in), &src, midi_in);
    }
    let playback = physical("audio", jack::PortFlags::IS_INPUT);
    for (src, dst) in outs.iter().zip(&playback) {
        report(client.connect_ports_by_name(src, dst), src, dst);
    }
}

fn report(r: Result<(), jack::Error>, src: &str, dst: &str) {
    match r {
        Ok(()) | Err(jack::Error::PortAlreadyConnected(..)) => println!("  {src} → {dst}"),
        Err(e) => eprintln!("  {src} → {dst}: {e}"),
    }
}
