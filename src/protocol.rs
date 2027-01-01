//! Constants, command encoding, and response parsing for the Logitech Z407
//! BLE control protocol.

pub const SERVICE_UUID: &str = "0000fdc2-0000-1000-8000-00805f9b34fb";
pub const COMMAND_UUID: &str = "c2e758b9-0e78-41e0-b0cb-98a593193fc5";
pub const RESPONSE_UUID: &str = "b84ac9c6-29c5-46d4-bba1-9d534784330f";

/// An audio input on the speaker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputSource {
    Bluetooth,
    Aux,
    Usb,
}

impl InputSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::Bluetooth => "Bluetooth",
            Self::Aux => "AUX 3.5 mm",
            Self::Usb => "USB",
        }
    }
}

/// A command that the Z407 accepts on the command characteristic.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    BassUp,
    BassDown,
    VolumeUp,
    VolumeDown,
    PlayPause,
    NextTrack,
    PreviousTrack,
    InputBluetooth,
    InputAux,
    InputUsb,
    PairBluetooth,
    FactoryReset,
    HandshakeInitiate,
    HandshakeAcknowledge,
    SoundFail,
    SoundSwitch,
    SoundConnect,
    Unknown8500,
}

impl Command {
    /// Return the two bytes of this command.
    pub const fn bytes(self) -> [u8; 2] {
        match self {
            Self::BassUp => [0x80, 0x00],
            Self::BassDown => [0x80, 0x01],
            Self::VolumeUp => [0x80, 0x02],
            Self::VolumeDown => [0x80, 0x03],
            Self::PlayPause => [0x80, 0x04],
            Self::NextTrack => [0x80, 0x05],
            Self::PreviousTrack => [0x80, 0x06],
            Self::InputBluetooth => [0x81, 0x01],
            Self::InputAux => [0x81, 0x02],
            Self::InputUsb => [0x81, 0x03],
            Self::PairBluetooth => [0x82, 0x00],
            Self::FactoryReset => [0x83, 0x00],
            Self::HandshakeAcknowledge => [0x84, 0x00],
            Self::HandshakeInitiate => [0x84, 0x05],
            Self::SoundFail => [0x85, 0x01],
            Self::SoundSwitch => [0x85, 0x02],
            Self::SoundConnect => [0x85, 0x03],
            Self::Unknown8500 => [0x85, 0x00],
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::BassUp => "Bass up",
            Self::BassDown => "Bass down",
            Self::VolumeUp => "Volume up",
            Self::VolumeDown => "Volume down",
            Self::PlayPause => "Play / pause",
            Self::NextTrack => "Next track",
            Self::PreviousTrack => "Previous track",
            Self::InputBluetooth => "Input Bluetooth",
            Self::InputAux => "Input AUX",
            Self::InputUsb => "Input USB",
            Self::PairBluetooth => "Pair Bluetooth",
            Self::FactoryReset => "Factory reset",
            Self::HandshakeInitiate => "Handshake initiate",
            Self::HandshakeAcknowledge => "Handshake acknowledge",
            Self::SoundFail => "Sound fail",
            Self::SoundSwitch => "Sound switch",
            Self::SoundConnect => "Sound connect",
            Self::Unknown8500 => "Unknown 8500",
        }
    }

    pub const fn input_source(self) -> Option<InputSource> {
        match self {
            Self::InputBluetooth => Some(InputSource::Bluetooth),
            Self::InputAux => Some(InputSource::Aux),
            Self::InputUsb => Some(InputSource::Usb),
            _ => None,
        }
    }

    pub const fn is_handshake(self) -> bool {
        matches!(self, Self::HandshakeInitiate | Self::HandshakeAcknowledge)
    }

    /// Parse a command from a short name or a four digit hex code.
    pub fn from_name(name: &str) -> Option<Self> {
        let normalized = name.to_lowercase().replace('-', "_");
        let all = [
            Self::BassUp,
            Self::BassDown,
            Self::VolumeUp,
            Self::VolumeDown,
            Self::PlayPause,
            Self::NextTrack,
            Self::PreviousTrack,
            Self::InputBluetooth,
            Self::InputAux,
            Self::InputUsb,
            Self::PairBluetooth,
            Self::FactoryReset,
            Self::HandshakeInitiate,
            Self::HandshakeAcknowledge,
            Self::SoundFail,
            Self::SoundSwitch,
            Self::SoundConnect,
            Self::Unknown8500,
        ];
        if let Some(bytes) = parse_hex_2(&normalized) {
            return all.into_iter().find(|cmd| cmd.bytes() == bytes);
        }
        match normalized.as_str() {
            "bass_up" => Some(Self::BassUp),
            "bass_down" => Some(Self::BassDown),
            "volume_up" => Some(Self::VolumeUp),
            "volume_down" => Some(Self::VolumeDown),
            "play_pause" | "play" | "pause" => Some(Self::PlayPause),
            "next" | "next_track" => Some(Self::NextTrack),
            "previous" | "prev" | "previous_track" => Some(Self::PreviousTrack),
            "input_bluetooth" | "bluetooth" => Some(Self::InputBluetooth),
            "input_aux" | "aux" => Some(Self::InputAux),
            "input_usb" | "usb" => Some(Self::InputUsb),
            "pair" | "pair_bluetooth" => Some(Self::PairBluetooth),
            "factory_reset" | "reset" => Some(Self::FactoryReset),
            "sound_fail" => Some(Self::SoundFail),
            "sound_switch" => Some(Self::SoundSwitch),
            "sound_connect" => Some(Self::SoundConnect),
            "unknown_8500" => Some(Self::Unknown8500),
            _ => None,
        }
    }
}

fn parse_hex_2(value: &str) -> Option<[u8; 2]> {
    if value.len() != 4 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let high = u8::from_str_radix(&value[0..2], 16).ok()?;
    let low = u8::from_str_radix(&value[2..4], 16).ok()?;
    Some([high, low])
}

/// A parsed response from the response characteristic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Response {
    HandshakeInitiateAccepted,
    HandshakeAcknowledge { code: u8 },
    CommandAccepted(Command),
    SourceChanged(InputSource),
    Unknown(Vec<u8>),
}

impl Response {
    /// Return true when this response confirms the given command.
    pub fn confirms(&self, command: Command) -> bool {
        match self {
            Self::CommandAccepted(accepted) => *accepted == command,
            Self::SourceChanged(source) => command.input_source() == Some(*source),
            _ => false,
        }
    }
}

/// Parse a notification from the response characteristic.
pub fn parse_response(data: &[u8]) -> Response {
    match data {
        [0xd4, 0x05, 0x01] => Response::HandshakeInitiateAccepted,
        [0xd4, 0x00, code] => Response::HandshakeAcknowledge { code: *code },
        [0xc0, code @ 0x00..=0x06] => Response::CommandAccepted(confirmation_command(0xc0, *code)),
        [0xc1, code @ 0x01..=0x03] => Response::CommandAccepted(confirmation_command(0xc1, *code)),
        [0xc2, 0x00] => Response::CommandAccepted(Command::PairBluetooth),
        [0xc3, 0x00] => Response::CommandAccepted(Command::FactoryReset),
        [0xc5, 0x00] => Response::CommandAccepted(Command::Unknown8500),
        // The sound confirmations use the opposite number order from the
        // command codes.
        [0xc5, 0x01] => Response::CommandAccepted(Command::SoundConnect),
        [0xc5, 0x02] => Response::CommandAccepted(Command::SoundSwitch),
        [0xc5, 0x03] => Response::CommandAccepted(Command::SoundFail),
        [0xcf, 0x04] => Response::SourceChanged(InputSource::Bluetooth),
        [0xcf, 0x05] => Response::SourceChanged(InputSource::Aux),
        [0xcf, 0x06] => Response::SourceChanged(InputSource::Usb),
        other => Response::Unknown(other.to_vec()),
    }
}

fn confirmation_command(group: u8, code: u8) -> Command {
    match (group, code) {
        (0xc0, 0x00) => Command::BassUp,
        (0xc0, 0x01) => Command::BassDown,
        (0xc0, 0x02) => Command::VolumeUp,
        (0xc0, 0x03) => Command::VolumeDown,
        (0xc0, 0x04) => Command::PlayPause,
        (0xc0, 0x05) => Command::NextTrack,
        (0xc0, 0x06) => Command::PreviousTrack,
        (0xc1, 0x01) => Command::InputBluetooth,
        (0xc1, 0x02) => Command::InputAux,
        (0xc1, 0x03) => Command::InputUsb,
        _ => Command::Unknown8500,
    }
}

pub fn hex(data: &[u8]) -> String {
    data.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_handshake_responses() {
        assert_eq!(
            parse_response(&[0xd4, 0x05, 0x01]),
            Response::HandshakeInitiateAccepted
        );
        assert_eq!(
            parse_response(&[0xd4, 0x00, 0x02]),
            Response::HandshakeAcknowledge { code: 0x02 }
        );
        assert_eq!(
            parse_response(&[0xd4, 0x00, 0x01]),
            Response::HandshakeAcknowledge { code: 0x01 }
        );
    }

    #[test]
    fn parses_command_confirmations() {
        assert_eq!(
            parse_response(&[0xc0, 0x02]),
            Response::CommandAccepted(Command::VolumeUp)
        );
        assert_eq!(
            parse_response(&[0xc1, 0x02]),
            Response::CommandAccepted(Command::InputAux)
        );
        assert_eq!(
            parse_response(&[0xc5, 0x03]),
            Response::CommandAccepted(Command::SoundFail)
        );
        assert_eq!(
            parse_response(&[0xc5, 0x01]),
            Response::CommandAccepted(Command::SoundConnect)
        );
    }

    #[test]
    fn parses_source_status() {
        assert_eq!(
            parse_response(&[0xcf, 0x04]),
            Response::SourceChanged(InputSource::Bluetooth)
        );
        assert_eq!(
            parse_response(&[0xcf, 0x05]),
            Response::SourceChanged(InputSource::Aux)
        );
        assert_eq!(
            parse_response(&[0xcf, 0x06]),
            Response::SourceChanged(InputSource::Usb)
        );
        assert_eq!(
            parse_response(&[0xcf, 0x0b]),
            Response::Unknown(vec![0xcf, 0x0b])
        );
    }

    #[test]
    fn source_status_confirms_input_command() {
        let response = Response::SourceChanged(InputSource::Bluetooth);
        assert!(response.confirms(Command::InputBluetooth));
        assert!(!response.confirms(Command::InputAux));
    }

    #[test]
    fn encodes_commands() {
        assert_eq!(Command::HandshakeInitiate.bytes(), [0x84, 0x05]);
        assert_eq!(Command::VolumeUp.bytes(), [0x80, 0x02]);
        assert_eq!(Command::InputAux.bytes(), [0x81, 0x02]);
    }

    #[test]
    fn parses_command_names() {
        assert_eq!(Command::from_name("volume_up"), Some(Command::VolumeUp));
        assert_eq!(Command::from_name("8003"), Some(Command::VolumeDown));
        assert_eq!(Command::from_name("nope"), None);
    }
}
