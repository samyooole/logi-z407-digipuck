//! Tokio worker that owns the BLE control link to the Z407.
//!
//! The UI sends [`WorkerIntent`] values and receives [`WorkerEvent`] values.
//! This worker is the only part of the app that opens or closes the speaker
//! connection.

use std::collections::VecDeque;
use std::thread;
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow};
use btleplug::api::{
    Central, Characteristic, Manager as _, Peripheral as _, ScanFilter, ValueNotification,
    WriteType,
};
use btleplug::platform::{Adapter, Manager, Peripheral};
use futures::stream::StreamExt;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use tokio::time::Instant;
use uuid::Uuid;

use crate::audio::AudioRoute;
use crate::protocol::{self, COMMAND_UUID, Command, RESPONSE_UUID, Response, SERVICE_UUID};
use crate::state::ConnectionState;

const SCAN_TIMEOUT: Duration = Duration::from_secs(8);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(2);
const COMMAND_TIMEOUT: Duration = Duration::from_millis(1500);
const DRAIN_TICK: Duration = Duration::from_millis(10);
const MAX_QUEUED_DISCRETE: usize = 16;
const MAX_QUEUED_STEPS: i32 = 60;
const MIN_BACKOFF: Duration = Duration::from_secs(1);
const MAX_BACKOFF: Duration = Duration::from_secs(10);

/// An intent from the UI to the BLE worker.
#[derive(Debug, Clone)]
pub enum WorkerIntent {
    Command(Command),
    Disconnect,
    Reconnect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SessionOutcome {
    LinkLost,
    UserDisconnect,
    UserReconnect,
}

/// An event from the BLE worker to the UI.
#[derive(Debug, Clone)]
pub enum WorkerEvent {
    Connection {
        state: ConnectionState,
        detail: Option<String>,
    },
    Response {
        raw: Vec<u8>,
        parsed: Response,
    },
    CommandSent(Command),
    CommandConfirmed(Command),
    CommandTimeout(Command),
    PendingSteps {
        volume: i32,
        bass: i32,
    },
    AudioRoute(AudioRoute),
    Log(String),
}

impl WorkerEvent {
    pub fn summary(&self) -> String {
        match self {
            Self::Connection { state, detail } => match detail {
                Some(detail) => format!("link: {} ({detail})", state.label()),
                None => format!("link: {}", state.label()),
            },
            Self::Response { raw, parsed } => {
                format!("response: {} -> {parsed:?}", protocol::hex(raw))
            }
            Self::CommandSent(command) => format!("sent: {}", command.label()),
            Self::CommandConfirmed(command) => format!("confirmed: {}", command.label()),
            Self::CommandTimeout(command) => format!("timeout: {}", command.label()),
            Self::PendingSteps { volume, bass } => {
                format!("pending steps: volume {volume:+}, bass {bass:+}")
            }
            Self::AudioRoute(route) => format!(
                "audio output: {}; Z407 audio: {}",
                route.default_label(),
                route.z407_label()
            ),
            Self::Log(message) => message.clone(),
        }
    }
}

impl PartialEq for WorkerEvent {
    fn eq(&self, other: &Self) -> bool {
        self.summary() == other.summary()
    }
}

impl Eq for WorkerEvent {}

/// Start the BLE worker on a dedicated thread with its own Tokio runtime.
pub fn spawn_worker(
    intent_rx: UnboundedReceiver<WorkerIntent>,
    event_tx: UnboundedSender<WorkerEvent>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("failed to start the BLE runtime");
        runtime.block_on(run_worker(intent_rx, event_tx));
    })
}

async fn run_worker(
    mut intent_rx: UnboundedReceiver<WorkerIntent>,
    event_tx: UnboundedSender<WorkerEvent>,
) {
    let mut backoff = MIN_BACKOFF;
    let mut paused = false;
    loop {
        if paused {
            emit_connection(
                &event_tx,
                ConnectionState::Disconnected,
                Some("Disconnected. Press Connect to resume.".to_string()),
            );
            match intent_rx.recv().await {
                Some(WorkerIntent::Reconnect) => {
                    paused = false;
                    backoff = MIN_BACKOFF;
                    emit_log(&event_tx, "Reconnect requested by UI");
                    continue;
                }
                Some(WorkerIntent::Command(command)) => {
                    emit_log(
                        &event_tx,
                        format!("Ignored {} while disconnected", command.label()),
                    );
                    continue;
                }
                Some(WorkerIntent::Disconnect) => continue,
                None => break,
            }
        }

        emit_connection(&event_tx, ConnectionState::Scanning, None);

        match find_speaker(&event_tx).await {
            Ok(Some((_adapter, peripheral))) => {
                backoff = MIN_BACKOFF;
                let outcome = run_session(&peripheral, &mut intent_rx, &event_tx).await;
                peripheral.disconnect().await.ok();
                match outcome {
                    Ok(SessionOutcome::UserDisconnect) => {
                        emit_log(&event_tx, "Disconnected by UI");
                        paused = true;
                        continue;
                    }
                    Ok(SessionOutcome::UserReconnect) => {
                        emit_log(&event_tx, "Reconnect requested by UI");
                        emit_connection(
                            &event_tx,
                            ConnectionState::Reconnecting,
                            Some("Reconnecting.".to_string()),
                        );
                    }
                    Ok(SessionOutcome::LinkLost) => {
                        emit_log(&event_tx, "Control session ended");
                        emit_connection(
                            &event_tx,
                            ConnectionState::Reconnecting,
                            Some("Link lost. Scanning again.".to_string()),
                        );
                    }
                    Err(error) => {
                        emit_log(&event_tx, format!("Control session error: {error:#}"));
                        emit_connection(
                            &event_tx,
                            ConnectionState::Reconnecting,
                            Some("Link lost. Scanning again.".to_string()),
                        );
                    }
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            Ok(None) => {
                emit_connection(
                    &event_tx,
                    ConnectionState::RemoteConnected,
                    Some(
                        "No Z407 advertisement. Turn the original remote off and try again."
                            .to_string(),
                    ),
                );
                tokio::time::sleep(backoff).await;
                backoff = (backoff * 2).min(MAX_BACKOFF);
            }
            Err(error) => {
                let state = classify_error(&error);
                emit_connection(&event_tx, state, Some(format!("{error:#}")));
                tokio::time::sleep(backoff).await;
                backoff = (backoff * 2).min(MAX_BACKOFF);
            }
        }
    }
}

async fn find_speaker(
    event_tx: &UnboundedSender<WorkerEvent>,
) -> Result<Option<(Adapter, Peripheral)>> {
    let manager = Manager::new().await.context("open Bluetooth manager")?;
    let adapters = manager
        .adapters()
        .await
        .context("list Bluetooth adapters")?;
    let adapter = adapters
        .into_iter()
        .next()
        .ok_or_else(|| anyhow!("No Bluetooth adapter found"))?;

    let service_uuid = Uuid::parse_str(SERVICE_UUID)?;
    adapter
        .start_scan(ScanFilter {
            services: vec![service_uuid],
        })
        .await
        .context("start BLE scan")?;

    let deadline = Instant::now() + SCAN_TIMEOUT;
    let found = loop {
        let peripherals = adapter
            .peripherals()
            .await
            .context("list BLE peripherals")?;
        let mut match_found = None;
        for peripheral in peripherals {
            let properties = peripheral.properties().await.ok().flatten();
            let has_service = properties
                .as_ref()
                .map(|properties| properties.services.contains(&service_uuid))
                .unwrap_or(false);
            if has_service {
                let label = properties
                    .as_ref()
                    .and_then(|properties| {
                        properties
                            .local_name
                            .clone()
                            .or_else(|| properties.advertisement_name.clone())
                    })
                    .unwrap_or_else(|| "unknown name".to_string());
                emit_log(
                    event_tx,
                    format!("Found Z407 candidate {label} at {:?}", peripheral.id()),
                );
                match_found = Some(peripheral);
                break;
            }
        }
        if match_found.is_some() {
            break match_found;
        }
        if Instant::now() >= deadline {
            break None;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    };

    adapter.stop_scan().await.ok();
    Ok(found.map(|peripheral| (adapter, peripheral)))
}

async fn run_session(
    peripheral: &Peripheral,
    intent_rx: &mut UnboundedReceiver<WorkerIntent>,
    event_tx: &UnboundedSender<WorkerEvent>,
) -> Result<SessionOutcome> {
    let command_uuid = Uuid::parse_str(COMMAND_UUID)?;
    let response_uuid = Uuid::parse_str(RESPONSE_UUID)?;

    emit_connection(event_tx, ConnectionState::Connecting, None);
    peripheral.connect().await.context("connect to Z407")?;
    peripheral
        .discover_services()
        .await
        .context("discover Z407 services")?;

    let characteristics = peripheral.characteristics();
    let command_char = characteristics
        .iter()
        .find(|characteristic| characteristic.uuid == command_uuid)
        .cloned()
        .ok_or_else(|| anyhow!("command characteristic not found"))?;
    let response_char = characteristics
        .iter()
        .find(|characteristic| characteristic.uuid == response_uuid)
        .cloned()
        .ok_or_else(|| anyhow!("response characteristic not found"))?;

    peripheral
        .subscribe(&response_char)
        .await
        .context("subscribe to response characteristic")?;
    let mut notifications = peripheral
        .notifications()
        .await
        .context("open notification stream")?;

    emit_connection(event_tx, ConnectionState::Handshaking, None);
    handshake(
        peripheral,
        &command_char,
        &mut notifications,
        response_uuid,
        event_tx,
    )
    .await?;

    emit_connection(event_tx, ConnectionState::Ready, None);
    connected_loop(
        peripheral,
        &command_char,
        response_uuid,
        &mut notifications,
        intent_rx,
        event_tx,
    )
    .await
}

async fn handshake<S>(
    peripheral: &Peripheral,
    command_char: &Characteristic,
    notifications: &mut S,
    response_uuid: Uuid,
    event_tx: &UnboundedSender<WorkerEvent>,
) -> Result<()>
where
    S: futures::Stream<Item = ValueNotification> + Unpin,
{
    write_command(peripheral, command_char, Command::HandshakeInitiate)
        .await
        .context("write handshake initiate")?;
    emit_log(event_tx, "Sent 8405 (handshake initiate)");
    wait_for_response(notifications, response_uuid, event_tx, |response| {
        matches!(response, Response::HandshakeInitiateAccepted)
    })
    .await
    .context("wait for handshake initiate response")?;

    write_command(peripheral, command_char, Command::HandshakeAcknowledge)
        .await
        .context("write handshake acknowledge")?;
    emit_log(event_tx, "Sent 8400 (handshake acknowledge)");
    wait_for_response(notifications, response_uuid, event_tx, |response| {
        matches!(response, Response::HandshakeAcknowledge { .. })
    })
    .await
    .context("wait for handshake acknowledge response")?;

    Ok(())
}

async fn wait_for_response<S>(
    notifications: &mut S,
    response_uuid: Uuid,
    event_tx: &UnboundedSender<WorkerEvent>,
    mut predicate: impl FnMut(&Response) -> bool,
) -> Result<()>
where
    S: futures::Stream<Item = ValueNotification> + Unpin,
{
    let deadline = Instant::now() + HANDSHAKE_TIMEOUT;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(anyhow!("handshake response timed out"));
        }
        match tokio::time::timeout(remaining, notifications.next()).await {
            Err(_) => return Err(anyhow!("handshake response timed out")),
            Ok(None) => return Err(anyhow!("notification stream closed")),
            Ok(Some(notification)) => {
                if notification.uuid != response_uuid {
                    continue;
                }
                let parsed = protocol::parse_response(&notification.value);
                emit_response(event_tx, notification.value.clone(), parsed.clone());
                if predicate(&parsed) {
                    return Ok(());
                }
            }
        }
    }
}

struct PendingCommand {
    command: Command,
    sent_at: Instant,
}

/// Coalescing queue for commands that wait for their turn.
///
/// Relative volume and bass steps keep a net count, so a fast drag down and up
/// cancels out instead of replaying stale steps. The worker sends one command
/// at a time and waits for its confirmation before it sends the next.
#[derive(Debug, Default)]
struct CommandQueue {
    discrete: VecDeque<Command>,
    volume: i32,
    bass: i32,
}

impl CommandQueue {
    fn push(&mut self, command: Command) -> bool {
        match command {
            Command::VolumeUp => {
                self.volume = (self.volume + 1).clamp(-MAX_QUEUED_STEPS, MAX_QUEUED_STEPS);
                true
            }
            Command::VolumeDown => {
                self.volume = (self.volume - 1).clamp(-MAX_QUEUED_STEPS, MAX_QUEUED_STEPS);
                true
            }
            Command::BassUp => {
                self.bass = (self.bass + 1).clamp(-MAX_QUEUED_STEPS, MAX_QUEUED_STEPS);
                true
            }
            Command::BassDown => {
                self.bass = (self.bass - 1).clamp(-MAX_QUEUED_STEPS, MAX_QUEUED_STEPS);
                true
            }
            _ => {
                if self.discrete.len() >= MAX_QUEUED_DISCRETE {
                    false
                } else {
                    self.discrete.push_back(command);
                    true
                }
            }
        }
    }

    fn next(&mut self) -> Option<Command> {
        if let Some(command) = self.discrete.pop_front() {
            return Some(command);
        }
        if self.volume != 0 {
            if self.volume > 0 {
                self.volume -= 1;
                return Some(Command::VolumeUp);
            }
            self.volume += 1;
            return Some(Command::VolumeDown);
        }
        if self.bass != 0 {
            if self.bass > 0 {
                self.bass -= 1;
                return Some(Command::BassUp);
            }
            self.bass += 1;
            return Some(Command::BassDown);
        }
        None
    }

    fn pending_totals(&self, in_flight: Option<Command>) -> (i32, i32) {
        let mut volume = self.volume;
        let mut bass = self.bass;
        match in_flight {
            Some(Command::VolumeUp) => volume += 1,
            Some(Command::VolumeDown) => volume -= 1,
            Some(Command::BassUp) => bass += 1,
            Some(Command::BassDown) => bass -= 1,
            _ => {}
        }
        (volume, bass)
    }
}

async fn connected_loop<S>(
    peripheral: &Peripheral,
    command_char: &Characteristic,
    response_uuid: Uuid,
    notifications: &mut S,
    intent_rx: &mut UnboundedReceiver<WorkerIntent>,
    event_tx: &UnboundedSender<WorkerEvent>,
) -> Result<SessionOutcome>
where
    S: futures::Stream<Item = ValueNotification> + Unpin,
{
    let mut queue = CommandQueue::default();
    let mut in_flight: Option<PendingCommand> = None;
    let mut ticker = tokio::time::interval(Duration::from_millis(200));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut drain_ticker = tokio::time::interval(DRAIN_TICK);
    drain_ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        tokio::select! {
            _ = drain_ticker.tick() => {
                if in_flight.is_some() {
                    continue;
                }
                let Some(command) = queue.next() else {
                    continue;
                };
                if let Err(error) = write_command(peripheral, command_char, command).await {
                    emit_log(event_tx, format!("Write failed: {error:#}"));
                    return Err(error);
                }
                let _ = event_tx.send(WorkerEvent::CommandSent(command));
                in_flight = Some(PendingCommand {
                    command,
                    sent_at: Instant::now(),
                });
                emit_pending(event_tx, &queue, in_flight.as_ref());
            }
            _ = ticker.tick() => {
                if !peripheral.is_connected().await.unwrap_or(false) {
                    emit_log(event_tx, "BLE link disconnected");
                    return Ok(SessionOutcome::LinkLost);
                }
                if let Some(waiting) = in_flight.as_ref() {
                    if waiting.sent_at.elapsed() >= COMMAND_TIMEOUT {
                        let command = waiting.command;
                        in_flight = None;
                        emit_connection(
                            event_tx,
                            ConnectionState::Ready,
                            Some(format!("No confirmation for {}", command.label())),
                        );
                        let _ = event_tx.send(WorkerEvent::CommandTimeout(command));
                        emit_pending(event_tx, &queue, in_flight.as_ref());
                    }
                }
            }
            notification = notifications.next() => {
                match notification {
                    Some(notification) if notification.uuid == response_uuid => {
                        let parsed = protocol::parse_response(&notification.value);
                        emit_response(event_tx, notification.value.clone(), parsed.clone());
                        let matched = in_flight
                            .as_ref()
                            .map(|waiting| parsed.confirms(waiting.command))
                            .unwrap_or(false);
                        if matched {
                            let waiting = in_flight.take().expect("in flight command exists");
                            let _ = event_tx.send(WorkerEvent::CommandConfirmed(waiting.command));
                            emit_pending(event_tx, &queue, in_flight.as_ref());
                        }
                    }
                    Some(_) => {}
                    None => {
                        emit_log(event_tx, "Notification stream ended");
                        return Ok(SessionOutcome::LinkLost);
                    }
                }
            }
            intent = intent_rx.recv() => {
                match intent {
                    Some(WorkerIntent::Command(command)) => {
                        if command.is_handshake() {
                            emit_log(event_tx, "Ignored handshake command from UI");
                            continue;
                        }
                        if !queue.push(command) {
                            emit_log(event_tx, format!("Command queue full, dropped {}", command.label()));
                            continue;
                        }
                        emit_pending(event_tx, &queue, in_flight.as_ref());
                    }
                    Some(WorkerIntent::Disconnect) => {
                        return Ok(SessionOutcome::UserDisconnect);
                    }
                    Some(WorkerIntent::Reconnect) => {
                        return Ok(SessionOutcome::UserReconnect);
                    }
                    None => return Ok(SessionOutcome::LinkLost),
                }
            }
        }
    }
}

fn emit_pending(
    event_tx: &UnboundedSender<WorkerEvent>,
    queue: &CommandQueue,
    in_flight: Option<&PendingCommand>,
) {
    let (volume, bass) = queue.pending_totals(in_flight.map(|waiting| waiting.command));
    let _ = event_tx.send(WorkerEvent::PendingSteps { volume, bass });
}

async fn write_command(
    peripheral: &Peripheral,
    command_char: &Characteristic,
    command: Command,
) -> Result<()> {
    peripheral
        .write(command_char, &command.bytes(), WriteType::WithoutResponse)
        .await
        .with_context(|| format!("write {}", command.label()))
}

fn emit_connection(
    event_tx: &UnboundedSender<WorkerEvent>,
    state: ConnectionState,
    detail: Option<String>,
) {
    let _ = event_tx.send(WorkerEvent::Connection { state, detail });
}

fn emit_response(event_tx: &UnboundedSender<WorkerEvent>, raw: Vec<u8>, parsed: Response) {
    let _ = event_tx.send(WorkerEvent::Response { raw, parsed });
}

fn emit_log(event_tx: &UnboundedSender<WorkerEvent>, message: impl Into<String>) {
    let _ = event_tx.send(WorkerEvent::Log(message.into()));
}

pub fn classify_error(error: &anyhow::Error) -> ConnectionState {
    let text = format!("{error:#}").to_lowercase();
    if text.contains("denied")
        || text.contains("unauthorized")
        || text.contains("not authorized")
        || text.contains("permission")
    {
        ConnectionState::PermissionDenied
    } else if text.contains("no bluetooth adapter")
        || text.contains("no adapter")
        || text.contains("powered off")
        || text.contains("not available")
    {
        ConnectionState::NoBluetooth
    } else {
        ConnectionState::Failed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_permission_errors() {
        let error = anyhow!("Bluetooth permission denied");
        assert_eq!(classify_error(&error), ConnectionState::PermissionDenied);
    }

    #[test]
    fn classifies_missing_adapter() {
        let error = anyhow!("No Bluetooth adapter found");
        assert_eq!(classify_error(&error), ConnectionState::NoBluetooth);
    }

    #[test]
    fn queue_nets_opposite_volume_steps() {
        let mut queue = CommandQueue::default();
        for _ in 0..5 {
            assert!(queue.push(Command::VolumeDown));
        }
        for _ in 0..2 {
            assert!(queue.push(Command::VolumeUp));
        }
        assert_eq!(queue.pending_totals(None), (-3, 0));
        assert_eq!(queue.next(), Some(Command::VolumeDown));
        assert_eq!(queue.next(), Some(Command::VolumeDown));
        assert_eq!(queue.next(), Some(Command::VolumeDown));
        assert_eq!(queue.next(), None);
    }

    #[test]
    fn queue_keeps_discrete_commands_in_order() {
        let mut queue = CommandQueue::default();
        assert!(queue.push(Command::InputAux));
        assert!(queue.push(Command::VolumeUp));
        assert!(queue.push(Command::PairBluetooth));
        assert_eq!(queue.next(), Some(Command::InputAux));
        assert_eq!(queue.next(), Some(Command::PairBluetooth));
        assert_eq!(queue.next(), Some(Command::VolumeUp));
        assert_eq!(queue.next(), None);
    }

    #[test]
    fn pending_totals_include_in_flight_command() {
        let mut queue = CommandQueue::default();
        queue.push(Command::BassDown);
        queue.push(Command::BassDown);
        assert_eq!(queue.pending_totals(Some(Command::BassDown)), (0, -3));
    }
}
