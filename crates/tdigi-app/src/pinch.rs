//! Touchpad pinch on Linux.
//!
//! WebKitGTK handles touchpad pinch gestures itself (GDK_TOUCHPAD_PINCH) and
//! zooms the whole page; the gesture never reaches page script as a wheel or
//! gesture event, and WebKitGTK has no setting to turn it off. Intercept those
//! events on the web view before WebKit sees them and forward the gesture to
//! the page, which zooms the waterfall around the pointer instead.

/// Pure routing decision, unit tested on every platform.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PinchForward {
    pub phase: i8,
    pub scale: f64,
    pub x: f64,
    pub y: f64,
}

/// Script evaluated in the page for one forwarded pinch event.
pub fn forward_script(event: PinchForward) -> String {
    let scale = if event.scale.is_finite() && event.scale > 0.0 {
        event.scale
    } else {
        1.0
    };
    format!(
        "window.__tdigiNativePinch&&window.__tdigiNativePinch({},{},{},{})",
        event.phase.clamp(0, 3),
        scale,
        event.x,
        event.y
    )
}

#[cfg(target_os = "linux")]
pub fn install(window: &tauri::WebviewWindow) {
    use gtk::glib::translate::ToGlibPtr;
    use gtk::prelude::*;

    let result = window.with_webview(|webview| {
        let view = webview.inner();
        view.connect_event(|view, event| {
            if event.event_type() != gtk::gdk::EventType::TouchpadPinch {
                return gtk::glib::Propagation::Proceed;
            }
            let Some(pinch) = event.downcast_ref::<gtk::gdk::EventTouchpadPinch>() else {
                return gtk::glib::Propagation::Stop;
            };
            // The phase field is not exposed by the gdk crate; read it from the event.
            let phase = unsafe {
                let ptr: *const gtk::gdk::ffi::GdkEventTouchpadPinch =
                    ToGlibPtr::<*const gtk::gdk::ffi::GdkEventTouchpadPinch>::to_glib_none(pinch).0;
                (*ptr).phase
            };
            let (x, y) = pinch.position();
            let script = forward_script(PinchForward {
                phase,
                scale: pinch.scale(),
                x,
                y,
            });
            use webkit2gtk::WebViewExt;
            view.evaluate_javascript(&script, None, None, None::<&gtk::gio::Cancellable>, |_| {});
            // Never let WebKitGTK apply its own page zoom.
            gtk::glib::Propagation::Stop
        });
    });
    if let Err(error) = result {
        eprintln!("TDIGI: could not install touchpad pinch handler: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forwards_phase_scale_and_position() {
        let script = forward_script(PinchForward {
            phase: 1,
            scale: 1.25,
            x: 300.5,
            y: 120.0,
        });
        assert_eq!(
            script,
            "window.__tdigiNativePinch&&window.__tdigiNativePinch(1,1.25,300.5,120)"
        );
    }

    #[test]
    fn sanitises_bad_scale_and_phase() {
        let script = forward_script(PinchForward {
            phase: 9,
            scale: f64::NAN,
            x: 0.0,
            y: 0.0,
        });
        assert_eq!(
            script,
            "window.__tdigiNativePinch&&window.__tdigiNativePinch(3,1,0,0)"
        );
        let script = forward_script(PinchForward {
            phase: 1,
            scale: 0.0,
            x: 1.0,
            y: 2.0,
        });
        assert!(script.ends_with("(1,1,1,2)"));
    }
}
