# Logi Z407 Digipuck

A macOS desktop utility that replaces the Logitech Z407 dial remote.

Read [docs/SPEC.md](docs/SPEC.md) for the product and technical specification.

## Current state

Milestones M0 to M3 are in place:

- macOS audio route reader through CoreAudio. The window shows the default
  output device and the Z407 Bluetooth audio state, and warns when the speaker
  source and Mac output conflict.
- Pairing help with a button that opens macOS Bluetooth settings.
- Floating window pin control and keyboard controls. Arrows step the dial, Tab
  switches volume and bass, Space plays or pauses, and 1, 2, 3 select an input.
- A compact state-first layout with Avenir Next and Menlo typography, a source
  selector beside the connection state, Disconnect and Connect actions, level
  cards, an audio routing panel, and a collapsed debug log.

- BLE worker with scan, connect, handshake, notification parsing, a coalescing
  command queue that sends one command at a time and waits for confirmation
  before draining the next step, command timeouts, and reconnect.
- State reducer with unknown and estimated level tracking.
- GPUI window with a dial puck. Drag up or down to step the selected level,
  click to play or pause, and scroll to step in smaller amounts. Volume and
  bass gauges show unknown, estimated, and pending state.
- Input, transport, pairing, chime, and debug controls.

Known limit: the firmware accepts steps past the volume or bass limit and still
returns a confirmation. The app counts requested steps and cannot detect the
device limit from response bytes yet.

## Run

From source:

```
cargo run
```

From a release build, download the macOS zip, open `Logi Z407 Digipuck.app`, and
allow it in System Settings if macOS blocks the unsigned app. The bundle is
ad-hoc signed. If macOS shows the developer warning, right-click the app and
choose Open. To build the bundle locally:

```
./scripts/package-macos.sh
```

The script builds a release binary, creates `dist/Logi Z407 Digipuck.app`,
signs it ad hoc, and writes a zip next to it.

macOS asks for Bluetooth permission for the terminal during development. A
packaged application needs `NSBluetoothAlwaysUsageDescription` in its
`Info.plist`.

The original dial remote must be off or disconnected. The speaker advertises
its control service only when no remote holds the link.

## Probe

Use the command line probe to test the BLE worker without the window:

```
cargo run --bin probe -- volume_up input_aux
```

The probe connects, shows every response, sends the named commands after the
handshake, and exits after two seconds. Run it without arguments to test only
the connection and handshake.
