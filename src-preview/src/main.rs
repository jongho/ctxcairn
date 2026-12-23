//! Preview app: shows single files read-only, one window per file. It is what "Open With" starts.
//!
//! macOS hands the files over in an event, to the one running app. Elsewhere they are arguments; a start while the app
//! runs passes them on to it and ends. Files can be dropped on a window too. The page gets no way to open a path: files come only from the system or the file dialog here.

// Keep a Windows console window from opening alongside in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use ctxcairn_session::ApiError;
use ctxcairn_session::preview::{self, Preview};
use serde_json::Value;
use tauri::{AppHandle, DragDropEvent, Manager, WebviewEvent, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_dialog::DialogExt as _;

const PRODUCT: &str = "CtxCairn Preview";
/// The main app's identifier.
const MAIN_APP: &str = "org.zwolf.ctxcairn";

/// What a window shows.
#[derive(Clone)]
enum Shown {
    Nothing,
    File(Arc<Preview>),
    Failed(ApiError),
}

/// Windows by label.
#[derive(Default)]
struct Windows {
    next: AtomicU32,
    shown: Mutex<HashMap<String, Shown>>,
}

impl Windows {
    fn get(&self, label: &str) -> Option<Shown> {
        self.shown.lock().unwrap().get(label).cloned()
    }
}

fn no_file() -> ApiError {
    ApiError { code: "not-found", message: "this window shows no file".to_owned() }
}

/// The same name and arguments as in the main app, so its file viewer works here unchanged. Runs on the thread pool.
#[tauri::command(async)]
fn rpc(window: WebviewWindow, command: String, args: Value) -> Result<Value, ApiError> {
    if command == "set_languages" {
        let tags: Vec<String> = args["tags"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_owned)).collect();
        preview::set_languages(&tags);
        return Ok(Value::Null);
    }
    // A link in a document, after the page asked.
    if command == "open_external" {
        return preview::open_external(args).map(|()| Value::Null);
    }
    let Some(Shown::File(file)) = window.state::<Windows>().get(window.label()) else { return Err(no_file()) };
    let result = file.dispatch(&command, args);
    if command == "file_open" {
        trace(|| format!("file_open {} {}", file.name(), result.as_ref().map_or_else(|e| e.code, |v| v["kind"].as_str().unwrap_or("?"))));
    }
    result
}

/// What the page needs to know about its window's file.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct FileHere {
    name: String,
    /// The main app may be there to open the file in.
    main_app: bool,
}

/// The file this window shows. None for a window opened without a file.
#[tauri::command]
fn preview_file(window: WebviewWindow) -> Result<Option<FileHere>, ApiError> {
    match window.state::<Windows>().get(window.label()) {
        Some(Shown::File(file)) => Ok(Some(FileHere { name: file.name().to_owned(), main_app: main_app().is_some() })),
        Some(Shown::Failed(e)) => Err(e),
        Some(Shown::Nothing) | None => Ok(None),
    }
}

/// Says when the file was last written, and how long it is: the page asks as its window gets the focus, and reads the
/// file again when the answer has changed. None once the file is gone.
#[tauri::command(async)]
fn preview_stamp(window: WebviewWindow) -> Option<String> {
    let Some(Shown::File(file)) = window.state::<Windows>().get(window.label()) else { return None };
    let meta = std::fs::metadata(file.path()).ok()?;
    let written = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(format!("{}.{:09} {}", written.as_secs(), written.subsec_nanos(), meta.len()))
}

/// How to start the main app, if it is installed. macOS finds it by its identifier, wherever it is, so there it is only
/// known to be missing once opening fails. Elsewhere both programs are installed in one folder.
fn main_app() -> Option<std::process::Command> {
    if cfg!(target_os = "macos") {
        let mut open = std::process::Command::new("open");
        open.args(["-b", MAIN_APP]);
        return Some(open);
    }
    let program = std::env::current_exe().ok()?.with_file_name(format!("ctxcairn-app{}", std::env::consts::EXE_SUFFIX));
    program.is_file().then(|| std::process::Command::new(program))
}

/// Opens this window's file in the main app, for editing. The page can't name another file.
#[tauri::command(async)]
fn preview_open_main(window: WebviewWindow) -> Result<(), ApiError> {
    let Some(Shown::File(file)) = window.state::<Windows>().get(window.label()) else { return Err(no_file()) };
    let missing = |why: String| ApiError { code: "no-app", message: why };
    let mut command = main_app().ok_or_else(|| missing("not installed".to_owned()))?;
    let mut child = command.arg(file.path()).spawn().map_err(|e| missing(e.to_string()))?;
    if cfg!(target_os = "macos") {
        // `open` ends at once and says whether the app was found.
        let status = child.wait().map_err(|e| missing(e.to_string()))?;
        return if status.success() { Ok(()) } else { Err(missing("not found".to_owned())) };
    }
    // Waited for elsewhere, so it doesn't stay as a zombie once closed.
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// The main app's look settings (theme, language, fonts, …), as it last left them, for the page to start with. None if
/// it was never used. The page checks each value as it does its own stored ones.
fn look(app: &AppHandle) -> Option<Value> {
    let path = app.path().config_dir().ok()?.join(MAIN_APP).join("look.json");
    if std::fs::metadata(&path).ok()?.len() > 64 * 1024 {
        return None;
    }
    serde_json::from_slice(&std::fs::read(path).ok()?).ok().filter(Value::is_object)
}

/// Asks for files and opens each in its own window. A window whose file couldn't be opened gives way to them.
#[tauri::command(async)]
fn preview_pick(app: AppHandle, window: WebviewWindow) {
    let Some(files) = app.dialog().file().set_parent(&window).blocking_pick_files() else { return };
    let paths: Vec<PathBuf> = files.into_iter().filter_map(|f| f.into_path().ok()).collect();
    if paths.is_empty() {
        return;
    }
    open_files(&app, &paths);
    if matches!(app.state::<Windows>().get(window.label()), Some(Shown::Failed(_))) {
        let _ = window.close();
    }
}

/// Opens each file in its own window. Windows waiting for a file give way to them, however the files came: on macOS
/// the event with the files can arrive after such a window was shown.
fn open_files(app: &AppHandle, paths: &[PathBuf]) {
    if paths.is_empty() {
        return;
    }
    let waiting: Vec<String> = {
        let windows = app.state::<Windows>();
        let shown = windows.shown.lock().unwrap();
        shown.iter().filter(|(_, s)| matches!(s, Shown::Nothing)).map(|(label, _)| label.clone()).collect()
    };
    for path in paths {
        match Preview::open(path) {
            Ok(file) => open_or_focus(app, file),
            Err(e) => {
                trace(|| format!("failed {}", e.code));
                open_window(app, path.file_name().map(|n| n.to_string_lossy().into_owned()), Shown::Failed(e));
            }
        }
    }
    // Last, since the app ends with its last window.
    for window in waiting.iter().filter_map(|label| app.get_webview_window(label)) {
        let _ = window.close();
    }
}

/// A file already shown comes to the front instead of opening twice.
fn open_or_focus(app: &AppHandle, file: Preview) {
    let same = |shown: &Shown| matches!(shown, Shown::File(f) if f.path() == file.path());
    let label = app.state::<Windows>().shown.lock().unwrap().iter().find(|(_, shown)| same(shown)).map(|(label, _)| label.clone());
    if let Some(window) = label.and_then(|label| app.get_webview_window(&label)) {
        trace(|| format!("focus {}", file.name()));
        let _ = window.unminimize();
        let _ = window.set_focus();
        return;
    }
    open_window(app, Some(file.name().to_owned()), Shown::File(Arc::new(file)));
}

fn open_window(app: &AppHandle, name: Option<String>, shown: Shown) {
    let windows = app.state::<Windows>();
    let label = format!("file-{}", windows.next.fetch_add(1, Ordering::SeqCst));
    windows.shown.lock().unwrap().insert(label.clone(), shown);
    // The menu bar already names the app on macOS.
    let title = match name {
        Some(name) if cfg!(target_os = "macos") => name,
        Some(name) => format!("{name} — {PRODUCT}"),
        None => PRODUCT.to_owned(),
    };
    trace(|| format!("window {title}"));
    // Set before the page's own scripts run, so it never shows in other colors first.
    let look = format!("window.__CTXCAIRN_LOOK__ = {};", look(app).unwrap_or(Value::Null));
    let built = WebviewWindowBuilder::new(app, &label, WebviewUrl::App("preview.html".into()))
        .title(title)
        .initialization_script(look)
        .inner_size(960.0, 720.0)
        .min_inner_size(480.0, 320.0)
        .build();
    if let Err(e) = built {
        eprintln!("window: {e}");
        windows.shown.lock().unwrap().remove(&label);
    }
}

/// Opens files dropped on a window. Off the event loop: on Windows, making a window inside an event handler hangs.
fn dropped(app: &AppHandle, event: &DragDropEvent) {
    if let DragDropEvent::Drop { paths, .. } = event {
        let (app, paths) = (app.clone(), paths.clone());
        std::thread::spawn(move || open_files(&app, &paths));
    }
}

/// A second start of the app, which hands over its arguments: opens its files here, or shows the app if it has none.
#[cfg(not(target_os = "macos"))]
fn started_again(app: &AppHandle, args: Vec<String>, folder: String) {
    let app = app.clone();
    std::thread::spawn(move || {
        let files: Vec<PathBuf> = files_of(args.iter().skip(1).map(OsStr::new)).iter().map(|f| Path::new(&folder).join(f)).collect();
        trace(|| format!("started again with {}", files.len()));
        if files.is_empty() {
            open_window(&app, None, Shown::Nothing);
        } else {
            open_files(&app, &files);
        }
    });
}

/// The files among the program's arguments. Launchers give paths or, on some Linux desktops, `file://` addresses.
fn files_of<'a>(args: impl Iterator<Item = &'a OsStr>) -> Vec<PathBuf> {
    args.filter(|a| !a.is_empty() && !a.to_string_lossy().starts_with('-'))
        .map(|a| match a.to_str().filter(|s| s.starts_with("file://")).and_then(|s| tauri::Url::parse(s).ok()) {
            Some(url) => url.to_file_path().unwrap_or_else(|()| Path::new(a).to_owned()),
            None => Path::new(a).to_owned(),
        })
        .collect()
}

/// With `CTXCAIRN_TRACE` set, says what was opened, so opening files can be checked without looking at the window.
fn trace(text: impl FnOnce() -> String) {
    if std::env::var_os("CTXCAIRN_TRACE").is_some() {
        eprintln!("preview: {}", text());
    }
}

fn main() {
    let builder = tauri::Builder::default();
    // Registered first, so a second start ends before it does anything else.
    #[cfg(not(target_os = "macos"))]
    let builder = builder.plugin(tauri_plugin_single_instance::init(started_again));
    builder
        .plugin(tauri_plugin_dialog::init())
        .manage(Windows::default())
        .invoke_handler(tauri::generate_handler![rpc, preview_file, preview_stamp, preview_pick, preview_open_main])
        .on_window_event(|window, event| {
            match event {
                WindowEvent::Destroyed => {
                    window.state::<Windows>().shown.lock().unwrap().remove(window.label());
                }
                WindowEvent::DragDrop(event) => dropped(window.app_handle(), event),
                _ => {}
            }
        })
        // Which of the two reports a drop depends on how the window was made.
        .on_webview_event(|webview, event| {
            if let WebviewEvent::DragDrop(event) = event {
                dropped(webview.app_handle(), event);
            }
        })
        .setup(|app| {
            let args: Vec<_> = std::env::args_os().skip(1).collect();
            let files = files_of(args.iter().map(|a| a.as_os_str()));
            let app = app.handle().clone();
            if !files.is_empty() {
                open_files(&app, &files);
            } else if cfg!(target_os = "macos") {
                // Files given by Finder arrive in an event just after the start. Only without one is a window for
                // choosing a file shown.
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(500));
                    let handle = app.clone();
                    let _ = app.run_on_main_thread(move || {
                        if handle.webview_windows().is_empty() {
                            open_window(&handle, None, Shown::Nothing);
                        }
                    });
                });
            } else {
                open_window(&app, None, Shown::Nothing);
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("failed to start the preview app")
        .run(|_app, _event| {
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Opened { urls } = _event {
                let files: Vec<PathBuf> = urls.iter().filter_map(|url| url.to_file_path().ok()).collect();
                open_files(_app, &files);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::files_of;
    use std::ffi::OsStr;
    use std::path::PathBuf;

    #[test]
    fn arguments_are_paths_or_file_addresses() {
        let args = ["--flag", "", "/a b/c.png", "relative.rs"].map(OsStr::new);
        assert_eq!(files_of(args.into_iter()), [PathBuf::from("/a b/c.png"), PathBuf::from("relative.rs")]);
        if cfg!(unix) {
            let args = ["file:///a%20b/%ED%95%9C.png"].map(OsStr::new);
            assert_eq!(files_of(args.into_iter()), [PathBuf::from("/a b/한.png")]);
        }
    }
}
