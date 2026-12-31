//! Smooth scrolling on fast screens. On Linux two limits keep a web page at about 60 frames a
//! second, out of step with the screen, so on a 144 Hz screen scrolling stutters:
//!
//! 1. WebKit divides the refresh rate until it is near 60.
//! 2. GTK 3 does not follow the screen when a window is drawn by the graphics card, as WebKit's
//!    is. It waits for a 60 Hz timer instead. See `gdk_frame_clock_paint_idle` in its source.

use gtk::{
    gdk::{
        self,
        ffi::{
            GdkWindow, gdk_window_freeze_toplevel_updates_libgtk_only as hold,
            gdk_window_set_invalidate_handler,
            gdk_window_thaw_toplevel_updates_libgtk_only as release,
        },
    },
    glib,
    prelude::*,
};
use std::{cell::Cell, ffi::CStr, rc::Rc, time::Duration};
use webkit2gtk::{WebView, WebViewExt};
use webkit2gtk_sys as webkit;

pub fn follow_screen(view: &WebView) {
    lift_webkit_limit(view);
    // Only Wayland has the second limit.
    if view.display().type_().name() == "GdkWaylandDisplay"
        && let Some(window) = view.toplevel().and_then(|toplevel| toplevel.window())
    {
        lift_gtk_limit(view, window);
    }
}

fn lift_webkit_limit(view: &WebView) {
    let Some(settings) = WebViewExt::settings(view) else {
        return;
    };
    // SAFETY: the list is owned here and freed once. Its features are only used before that.
    unsafe {
        let features = webkit::webkit_settings_get_all_features();
        for index in 0..webkit::webkit_feature_list_get_length(features) {
            let feature = webkit::webkit_feature_list_get(features, index);
            let name = CStr::from_ptr(webkit::webkit_feature_get_identifier(feature));
            if name == c"PreferPageRenderingUpdatesNear60FPS" {
                webkit::webkit_settings_set_feature_enabled(settings.as_ptr(), feature, 0);
            }
        }
        webkit::webkit_feature_list_unref(features);
    }
}

/// A screen this slow, in thousandths of a hertz, is fine with GTK's own timer.
const SLOW_SCREEN: i32 = 75_000;

/// How long after a frame the page may still be moving, in microseconds. A touchpad reports less
/// often than a fast screen draws, so a frame can pass with nothing new in the middle of a scroll.
const STILL_MOVING: i64 = 100_000;

/// The hold on the window after a frame. See [`lift_gtk_limit`].
struct Hold {
    /// Ends the hold, if nothing else does before.
    timeout: glib::SourceId,
    /// When the next frame may start, on GLib's clock, in microseconds.
    next_frame: i64,
}

thread_local! {
    static HOLD: Cell<Option<Hold>> = const { Cell::new(None) };
}

/// GTK starts its timer at the end of a frame, unless updates are on hold then. So while the page
/// is moving, hold them after each frame, until the page has something new to draw and the screen
/// can show it. WebKit follows the screen, so the frames then do too.
///
/// Mouse moves also wait during a hold, so it ends after two frames at the latest. GTK then runs an
/// empty frame, and the next hold starts.
fn lift_gtk_limit(view: &WebView, window: gdk::Window) {
    let Some(clock) = window.frame_clock() else {
        return;
    };
    // SAFETY: the handler has the type GTK expects and lives as long as the program.
    unsafe { gdk_window_set_invalidate_handler(window.as_ptr(), Some(on_new_content)) };
    let drawn_at = Rc::new(Cell::new(0));
    let draws = drawn_at.clone();
    view.connect_draw(move |_, _| {
        draws.set(glib::monotonic_time());
        glib::Propagation::Proceed
    });
    clock.connect_after_paint(move |_| {
        let start = drawn_at.get();
        if glib::monotonic_time() - start > STILL_MOVING {
            return;
        }
        let rate = window
            .display()
            .monitor_at_window(&window)
            .map_or(0, |monitor| monitor.refresh_rate());
        if rate < SLOW_SCREEN {
            return;
        }
        let frame = 1_000_000_000 / i64::from(rate);
        // SAFETY: on the main thread. Each hold is released once, by whoever takes `HOLD`.
        unsafe { hold(window.as_ptr()) };
        HOLD.set(Some(Hold {
            timeout: release_in(2 * frame, &window),
            // A little early, so that a frame never misses its turn by a hair.
            next_frame: start + frame * 9 / 10,
        }));
    });
}

fn release_in(microseconds: i64, window: &gdk::Window) -> glib::SourceId {
    let window = window.clone();
    let time = Duration::from_micros(microseconds.max(0) as u64);
    glib::timeout_add_local_full(time, glib::Priority::HIGH, move || {
        if HOLD.take().is_some() {
            unsafe { release(window.as_ptr()) };
        }
        glib::ControlFlow::Break
    })
}

unsafe extern "C" fn on_new_content(
    window: *mut GdkWindow,
    _: *mut gtk::cairo::ffi::cairo_region_t,
) {
    let Some(Hold {
        timeout,
        next_frame,
    }) = HOLD.take()
    else {
        return;
    };
    timeout.remove();
    let early = next_frame - glib::monotonic_time();
    if early <= 0 {
        unsafe { release(window) };
    } else {
        let window: gdk::Window = unsafe { glib::translate::from_glib_none(window) };
        let timeout = release_in(early, &window);
        HOLD.set(Some(Hold {
            timeout,
            next_frame,
        }));
    }
}
