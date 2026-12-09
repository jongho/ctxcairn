//! Remembers window size and position.
//!
//! Done directly instead of with a plugin (`tauri-plugin-window-state`) — all it does is read and write one
//! file, so there's no reason to add a dependency. It isn't in the UI settings (localStorage) because the size must be set *before*
//! the window appears to avoid flicker. So the window is created hidden, sized here, and then shown.

use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::{LogicalSize, Manager, PhysicalPosition, Runtime, WebviewWindow, Window, WindowEvent};

const FILE: &str = "window.json";
// Same as the minimum size in `tauri.conf.json`. Keeps a corrupt file from producing an unusably small window.
const MIN_W: f64 = 800.0;
const MIN_H: f64 = 480.0;

/// Size is in logical pixels (same size when moved to a monitor with a different scale); position is the physical pixels the OS gives.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bounds {
    pub width: f64,
    pub height: f64,
    pub x: i32,
    pub y: i32,
    #[serde(default)]
    pub maximized: bool,
}

/// The last seen window state and the state already written to the file. If equal, it isn't written again.
#[derive(Default)]
pub struct Remembered {
    now: Mutex<Option<Bounds>>,
    saved: Mutex<Option<Bounds>>,
}

fn file<R: Runtime>(app: &impl Manager<R>) -> Option<PathBuf> {
    app.path().app_config_dir().ok().map(|dir| dir.join(FILE))
}

fn read<R: Runtime>(app: &impl Manager<R>) -> Option<Bounds> {
    let text = std::fs::read_to_string(file(app)?).ok()?;
    let bounds: Bounds = serde_json::from_str(&text).ok()?;
    (bounds.width.is_finite() && bounds.height.is_finite()).then_some(bounds)
}

/// Sets the window to the saved size and position and shows it. If nothing is saved or it's corrupt, opens at the default size.
pub fn restore<R: Runtime>(window: &WebviewWindow<R>) {
    if let Some(bounds) = read(window) {
        let _ = window.set_size(LogicalSize::new(bounds.width.max(MIN_W), bounds.height.max(MIN_H)));
        // If that spot is off-screen because a monitor was disconnected, drop the position — otherwise the window can't be found.
        if on_some_monitor(window, &bounds) {
            let _ = window.set_position(PhysicalPosition::new(bounds.x, bounds.y));
        }
        if bounds.maximized {
            let _ = window.maximize();
        }
        let state = window.state::<Remembered>();
        *state.now.lock().unwrap() = Some(bounds);
        *state.saved.lock().unwrap() = Some(bounds);
    }
    let _ = window.show();
}

/// Checks whether at least part of the window's title bar is inside some monitor.
fn on_some_monitor<R: Runtime>(window: &WebviewWindow<R>, bounds: &Bounds) -> bool {
    let Ok(monitors) = window.available_monitors() else { return false };
    monitors.iter().any(|monitor| {
        let (left, top) = (monitor.position().x, monitor.position().y);
        let (right, bottom) = (left + monitor.size().width as i32, top + monitor.size().height as i32);
        // A point slightly in from the top-left corner (where the title bar can be grabbed) must be on screen.
        let (grab_x, grab_y) = (bounds.x.saturating_add(80), bounds.y.saturating_add(10));
        grab_x >= left && grab_x < right && grab_y >= top && grab_y < bottom
    })
}

/// Called on every window event. Size and position changes are only remembered and written to the file rarely —
/// while dragging to resize, events arrive dozens of times per second.
pub fn on_event<R: Runtime>(window: &Window<R>, event: &WindowEvent) {
    match event {
        WindowEvent::Resized(_) | WindowEvent::Moved(_) => remember(window),
        // Also write on focus loss. Covers cases with no close event, like Ctrl+C during development or a forced quit.
        WindowEvent::Focused(false) | WindowEvent::CloseRequested { .. } | WindowEvent::Destroyed => write(window),
        _ => {}
    }
}

fn remember<R: Runtime>(window: &Window<R>) {
    let state = window.state::<Remembered>();
    let mut now = state.now.lock().unwrap();
    let maximized = window.is_maximized().unwrap_or(false);
    // The size while maximized, fullscreen, or minimized isn't the "normal size". Then only the flag changes and
    // size and position keep their previous values — where it returns when unmaximized.
    let hidden = window.is_fullscreen().unwrap_or(false) || window.is_minimized().unwrap_or(false);
    if maximized || hidden {
        // Minimized or fullscreen says nothing about maximized (a maximized window reports false then): the flag stays.
        if !hidden && let Some(bounds) = now.as_mut() {
            bounds.maximized = maximized;
        }
        return;
    }
    let (Ok(size), Ok(position), Ok(scale)) = (window.inner_size(), window.outer_position(), window.scale_factor()) else {
        return;
    };
    let size = size.to_logical::<f64>(scale);
    // Some platforms report a zero size while closing.
    if size.width < 1.0 || size.height < 1.0 {
        return;
    }
    *now = Some(Bounds { width: size.width.round(), height: size.height.round(), x: position.x, y: position.y, maximized: false });
}

fn write<R: Runtime>(window: &Window<R>) {
    let state = window.state::<Remembered>();
    let Some(bounds) = *state.now.lock().unwrap() else { return };
    let mut saved = state.saved.lock().unwrap();
    if *saved == Some(bounds) {
        return;
    }
    let Some(path) = file(window) else { return };
    // Failing to save doesn't stop the app. It just opens at the default size next time.
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    // Written beside and renamed over, so a quit midway leaves the old file, not half of a new one.
    let temp = path.with_extension("json.tmp");
    if let Ok(text) = serde_json::to_string(&bounds)
        && std::fs::write(&temp, text).is_ok()
        && std::fs::rename(&temp, &path).is_ok()
    {
        *saved = Some(bounds);
    } else {
        let _ = std::fs::remove_file(&temp);
    }
}
