//! Folder mode with a global excludes file. Kept in its own test binary: it points git's config folder somewhere else
//! for the whole process.

use ctxcairn_session::{Manager, dispatch};
use serde_json::json;

#[test]
fn a_global_excludes_file_applies_to_folders_anywhere() {
    let base = std::env::temp_dir().join(format!("ctxcairn-folder-global-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let config = base.join("config");
    std::fs::create_dir_all(config.join("git")).unwrap();
    std::fs::write(config.join("git/ignore"), "*.tmp\n").unwrap();
    // SAFETY: the only test in this binary, set before anything reads the environment.
    unsafe { std::env::set_var("XDG_CONFIG_HOME", &config) };
    // Outside the current folder, which the global rules must not be tied to.
    let dir = base.join("plain");
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(dir.join("a.tmp"), "needle\n").unwrap();
    std::fs::write(dir.join("a.txt"), "needle\n").unwrap();
    std::fs::create_dir_all(dir.join("new")).unwrap();

    let manager = Manager::new(|_| {});
    let summary = dispatch(&manager, "open_repo", json!({ "path": dir })).unwrap();
    let call = |command: &str, mut input: serde_json::Value| {
        input["session"] = summary["session"].clone();
        dispatch(&manager, command, input)
    };
    let list = call("dir_list", json!({ "path": "" })).unwrap();
    let tmp = list["entries"].as_array().unwrap().iter().find(|e| e["name"] == "a.tmp").unwrap();
    assert_eq!(tmp["ignored"], true, "{list}");
    let names = call("file_names", json!({})).unwrap();
    assert_eq!(names["names"], json!(["a.txt"]));
    // The watcher checks new folders against the same rules.
    assert_eq!(call("set_work_watch", json!({ "enabled": true })).unwrap(), json!(true));
    std::fs::create_dir_all(dir.join("new/inner")).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(400));
    assert_eq!(call("set_work_watch", json!({ "enabled": false })).unwrap(), json!(false));
    let _ = std::fs::remove_dir_all(&base);
}
