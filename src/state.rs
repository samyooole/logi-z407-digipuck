//! UI-facing speaker state and the reducer for worker events.
//!
//! The speaker does not report the current volume, bass level, or input source
//! at connect time. Values in this model are inferred from command
//! confirmations and status updates until the firmware exposes a query command.

use crate::ble::WorkerEvent;
use crate::protocol::{Command, InputSource, Response};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ConnectionState {
    #[default]
    Scanning,
    RemoteConnected,
    Connecting,
    Handshaking,
    Ready,
    Reconnecting,
    NoBluetooth,
    PermissionDenied,
    Failed,
}

impl ConnectionState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Scanning => "Scanning for Z407",
            Self::RemoteConnected => "Original remote is connected",
            Self::Connecting => "Connecting",
            Self::Handshaking => "Handshaking",
            Self::Ready => "Connected",
            Self::Reconnecting => "Reconnecting",
            Self::NoBluetooth => "Bluetooth unavailable",
            Self::PermissionDenied => "Bluetooth permission needed",
            Self::Failed => "Connection failed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LevelConfidence {
    #[default]
    Unknown,
    EstimatedSinceConnect,
    Calibrated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Level {
    pub steps: Option<i32>,
    pub confidence: LevelConfidence,
    pub pending_delta: i32,
}

impl Level {
    pub const fn unknown() -> Self {
        Self {
            steps: None,
            confidence: LevelConfidence::Unknown,
            pending_delta: 0,
        }
    }

    pub fn reset(&mut self) {
        *self = Self::unknown();
    }

    pub fn confirm_step(&mut self, delta: i32) {
        self.steps = Some(self.steps.unwrap_or(0) + delta);
        self.confidence = LevelConfidence::EstimatedSinceConnect;
    }

    pub fn display(&self) -> String {
        match self.steps {
            Some(steps) => format!("{steps:+} steps since connect"),
            None => "Unknown".to_string(),
        }
    }

    pub fn display_compact(&self) -> String {
        match self.steps {
            Some(steps) => format!("{steps:+} steps"),
            None => "Unknown".to_string(),
        }
    }

    pub fn confidence_label(&self) -> &'static str {
        match self.confidence {
            LevelConfidence::Unknown => "Unknown",
            LevelConfidence::EstimatedSinceConnect => "Estimated since connect",
            LevelConfidence::Calibrated => "Calibrated",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpeakerState {
    pub connection: ConnectionState,
    pub connection_detail: Option<String>,
    pub input: Option<InputSource>,
    pub pending_input: Option<InputSource>,
    pub audio_route: Option<InputSource>,
    pub volume: Level,
    pub bass: Level,
    pub last_command: Option<&'static str>,
    pub last_error: Option<String>,
}

impl Default for SpeakerState {
    fn default() -> Self {
        Self {
            connection: ConnectionState::Scanning,
            connection_detail: None,
            input: None,
            pending_input: None,
            audio_route: None,
            volume: Level::unknown(),
            bass: Level::unknown(),
            last_command: None,
            last_error: None,
        }
    }
}

impl SpeakerState {
    pub fn apply(&mut self, event: WorkerEvent) {
        match event {
            WorkerEvent::Connection { state, detail } => {
                let was_ready = self.connection == ConnectionState::Ready;
                self.connection = state;
                self.connection_detail = detail.clone();

                if state == ConnectionState::Ready {
                    if !was_ready {
                        self.input = None;
                        self.pending_input = None;
                        self.volume.reset();
                        self.bass.reset();
                    }
                    self.last_error = None;
                } else {
                    self.pending_input = None;
                    self.volume.pending_delta = 0;
                    self.bass.pending_delta = 0;
                    if matches!(
                        state,
                        ConnectionState::Failed
                            | ConnectionState::PermissionDenied
                            | ConnectionState::NoBluetooth
                            | ConnectionState::RemoteConnected
                    ) {
                        self.last_error = detail;
                    }
                }
            }
            WorkerEvent::Response { parsed, .. } => {
                if let Response::SourceChanged(source) = parsed {
                    self.input = Some(source);
                    if self.pending_input == Some(source) {
                        self.pending_input = None;
                    }
                }
            }
            WorkerEvent::CommandSent(command) => {
                self.last_command = Some(command.label());
                if let Some(source) = command.input_source() {
                    self.pending_input = Some(source);
                }
                match command {
                    Command::VolumeUp => self.volume.pending_delta += 1,
                    Command::VolumeDown => self.volume.pending_delta -= 1,
                    Command::BassUp => self.bass.pending_delta += 1,
                    Command::BassDown => self.bass.pending_delta -= 1,
                    _ => {}
                }
            }
            WorkerEvent::CommandConfirmed(command) => {
                if let Some(source) = command.input_source() {
                    self.input = Some(source);
                    if self.pending_input == Some(source) {
                        self.pending_input = None;
                    }
                }
                match command {
                    Command::VolumeUp => {
                        self.volume.pending_delta -= 1;
                        self.volume.confirm_step(1);
                    }
                    Command::VolumeDown => {
                        self.volume.pending_delta += 1;
                        self.volume.confirm_step(-1);
                    }
                    Command::BassUp => {
                        self.bass.pending_delta -= 1;
                        self.bass.confirm_step(1);
                    }
                    Command::BassDown => {
                        self.bass.pending_delta += 1;
                        self.bass.confirm_step(-1);
                    }
                    _ => {}
                }
            }
            WorkerEvent::CommandTimeout(command) => {
                if let Some(source) = command.input_source() {
                    if self.pending_input == Some(source) {
                        self.pending_input = None;
                    }
                }
                match command {
                    Command::VolumeUp => self.volume.pending_delta -= 1,
                    Command::VolumeDown => self.volume.pending_delta += 1,
                    Command::BassUp => self.bass.pending_delta -= 1,
                    Command::BassDown => self.bass.pending_delta += 1,
                    _ => {}
                }
                self.last_error = Some(format!("{} timed out", command.label()));
            }
            WorkerEvent::Log(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready_state() -> SpeakerState {
        let mut state = SpeakerState::default();
        state.apply(WorkerEvent::Connection {
            state: ConnectionState::Ready,
            detail: None,
        });
        state
    }

    #[test]
    fn levels_start_unknown_and_reset_on_new_connection() {
        let mut state = ready_state();
        assert_eq!(state.volume.steps, None);
        state.apply(WorkerEvent::CommandSent(Command::VolumeUp));
        state.apply(WorkerEvent::CommandConfirmed(Command::VolumeUp));
        assert_eq!(state.volume.steps, Some(1));
        assert_eq!(
            state.volume.confidence,
            LevelConfidence::EstimatedSinceConnect
        );

        state.apply(WorkerEvent::Connection {
            state: ConnectionState::Reconnecting,
            detail: None,
        });
        state.apply(WorkerEvent::Connection {
            state: ConnectionState::Ready,
            detail: None,
        });
        assert_eq!(state.volume.steps, None);
        assert_eq!(state.volume.confidence, LevelConfidence::Unknown);
    }

    #[test]
    fn confirmation_counts_steps_once() {
        let mut state = ready_state();
        state.apply(WorkerEvent::CommandSent(Command::VolumeUp));
        assert_eq!(state.volume.pending_delta, 1);
        state.apply(WorkerEvent::CommandConfirmed(Command::VolumeUp));
        assert_eq!(state.volume.pending_delta, 0);
        assert_eq!(state.volume.steps, Some(1));
        state.apply(WorkerEvent::CommandSent(Command::VolumeDown));
        state.apply(WorkerEvent::CommandConfirmed(Command::VolumeDown));
        assert_eq!(state.volume.steps, Some(0));
    }

    #[test]
    fn timeout_does_not_count_step() {
        let mut state = ready_state();
        state.apply(WorkerEvent::CommandSent(Command::BassUp));
        assert_eq!(state.bass.pending_delta, 1);
        state.apply(WorkerEvent::CommandTimeout(Command::BassUp));
        assert_eq!(state.bass.pending_delta, 0);
        assert_eq!(state.bass.steps, None);
        assert!(state.last_error.is_some());
    }

    #[test]
    fn source_status_updates_input_and_clears_pending() {
        let mut state = ready_state();
        state.apply(WorkerEvent::CommandSent(Command::InputAux));
        assert_eq!(state.pending_input, Some(InputSource::Aux));
        state.apply(WorkerEvent::Response {
            raw: vec![0xcf, 0x05],
            parsed: Response::SourceChanged(InputSource::Aux),
        });
        assert_eq!(state.input, Some(InputSource::Aux));
        assert_eq!(state.pending_input, None);
    }

    #[test]
    fn input_confirmation_updates_source() {
        let mut state = ready_state();
        state.apply(WorkerEvent::CommandSent(Command::InputBluetooth));
        state.apply(WorkerEvent::CommandConfirmed(Command::InputBluetooth));
        assert_eq!(state.input, Some(InputSource::Bluetooth));
        assert_eq!(state.pending_input, None);
    }
}
