//! MIDI channel messages, decoded from the raw bytes of one event (as JACK delivers
//! them: each event is one complete message, no running status). Any channel is
//! accepted (omni). Malformed or uninteresting events decode to `None`.

/// Controller numbers the synth reacts to.
pub mod cc {
    /// Modulation wheel (vibrato depth).
    pub const MOD_WHEEL: u8 = 1;
    /// Sustain (damper) pedal: held at 64 and above.
    pub const SUSTAIN: u8 = 64;
    /// Silence at once.
    pub const ALL_SOUND_OFF: u8 = 120;
    /// Reset controllers (bend, mod wheel, sustain).
    pub const RESET_CONTROLLERS: u8 = 121;
    /// Release every note.
    pub const ALL_NOTES_OFF: u8 = 123;
}

/// MIDI clock tick (a system real-time message, 24 per beat).
pub const CLOCK: u8 = 0xF8;

/// A decoded channel message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MidiMessage {
    /// Key pressed, velocity 1..=127.
    NoteOn {
        /// Note number, 60 = middle C.
        note: u8,
        /// How hard, 1..=127.
        velocity: u8,
    },
    /// Key released (also a note-on with velocity 0).
    NoteOff {
        /// Note number.
        note: u8,
    },
    /// Controller change.
    Control {
        /// Controller number, see [`cc`].
        controller: u8,
        /// 0..=127.
        value: u8,
    },
    /// Pitch bend, −8192..=8191 (0 = centre).
    PitchBend(i16),
    /// Channel aftertouch, 0..=127.
    Pressure(u8),
}

/// Decodes one event; `None` for system, malformed or unsupported messages.
pub fn parse(bytes: &[u8]) -> Option<MidiMessage> {
    let (&status, data) = bytes.split_first()?;
    if !(0x80..0xF0).contains(&status) || data.iter().any(|&b| b >= 0x80) {
        return None;
    }
    let byte = |i: usize| data.get(i).copied();
    Some(match status & 0xF0 {
        0x80 => MidiMessage::NoteOff { note: byte(0)? },
        0x90 => match (byte(0)?, byte(1)?) {
            (note, 0) => MidiMessage::NoteOff { note },
            (note, velocity) => MidiMessage::NoteOn { note, velocity },
        },
        0xB0 => MidiMessage::Control {
            controller: byte(0)?,
            value: byte(1)?,
        },
        0xD0 => MidiMessage::Pressure(byte(0)?),
        0xE0 => {
            let value = (byte(0)? as i16) | ((byte(1)? as i16) << 7);
            MidiMessage::PitchBend(value - 8192)
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_channel_messages() {
        assert_eq!(
            parse(&[0x93, 60, 100]),
            Some(MidiMessage::NoteOn {
                note: 60,
                velocity: 100
            })
        );
        assert_eq!(
            parse(&[0x90, 60, 0]),
            Some(MidiMessage::NoteOff { note: 60 })
        );
        assert_eq!(
            parse(&[0x85, 61, 64]),
            Some(MidiMessage::NoteOff { note: 61 })
        );
        assert_eq!(
            parse(&[0xB0, 64, 127]),
            Some(MidiMessage::Control {
                controller: 64,
                value: 127
            })
        );
        assert_eq!(parse(&[0xE0, 0, 0x40]), Some(MidiMessage::PitchBend(0)));
        assert_eq!(parse(&[0xE0, 0, 0]), Some(MidiMessage::PitchBend(-8192)));
        assert_eq!(
            parse(&[0xE0, 0x7F, 0x7F]),
            Some(MidiMessage::PitchBend(8191))
        );
        assert_eq!(parse(&[0xD2, 33]), Some(MidiMessage::Pressure(33)));
    }

    #[test]
    fn rejects_malformed_and_system_messages() {
        for bad in [
            &[][..],
            &[0x90, 60],
            &[0x90, 0x80, 1],
            &[60, 100],
            &[0xF8],
            &[0xF0, 1, 2, 0xF7],
            &[0xC0, 5],
            &[0xB0, 1],
        ] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
    }
}
