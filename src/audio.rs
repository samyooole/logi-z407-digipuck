//! Read-only view of the macOS audio route.
//!
//! The app checks the default output device and looks for the Z407 Bluetooth
//! audio device in the CoreAudio device list.

#![allow(unsafe_op_in_unsafe_fn)]

use std::thread;
use std::time::Duration;

use crate::ble::WorkerEvent;

/// A snapshot of the macOS audio route.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AudioRoute {
    pub default_output_name: Option<String>,
    pub default_transport: Option<String>,
    pub z407_audio_connected: bool,
    pub z407_audio_is_default: bool,
}

impl AudioRoute {
    pub fn default_label(&self) -> String {
        match (&self.default_output_name, &self.default_transport) {
            (Some(name), Some(transport)) => format!("{name} ({transport})"),
            (Some(name), None) => name.clone(),
            (None, _) => "Unknown".to_string(),
        }
    }

    pub fn z407_label(&self) -> &'static str {
        if self.z407_audio_is_default {
            "Connected and selected as output"
        } else if self.z407_audio_connected {
            "Connected, but another output is selected"
        } else {
            "Not found"
        }
    }
}

/// Start a background thread that sends route changes to the app.
pub fn spawn_audio_watcher(event_tx: tokio::sync::mpsc::UnboundedSender<WorkerEvent>) {
    // The worker uses a Tokio channel. Bridge from this plain thread with a
    // small local loop and `blocking_send`.
    thread::spawn(move || {
        let mut last: Option<AudioRoute> = None;
        loop {
            let route = current_route();
            if last.as_ref() != Some(&route) {
                let event = WorkerEvent::AudioRoute(route.clone());
                if event_tx.send(event).is_err() {
                    break;
                }
                last = Some(route);
            }
            thread::sleep(Duration::from_secs(1));
        }
    });
}

/// Read the current default output and Z407 audio device state.
pub fn current_route() -> AudioRoute {
    platform::current_route()
}

#[cfg(target_os = "macos")]
mod platform {
    use std::ffi::{CStr, c_void};
    use std::mem::MaybeUninit;
    use std::ptr;

    use super::AudioRoute;

    type AudioObjectID = u32;
    type OsStatus = i32;
    type CfStringRef = *const c_void;

    #[repr(C)]
    struct AudioObjectPropertyAddress {
        selector: u32,
        scope: u32,
        element: u32,
    }

    const fn fourcc(value: &[u8; 4]) -> u32 {
        u32::from_be_bytes(*value)
    }

    const SYSTEM_OBJECT: AudioObjectID = 1;
    const SCOPE_GLOBAL: u32 = fourcc(b"glob");
    const ELEMENT_MAIN: u32 = 0;
    const SELECTOR_DEFAULT_OUTPUT: u32 = fourcc(b"dOut");
    const SELECTOR_DEVICES: u32 = fourcc(b"dev#");
    const SELECTOR_NAME: u32 = fourcc(b"lnam");
    const SELECTOR_TRANSPORT: u32 = fourcc(b"tran");
    const SELECTOR_ALIVE: u32 = fourcc(b"livn");
    const CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;

    const TRANSPORT_BLUETOOTH: u32 = fourcc(b"blue");
    const TRANSPORT_BLUETOOTH_LE: u32 = fourcc(b"blea");
    const TRANSPORT_BUILT_IN: u32 = fourcc(b"bltn");
    const TRANSPORT_HDMI: u32 = fourcc(b"hdmi");
    const TRANSPORT_USB: u32 = fourcc(b"usb ");
    const TRANSPORT_AGGREGATE: u32 = fourcc(b"grup");
    const TRANSPORT_VIRTUAL: u32 = fourcc(b"virt");
    const TRANSPORT_AIRPLAY: u32 = fourcc(b"airp");

    #[link(name = "CoreAudio", kind = "framework")]
    unsafe extern "C" {
        fn AudioObjectGetPropertyData(
            in_object_id: AudioObjectID,
            in_address: *const AudioObjectPropertyAddress,
            in_qualifier_data_size: u32,
            in_qualifier_data: *const c_void,
            io_data_size: *mut u32,
            out_data: *mut c_void,
        ) -> OsStatus;

        fn AudioObjectGetPropertyDataSize(
            in_object_id: AudioObjectID,
            in_address: *const AudioObjectPropertyAddress,
            in_qualifier_data_size: u32,
            in_qualifier_data: *const c_void,
            out_data_size: *mut u32,
        ) -> OsStatus;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFStringGetLength(the_string: CfStringRef) -> isize;
        fn CFStringGetMaximumSizeForEncoding(length: isize, encoding: u32) -> isize;
        fn CFStringGetCString(
            the_string: CfStringRef,
            buffer: *mut i8,
            buffer_size: isize,
            encoding: u32,
        ) -> u8;
        fn CFRelease(cf: *const c_void);
    }

    fn address(selector: u32) -> AudioObjectPropertyAddress {
        AudioObjectPropertyAddress {
            selector,
            scope: SCOPE_GLOBAL,
            element: ELEMENT_MAIN,
        }
    }

    unsafe fn get_property<T: Copy>(object_id: AudioObjectID, selector: u32) -> Option<T> {
        let address = address(selector);
        let mut data = MaybeUninit::<T>::uninit();
        let mut size = std::mem::size_of::<T>() as u32;
        let status = AudioObjectGetPropertyData(
            object_id,
            &address,
            0,
            ptr::null(),
            &mut size,
            data.as_mut_ptr() as *mut c_void,
        );
        if status == 0 {
            Some(data.assume_init())
        } else {
            None
        }
    }

    unsafe fn device_ids() -> Vec<AudioObjectID> {
        let address = address(SELECTOR_DEVICES);
        let mut size = 0u32;
        let status =
            AudioObjectGetPropertyDataSize(SYSTEM_OBJECT, &address, 0, ptr::null(), &mut size);
        if status != 0 || size == 0 {
            return Vec::new();
        }
        let count = (size / std::mem::size_of::<AudioObjectID>() as u32) as usize;
        let mut ids = vec![0u32; count];
        let status = AudioObjectGetPropertyData(
            SYSTEM_OBJECT,
            &address,
            0,
            ptr::null(),
            &mut size,
            ids.as_mut_ptr() as *mut c_void,
        );
        if status == 0 { ids } else { Vec::new() }
    }

    unsafe fn device_name(device_id: AudioObjectID) -> Option<String> {
        let name: CfStringRef = get_property(device_id, SELECTOR_NAME)?;
        if name.is_null() {
            return None;
        }
        let length = CFStringGetLength(name);
        let max_size = CFStringGetMaximumSizeForEncoding(length, CF_STRING_ENCODING_UTF8);
        if max_size <= 0 {
            CFRelease(name);
            return None;
        }
        let mut buffer = vec![0i8; (max_size + 1) as usize];
        let ok = CFStringGetCString(
            name,
            buffer.as_mut_ptr(),
            buffer.len() as isize,
            CF_STRING_ENCODING_UTF8,
        );
        CFRelease(name);
        if ok == 0 {
            return None;
        }
        let text = CStr::from_ptr(buffer.as_ptr());
        Some(text.to_string_lossy().into_owned())
    }

    unsafe fn device_alive(device_id: AudioObjectID) -> bool {
        get_property::<u32>(device_id, SELECTOR_ALIVE)
            .map(|value| value != 0)
            .unwrap_or(true)
    }

    fn transport_label(transport: u32) -> String {
        match transport {
            TRANSPORT_BLUETOOTH => "Bluetooth",
            TRANSPORT_BLUETOOTH_LE => "Bluetooth LE",
            TRANSPORT_BUILT_IN => "Built-in",
            TRANSPORT_HDMI => "HDMI",
            TRANSPORT_USB => "USB",
            TRANSPORT_AGGREGATE => "Aggregate",
            TRANSPORT_VIRTUAL => "Virtual",
            TRANSPORT_AIRPLAY => "AirPlay",
            _ => "Other",
        }
        .to_string()
    }

    pub fn current_route() -> AudioRoute {
        unsafe {
            let default_id = get_property::<AudioObjectID>(SYSTEM_OBJECT, SELECTOR_DEFAULT_OUTPUT)
                .filter(|id| *id != 0);
            let default_output_name = default_id.and_then(|id| device_name(id));
            let default_transport = default_id
                .and_then(|id| get_property::<u32>(id, SELECTOR_TRANSPORT))
                .map(transport_label);

            let mut z407_audio_connected = false;
            let mut z407_audio_is_default = false;
            for id in device_ids() {
                let Some(name) = device_name(id) else {
                    continue;
                };
                if name.to_lowercase().contains("z407") && device_alive(id) {
                    z407_audio_connected = true;
                    if Some(id) == default_id {
                        z407_audio_is_default = true;
                    }
                }
            }

            AudioRoute {
                default_output_name,
                default_transport,
                z407_audio_connected,
                z407_audio_is_default,
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod platform {
    use super::AudioRoute;

    pub fn current_route() -> AudioRoute {
        AudioRoute::default()
    }
}
