# Logi Z407 Digipuck Specification

## Status

This document defines the product and technical plan for the digipuck app.
Milestones M0 to M3 are implemented: the GPUI window, BLE worker, dial puck,
state visuals, CoreAudio route reader, mismatch warnings, pairing help,
floating pin control, and keyboard controls.

The bootstrap pins `gpui = "=0.2.2"` with the `runtime_shaders` feature. The
installed Rust 1.96 toolchain cannot build GPUI 0.3, and this machine has no
Metal compiler from full Xcode. The `runtime_shaders` feature compiles shaders
at runtime. Revisit this pin when the toolchain and Xcode setup change.

## Goal

Replace the physical Z407 dial remote with a macOS application. The app owns
the BLE control link to the speaker and presents speaker state and controls in
one small window.

The app controls the speaker. macOS keeps ownership of audio playback and
audio routing. The app shows the state of both links so the user can see why
sound does or does not come out of the speakers.

## Terms

Control link: the BLE GATT connection from the app to the speaker control
service. The original dial remote uses this link.

Audio link: the Bluetooth A2DP connection from the Mac to the speaker, or the
3.5 mm cable to the AUX input.

Source: the active input on the speaker. The known values are Bluetooth, AUX,
and USB.

Confirmed state: a fact that the speaker reports through a command
confirmation or a status notification.

Unknown state: a fact that the speaker does not report. Volume, bass level, and
source at connect time are unknown until the app receives evidence.

## Firmware Capabilities

### Transport

The speaker is the GATT server. The app is the GATT client.

| Item | Value |
|---|---|
| Service UUID | `0000fdc2-0000-1000-8000-00805f9b34fb` |
| Command characteristic | `c2e758b9-0e78-41e0-b0cb-98a593193fc5` |
| Response characteristic | `b84ac9c6-29c5-46d4-bba1-9d534784330f` |
| Observed advertised name | `ZS283A_develop_ot` |
| Observed additional advertised service | `0000ffc0-0000-1000-8000-00805f9b34fb` |

The speaker advertises the control service only when no remote is connected.
The original dial remote disconnects after about five minutes of inactivity or
when its batteries are removed. A connected remote blocks new control links.

### Handshake

1. Subscribe to notifications on the response characteristic.
2. Write `8405` to the command characteristic.
3. Wait for `d40501` on the response characteristic.
4. Write `8400` to the command characteristic.
5. Wait for a `d400xx` response. The documented trace is `d40001` then
   `d40003`. The tested unit sends `d40002`.

The app must accept any `d400xx` response as the second handshake step and must
log the raw response bytes.

### Commands

All commands are two bytes and use write without response.

| Code | Action | Notes |
|---|---|---|
| `8000` | Bass up | Relative step |
| `8001` | Bass down | Relative step |
| `8002` | Volume up | Relative step |
| `8003` | Volume down | Relative step |
| `8004` | Play or pause | Acts on the Bluetooth audio source |
| `8005` | Next track | Acts on the Bluetooth audio source |
| `8006` | Previous track | Acts on the Bluetooth audio source |
| `8101` | Select Bluetooth input | Speaker answers with `c101` |
| `8102` | Select AUX input | Speaker answers with `c102` |
| `8103` | Select USB input | Speaker answers with `c103` |
| `8200` | Start Bluetooth pairing | Speaker answers with `c200` |
| `8300` | Factory reset | Destructive command |
| `8405` | Handshake initiate | Sent once per connection |
| `8400` | Handshake acknowledge | Sent once per connection |
| `8500` | Unknown sound command | Has no observed effect |
| `8501` | Failure or disconnect chime | Speaker answers with `c503` |
| `8502` | Mode switch chime | Speaker answers with `c502` |
| `8503` | Connection chime | Speaker answers with `c501` |

### Responses

| Code | Meaning |
|---|---|
| `d40501` | Handshake initiate accepted |
| `d400xx` | Handshake acknowledge accepted |
| `c000` to `c006` | Confirmation for commands `8000` to `8006` |
| `c101` to `c103` | Confirmation for the three input commands |
| `c200` | Pairing confirmation |
| `c300` | Factory reset confirmation |
| `c500` to `c503` | Confirmation for sound commands |
| `cf04` | Speaker switched to Bluetooth input |
| `cf05` | Speaker switched to AUX input |
| `cf06` | Speaker switched to USB input |
| `cf0b` | Observed after `d40501`. Meaning is unknown |

The speaker sends the `cf04`, `cf05`, and `cf06` status updates only when the
source changes. The app must treat these updates as the authority for source
state.

### Limits and Gaps

- No known command sets volume or bass to an absolute value.
- The speaker accepts relative steps past the volume or bass limit and still
  replies with a confirmation. It plays a limit chime on the device, but sends
  no distinct response code for the limit.
- No known command queries volume, bass, source, firmware version, or battery.
- No known command queries the current audio link state of the Mac.
- Command confirmations prove that the speaker accepted a command. They do not
  prove that the audio path carries sound.
- The app cannot complete classic Bluetooth audio pairing over the BLE control
  link. Command `8200` only starts pairing mode on the speaker. The user
  completes pairing in macOS System Settings.

## Open Questions and Experiments

These experiments must run against the real speaker before the app claims
precise state.

| Question | Method | Effect on design |
|---|---|---|
| What is the step size and maximum for volume and bass? | Send repeated steps from a known minimum, count steps to the limit, and listen or measure output | Map steps to a display scale |
| Does the speaker report a limit when volume or bass reaches max? | Send repeated steps past the limit and compare response bytes | Confirmed on 2026-01-01: 20 `bass_up` commands all returned `c000`, including after the max chime. The firmware does not report clamping |
| Does the speaker report volume or bass changes from the physical controls? | Capture notifications while pressing speaker buttons | Decide whether the app can trust a live level |
| What does `cf0b` mean? | Compare traces across power state, source, and remote battery state | Parse or record as unknown |
| Do firmware versions differ in the handshake reply? | Capture handshake traces on more units | Keep tolerant `d400xx` handling |
| Does the speaker send unsolicited status updates? | Keep the control link open for ten minutes with no commands | Add notification handlers |
| Does input state persist across power cycles? | Switch to each source, power cycle, and observe with commands | Decide stale state rules |
| What happens when AUX and USB sources are absent? | Send each input command without a source and capture replies | Show source validity hints |
| Can control and Bluetooth audio links run at the same time? | Pair audio, connect control, and test commands | Confirm the two-link model |
| How fast can writes run without loss? | Send bursts with known spacing and count confirmations | Set command pacing and coalescing |

## State Model

The UI renders a snapshot of one speaker model. The BLE worker is the only
component that changes the real device. The state reducer applies protocol
events to the snapshot.

### Control link state

| State | Meaning | Next states |
|---|---|---|
| `PermissionDenied` | macOS denied Bluetooth access | User grants access and retries |
| `NoBluetooth` | No adapter or adapter is off | Adapter becomes available |
| `Scanning` | Looking for the control service | `RemoteOccupies`, `Connecting`, `Failed` |
| `RemoteOccupies` | The speaker is not advertising after a scan window | `Scanning` on retry |
| `Connecting` | BLE connection in progress | `Handshaking`, `Failed` |
| `Handshaking` | Running `8405` then `8400` | `Ready`, `Failed` |
| `Ready` | Handshake complete and link alive | `Reconnecting`, `Failed` |
| `Reconnecting` | Link dropped and the worker scans again | `Connecting`, `RemoteOccupies` |
| `Failed` | Connection or handshake error with a message | Retry starts `Scanning` |

### Speaker state

| Field | Type | Source of truth |
|---|---|---|
| `source` | `Option<InputSource>` | Input confirmation plus `cf04` to `cf06` |
| `source_pending` | `Option<InputSource>` | Command in flight, cleared on reply or timeout |
| `volume` | `Level` | Unknown at connect. Steps counted after confirmed commands |
| `bass` | `Level` | Unknown at connect. Steps counted after confirmed commands |
| `last_command` | `Option<Command>` | Most recent write |
| `last_error` | `Option<String>` | Worker error text |

A `Level` holds an optional value, a pending delta, and a confidence flag. The
app has three confidence values: `Unknown`, `EstimatedSinceConnect`, and
`Calibrated`. The UI must show the confidence. A percent value with
`Unknown` confidence is a design error.

### Audio route state

The macOS audio module reads the default output device and the Bluetooth audio
device list. The router state contains:

| Field | Meaning |
|---|---|
| `default_output` | Name and transport of the macOS default output |
| `z407_audio_present` | A Bluetooth audio device with the Z407 name exists |
| `z407_audio_connected` | The Z407 audio device is connected |
| `z407_is_default` | The Z407 audio device is the macOS output |

The app matches the audio device by name and vendor and product identifiers.
The BLE address and the classic audio address differ, so the app must not match
by address.

### Derived warnings

The reducer derives warnings from the speaker state and the audio route state.

| Condition | Warning |
|---|---|
| `source` is AUX or USB and `z407_is_default` is true | macOS sends audio over Bluetooth but the speaker plays the wired source |
| `source` is Bluetooth and `z407_audio_connected` is false | Speaker expects Bluetooth audio but the Mac has no audio link |
| `source` is Bluetooth and `z407_is_default` is false | Audio link exists but another output device is selected |
| `source` is unknown | Tell the user to select an input to establish state |
| `level` confidence is unknown | Show ticks or steps, not a percent |

## User Flows

### First run and connect

1. The app requests Bluetooth access on first launch.
2. The app scans for the control service and shows `Scanning`.
3. If no advertiser appears, the app shows `RemoteOccupies` with the hint to
   turn the original remote off.
4. On discovery, the app connects and performs the handshake.
5. The app shows `Ready` and keeps the control link open.
6. The app reads the macOS audio route and shows the audio state beside the
   control state.

### Reconnect

1. The worker detects a disconnect from the peripheral event stream.
2. The worker moves to `Reconnecting` and scans again with backoff.
3. The worker repeats the handshake after every new connection.
4. The app keeps the last known source only as a hint until a new status
   update arrives. It resets volume and bass confidence to `Unknown` at each
   new connection unless calibration proves that the speaker keeps its level
   and the app can observe it.

### Volume and bass

1. The user drags the dial or scrolls on the puck.
2. The UI converts motion into steps and sends `volume_up` or `volume_down`.
3. The command worker coalesces rapid steps and paces writes to the measured
   safe rate.
4. Each confirmation advances the estimated level.
5. If a confirmation times out, the app marks the level uncertain and stops
   counting that step. The app must not retry relative commands blindly.

Bass uses the same mechanism with a mode switch on the puck. The mode switch
changes which level the dial controls.

### Input switch

1. The user selects Bluetooth, AUX, or USB.
2. The app sends `8101`, `8102`, or `8103` and marks the source pending.
3. The app clears pending on the matching `c1xx` confirmation or a `cf0x`
   status update.
4. The app updates `source` only from `cf04`, `cf05`, `cf06`, or a confirmed
   command when no status update follows.

### Bluetooth pairing

1. The user selects the pairing action.
2. The app sends `8200` and explains that pairing mode is active.
3. The app shows the current macOS Bluetooth audio state and a button that opens
   the Bluetooth settings pane.
4. The user pairs in macOS and selects the Z407 as the output device.
5. The user selects Bluetooth source in the app, or the app offers it as the
   next step.

### Destructive and diagnostic actions

Factory reset (`8300`) requires a held press or a typed confirmation. Test
chimes (`8501` to `8503`) live in a secondary panel. Unknown command `8500` lives
in a debug panel only.

The app writes a local diagnostic log. The log records connection events,
raw response bytes, command writes, timeouts, and audio route changes. The log
must not include audio content or personal data.

## Visual Design

The puck is the central object. State carries the design. A 3D dial can make
the app pleasant, but every state must remain readable without motion, without
color, and without the 3D effect.

| Element | State | Visual rule |
|---|---|---|
| Outer ring | Control link ready | Solid ring in the ready color |
| Outer ring | Scanning or reconnecting | Slow pulse with a text state label |
| Outer ring | Remote occupies or failure | Broken ring and an icon with text |
| Dial face | Volume unknown | Tick marks with no filled arc and the label `Unknown` |
| Dial face | Volume estimated | Filled arc with a segmented edge and the label `Estimated` |
| Dial face | Volume calibrated | Continuous filled arc with percent text |
| Dial face | Command pending | Leading edge glows until confirmation or timeout |
| Inner ring | Bass level | Same confidence rules as volume |
| Base plate | Source | Three labeled input positions with the active position lit |
| Side rail | Audio route | Shows the macOS output device and link type |
| Banner | Source and audio mismatch | Plain text warning with one action hint |

The app must follow macOS reduced motion settings. Pulse and glow effects turn
into static state marks when reduced motion is active. Color is never the only
difference between states.

The main window is a small floating window without a title bar. It stays above
normal windows by default and has a pin control to disable that behavior. A
menu bar item can open or hide the window in a later milestone. Keyboard
controls cover volume, bass, play or pause, and input selection.

## Architecture

### Modules

| Module | Responsibility |
|---|---|
| `protocol.rs` | UUIDs, command bytes, response parsing, pure codec |
| `state.rs` | UI snapshot, reducer, confidence rules, derived warnings |
| `ble.rs` or `ble/` | Tokio worker, btleplug adapter, scan, connect, handshake, command queue, reconnect |
| `audio.rs` | CoreAudio and Bluetooth audio route inspection |
| `app.rs` | GPUI view, input handling, intent dispatch |
| `diagnostics.rs` | Local rolling log for protocol traces |

Start with one crate and these modules. Split the BLE worker into a library
crate when tests or a command line tool need it.

### Concurrency

The GPUI foreground thread owns the view state. The Tokio runtime owns the BLE
worker and the audio watcher.

The view sends intents to the worker through one bounded channel. The worker
sends events to the view through one channel. The view applies events in its
reducer and calls `cx.notify()`.

The BLE worker is the only component that opens a peripheral connection. It
handles one connection at a time. It discovers services after connect and
checks that the command and response characteristics exist. It subscribes to
notifications before the handshake.

The command queue keeps a net step count for volume and bass. Opposite steps
cancel before they reach the speaker, so a fast drag down and back up does not
replay stale steps. The worker sends one command at a time and waits for its
confirmation or timeout before it drains the next command. Relative steps have
a bound of 60 in each direction and discrete commands have a bound of 16. The
queue never drops handshake writes.

### Reconnect rules

The worker uses bounded backoff from one second to ten seconds. An explicit
discovery timeout of about eight seconds matches the measured advertising
window. The worker treats a missing advertiser as either out of range or
occupied by another remote and reports both options.

### Persistence

The app stores window position, pin state, dial sensitivity, and calibration
results in a local configuration file. The app must not restore volume or bass
values as confirmed device state at launch. Those values stay `Unknown` until
new evidence arrives.

### macOS integration

The app reads the default output device and the Bluetooth audio device list
through CoreAudio. A small Objective-C bridge or `objc2` calls read this data.
The module is read-only for the MVP. Changing the system output device is a
later feature.

The packaged app needs an `Info.plist` with
`NSBluetoothAlwaysUsageDescription`. Development builds get Bluetooth access
through the terminal privacy entry. The app also needs a stable bundle
identifier for TCC permissions.

## Testing

Unit tests cover command bytes, response parsing, reducer transitions, and
warning derivation.

Transport tests use a mock BLE transport. The mock replays recorded traces,
including the `d40002` handshake, `cf0b`, timeouts, disconnects during the
handshake, and writes without confirmations.

Hardware tests use a manual checklist with the real speaker. Each run records
a diagnostic log. The checklist covers discovery with the remote on and off,
every command, each input, disconnects, sleep and wake, pairing, and a factory
reset on a test unit only.

## Milestones

### M0: Bootstrap

- Cargo package, GPUI window, state placeholder, protocol constants, spec.
- Acceptance: `cargo build` passes and `cargo run` opens the static window.

### M1: Control core

- BLE worker with scan, connect, handshake, notification parsing, command
  send, and disconnect handling.
- Reducer with tests and a debug panel in the window.
- Acceptance: the app connects, shows `Ready`, switches inputs, changes
  volume, and reconnects after the speaker power cycles.

### M2: Usable puck

- Dial interaction for volume and bass, pending and confirmation feedback,
  input buttons, unknown and estimated level visuals.
- Acceptance: a user controls volume, bass, and source without the original
  remote. The UI never shows a precise level as confirmed without evidence.

### M3: Audio route and pairing

- CoreAudio route inspection, mismatch warnings, pairing guidance, pin and
  floating window behavior, keyboard controls.
- Acceptance: the app explains the AUX and Bluetooth routing problem before
  the user reports no sound. Pairing flow guides the user through macOS.

### M4: Calibration and polish

- Calibration results for volume and bass, 3D dial polish, reduced motion and
  accessibility pass, app bundle with signing and notarization.
- Acceptance: calibrated levels match the speaker, all states remain legible
  in a monochrome reduced motion mode, and the app runs from a signed bundle.

## Non-Goals

- Streaming or routing audio through the app.
- Replacing macOS media keys or the system audio stack.
- Firmware flashing or protocol changes on the speaker.
- Multiple speakers or multiple remotes at once.
- Windows and Linux builds in the first release.
- Exact volume or bass readback unless an experiment finds a firmware command
  that provides it.
