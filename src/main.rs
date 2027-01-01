mod app;

use gpui::{
    App, AppContext, Application, Bounds, TitlebarOptions, WindowBounds, WindowOptions, point, px,
    size,
};
use logi_z407_digipuck::macos;

use crate::app::DigipuckApp;

fn main() {
    Application::new().run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(520.0), px(900.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Logi Z407 Digipuck".into()),
                    appears_transparent: true,
                    traffic_light_position: Some(point(px(444.0), px(16.0))),
                }),
                is_resizable: false,
                ..Default::default()
            },
            |window, cx| {
                let view = cx.new(|cx| DigipuckApp::new(cx));
                window.focus(&view.read(cx).focus_handle());
                view
            },
        )
        .expect("failed to open the digipuck window");
        macos::set_window_floating(true);
        cx.activate(true);
    });
}
