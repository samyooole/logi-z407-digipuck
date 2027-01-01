//! GPUI view for the digital puck.

use std::collections::VecDeque;

use gpui::{
    Bounds, ClickEvent, Context, FocusHandle, FontWeight, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Path, PathBuilder, Pixels, Point, Render, Rgba,
    ScrollDelta, ScrollWheelEvent, Window, canvas, div, point, prelude::*, px, rgb,
};
use logi_z407_digipuck::audio::{AudioRoute, spawn_audio_watcher};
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

const FONT_UI: &str = "Avenir Next";
const FONT_MONO: &str = "Menlo";

const COLOR_BG: u32 = 0x090c11;
const COLOR_PANEL: u32 = 0x121722;
const COLOR_PANEL_DEEP: u32 = 0x0b0f17;
const COLOR_BORDER: u32 = 0x232c3c;
const COLOR_TEXT: u32 = 0xf2f5fa;
const COLOR_MUTED: u32 = 0x7f8da4;
const COLOR_DIM: u32 = 0x536078;
const COLOR_VOLUME: u32 = 0x5aa9ff;
const COLOR_BASS: u32 = 0xff7ad9;
const COLOR_GOOD: u32 = 0x39d98a;
const COLOR_WARN: u32 = 0xffb020;
const COLOR_BAD: u32 = 0xff5d5d;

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

    fn accent(self) -> Rgba {
        match self {
            Self::Volume => rgb(COLOR_VOLUME),
            Self::Bass => rgb(COLOR_BASS),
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
    show_debug: bool,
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
            show_debug: false,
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

    fn send_intent(&mut self, intent: WorkerIntent) {
        let _ = self.intents.send(intent);
    }

    fn send_command(&mut self, command: Command) {
        if self.state.connection == ConnectionState::Ready {
            self.send_intent(WorkerIntent::Command(command));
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

    fn on_log_toggle(&mut self, _event: &ClickEvent, _window: &mut Window, cx: &mut Context<Self>) {
        self.show_debug = !self.show_debug;
        cx.notify();
    }
}

fn with_alpha(mut color: Rgba, alpha: f32) -> Rgba {
    color.a = alpha;
    color
}

fn status_color(state: ConnectionState) -> Rgba {
    match state {
        ConnectionState::Ready => rgb(COLOR_GOOD),
        ConnectionState::Scanning
        | ConnectionState::Connecting
        | ConnectionState::Handshaking
        | ConnectionState::Reconnecting => rgb(COLOR_VOLUME),
        ConnectionState::RemoteConnected => rgb(COLOR_WARN),
        ConnectionState::Disconnected => rgb(COLOR_DIM),
        ConnectionState::NoBluetooth
        | ConnectionState::PermissionDenied
        | ConnectionState::Failed => rgb(COLOR_BAD),
    }
}

fn section_label(text: &'static str) -> impl IntoElement {
    div()
        .font_family(FONT_MONO)
        .text_xs()
        .text_color(rgb(COLOR_MUTED))
        .child(text)
}

fn pill_button(
    cx: &mut Context<DigipuckApp>,
    id: &'static str,
    label: &'static str,
    command: Command,
    enabled: bool,
    active: bool,
    pending: bool,
) -> impl IntoElement {
    let border_color = if pending {
        rgb(COLOR_WARN)
    } else if active {
        rgb(COLOR_GOOD)
    } else {
        rgb(COLOR_BORDER)
    };
    let background = if active {
        rgb(0x163329)
    } else if pending {
        rgb(0x3a2c12)
    } else {
        rgb(0x18202e)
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
        .font_family(FONT_UI)
        .font_weight(FontWeight::MEDIUM)
        .text_sm()
        .text_color(rgb(COLOR_TEXT))
        .child(label.to_string());

    if enabled {
        button
            .bg(background)
            .hover(|style| style.bg(rgb(0x253148)))
            .on_click(cx.listener(
                move |this: &mut DigipuckApp, _: &ClickEvent, _: &mut Window, cx| {
                    this.send_command(command);
                    cx.notify();
                },
            ))
    } else {
        button.bg(rgb(0x11151d)).opacity(0.38)
    }
}

fn mode_button(
    cx: &mut Context<DigipuckApp>,
    id: &'static str,
    label: &'static str,
    mode: DialMode,
    active: bool,
) -> impl IntoElement {
    let accent = mode.accent();
    div()
        .id(id)
        .flex()
        .flex_1()
        .items_center()
        .justify_center()
        .p_2()
        .rounded_md()
        .border_1()
        .border_color(if active { accent } else { rgb(COLOR_BORDER) })
        .bg(if active {
            with_alpha(accent, 0.18)
        } else {
            rgb(0x18202e)
        })
        .hover(|style| style.bg(rgb(0x253148)))
        .font_family(FONT_UI)
        .font_weight(FontWeight::MEDIUM)
        .text_sm()
        .text_color(if active { accent } else { rgb(COLOR_MUTED) })
        .child(label.to_string())
        .on_click(cx.listener(
            move |this: &mut DigipuckApp, _: &ClickEvent, _: &mut Window, cx| {
                this.dial_mode = mode;
                cx.notify();
            },
        ))
}

fn connection_button(
    cx: &mut Context<DigipuckApp>,
    connection: ConnectionState,
) -> impl IntoElement {
    let (label, intent, enabled) = match connection {
        ConnectionState::Ready => ("Disconnect", WorkerIntent::Disconnect, true),
        ConnectionState::Disconnected => ("Connect", WorkerIntent::Reconnect, true),
        _ => ("Connecting", WorkerIntent::Reconnect, false),
    };
    let button = div()
        .id("connection_action")
        .flex()
        .items_center()
        .justify_center()
        .p_2()
        .rounded_md()
        .border_1()
        .border_color(if connection == ConnectionState::Disconnected {
            rgb(COLOR_VOLUME)
        } else {
            rgb(COLOR_BORDER)
        })
        .font_family(FONT_UI)
        .font_weight(FontWeight::MEDIUM)
        .text_sm()
        .text_color(rgb(COLOR_TEXT))
        .child(label);

    if enabled {
        button
            .bg(rgb(0x18202e))
            .hover(|style| style.bg(rgb(0x253148)))
            .on_click(cx.listener(
                move |this: &mut DigipuckApp, _: &ClickEvent, _: &mut Window, cx| {
                    this.send_intent(intent.clone());
                    cx.notify();
                },
            ))
    } else {
        button.bg(rgb(0x11151d)).opacity(0.45)
    }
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
        .border_color(if pinned {
            rgb(COLOR_GOOD)
        } else {
            rgb(COLOR_BORDER)
        })
        .bg(if pinned { rgb(0x163329) } else { rgb(0x18202e) })
        .hover(|style| style.bg(rgb(0x253148)))
        .font_family(FONT_UI)
        .font_weight(FontWeight::MEDIUM)
        .text_sm()
        .text_color(if pinned {
            rgb(COLOR_GOOD)
        } else {
            rgb(COLOR_MUTED)
        })
        .child(if pinned { "Pinned" } else { "Pin" })
        .on_click(cx.listener(DigipuckApp::on_pin_toggle))
}

fn log_button(cx: &mut Context<DigipuckApp>, open: bool) -> impl IntoElement {
    div()
        .id("log_toggle")
        .flex()
        .items_center()
        .justify_center()
        .p_2()
        .rounded_md()
        .border_1()
        .border_color(if open {
            rgb(COLOR_VOLUME)
        } else {
            rgb(COLOR_BORDER)
        })
        .bg(rgb(0x18202e))
        .hover(|style| style.bg(rgb(0x253148)))
        .font_family(FONT_MONO)
        .text_xs()
        .text_color(if open {
            rgb(COLOR_VOLUME)
        } else {
            rgb(COLOR_MUTED)
        })
        .child("LOG")
        .on_click(cx.listener(DigipuckApp::on_log_toggle))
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
        .border_color(rgb(COLOR_BORDER))
        .bg(rgb(0x18202e))
        .hover(|style| style.bg(rgb(0x253148)))
        .font_family(FONT_UI)
        .font_weight(FontWeight::MEDIUM)
        .text_sm()
        .text_color(rgb(COLOR_TEXT))
        .child("Bluetooth settings")
        .on_click(cx.listener(DigipuckApp::on_open_bluetooth))
}

fn level_card(title: &'static str, level: Level, accent: Rgba) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .flex_1()
        .p_3()
        .rounded_md()
        .bg(rgb(COLOR_PANEL))
        .border_1()
        .border_color(rgb(COLOR_BORDER))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(div().size(px(8.0)).rounded_full().bg(accent))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_xs()
                        .text_color(rgb(COLOR_MUTED))
                        .child(title),
                ),
        )
        .child(
            div()
                .font_family(FONT_MONO)
                .text_lg()
                .text_color(rgb(COLOR_TEXT))
                .child(level.display_compact()),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .p_1()
                        .rounded_md()
                        .bg(rgb(0x1a2231))
                        .font_family(FONT_MONO)
                        .text_xs()
                        .text_color(rgb(COLOR_MUTED))
                        .child(level.confidence_label()),
                )
                .when(level.pending_delta != 0, |this| {
                    this.child(
                        div()
                            .font_family(FONT_MONO)
                            .text_xs()
                            .text_color(rgb(COLOR_WARN))
                            .child(format!("pending {:+}", level.pending_delta)),
                    )
                }),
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
                rgb(COLOR_WARN),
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
    let ring_radius = 114.0;
    let dim = rgb(0x1a2230);
    let ring_dim = rgb(0x232c3d);

    paint_arc(
        window,
        center,
        ring_radius,
        GAUGE_START_DEG,
        GAUGE_START_DEG + 360.0,
        2.5,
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
                2.5,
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
                2.5,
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
                2.5,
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
                2.5,
                ring_color,
                false,
            );
            paint_arc(
                window,
                center,
                ring_radius,
                90.0,
                210.0,
                2.5,
                ring_color,
                false,
            );
        }
        ConnectionState::Disconnected => {}
        ConnectionState::NoBluetooth
        | ConnectionState::PermissionDenied
        | ConnectionState::Failed => {
            paint_arc(
                window,
                center,
                ring_radius,
                -60.0,
                0.0,
                2.5,
                ring_color,
                false,
            );
            paint_arc(
                window,
                center,
                ring_radius,
                120.0,
                180.0,
                2.5,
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
        96.0,
        102.0,
        108.0,
        volume,
        rgb(COLOR_VOLUME),
        dim,
        volume_active,
    );
    paint_gauge(
        window,
        center,
        68.0,
        73.0,
        79.0,
        bass,
        rgb(COLOR_BASS),
        dim,
        bass_active,
    );
}

fn routing_dot(route: &AudioRoute) -> Rgba {
    if route.z407_audio_is_default {
        rgb(COLOR_GOOD)
    } else if route.z407_audio_connected {
        rgb(COLOR_WARN)
    } else {
        rgb(COLOR_DIM)
    }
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
        let show_debug = self.show_debug;
        let volume = self.state.volume;
        let bass = self.state.bass;
        let input = self.state.input;
        let pending_input = self.state.pending_input;
        let route = self.state.audio_route.clone();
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

        let source_selector = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .child(section_label("SOURCE"))
            .child(pill_button(
                cx,
                "input_bluetooth",
                "Bluetooth",
                Command::InputBluetooth,
                ready,
                is_active(InputSource::Bluetooth),
                is_pending(InputSource::Bluetooth),
            ))
            .child(pill_button(
                cx,
                "input_aux",
                "AUX",
                Command::InputAux,
                ready,
                is_active(InputSource::Aux),
                is_pending(InputSource::Aux),
            ))
            .child(pill_button(
                cx,
                "input_usb",
                "USB",
                Command::InputUsb,
                ready,
                is_active(InputSource::Usb),
                is_pending(InputSource::Usb),
            ));

        let mode_segment = div()
            .flex()
            .flex_row()
            .w_full()
            .gap_1()
            .child(mode_button(
                cx,
                "mode_volume",
                "Volume",
                DialMode::Volume,
                dial_mode == DialMode::Volume,
            ))
            .child(mode_button(
                cx,
                "mode_bass",
                "Bass",
                DialMode::Bass,
                dial_mode == DialMode::Bass,
            ));

        let puck = div()
            .id("dial")
            .relative()
            .size(px(240.0))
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
                            .font_family(FONT_MONO)
                            .text_xs()
                            .text_color(dial_mode.accent())
                            .child(dial_mode.label().to_uppercase()),
                    )
                    .child(
                        div()
                            .font_family(FONT_MONO)
                            .text_xl()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(COLOR_TEXT))
                            .child(selected_level.display_compact()),
                    )
                    .child(
                        div()
                            .font_family(FONT_MONO)
                            .text_xs()
                            .text_color(rgb(COLOR_MUTED))
                            .child(selected_level.confidence_label()),
                    )
                    .child(
                        div()
                            .font_family(FONT_MONO)
                            .text_xs()
                            .text_color(if selected_level.pending_delta == 0 {
                                rgb(COLOR_DIM)
                            } else {
                                rgb(COLOR_WARN)
                            })
                            .child(if selected_level.pending_delta == 0 {
                                "no pending steps".to_string()
                            } else {
                                format!("pending {:+}", selected_level.pending_delta)
                            }),
                    ),
            );

        let audio_panel = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded_md()
            .bg(rgb(COLOR_PANEL))
            .border_1()
            .border_color(rgb(COLOR_BORDER))
            .child(section_label("MAC AUDIO"))
            .child(
                div()
                    .font_family(FONT_UI)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_sm()
                    .text_color(rgb(COLOR_TEXT))
                    .child(route.default_label()),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(div().size(px(7.0)).rounded_full().bg(routing_dot(&route)))
                    .child(
                        div()
                            .font_family(FONT_MONO)
                            .text_xs()
                            .text_color(rgb(COLOR_MUTED))
                            .child(route.z407_label()),
                    ),
            )
            .child(bluetooth_button(cx));

        let side_panel = div()
            .flex()
            .flex_col()
            .flex_1()
            .gap_2()
            .child(section_label("DIAL TARGET"))
            .child(mode_segment)
            .child(audio_panel);

        let transport_row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .child(pill_button(
                cx,
                "previous",
                "Prev",
                Command::PreviousTrack,
                ready,
                false,
                false,
            ))
            .child(pill_button(
                cx,
                "play_pause",
                "Play / Pause",
                Command::PlayPause,
                ready,
                false,
                false,
            ))
            .child(pill_button(
                cx,
                "next",
                "Next",
                Command::NextTrack,
                ready,
                false,
                false,
            ))
            .child(div().flex_1())
            .child(pill_button(
                cx,
                "sound_connect",
                "Chime",
                Command::SoundConnect,
                ready,
                false,
                false,
            ))
            .child(pill_button(
                cx,
                "pair",
                "Pair",
                Command::PairBluetooth,
                ready,
                false,
                false,
            ));

        let log_lines: Vec<String> = self.log.iter().take(14).cloned().collect();

        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .gap_3()
            .bg(rgb(COLOR_BG))
            .text_color(rgb(COLOR_TEXT))
            .font_family(FONT_UI)
            .p_5()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .font_family(FONT_UI)
                                            .font_weight(FontWeight::BOLD)
                                            .text_2xl()
                                            .child("Logi Z407"),
                                    )
                                    .child(
                                        div()
                                            .font_family(FONT_MONO)
                                            .text_xs()
                                            .text_color(rgb(COLOR_VOLUME))
                                            .child("DIGIPUCK"),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(log_button(cx, show_debug))
                                    .child(pin_button(cx, pinned)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .justify_between()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .size(px(9.0))
                                            .rounded_full()
                                            .bg(status_color(connection)),
                                    )
                                    .child(
                                        div()
                                            .font_family(FONT_UI)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_lg()
                                            .child(connection.label()),
                                    )
                                    .child(connection_button(cx, connection)),
                            )
                            .child(source_selector),
                    )
                    .when(
                        !detail.is_empty() && connection != ConnectionState::Ready,
                        |this| {
                            this.child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_xs()
                                    .text_color(rgb(COLOR_MUTED))
                                    .child(detail.clone()),
                            )
                        },
                    ),
            )
            .when(!warnings.is_empty(), |this| {
                this.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .p_3()
                        .rounded_md()
                        .bg(rgb(0x33260f))
                        .border_1()
                        .border_color(rgb(COLOR_WARN))
                        .child(section_label("ROUTING"))
                        .children(warnings.into_iter().map(|warning| {
                            div()
                                .font_family(FONT_UI)
                                .text_sm()
                                .text_color(rgb(0xffe0a3))
                                .child(warning)
                        })),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_4()
                    .child(puck)
                    .child(side_panel),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .child(level_card("VOLUME", volume, rgb(COLOR_VOLUME)))
                    .child(level_card("BASS", bass, rgb(COLOR_BASS))),
            )
            .child(transport_row)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .font_family(FONT_MONO)
                            .text_xs()
                            .text_color(rgb(COLOR_DIM))
                            .child("ARROWS step / TAB dial / SPACE play / 1 2 3 source"),
                    )
                    .child(
                        div()
                            .font_family(FONT_MONO)
                            .text_xs()
                            .text_color(rgb(COLOR_DIM))
                            .child(format!("last: {last}")),
                    ),
            )
            .when(show_debug, |this| {
                this.child(
                    div()
                        .absolute()
                        .left(px(20.0))
                        .right(px(20.0))
                        .bottom(px(20.0))
                        .flex()
                        .flex_col()
                        .gap_1()
                        .p_4()
                        .rounded_md()
                        .bg(rgb(COLOR_PANEL_DEEP))
                        .border_1()
                        .border_color(rgb(0x35445c))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .justify_between()
                                .items_center()
                                .child(section_label("DEBUG LOG"))
                                .child(
                                    div()
                                        .id("close_log")
                                        .p_1()
                                        .font_family(FONT_MONO)
                                        .text_xs()
                                        .text_color(rgb(COLOR_VOLUME))
                                        .child("CLOSE")
                                        .on_click(cx.listener(Self::on_log_toggle)),
                                ),
                        )
                        .children(log_lines.into_iter().map(|line| {
                            div()
                                .font_family(FONT_MONO)
                                .text_xs()
                                .text_color(rgb(COLOR_MUTED))
                                .child(line)
                        })),
                )
            })
    }
}
