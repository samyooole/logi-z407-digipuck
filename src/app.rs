//! GPUI view for the digital puck.

use std::collections::VecDeque;

use gpui::{
    Bounds, ClickEvent, Context, FocusHandle, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Path, PathBuilder, Pixels, Point, Render, Rgba, ScrollDelta,
    ScrollWheelEvent, Window, canvas, div, point, prelude::*, px, rgb,
};
use logi_z407_digipuck::audio::spawn_audio_watcher;
use logi_z407_digipuck::ble::{WorkerEvent, WorkerIntent, spawn_worker};
use logi_z407_digipuck::macos;
use logi_z407_digipuck::protocol::{Command, InputSource};
use logi_z407_digipuck::state::{ConnectionState, Level, SpeakerState};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

const MAX_LOG_LINES: usize = 40;
const DIAL_PIXELS_PER_STEP: f32 = 18.0;
const SCROLL_PIXELS_PER_STEP: f32 = 50.0;
const MAX_STEPS_PER_EVENT: i32 = 10;
const MAX_GAUGE_STEPS: i32 = 10;
const DEGREES_PER_STEP: f32 = 13.0;
const GAUGE_START_DEG: f32 = -225.0;
const GAUGE_END_DEG: f32 = 45.0;
const GAUGE_CENTER_DEG: f32 = -90.0;
const GAUGE_TICKS: usize = 15;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DialMode {
    Volume,
    Bass,
}

impl DialMode {
    fn label(self) -> &'static str {
        match self {
            Self::Volume => "Volume",
            Self::Bass => "Bass",
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct DialDrag {
    last_y: f32,
    distance: f32,
    remainder: f32,
    mode: DialMode,
}

pub struct DigipuckApp {
    pub state: SpeakerState,
    intents: UnboundedSender<WorkerIntent>,
    log: VecDeque<String>,
    dial_mode: DialMode,
    dial_drag: Option<DialDrag>,
    scroll_remainder: f32,
    focus_handle: FocusHandle,
    pinned: bool,
    applied_initial_pin: bool,
}

impl DigipuckApp {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let (intent_tx, intent_rx) = unbounded_channel();
        let (event_tx, mut event_rx) = unbounded_channel();
        spawn_worker(intent_rx, event_tx.clone());
        spawn_audio_watcher(event_tx);

        cx.spawn(async move |this, cx| {
            while let Some(event) = event_rx.recv().await {
                this.update(cx, |app, cx| {
                    app.handle_event(event);
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();

        Self {
            state: SpeakerState::default(),
            intents: intent_tx,
            log: VecDeque::new(),
            dial_mode: DialMode::Volume,
            dial_drag: None,
            scroll_remainder: 0.0,
            focus_handle: cx.focus_handle(),
            pinned: true,
            applied_initial_pin: false,
        }
    }

    pub fn focus_handle(&self) -> FocusHandle {
        self.focus_handle.clone()
    }

    fn handle_event(&mut self, event: WorkerEvent) {
        self.push_log(event.summary());
        self.state.apply(event);
    }

    fn push_log(&mut self, line: String) {
        self.log.push_front(line);
        self.log.truncate(MAX_LOG_LINES);
    }

    fn send_command(&mut self, command: Command) {
        if self.state.connection == ConnectionState::Ready {
            let _ = self.intents.send(WorkerIntent::Command(command));
        }
    }

    fn send_dial_steps(&mut self, mode: DialMode, steps: i32) {
        if steps == 0 {
            return;
        }
        let up = steps > 0;
        let command = match (mode, up) {
            (DialMode::Volume, true) => Command::VolumeUp,
            (DialMode::Volume, false) => Command::VolumeDown,
            (DialMode::Bass, true) => Command::BassUp,
            (DialMode::Bass, false) => Command::BassDown,
        };
        for _ in 0..steps.abs() {
            self.send_command(command);
        }
    }

    fn on_dial_down(
        &mut self,
        event: &MouseDownEvent,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
        if self.state.connection != ConnectionState::Ready {
            return;
        }
        self.dial_drag = Some(DialDrag {
            last_y: f32::from(event.position.y),
            distance: 0.0,
            remainder: 0.0,
            mode: self.dial_mode,
        });
    }

    fn on_dial_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.pressed_button != Some(MouseButton::Left) {
            return;
        }
        let Some(drag) = self.dial_drag.as_mut() else {
            return;
        };
        let y = f32::from(event.position.y);
        let delta_y = drag.last_y - y;
        drag.last_y = y;
        drag.distance += delta_y.abs();
        drag.remainder += delta_y;
        let steps = (drag.remainder / DIAL_PIXELS_PER_STEP).trunc() as i32;
        if steps == 0 {
            return;
        }
        drag.remainder -= steps as f32 * DIAL_PIXELS_PER_STEP;
        let mode = drag.mode;
        self.send_dial_steps(mode, steps.clamp(-MAX_STEPS_PER_EVENT, MAX_STEPS_PER_EVENT));
        cx.notify();
    }

    fn on_dial_up(&mut self, _event: &MouseUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = self.dial_drag.take() else {
            return;
        };
        if drag.distance < 4.0 {
            self.send_command(Command::PlayPause);
        }
        cx.notify();
    }

    fn on_dial_scroll(
        &mut self,
        event: &ScrollWheelEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let amount = match event.delta {
            ScrollDelta::Pixels(delta) => f32::from(delta.y),
            ScrollDelta::Lines(delta) => delta.y * 20.0,
        };
        self.scroll_remainder += amount;
        let steps = (self.scroll_remainder / SCROLL_PIXELS_PER_STEP).trunc() as i32;
        if steps == 0 {
            return;
        }
        self.scroll_remainder -= steps as f32 * SCROLL_PIXELS_PER_STEP;
        self.send_dial_steps(
            self.dial_mode,
            steps.clamp(-MAX_STEPS_PER_EVENT, MAX_STEPS_PER_EVENT),
        );
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.state.connection != ConnectionState::Ready {
            return;
        }
        match event.keystroke.key.as_str() {
            "up" | "right" => self.send_dial_steps(self.dial_mode, 1),
            "down" | "left" => self.send_dial_steps(self.dial_mode, -1),
            "space" => self.send_command(Command::PlayPause),
            "tab" => {
                self.dial_mode = match self.dial_mode {
                    DialMode::Volume => DialMode::Bass,
                    DialMode::Bass => DialMode::Volume,
                }
            }
            "1" => self.send_command(Command::InputBluetooth),
            "2" => self.send_command(Command::InputAux),
            "3" => self.send_command(Command::InputUsb),
            _ => return,
        }
        cx.notify();
    }

    fn on_pin_toggle(&mut self, _event: &ClickEvent, _window: &mut Window, cx: &mut Context<Self>) {
        self.pinned = !self.pinned;
        macos::set_window_floating(self.pinned);
        self.push_log(if self.pinned {
            "Window pinned above other windows".to_string()
        } else {
            "Window pin disabled".to_string()
        });
        cx.notify();
    }

    fn on_open_bluetooth(
        &mut self,
        _event: &ClickEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        macos::open_bluetooth_settings();
        self.push_log("Opened macOS Bluetooth settings".to_string());
        cx.notify();
    }
}

fn with_alpha(mut color: Rgba, alpha: f32) -> Rgba {
    color.a = alpha;
    color
}

fn status_color(state: ConnectionState) -> Rgba {
    match state {
        ConnectionState::Ready => rgb(0x39d98a),
        ConnectionState::Scanning
        | ConnectionState::Connecting
        | ConnectionState::Handshaking
        | ConnectionState::Reconnecting => rgb(0x4da3ff),
        ConnectionState::RemoteConnected => rgb(0xffb020),
        ConnectionState::NoBluetooth
        | ConnectionState::PermissionDenied
        | ConnectionState::Failed => rgb(0xff5d5d),
    }
}

fn action_button(
    cx: &mut Context<DigipuckApp>,
    id: &'static str,
    label: &'static str,
    command: Command,
    enabled: bool,
    active: bool,
    pending: bool,
) -> impl IntoElement {
    let border_color = if pending {
        rgb(0xffb020)
    } else if active {
        rgb(0x39d98a)
    } else {
        rgb(0x2a3140)
    };
    let background = if active {
        rgb(0x17352b)
    } else if pending {
        rgb(0x3a2c12)
    } else {
        rgb(0x1b2230)
    };

    let button = div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .p_2()
        .rounded_md()
        .border_1()
        .border_color(border_color)
        .child(label.to_string());

    if enabled {
        button
            .bg(background)
            .hover(|style| style.bg(rgb(0x263044)))
            .on_click(cx.listener(
                move |this: &mut DigipuckApp, _: &ClickEvent, _: &mut Window, cx| {
                    this.send_command(command);
                    cx.notify();
                },
            ))
    } else {
        button.bg(rgb(0x11151d)).opacity(0.4)
    }
}

fn mode_button(
    cx: &mut Context<DigipuckApp>,
    id: &'static str,
    label: &'static str,
    mode: DialMode,
    active: bool,
) -> impl IntoElement {
    let button = div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .p_2()
        .rounded_md()
        .border_1()
        .border_color(if active { rgb(0x4da3ff) } else { rgb(0x2a3140) })
        .bg(if active { rgb(0x162b45) } else { rgb(0x1b2230) })
        .hover(|style| style.bg(rgb(0x263044)))
        .child(label.to_string())
        .on_click(cx.listener(
            move |this: &mut DigipuckApp, _: &ClickEvent, _: &mut Window, cx| {
                this.dial_mode = mode;
                cx.notify();
            },
        ));
    button
}

fn pin_button(cx: &mut Context<DigipuckApp>, pinned: bool) -> impl IntoElement {
    div()
        .id("pin_toggle")
        .flex()
        .items_center()
        .justify_center()
        .p_2()
        .rounded_md()
        .border_1()
        .border_color(if pinned { rgb(0x39d98a) } else { rgb(0x2a3140) })
        .bg(if pinned { rgb(0x17352b) } else { rgb(0x1b2230) })
        .hover(|style| style.bg(rgb(0x263044)))
        .child(if pinned { "Pin: On" } else { "Pin: Off" })
        .on_click(cx.listener(DigipuckApp::on_pin_toggle))
}

fn bluetooth_button(cx: &mut Context<DigipuckApp>) -> impl IntoElement {
    div()
        .id("open_bluetooth")
        .flex()
        .items_center()
        .justify_center()
        .p_2()
        .rounded_md()
        .border_1()
        .border_color(rgb(0x2a3140))
        .bg(rgb(0x1b2230))
        .hover(|style| style.bg(rgb(0x263044)))
        .child("Open Bluetooth settings")
        .on_click(cx.listener(DigipuckApp::on_open_bluetooth))
}

fn level_block(title: &'static str, level: Level) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .flex_1()
        .p_3()
        .rounded_md()
        .bg(rgb(0x141923))
        .border_1()
        .border_color(rgb(0x2a3140))
        .child(div().text_color(rgb(0x9aa7bd)).child(title))
        .child(div().child(level.display()))
        .child(
            div()
                .text_color(rgb(0x9aa7bd))
                .child(level.confidence_label()),
        )
}

fn arc_path(
    center: Point<Pixels>,
    radius: f32,
    start_deg: f32,
    end_deg: f32,
    width: f32,
    dashed: bool,
) -> Option<Path<Pixels>> {
    if (end_deg - start_deg).abs() < 0.2 {
        return None;
    }
    let span = (end_deg - start_deg).abs();
    let steps = ((span / 4.0).ceil() as usize).max(2);
    let mut builder = PathBuilder::stroke(px(width));
    if dashed {
        builder = builder.dash_array(&[px(4.0), px(4.0)]);
    }
    for index in 0..=steps {
        let t = index as f32 / steps as f32;
        let angle = (start_deg + (end_deg - start_deg) * t).to_radians();
        let position = point(
            center.x + px(radius * angle.cos()),
            center.y + px(radius * angle.sin()),
        );
        if index == 0 {
            builder.move_to(position);
        } else {
            builder.line_to(position);
        }
    }
    builder.build().ok()
}

fn paint_arc(
    window: &mut Window,
    center: Point<Pixels>,
    radius: f32,
    start_deg: f32,
    end_deg: f32,
    width: f32,
    color: Rgba,
    dashed: bool,
) {
    if let Some(path) = arc_path(center, radius, start_deg, end_deg, width, dashed) {
        window.paint_path(path, color);
    }
}

fn paint_ticks(
    window: &mut Window,
    center: Point<Pixels>,
    inner_radius: f32,
    outer_radius: f32,
    color: Rgba,
) {
    let mut builder = PathBuilder::stroke(px(1.5));
    for index in 0..GAUGE_TICKS {
        let t = index as f32 / (GAUGE_TICKS - 1) as f32;
        let angle = (GAUGE_START_DEG + (GAUGE_END_DEG - GAUGE_START_DEG) * t).to_radians();
        let inner = point(
            center.x + px(inner_radius * angle.cos()),
            center.y + px(inner_radius * angle.sin()),
        );
        let outer = point(
            center.x + px(outer_radius * angle.cos()),
            center.y + px(outer_radius * angle.sin()),
        );
        builder.move_to(inner);
        builder.line_to(outer);
    }
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

fn paint_gauge(
    window: &mut Window,
    center: Point<Pixels>,
    radius: f32,
    tick_inner: f32,
    tick_outer: f32,
    level: Level,
    color: Rgba,
    dim_color: Rgba,
    active: bool,
) {
    paint_ticks(window, center, tick_inner, tick_outer, dim_color);
    paint_arc(
        window,
        center,
        radius,
        GAUGE_START_DEG,
        GAUGE_END_DEG,
        5.0,
        dim_color,
        false,
    );

    if let Some(steps) = level.steps {
        let clamped = steps.clamp(-MAX_GAUGE_STEPS, MAX_GAUGE_STEPS) as f32;
        let end = GAUGE_CENTER_DEG + clamped * DEGREES_PER_STEP;
        let stroke_color = if active {
            color
        } else {
            with_alpha(color, 0.55)
        };
        if (end - GAUGE_CENTER_DEG).abs() < 0.2 {
            paint_arc(
                window,
                center,
                radius,
                GAUGE_CENTER_DEG - 1.5,
                GAUGE_CENTER_DEG + 1.5,
                8.0,
                stroke_color,
                false,
            );
        } else {
            paint_arc(
                window,
                center,
                radius,
                GAUGE_CENTER_DEG,
                end,
                8.0,
                stroke_color,
                false,
            );
        }

        let pending = level.pending_delta.clamp(-MAX_GAUGE_STEPS, MAX_GAUGE_STEPS) as f32;
        if pending.abs() > 0.1 {
            let pending_end =
                (end + pending * DEGREES_PER_STEP).clamp(GAUGE_START_DEG, GAUGE_END_DEG);
            paint_arc(
                window,
                center,
                radius,
                end,
                pending_end,
                8.0,
                rgb(0xffb020),
                false,
            );
        }
    }

    if active {
        paint_arc(
            window,
            center,
            tick_inner - 2.0,
            GAUGE_START_DEG,
            GAUGE_END_DEG,
            1.0,
            with_alpha(color, 0.35),
            false,
        );
    }
}

fn paint_puck(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    connection: ConnectionState,
    dial_mode: DialMode,
    volume: Level,
    bass: Level,
) {
    let center = bounds.center();
    let ring_radius = 122.0;
    let dim = rgb(0x1c2433);
    let ring_dim = rgb(0x232c3d);

    paint_arc(
        window,
        center,
        ring_radius,
        GAUGE_START_DEG,
        GAUGE_START_DEG + 360.0,
        3.0,
        ring_dim,
        false,
    );

    let ring_color = status_color(connection);
    match connection {
        ConnectionState::Ready => {
            paint_arc(
                window,
                center,
                ring_radius,
                GAUGE_START_DEG,
                GAUGE_START_DEG + 360.0,
                3.0,
                ring_color,
                false,
            );
        }
        ConnectionState::Scanning | ConnectionState::Reconnecting => {
            paint_arc(
                window,
                center,
                ring_radius,
                -90.0,
                160.0,
                3.0,
                ring_color,
                true,
            );
        }
        ConnectionState::Connecting | ConnectionState::Handshaking => {
            paint_arc(
                window,
                center,
                ring_radius,
                -90.0,
                160.0,
                3.0,
                ring_color,
                false,
            );
        }
        ConnectionState::RemoteConnected => {
            paint_arc(
                window,
                center,
                ring_radius,
                -90.0,
                30.0,
                3.0,
                ring_color,
                false,
            );
            paint_arc(
                window,
                center,
                ring_radius,
                90.0,
                210.0,
                3.0,
                ring_color,
                false,
            );
        }
        ConnectionState::NoBluetooth
        | ConnectionState::PermissionDenied
        | ConnectionState::Failed => {
            paint_arc(
                window,
                center,
                ring_radius,
                -60.0,
                0.0,
                3.0,
                ring_color,
                false,
            );
            paint_arc(
                window,
                center,
                ring_radius,
                120.0,
                180.0,
                3.0,
                ring_color,
                false,
            );
        }
    }

    let volume_active = dial_mode == DialMode::Volume;
    let bass_active = dial_mode == DialMode::Bass;
    paint_gauge(
        window,
        center,
        102.0,
        109.0,
        116.0,
        volume,
        rgb(0x4da3ff),
        dim,
        volume_active,
    );
    paint_gauge(
        window,
        center,
        72.0,
        78.0,
        84.0,
        bass,
        rgb(0xff7ad9),
        dim,
        bass_active,
    );
}

impl Render for DigipuckApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.applied_initial_pin {
            self.applied_initial_pin = true;
            macos::set_window_floating(self.pinned);
        }
        let connection = self.state.connection;
        let ready = connection == ConnectionState::Ready;
        let dial_mode = self.dial_mode;
        let pinned = self.pinned;
        let volume = self.state.volume;
        let bass = self.state.bass;
        let input = self.state.input;
        let pending_input = self.state.pending_input;

        let input_label = input.map(|input| input.label()).unwrap_or("Unknown");
        let pending_input_label = pending_input
            .map(|input| format!(" (switching to {})", input.label()))
            .unwrap_or_default();
        let audio_output_label = self.state.audio_route.default_label();
        let z407_audio_label = self.state.audio_route.z407_label();
        let warnings = self.state.warnings();
        let last = self.state.last_command.unwrap_or("None");
        let detail = self
            .state
            .connection_detail
            .clone()
            .or_else(|| self.state.last_error.clone())
            .unwrap_or_default();

        let selected_level = match dial_mode {
            DialMode::Volume => volume,
            DialMode::Bass => bass,
        };

        let is_active = |target: InputSource| input == Some(target);
        let is_pending = |target: InputSource| pending_input == Some(target);

        let volume_row = div()
            .flex()
            .flex_row()
            .gap_2()
            .items_center()
            .child(div().w(px(70.0)).child("Volume"))
            .child(action_button(
                cx,
                "volume_down",
                "Vol -",
                Command::VolumeDown,
                ready,
                false,
                false,
            ))
            .child(action_button(
                cx,
                "volume_up",
                "Vol +",
                Command::VolumeUp,
                ready,
                false,
                false,
            ))
            .child(action_button(
                cx,
                "play_pause",
                "Play / Pause",
                Command::PlayPause,
                ready,
                false,
                false,
            ));

        let bass_row = div()
            .flex()
            .flex_row()
            .gap_2()
            .items_center()
            .child(div().w(px(70.0)).child("Bass"))
            .child(action_button(
                cx,
                "bass_down",
                "Bass -",
                Command::BassDown,
                ready,
                false,
                false,
            ))
            .child(action_button(
                cx,
                "bass_up",
                "Bass +",
                Command::BassUp,
                ready,
                false,
                false,
            ));

        let input_row = div()
            .flex()
            .flex_row()
            .gap_2()
            .items_center()
            .child(div().w(px(70.0)).child("Input"))
            .child(action_button(
                cx,
                "input_bluetooth",
                "Bluetooth",
                Command::InputBluetooth,
                ready,
                is_active(InputSource::Bluetooth),
                is_pending(InputSource::Bluetooth),
            ))
            .child(action_button(
                cx,
                "input_aux",
                "AUX",
                Command::InputAux,
                ready,
                is_active(InputSource::Aux),
                is_pending(InputSource::Aux),
            ))
            .child(action_button(
                cx,
                "input_usb",
                "USB",
                Command::InputUsb,
                ready,
                is_active(InputSource::Usb),
                is_pending(InputSource::Usb),
            ));

        let extra_row = div()
            .flex()
            .flex_row()
            .gap_2()
            .items_center()
            .child(div().w(px(70.0)).child("Other"))
            .child(action_button(
                cx,
                "previous",
                "Prev",
                Command::PreviousTrack,
                ready,
                false,
                false,
            ))
            .child(action_button(
                cx,
                "next",
                "Next",
                Command::NextTrack,
                ready,
                false,
                false,
            ))
            .child(action_button(
                cx,
                "pair",
                "Pair",
                Command::PairBluetooth,
                ready,
                false,
                false,
            ))
            .child(action_button(
                cx,
                "sound_connect",
                "Chime",
                Command::SoundConnect,
                ready,
                false,
                false,
            ));

        let mode_row = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(mode_button(
                cx,
                "mode_volume",
                "Dial: Volume",
                DialMode::Volume,
                dial_mode == DialMode::Volume,
            ))
            .child(mode_button(
                cx,
                "mode_bass",
                "Dial: Bass",
                DialMode::Bass,
                dial_mode == DialMode::Bass,
            ))
            .child(pin_button(cx, pinned))
            .child(bluetooth_button(cx));

        let puck = div()
            .id("dial")
            .relative()
            .size(px(260.0))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_dial_down))
            .on_mouse_move(cx.listener(Self::on_dial_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_dial_up))
            .on_scroll_wheel(cx.listener(Self::on_dial_scroll))
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| {
                        paint_puck(window, bounds, connection, dial_mode, volume, bass);
                    },
                )
                .size_full(),
            )
            .child(
                div()
                    .absolute()
                    .top(px(0.0))
                    .left(px(0.0))
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_1()
                    .child(
                        div()
                            .text_color(if dial_mode == DialMode::Volume {
                                rgb(0x4da3ff)
                            } else {
                                rgb(0xff7ad9)
                            })
                            .child(dial_mode.label()),
                    )
                    .child(div().text_xl().child(selected_level.display_compact()))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(0x9aa7bd))
                            .child(selected_level.confidence_label()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(if selected_level.pending_delta == 0 {
                                rgb(0x9aa7bd)
                            } else {
                                rgb(0xffb020)
                            })
                            .child(if selected_level.pending_delta == 0 {
                                "No pending steps".to_string()
                            } else {
                                format!("Pending {:+} steps", selected_level.pending_delta)
                            }),
                    ),
            );

        let log_lines: Vec<String> = self.log.iter().take(10).cloned().collect();

        div()
            .flex()
            .flex_col()
            .size_full()
            .gap_3()
            .bg(rgb(0x0b0d12))
            .text_color(rgb(0xf5f7fa))
            .p_5()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().text_xl().child("Logi Z407 Digipuck"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .size(px(10.0))
                                    .rounded_full()
                                    .bg(status_color(connection)),
                            )
                            .child(connection.label()),
                    )
                    .child(div().text_color(rgb(0x9aa7bd)).child(if detail.is_empty() {
                        " ".to_string()
                    } else {
                        detail
                    })),
            )
            .when(!warnings.is_empty(), |this| {
                this.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .p_3()
                        .rounded_md()
                        .bg(rgb(0x3a2c12))
                        .border_1()
                        .border_color(rgb(0xffb020))
                        .children(
                            warnings
                                .into_iter()
                                .map(|warning| div().text_color(rgb(0xffe0a3)).child(warning)),
                        ),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_center()
                    .gap_4()
                    .child(puck)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .w(px(180.0))
                            .child(mode_row)
                            .child(div().text_xs().text_color(rgb(0x9aa7bd)).child(
                                "Drag the puck up or down. Click to play or pause. Scroll to step. Keys: arrows step, Tab switches dial, Space plays, 1/2/3 selects input.",
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .child(level_block("Volume", volume))
                    .child(level_block("Bass", bass)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_3()
                    .rounded_md()
                    .bg(rgb(0x141923))
                    .border_1()
                    .border_color(rgb(0x2a3140))
                    .child(div().child(format!("Input: {input_label}{pending_input_label}")))
                    .child(div().child(format!("Audio output: {audio_output_label}")))
                    .child(div().child(format!("Z407 audio: {z407_audio_label}")))
                    .child(div().child(format!("Last command: {last}"))),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .rounded_md()
                    .bg(rgb(0x10151e))
                    .border_1()
                    .border_color(rgb(0x2a3140))
                    .child(div().text_color(rgb(0x9aa7bd)).child("Controls"))
                    .child(volume_row)
                    .child(bass_row)
                    .child(input_row)
                    .child(extra_row),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .flex_1()
                    .p_3()
                    .rounded_md()
                    .bg(rgb(0x080a0f))
                    .border_1()
                    .border_color(rgb(0x1c2230))
                    .child(div().text_color(rgb(0x9aa7bd)).child("Debug log"))
                    .children(
                        log_lines
                            .into_iter()
                            .map(|line| div().text_color(rgb(0x8fa0b8)).child(line)),
                    ),
            )
    }
}
