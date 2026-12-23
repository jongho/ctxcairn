//! App shell. A thin bridge between the UI and the core, with no logic.
//!
//! There is a single command, `rpc`. It passes the name and arguments straight to `ctxcairn_session::dispatch` —
//! the same entry point as the dev bridge, so the UI runs identically in the app and in a browser.

mod window_state;

use ctxcairn_session::{ApiError, Manager};
use serde_json::Value;
use tauri::{Emitter, Manager as _, State};

/// Marked `async` so it runs on the thread pool. Otherwise it runs on the main thread
/// and the window freezes while a repository opens.
#[tauri::command(async)]
fn rpc(command: String, args: Value, manager: State<'_, Manager>) -> Result<Value, ApiError> {
    let started = std::time::Instant::now();
    let result = ctxcairn_session::dispatch(&manager, &command, args);
    // During benchmarks, records which command took how long without looking at the window.
    if std::env::var_os("CTXCAIRN_TRACE").is_some() {
        let outcome = result.as_ref().map_or_else(|e| e.code, |_| "ok");
        // Record the time too — to match up what was going on if the app goes down.
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let (h, m, s) = ((now / 3600) % 24, (now / 60) % 60, now % 60);
        eprintln!("rpc {command} {outcome} {:.1}ms @{h:02}:{m:02}:{s:02}Z", started.elapsed().as_secs_f64() * 1000.0);
    }
    result
}

/// Shows a file of the working folder in the system's file manager (Explorer, Finder, or the Linux one), selected.
/// The core checks the path is inside the working folder first; the window gets no general way to open paths.
#[tauri::command(async)]
fn reveal(session: u32, path: String, manager: State<'_, Manager>) -> Result<(), ApiError> {
    let full = ctxcairn_session::dispatch(&manager, "local_path", serde_json::json!({ "session": session, "path": path }))?;
    let full = shell_path(full.as_str().unwrap_or_default());
    tauri_plugin_opener::reveal_item_in_dir(full.as_ref()).map_err(|e| ApiError { code: "io", message: format!("reveal: {e}") })
}

/// Opens a file of the working folder with the program the system has set for its type. The path is checked the same
/// way as for `reveal`. A file the system could run as a program instead of opening fails with `risky` unless
/// `confirmed`, so the window asks first.
#[tauri::command(async)]
fn open_default(session: u32, path: String, confirmed: bool, manager: State<'_, Manager>) -> Result<(), ApiError> {
    let full = ctxcairn_session::dispatch(&manager, "local_path", serde_json::json!({ "session": session, "path": path }))?;
    let full = full.as_str().unwrap_or_default();
    if !confirmed && may_run(std::path::Path::new(full)) {
        return Err(ApiError { code: "risky", message: format!("{path} may run as a program") });
    }
    let full = shell_path(full);
    tauri_plugin_opener::open_path(&*full, None::<&str>).map_err(|e| ApiError { code: "io", message: format!("open: {e}") })
}

/// File types that the shells of Windows, macOS, or Linux desktops run (or install, or follow to a program) when
/// asked to open them, rather than showing them in a viewer. On Windows the system's own list is asked as well
/// (`dangerous_to_windows`), since it also knows the types that installed programs register.
const RUNNABLE: &[&str] = &[
    // Windows: programs, installers, scripts, and shortcuts or shell files that lead to a program.
    "exe", "com", "scr", "pif", "cpl", "msc", "msi", "msp", "mst", "msix", "msixbundle", "appx", "appxbundle", "appinstaller",
    "application", "appref-ms", "gadget", "bat", "cmd", "ps1", "psm1", "psd1", "vb", "vbs", "vbe", "js", "jse", "ws", "wsc",
    "wsf", "wsh", "hta", "chm", "lnk", "url", "website", "scf", "settingcontent-ms", "library-ms", "search-ms",
    "searchconnector-ms", "diagcab", "reg", "inf", "xll", "jar",
    // macOS: apps, installers, scripts the Terminal runs, and location files that can point at a program.
    "app", "command", "tool", "pkg", "mpkg", "terminal", "workflow", "action", "prefpane", "fileloc", "inetloc",
    // Web, file-share, and FTP locations: a `file://` one leads to a program as `.fileloc` does.
    "webloc", "afploc", "ftploc",
    // Linux and Unix shells.
    "sh", "bash", "zsh", "csh", "ksh", "fish", "run", "appimage", "desktop",
];

/// Script types that Windows runs when an interpreter is installed and registered, while macOS and Linux desktops open
/// them in an editor. They count as runnable on Windows only, so the other systems don't ask needlessly.
const RUNNABLE_ON_WINDOWS: &[&str] = &["py", "pyw", "pyz", "pyzw", "pl", "rb"];

/// The type a file name opens as, lowercased. Windows drops dots and spaces at the end of a name when it opens it, so
/// `setup.exe.` and `setup.exe ` run as `.exe`; they are dropped here too, on every system, since a working folder on a
/// network or WSL drive can be opened from Windows.
fn open_type(name: &str) -> String {
    let name = name.trim_end_matches(['.', ' ']);
    std::path::Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase()
}

/// Whether a file name is of a type the system runs rather than shows. `windows` adds the types only Windows runs.
fn runnable_type(name: &str, windows: bool) -> bool {
    let ext = open_type(name);
    RUNNABLE.contains(&ext.as_str()) || (windows && RUNNABLE_ON_WINDOWS.contains(&ext.as_str())) || dangerous_to_windows(&ext)
}

/// Whether opening the file could run something: a runnable type, an executable bit on Unix, or a symbolic link
/// (which the system follows to whatever it points at). A file whose details can't be read counts as one, so the
/// window asks rather than opening something it couldn't check.
fn may_run(full: &std::path::Path) -> bool {
    let name = full.file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
    if runnable_type(&name, cfg!(windows)) {
        return true;
    }
    let Ok(meta) = std::fs::symlink_metadata(full) else { return true };
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        if meta.is_file() && meta.permissions().mode() & 0o111 != 0 {
            return true;
        }
    }
    false
}

/// Whether Windows itself counts the type as dangerous to open (`AssocIsDangerous`), which covers types that
/// installed programs register, such as a script language's files. Always false elsewhere.
#[cfg(windows)]
fn dangerous_to_windows(ext: &str) -> bool {
    #[link(name = "shlwapi")]
    unsafe extern "system" {
        fn AssocIsDangerous(assoc: *const u16) -> i32;
    }
    if ext.is_empty() {
        return false;
    }
    let wide: Vec<u16> = format!(".{ext}").encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `wide` is a NUL-terminated UTF-16 string that outlives the call, which only reads it.
    unsafe { AssocIsDangerous(wide.as_ptr()) != 0 }
}

#[cfg(not(windows))]
fn dangerous_to_windows(_ext: &str) -> bool {
    false
}

/// The Windows shell can't take the `\\?\UNC\server\share\…` spelling that resolving a network or WSL folder
/// (`\\wsl.localhost\Ubuntu\…`) gives, so it gets the plain `\\server\share\…` one. Other paths pass unchanged.
fn shell_path(full: &str) -> std::borrow::Cow<'_, str> {
    match full.strip_prefix(r"\\?\UNC\") {
        Some(rest) => format!(r"\\{rest}").into(),
        None => full.into(),
    }
}

/// A file the system asked to open, until the page takes it: it may come before the page listens for `open-file`.
#[derive(Default)]
struct FileToOpen(std::sync::Mutex<Option<String>>);

#[tauri::command]
fn file_to_open(file: State<'_, FileToOpen>) -> Option<String> {
    file.0.lock().unwrap().take()
}

/// Keeps the look settings where the preview app reads them as it opens a window (`look.json` in the config folder).
/// The page's own storage can't be shared between two apps.
#[tauri::command(async)]
fn share_look(app: tauri::AppHandle, look: serde_json::Map<String, Value>) -> Result<(), ApiError> {
    let fail = |e: String| ApiError { code: "io", message: format!("look: {e}") };
    let dir = app.path().app_config_dir().map_err(|e| fail(e.to_string()))?;
    std::fs::create_dir_all(&dir).map_err(|e| fail(e.to_string()))?;
    // One at a time: two writes through the same temporary file could leave half of one behind.
    static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _writing = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    let (path, temp) = (dir.join("look.json"), dir.join("look.json.tmp"));
    // Renamed into place, so the other app never reads half a file.
    std::fs::write(&temp, Value::Object(look).to_string()).and_then(|()| std::fs::rename(&temp, &path)).map_err(|e| fail(e.to_string()))
}

/// Reports the repository given via `CTXCAIRN_REPO` or the first argument, so benchmarks don't need picking by hand.
#[tauri::command]
fn initial_repo() -> Option<String> {
    // An empty variable counts as unset. macOS may pass `-psn_…` when started from Finder; options aren't paths.
    let from_env = std::env::var("CTXCAIRN_REPO").ok().filter(|s| !s.is_empty());
    from_env.or_else(|| path_argument().filter(|s| !std::path::Path::new(s).is_file()))
}

fn path_argument() -> Option<String> {
    std::env::args().nth(1).filter(|s| !s.is_empty() && !s.starts_with('-'))
}

/// Localizes the text of items we added to the app menu to the UI language. The menu is built on the Rust side and doesn't know the UI's language setting.
/// `texts` maps item id → text.
#[tauri::command]
fn set_menu_text(app: tauri::AppHandle, texts: std::collections::HashMap<String, String>) {
    #[cfg(target_os = "macos")]
    if let Some(menu) = app.menu()
        && let Ok(subs) = menu.items()
    {
        for sub in subs.iter().filter_map(|item| item.as_submenu()) {
            for (id, text) in &texts {
                if let Some(item) = sub.get(id.as_str())
                    && let Some(item) = item.as_menuitem()
                {
                    let _ = item.set_text(text);
                }
            }
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (app, texts);
}

#[cfg(target_os = "macos")]
const SETTINGS_ID: &str = "settings";
#[cfg(target_os = "macos")]
const CLOSE_TAB_ID: &str = "close-tab";
#[cfg(target_os = "macos")]
const CLOSE_WINDOW_ID: &str = "close-window";

/// Builds the macOS menu bar. Changes two things from Tauri's default menu.
///
/// - Adds "Settings… ⌘," to the app menu (the app-name menu). Mac apps conventionally put settings there.
///   With the shortcut on a menu item, the menu receives `⌘,` first, so when pressed it tells the UI to open settings.
/// - `⌘W` closes the current tab, not the window. The default menu binds `⌘W` to "Close Window"
///   in the File and Window menus, so the window would close before the UI sees the key. Both "Close Window" items are removed and the File menu gets "Close Tab ⌘W" and
///   "Close Window ⇧⌘W" — the layout of tabbed editors (VS Code, etc.).
///
/// Windows and Linux have no menu bar; the UI receives `Ctrl+,` and `Ctrl+W` directly.
#[cfg(target_os = "macos")]
fn app_menu<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> tauri::Result<tauri::menu::Menu<R>> {
    use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
    let menu = Menu::default(app)?;
    let subs: Vec<_> = menu.items()?.into_iter().filter_map(|item| item.as_submenu().cloned()).collect();
    // The default app menu is [About, ─, Services, …]. Settings and a separator go after About and the separator (Mac app layout).
    if let Some(sub) = subs.first() {
        let settings = MenuItem::with_id(app, SETTINGS_ID, "Settings…", true, Some("CmdOrCtrl+,"))?;
        sub.insert(&settings, 2)?;
        sub.insert(&PredefinedMenuItem::separator(app)?, 3)?;
    }
    // Remove the default "Close Window" (fixed to ⌘W) from every menu. Identified by text — the default menu is built in English.
    for sub in &subs {
        for item in sub.items()? {
            if let Some(predefined) = item.as_predefined_menuitem()
                && predefined.text().is_ok_and(|text| text == "Close Window")
            {
                sub.remove(predefined)?;
            }
        }
    }
    // The second item of the default menu is the File menu.
    if let Some(file) = subs.get(1) {
        let close_tab = MenuItem::with_id(app, CLOSE_TAB_ID, "Close Tab", true, Some("CmdOrCtrl+W"))?;
        let close_window = MenuItem::with_id(app, CLOSE_WINDOW_ID, "Close Window", true, Some("CmdOrCtrl+Shift+W"))?;
        file.insert(&close_tab, 0)?;
        file.insert(&close_window, 1)?;
    }
    Ok(menu)
}

pub use ctxcairn_session::run_askpass_helper;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
/// Set for a start that is to be a window of its own, whatever else is running (see `started_again`).
#[cfg(not(target_os = "macos"))]
const OWN_WINDOW: &str = "CTXCAIRN_OWN_WINDOW";

/// Another start of the app, which ended and left its arguments here. Given a file (from the preview app's "Open in
/// CtxCairn", or the file manager), this window opens it, instead of one more app appearing for every file. Started
/// any other way, the app opens again as a window of its own, as it did before: two of them side by side are fine.
#[cfg(not(target_os = "macos"))]
fn started_again(app: &tauri::AppHandle, args: Vec<String>, folder: String) {
    let given = args.get(1).filter(|s| !s.is_empty() && !s.starts_with('-')).map(|s| std::path::Path::new(&folder).join(s));
    if let Some(file) = given.filter(|path| path.is_file()) {
        *app.state::<FileToOpen>().0.lock().unwrap_or_else(|e| e.into_inner()) = Some(file.display().to_string());
        let _ = app.emit("open-file", ());
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.unminimize();
            let _ = window.set_focus();
        }
        return;
    }
    let Ok(program) = std::env::current_exe() else { return };
    let mut again = std::process::Command::new(program);
    again.args(args.iter().skip(1)).env(OWN_WINDOW, "1");
    if !folder.is_empty() {
        again.current_dir(&folder);
    }
    if let Ok(mut child) = again.spawn() {
        // Waited for, so it doesn't stay as a zombie once closed.
        std::thread::spawn(move || child.wait());
    }
}

pub fn run() {
    let builder = tauri::Builder::default();
    // Registered first, so a start that only hands over a file ends before it does anything else. Not in a
    // development build, which would otherwise hand its start to the installed app.
    #[cfg(not(target_os = "macos"))]
    let builder = if cfg!(debug_assertions) || std::env::var_os(OWN_WINDOW).is_some() {
        builder
    } else {
        builder.plugin(tauri_plugin_single_instance::init(started_again))
    };
    let builder = builder.plugin(tauri_plugin_dialog::init());
    #[cfg(target_os = "macos")]
    let builder = builder.menu(app_menu).on_menu_event(|app, event| {
        if event.id() == SETTINGS_ID {
            let _ = app.emit("open-settings", ());
        } else if event.id() == CLOSE_TAB_ID {
            // The screen decides what to close (the current tab in edit mode).
            let _ = app.emit("close-tab", ());
        } else if event.id() == CLOSE_WINDOW_ID
            && let Some(window) = app.get_webview_window("main")
        {
            let _ = window.close();
        }
    });
    builder
        // Before `setup`: macOS hands over the file the app was started with even earlier than that.
        .manage(FileToOpen::default())
        .setup(|app| {
            let handle = app.handle().clone();
            // Pass core events (repository changed externally, etc.) straight to the UI.
            let manager = Manager::new(move |event| {
                let _ = handle.emit("ctxcairn-event", event);
            });
            // Commit data of large repositories is cached here between runs, never inside the repository.
            if let Ok(dir) = app.path().app_cache_dir() {
                manager.set_cache_dir(dir.join("commits"));
            }
            // Unsaved edits are kept here between runs — app data, not cache, which the system may clear.
            if let Ok(dir) = app.path().app_data_dir() {
                manager.set_draft_dir(dir.join("drafts"));
            }
            app.manage(manager);
            ctxcairn_session::warm_up();
            // Given a file, the app opens its folder with the file in edit mode.
            if let Some(file) = path_argument().filter(|s| std::path::Path::new(s).is_file()).and_then(|s| std::path::absolute(s).ok()) {
                *app.state::<FileToOpen>().0.lock().unwrap() = Some(file.display().to_string());
            }
            // The window is created hidden (`tauri.conf.json`). It is shown after being set to last time's size and position.
            app.manage(window_state::Remembered::default());
            if let Some(window) = app.get_webview_window("main") {
                window_state::restore(&window);
            }
            Ok(())
        })
        .on_window_event(window_state::on_event)
        .invoke_handler(tauri::generate_handler![rpc, initial_repo, file_to_open, share_look, set_menu_text, reveal, open_default])
        .build(tauri::generate_context!())
        .expect("failed to start the Tauri app")
        .run(|_app, _event| {
            // macOS hands over files in an event, also while the app runs.
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Opened { urls } = _event
                && let Some(path) = urls.iter().filter_map(|url| url.to_file_path().ok()).find(|p| p.is_file())
            {
                *_app.state::<FileToOpen>().0.lock().unwrap() = Some(path.display().to_string());
                let _ = _app.emit("open-file", ());
            }
        });
}

#[cfg(test)]
mod tests {
    use super::{may_run, runnable_type, shell_path};

    #[test]
    fn shell_path_drops_the_verbatim_unc_prefix() {
        assert_eq!(shell_path(r"\\?\UNC\wsl.localhost\Ubuntu\home\hana\a.txt"), r"\\wsl.localhost\Ubuntu\home\hana\a.txt");
        assert_eq!(shell_path(r"C:\work\a.txt"), r"C:\work\a.txt");
        assert_eq!(shell_path("/home/hana/a.txt"), "/home/hana/a.txt");
    }

    /// A fresh, empty folder for one test under the system's temporary folder.
    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("ctxcairn-app-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn may_run_flags_runnable_types_in_any_case() {
        let dir = scratch("types");
        for name in ["setup.exe", "SETUP.EXE", "Build.Cmd", "home.fileloc", "run.sh", "notes.settingcontent-ms", "app.webloc"] {
            let path = dir.join(name);
            std::fs::write(&path, b"x").unwrap();
            assert!(may_run(&path), "{name}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn runnable_type_ignores_dots_and_spaces_at_the_end() {
        for name in ["setup.exe.", "setup.exe ", "setup.EXE. .", "run.sh..."] {
            assert!(runnable_type(name, false), "{name}");
        }
        assert!(!runnable_type("photo.png.", false));
        assert!(!runnable_type("...", false));
    }

    #[test]
    fn runnable_type_counts_script_languages_on_windows_only() {
        for name in ["tool.py", "tool.PYW", "report.pl", "task.rb", "tool.py."] {
            assert!(runnable_type(name, true), "{name}");
            if !cfg!(windows) {
                assert!(!runnable_type(name, false), "{name}");
            }
        }
    }

    #[test]
    fn may_run_passes_plain_files() {
        let dir = scratch("plain");
        for name in ["photo.png", "report.pdf", "README", "data.tar.gz"] {
            let path = dir.join(name);
            std::fs::write(&path, b"x").unwrap();
            assert!(!may_run(&path), "{name}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn may_run_asks_when_the_file_cant_be_read() {
        let dir = scratch("gone");
        assert!(may_run(&dir.join("gone.png")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn may_run_flags_executable_bits_and_symbolic_links() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = scratch("unix");
        let script = dir.join("build");
        std::fs::write(&script, b"#!/bin/sh\n").unwrap();
        assert!(!may_run(&script));
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(may_run(&script));
        let plain = dir.join("photo.png");
        std::fs::write(&plain, b"x").unwrap();
        let link = dir.join("link.png");
        std::os::unix::fs::symlink(&plain, &link).unwrap();
        assert!(may_run(&link));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
