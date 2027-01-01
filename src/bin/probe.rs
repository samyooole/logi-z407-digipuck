//! Command line probe for the BLE worker.
//!
//! Usage: cargo run --bin probe -- volume_up input_aux
//!
//! The probe connects, waits for the handshake, sends each command, and exits
//! after a short delay.

use std::time::Duration;

use logi_z407_digipuck::ble::{WorkerEvent, WorkerIntent, spawn_worker};
use logi_z407_digipuck::protocol::Command;
use logi_z407_digipuck::state::ConnectionState;
use tokio::sync::mpsc::unbounded_channel;
use tokio::time::Instant;

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if arguments.iter().any(|argument| argument == "--audio") {
        println!("{:#?}", logi_z407_digipuck::audio::current_route());
        return;
    }

    let mut commands = Vec::new();
    for argument in arguments {
        match Command::from_name(&argument) {
            Some(command) => commands.push(command),
            None => {
                eprintln!("Unknown command name: {argument}");
                std::process::exit(2);
            }
        }
    }

    let (intent_tx, intent_rx) = unbounded_channel();
    let (event_tx, mut event_rx) = unbounded_channel();
    spawn_worker(intent_rx, event_tx);

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("failed to start probe runtime");

    runtime.block_on(async move {
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut exit_at: Option<Instant> = None;
        loop {
            tokio::select! {
                event = event_rx.recv() => {
                    let Some(event) = event else { break };
                    println!("{}", event.summary());
                    if let WorkerEvent::Connection { state, .. } = &event {
                        if *state == ConnectionState::Ready && exit_at.is_none() {
                            exit_at = Some(Instant::now() + Duration::from_secs(2));
                            for command in &commands {
                                let _ = intent_tx.send(WorkerIntent::Command(*command));
                            }
                            if commands.is_empty() {
                                println!("Ready. No commands requested.");
                            }
                        }
                    }
                }
                _ = async {
                    match exit_at {
                        Some(exit_at) => tokio::time::sleep_until(exit_at).await,
                        None => std::future::pending::<()>().await,
                    }
                } => break,
                _ = tokio::time::sleep_until(deadline) => {
                    eprintln!("Probe timed out");
                    break;
                }
            }
        }
    });
}
