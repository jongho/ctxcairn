//! Folder mode — a folder git doesn't manage opens for editing, with files listed and searched without git.

#[path = "../../../fixtures/support.rs"]
mod support;

use std::path::{Path, PathBuf};

use ctxcairn_session::{ApiError, Manager, dispatch};
use serde_json::{Value, json};

/// A plain folder, removed when dropped.
struct Plain {
    dir: PathBuf,
}

impl Plain {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("ctxcairn-folder-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self { dir }
    }

    fn put(&self, path: &str, bytes: &[u8]) {
        let full = self.dir.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, bytes).unwrap();
    }
}

impl Drop for Plain {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn open(manager: &Manager, path: &Path, as_folder: bool) -> Result<Value, ApiError> {
    dispatch(manager, "open_repo", json!({ "path": path, "asFolder": as_folder }))
}

fn call(manager: &Manager, summary: &Value, command: &str, mut input: Value) -> Result<Value, ApiError> {
    input["session"] = summary["session"].clone();
    dispatch(manager, command, input)
}

#[test]
fn a_folder_without_a_repository_opens_in_folder_mode() {
    let plain = Plain::new("open");
    let manager = Manager::new(|_| {});
    let summary = open(&manager, &plain.dir, false).unwrap();
    assert_eq!(summary["kind"], "folder", "{summary}");
    // Null, not 0: a repository with no commits yet has 0.
    assert!(summary["commits"].is_null() && summary["rows"].is_null(), "{summary}");
    assert!(summary["refs"].as_array().unwrap().is_empty());

    // The same folder again is the same session.
    let again = open(&manager, &plain.dir, false).unwrap();
    assert_eq!(again["session"], summary["session"]);
    assert_eq!(manager.open_paths().len(), 1);

    // The repository list shows it as a folder, not as a failure.
    let badges = dispatch(&manager, "repo_badges", json!({ "paths": [plain.dir] })).unwrap();
    let badge = &badges[0];
    assert_eq!((badge["ok"].as_bool(), badge["folder"].as_bool()), (Some(true), Some(true)), "{badge}");
}

#[test]
fn a_folder_inside_a_repository_opens_the_repository() {
    let fixture = support::Fixture::new("folder-inside");
    std::fs::create_dir_all(fixture.dir.join("sub/dir")).unwrap();
    let manager = Manager::new(|_| {});
    let summary = open(&manager, &fixture.dir.join("sub/dir"), false).unwrap();
    assert_eq!(summary["kind"], "repo");
    assert_eq!(summary["openedFrom"], "sub/dir");
    assert!(summary["commits"].as_u64().unwrap() > 0);
    let top = open(&manager, &fixture.dir, false).unwrap();
    assert!(top["openedFrom"].is_null());

    // Asked for as a folder, it is one, even inside a repository.
    let folder = open(&manager, &fixture.dir.join("sub"), true).unwrap();
    assert_eq!(folder["kind"], "folder");
    assert_ne!(folder["session"], top["session"]);
}

#[test]
fn repository_commands_say_there_is_no_repository() {
    let plain = Plain::new("commands");
    plain.put("a.txt", b"one\n");
    let manager = Manager::new(|_| {});
    let summary = open(&manager, &plain.dir, false).unwrap();
    for command in ["status", "branches", "commit_files", "graph_rows", "fetch", "file_history", "text_diff"] {
        let error = call(&manager, &summary, command, json!({})).unwrap_err();
        assert_eq!(error.code, "no-repository", "{command}: {}", error.message);
    }
    let marks = call(&manager, &summary, "line_marks", json!({ "path": "a.txt" })).unwrap();
    assert_eq!(marks["state"], "no-repository");
    let history = call(&manager, &summary, "op_history", json!({})).unwrap();
    assert!(history["entries"].as_array().unwrap().is_empty());
    assert_eq!(call(&manager, &summary, "check_repo", json!({})).unwrap(), json!(false));
}

#[test]
fn files_are_listed_and_searched_without_git() {
    let plain = Plain::new("walk");
    plain.put(".gitignore", b"build/\n*.log\n!keep.log\n");
    plain.put("build/out.txt", b"needle\n");
    plain.put("a.log", b"needle\n");
    plain.put("keep.log", b"needle here\n");
    plain.put("docs/.gitignore", b"draft.md\n");
    plain.put("docs/draft.md", b"needle\n");
    plain.put("docs/Read Me.md", b"Needle in the docs\nlink [[keep]]\n");
    plain.put("문서/한글.txt", "바늘 needle\n".as_bytes());
    plain.put("bin.dat", b"needle\0binary");
    // A folder holding its own repository belongs to it, not to this folder.
    plain.put("other/.git/HEAD", b"ref: refs/heads/main\n");
    plain.put("other/inner.txt", b"needle\n");
    let manager = Manager::new(|_| {});
    let summary = open(&manager, &plain.dir, false).unwrap();

    let names = call(&manager, &summary, "file_names", json!({})).unwrap();
    let names: Vec<&str> = names["names"].as_array().unwrap().iter().map(|n| n.as_str().unwrap()).collect();
    assert_eq!(names, [".gitignore", "bin.dat", "docs/.gitignore", "docs/Read Me.md", "keep.log", "문서/한글.txt"]);

    let list = call(&manager, &summary, "dir_list", json!({ "path": "" })).unwrap();
    let entries = list["entries"].as_array().unwrap();
    let entry = |name: &str| entries.iter().find(|e| e["name"] == name).unwrap_or_else(|| panic!("{name} in {list}"));
    assert_eq!(entry("build")["ignored"], true);
    assert_eq!(entry("a.log")["ignored"], true);
    assert_eq!(entry("keep.log")["ignored"], false);
    assert_eq!(entry("other")["repo"], true);
    assert_eq!(entry("docs")["repo"], false);
    let docs = call(&manager, &summary, "dir_list", json!({ "path": "docs" })).unwrap();
    let draft = docs["entries"].as_array().unwrap().iter().find(|e| e["name"] == "draft.md").unwrap();
    assert_eq!(draft["ignored"], true, "a nested .gitignore counts");

    let found = call(&manager, &summary, "find_in_files", json!({ "query": "needle" })).unwrap();
    let hits: Vec<(&str, u64)> =
        found["hits"].as_array().unwrap().iter().map(|h| (h["path"].as_str().unwrap(), h["line"].as_u64().unwrap())).collect();
    assert_eq!(hits, [("docs/Read Me.md", 1), ("keep.log", 1), ("문서/한글.txt", 1)]);
    let exact = call(&manager, &summary, "find_in_files", json!({ "query": "needle", "caseSensitive": true })).unwrap();
    assert_eq!(exact["hits"].as_array().unwrap().len(), 2);
    let under = call(&manager, &summary, "find_in_files", json!({ "query": "needle", "dir": "docs" })).unwrap();
    assert_eq!(under["hits"].as_array().unwrap().len(), 1);

    let backlinks = call(&manager, &summary, "backlinks", json!({ "path": "keep.md" })).unwrap();
    assert!(backlinks.to_string().contains("docs/Read Me.md"), "{backlinks}");

    let replaced = call(&manager, &summary, "replace_in_files", json!({ "query": "needle", "replacement": "pin", "paths": ["keep.log"] })).unwrap();
    assert_eq!(replaced["total"], 1);
    assert_eq!(std::fs::read(plain.dir.join("keep.log")).unwrap(), b"pin here\n");
}

#[test]
fn text_is_read_written_and_viewed_in_a_folder() {
    let plain = Plain::new("text");
    // CP949 text stays CP949 when saved.
    plain.put("old.txt", &[0xc7, 0xd1, 0xb1, 0xdb, b'\r', b'\n']);
    let manager = Manager::new(|_| {});
    // Two characters are too few to tell the encoding without knowing the user reads Korean.
    dispatch(&manager, "set_languages", json!({ "tags": ["ko-KR"] })).unwrap();
    let summary = open(&manager, &plain.dir, false).unwrap();
    let file = call(&manager, &summary, "text_read", json!({ "path": "old.txt" })).unwrap();
    assert_eq!(file["text"], "한글\n", "{file}");
    let written = call(
        &manager,
        &summary,
        "text_write",
        json!({ "path": "old.txt", "text": "한글 둘\n", "encoding": file["encoding"], "eol": file["eol"], "bom": file["bom"], "token": file["token"] }),
    );
    assert!(written.is_ok(), "{written:?}");
    assert_eq!(std::fs::read(plain.dir.join("old.txt")).unwrap(), [0xc7, 0xd1, 0xb1, 0xdb, b' ', 0xb5, 0xd1, b'\r', b'\n']);

    call(&manager, &summary, "file_create", json!({ "path": "new/note.md", "dir": false })).unwrap();
    assert!(plain.dir.join("new/note.md").is_file());

    let opened = call(&manager, &summary, "file_open", json!({ "file": { "path": "old.txt" } })).unwrap();
    assert_eq!(opened["kind"], "text", "{opened}");
    let from_commit = call(&manager, &summary, "file_open", json!({ "file": { "path": "old.txt", "commit": "0000000000000000000000000000000000000000" } }));
    assert_eq!(from_commit.unwrap_err().code, "no-repository");
}

#[test]
fn git_init_outside_is_noticed_and_the_repository_takes_over() {
    let plain = Plain::new("init");
    plain.put("a.txt", b"one\n");
    let manager = Manager::new(|_| {});
    let folder = open(&manager, &plain.dir, false).unwrap();
    let out = std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(&plain.dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(call(&manager, &folder, "check_repo", json!({})).unwrap(), json!(true));
    let repo = open(&manager, &plain.dir, false).unwrap();
    assert_eq!(repo["kind"], "repo");
    assert_eq!(repo["commits"], 0, "a repository with no commits yet has 0, not null");
    // The folder session gave way.
    assert_eq!(call(&manager, &folder, "summary", json!({})).unwrap_err().code, "not-found");
    assert_eq!(manager.open_paths().len(), 1);
}

fn git_init(dir: &Path) {
    let out = std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(out.status.success());
}

#[test]
fn the_folder_watch_leaves_repositories_inside_out_and_sees_them_come_and_go() {
    use ctxcairn_session::Event;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    let plain = Plain::new("nested-watch");
    plain.put("notes/a.txt", b"one\n");
    plain.put("tool/src/main.rs", b"fn main() {}\n");
    git_init(&plain.dir.join("tool"));
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    let manager = Manager::new(move |e| sink.lock().unwrap().push(e));
    let folder = open(&manager, &plain.dir, false).unwrap();
    let nested = || -> Vec<String> {
        call(&manager, &folder, "nested_list", json!({})).unwrap().as_array().unwrap().iter().map(|n| n["path"].as_str().unwrap().to_owned()).collect()
    };
    assert_eq!(nested(), ["tool"]);
    assert_eq!(call(&manager, &folder, "set_work_watch", json!({ "enabled": true })).unwrap(), true);
    std::thread::sleep(Duration::from_millis(300));
    let seen = |pick: fn(&Event) -> bool| {
        let deadline = Instant::now() + Duration::from_secs(6);
        while Instant::now() < deadline {
            if events.lock().unwrap().iter().any(pick) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    };

    // Files made inside the repository within: not this folder's.
    plain.put("tool/src/new.rs", b"x\n");
    std::thread::sleep(Duration::from_millis(1500));
    assert!(events.lock().unwrap().is_empty(), "{:?}", events.lock().unwrap());

    // A repository made in a watched folder.
    git_init(&plain.dir.join("notes"));
    assert!(seen(|e| matches!(e, Event::NestedChanged { .. })), "{:?}", events.lock().unwrap());
    assert_eq!(nested(), ["notes", "tool"]);
    // Inside it is no longer watched.
    std::thread::sleep(Duration::from_millis(300));
    events.lock().unwrap().clear();
    plain.put("notes/b.txt", b"two\n");
    std::thread::sleep(Duration::from_millis(1500));
    assert!(events.lock().unwrap().is_empty(), "{:?}", events.lock().unwrap());

    // One removed.
    std::fs::remove_dir_all(plain.dir.join("tool")).unwrap();
    assert!(seen(|e| matches!(e, Event::NestedChanged { .. })), "{:?}", events.lock().unwrap());
    assert_eq!(nested(), ["notes"]);

    // Removing `.git` turns it back into an ordinary folder, noticed without any other change, and changes inside it
    // are seen again.
    events.lock().unwrap().clear();
    std::fs::remove_dir_all(plain.dir.join("notes/.git")).unwrap();
    assert!(seen(|e| matches!(e, Event::NestedChanged { .. })), "{:?}", events.lock().unwrap());
    assert_eq!(nested(), Vec::<String>::new());
    std::thread::sleep(Duration::from_millis(300));
    events.lock().unwrap().clear();
    plain.put("notes/c.txt", b"three\n");
    assert!(seen(|e| matches!(e, Event::FilesChanged { .. })), "{:?}", events.lock().unwrap());
}

#[test]
fn a_deep_repository_the_explorer_finds_is_watched_for_its_git_going() {
    use ctxcairn_session::Event;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    // Deeper than the list is first read to: only the explorer comes across it.
    let plain = Plain::new("deep-watch");
    plain.put("a/b/c/d/e/deep/src.txt", b"x\n");
    git_init(&plain.dir.join("a/b/c/d/e/deep"));
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    let manager = Manager::new(move |e| sink.lock().unwrap().push(e));
    let folder = open(&manager, &plain.dir, false).unwrap();
    assert_eq!(call(&manager, &folder, "nested_list", json!({})).unwrap(), json!([]));
    assert_eq!(call(&manager, &folder, "set_work_watch", json!({ "enabled": true })).unwrap(), true);
    std::thread::sleep(Duration::from_millis(300));

    call(&manager, &folder, "dir_list", json!({ "path": "a/b/c/d/e" })).unwrap();
    assert_eq!(call(&manager, &folder, "nested_list", json!({})).unwrap()[0]["path"], "a/b/c/d/e/deep");
    std::thread::sleep(Duration::from_millis(500));
    events.lock().unwrap().clear();

    // Its `.git` going away is seen, though nothing else in that folder is watched.
    std::fs::remove_dir_all(plain.dir.join("a/b/c/d/e/deep/.git")).unwrap();
    let deadline = Instant::now() + Duration::from_secs(6);
    while Instant::now() < deadline && !events.lock().unwrap().iter().any(|e| matches!(e, Event::NestedChanged { .. })) {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(events.lock().unwrap().iter().any(|e| matches!(e, Event::NestedChanged { .. })), "{:?}", events.lock().unwrap());
    assert_eq!(call(&manager, &folder, "nested_list", json!({})).unwrap(), json!([]));
}

#[test]
fn drafts_follow_a_folder_into_its_repository_and_back() {
    let fixture = support::Fixture::new("folder-drafts");
    std::fs::create_dir_all(fixture.dir.join("sub")).unwrap();
    std::fs::write(fixture.dir.join("sub/note.txt"), "one\n").unwrap();
    let drafts = std::env::temp_dir().join(format!("ctxcairn-folder-drafts-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&drafts);
    let manager = Manager::new(|_| {});
    manager.set_draft_dir(drafts.clone());

    let folder = open(&manager, &fixture.dir.join("sub"), true).unwrap();
    let file = call(&manager, &folder, "text_read", json!({ "path": "note.txt" })).unwrap();
    let draft = json!({ "path": "note.txt", "text": "edited\n", "base": file["token"], "encoding": file["encoding"], "eol": file["eol"], "bom": false });
    call(&manager, &folder, "draft_save", draft).unwrap();
    assert_eq!(call(&manager, &folder, "draft_paths", json!({})).unwrap(), json!(["note.txt"]));

    let repo = open(&manager, &fixture.dir, false).unwrap();
    assert_eq!(call(&manager, &repo, "draft_paths", json!({})).unwrap(), json!(["sub/note.txt"]));
    let kept = call(&manager, &repo, "draft_read", json!({ "path": "sub/note.txt" })).unwrap();
    assert_eq!(kept["text"], "edited\n", "{kept}");

    let again = open(&manager, &fixture.dir.join("sub"), true).unwrap();
    assert_eq!(call(&manager, &again, "draft_paths", json!({})).unwrap(), json!(["note.txt"]));
    let _ = std::fs::remove_dir_all(&drafts);
}

#[test]
fn drafts_of_a_repository_inside_another_stay_with_it() {
    let fixture = support::Fixture::new("folder-drafts-nested");
    // A repository of its own inside the outer one, like a worktree kept inside its main one.
    std::fs::create_dir_all(fixture.dir.join("inner")).unwrap();
    std::fs::write(fixture.dir.join("inner/note.txt"), "one\n").unwrap();
    let out = std::process::Command::new("git").args(["init", "-q"]).current_dir(fixture.dir.join("inner")).output().unwrap();
    assert!(out.status.success());
    let drafts = std::env::temp_dir().join(format!("ctxcairn-folder-drafts-nested-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&drafts);
    let manager = Manager::new(|_| {});
    manager.set_draft_dir(drafts.clone());

    let inner = open(&manager, &fixture.dir.join("inner"), false).unwrap();
    let file = call(&manager, &inner, "text_read", json!({ "path": "note.txt" })).unwrap();
    let draft = json!({ "path": "note.txt", "text": "edited\n", "base": file["token"], "encoding": file["encoding"], "eol": file["eol"], "bom": false });
    call(&manager, &inner, "draft_save", draft).unwrap();

    let outer = open(&manager, &fixture.dir, false).unwrap();
    assert_eq!(call(&manager, &outer, "draft_paths", json!({})).unwrap(), json!([]));
    assert_eq!(call(&manager, &inner, "draft_paths", json!({})).unwrap(), json!(["note.txt"]));
    let _ = std::fs::remove_dir_all(&drafts);
}
