mod app;

use gpui::{
    App, AppContext, Application, Bounds, TitlebarOptions, WindowBounds, WindowOptions, point, px,
    size,
};
use logi_z407_digipuck::macos;

use crate::app::DigipuckApp;

fn main() {
    Application::new().run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(560.0), px(760.0)), cx);
        let _window = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Logi Z407 Digipuck".into()),
                        appears_transparent: true,
                        traffic_light_position: Some(point(px(480.0), px(18.0))),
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
