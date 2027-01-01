//! Small macOS helpers for window level and System Settings.

/// Keep the digipuck window above normal windows when pinned.
pub fn set_window_floating(pinned: bool) {
    #[cfg(target_os = "macos")]
    platform::set_window_floating(pinned);
    #[cfg(not(target_os = "macos"))]
    let _ = pinned;
}

/// Open the Bluetooth pane in macOS System Settings.
pub fn open_bluetooth_settings() {
    let _ = std::process::Command::new("open")
        .arg("x-apple.systempreferences:com.apple.BluetoothSettings")
        .spawn();
}

#[cfg(target_os = "macos")]
mod platform {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSFloatingWindowLevel, NSNormalWindowLevel};

    pub fn set_window_floating(pinned: bool) {
        let Some(marker) = MainThreadMarker::new() else {
            return;
        };
        let app = NSApplication::sharedApplication(marker);
        let level = if pinned {
            NSFloatingWindowLevel
        } else {
            NSNormalWindowLevel
        };
        if let Some(window) = app
            .keyWindow()
            .or_else(|| app.mainWindow())
            .or_else(|| app.windows().iter().next())
        {
            window.setLevel(level);
        }
    }
}
