//! The main window. It is created hidden by the configuration and shown once
//! the core is ready, so a start into the tray never flashes a window.
//!
//! The size and place the user chose are stored in the settings and put back
//! the next time the window opens.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tauri::{AppHandle, LogicalPosition, LogicalSize, Manager, WebviewWindow};

use crate::app::Core;

pub const MAIN: &str = "main";

/// The configured minimum, so a remembered size cannot slip under it.
const MIN_WIDTH: f64 = 940.0;
const MIN_HEIGHT: f64 = 600.0;

static RESTORED: AtomicBool = AtomicBool::new(false);
static LAST_SAVE: AtomicU64 = AtomicU64::new(0);
static SAVE_WAITING: AtomicBool = AtomicBool::new(false);

pub fn show_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(MAIN) {
        restore_once(app, &window);
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

pub fn hide_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(MAIN) {
        let _ = window.hide();
    }
}

/// A minimized window still reports itself as visible, so both are checked.
pub fn main_visible(app: &AppHandle) -> bool {
    app.get_webview_window(MAIN).is_some_and(|window| {
        window.is_visible().unwrap_or(false) && !window.is_minimized().unwrap_or(false)
    })
}

/// Writes the current size. A drag writes once it has settled; closing writes at once.
pub fn remember(window: &WebviewWindow, immediate: bool) {
    if immediate {
        save(window);
        return;
    }
    let now = millis();
    let last = LAST_SAVE.load(Ordering::Relaxed);
    if now.saturating_sub(last) >= 400 {
        save(window);
        return;
    }
    if SAVE_WAITING.swap(true, Ordering::Relaxed) {
        return;
    }
    let app = window.app_handle().clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(400));
        SAVE_WAITING.store(false, Ordering::Relaxed);
        if let Some(window) = app.get_webview_window(MAIN) {
            save(&window);
        }
    });
}

/// Puts a stored size back before the window is shown for the first time.
fn restore_once(app: &AppHandle, window: &WebviewWindow) {
    if RESTORED.swap(true, Ordering::Relaxed) {
        return;
    }
    let Some(core) = app.try_state::<Arc<Core>>() else {
        return;
    };
    let settings = core.engine.settings();
    if !settings.window_remembered {
        return;
    }
    let width = f64::from(settings.window_width).max(MIN_WIDTH);
    let height = f64::from(settings.window_height).max(MIN_HEIGHT);
    let _ = window.set_size(LogicalSize::new(width, height));
    if on_screen(window, settings.window_x, settings.window_y, width, height) {
        let _ = window.set_position(LogicalPosition::new(
            f64::from(settings.window_x),
            f64::from(settings.window_y),
        ));
    }
    if settings.window_maximized {
        let _ = window.maximize();
    }
}

fn save(window: &WebviewWindow) {
    let Some(core) = window.app_handle().try_state::<Arc<Core>>() else {
        return;
    };
    let scale = window.scale_factor().unwrap_or(1.0).max(0.1);
    let maximized = window.is_maximized().unwrap_or(false);
    let size = window.inner_size().ok();
    let place = window.outer_position().ok();
    LAST_SAVE.store(millis(), Ordering::Relaxed);
    let _ = core.engine.update_settings(|settings| {
        settings.window_remembered = true;
        settings.window_maximized = maximized;
        // A maximized window reports the screen size. Keep the size it had before.
        if maximized {
            return;
        }
        if let Some(size) = size {
            settings.window_width = (f64::from(size.width) / scale).round() as u32;
            settings.window_height = (f64::from(size.height) / scale).round() as u32;
        }
        if let Some(place) = place {
            settings.window_x = (f64::from(place.x) / scale).round() as i32;
            settings.window_y = (f64::from(place.y) / scale).round() as i32;
        }
    });
}

/// Whether the title bar would land on a connected screen.
fn on_screen(window: &WebviewWindow, x: i32, y: i32, width: f64, height: f64) -> bool {
    let Ok(monitors) = window.available_monitors() else {
        return true;
    };
    if monitors.is_empty() {
        return true;
    }
    let right = f64::from(x) + width;
    let bottom = f64::from(y) + height.min(80.0);
    monitors.iter().any(|monitor| {
        let scale = monitor.scale_factor().max(0.1);
        let left = f64::from(monitor.position().x) / scale;
        let top = f64::from(monitor.position().y) / scale;
        let far = left + f64::from(monitor.size().width) / scale;
        let low = top + f64::from(monitor.size().height) / scale;
        right > left + 80.0 && f64::from(x) < far - 80.0 && bottom > top && f64::from(y) < low
    })
}

fn millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| {
            u64::try_from(time.as_millis()).unwrap_or(u64::MAX)
        })
}
