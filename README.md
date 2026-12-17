# kcompanion

**English** | [Polski](README.pl.md)

A polyphonic analogue-style synthesizer played from a MIDI keyboard; a
[recorder](https://github.com/sybir6502/recorder) node (like acompanion and gcompanion).
Linux, JACK (PipeWire).

The app's interface is in Polish; labels below are given in Polish with an English
translation.

## Voice

- 3 oscillators (sine, triangle, saw, square with PWM), tuning: octave, semitones, cents;
  hard sync of VCO2 to VCO1, FM of VCO1 by VCO3.
- Sub-oscillator (1 or 2 octaves down), white or pink noise.
- Mixer, filter: 24/12 dB/oct ladder or SVF (LP/BP/HP/notch); cutoff from the envelope,
  keyboard tracking, LFO and velocity.
- Amplifier with its own ADSR envelope, velocity sensitivity.
- LFO (7 shapes, delayed onset): vibrato, PWM, filter; vibrato also from the modulation
  wheel. Pitch bend, portamento, sustain, analogue pitch drift.

## Effects

After the voices: a three-band equalizer (bass, mid with selectable frequency, treble),
stereo chorus (turns mono into a wide sound), echo (with ping-pong) and reverb, and on the
output a limiter that keeps peaks below −1 dBFS. The effects are part of the preset;
switching them on and off doesn't click, and echo and reverb ring out after being switched
off. The "Limiter" light in the status bar shows how much the limiter is turning the sound
down.

Play modes: poly (up to 16 voices, adjustable), mono (last key pressed, legato) and unison
(up to 8 detuned voices on one key).

## Window and presets

All the patch knobs, status (number of voices, peak level, MIDI light), the "Cisza"
(Silence) button and an on-screen keyboard: with the mouse (lower on the key = louder) or
with the computer keys A W S E D F T G Y H U J K, octave: Z / X.

Factory presets: Init, Brass, Strings, Bass, Sync lead, Pluck, PWM pad, Unison lead, Wind.
Your own are saved as JSON in `~/.config/kcompanion/presets/`. The last state (patch and
preset name) is in `~/.config/kcompanion/config.json`; it is saved 2 s after a change and
when the window is closed.

## MIDI learn and tempo

Right-click on a slider → "Ucz MIDI" (Learn MIDI), then turn a knob on the keyboard: from
then on that controller (CC) moves the slider across its whole range, and the number is
shown next to the slider's name, e.g. "Odcięcie · CC74" (Cutoff · CC74). One knob controls
one slider. Esc or "Anuluj" (Cancel) stops learning; "Zapomnij CC…" (Forget CC…) in the same
menu removes the assignment. Assignments belong to the keyboard, not to the preset: they are
in `config.json`.

The LFO can follow the tempo: the "Synchro" (Sync) field (from 4 bars to 1/32, with triplets
and dotted 1/8) instead of a rate in Hz. The tempo is in the network bar, next to the
transport light. After joining a recorder, the session tempo set by the engineer applies
("Tempo sesji", Session tempo). Without a recorder: when the keyboard or another program
sends MIDI clock, the tempo follows it ("Zegar MIDI", MIDI clock), and after half a second
of silence it returns to the one set in the window. Each voice's LFO restarts with every
note, so the tempo sets its speed, not its position in the bar.

## Network node

Like gcompanion: kcompanion finds recorders on the local network by itself (the bar at the
top of the window, the "Dołącz" (Join) button), sends them its sound (stereo, to two console
tracks) and receives the mix for monitoring. The "Miks" (Mix) and "Ja" (Me) sliders set the
headphone volume of the mix and of your own synthesizer. The transport light shows the
recorder's state (stop, playing, RECORDING) with a clock. The node name (defaults to the
computer's name), the last session and the volumes are saved in `config.json`; after a
restart kcompanion rejoins the same session by itself.

Status: stage 10h - session tempo from the recorder. Next: trials on real hardware.

## Running

```bash
sudo apt install libjack-jackd2-dev pipewire-jack
```

The recorder repository must sit next to this one (`../recorder`), because the `dsp` and
`netaudio` libraries come from there:

```bash
git clone https://github.com/sybir6502/recorder ../recorder
```

```bash
./install.sh
```

The script builds the app and adds it to the applications menu (with an icon). Without
installing:

```bash
cargo run --release
```

The app connects by itself to all hardware MIDI inputs and to the first two audio outputs.
`cargo run --release -- --headless` plays without a window and without networking (Enter
quits), `--no-connect` leaves the JACK ports unconnected.
