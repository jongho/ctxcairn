//! Working changes — status, staging (file, hunk, line), commit, and discard, run on a fixture repository.
//!
//! These are write features, so the check is "same result as doing it with git". Hunk staging is compared with `git add -p`.

#[path = "../../../fixtures/support.rs"]
mod support;

use std::io::Write;
use std::process::{Command, Stdio};

use ctxcairn_session::{ApiError, Manager, dispatch};
use serde_json::{Value, json};

struct Repo {
    fixture: support::Fixture,
    manager: Manager,
    session: u64,
    summary: Value,
}

fn open(tag: &str) -> Repo {
    let fixture = support::Fixture::new(tag);
    let manager = Manager::new(|_| {});
    let summary = dispatch(&manager, "open_repo", json!({ "path": fixture.dir })).unwrap();
    let session = summary["session"].as_u64().unwrap();
    Repo { fixture, manager, session, summary }
}

impl Repo {
    fn call(&self, command: &str, mut input: Value) -> Result<Value, ApiError> {
        input["session"] = json!(self.session);
        dispatch(&self.manager, command, input)
    }

    fn write(&self, path: &str, content: &str) {
        std::fs::write(self.fixture.dir.join(path), content).unwrap();
    }

    fn index(&self, path: &str) -> String {
        String::from_utf8(self.fixture.git(&["show", &format!(":{path}")])).unwrap()
    }

    fn worktree(&self, path: &str) -> String {
        std::fs::read_to_string(self.fixture.dir.join(path)).unwrap()
    }

    fn diff(&self, path: &str, staged: bool) -> Value {
        self.call("work_diff", json!({ "path": path, "staged": staged })).unwrap()
    }

    /// `[hunk, line]` indices of diff lines matching the condition.
    fn pick(&self, diff: &Value, want: impl Fn(usize, &str, &str) -> bool) -> Vec<Value> {
        let mut out = Vec::new();
        for (h, hunk) in diff["hunks"].as_array().unwrap().iter().enumerate() {
            for (l, line) in hunk["lines"].as_array().unwrap().iter().enumerate() {
                if want(h, line["k"].as_str().unwrap(), line["t"].as_str().unwrap()) {
                    out.push(json!([h, l]));
                }
            }
        }
        out
    }

    fn apply(&self, action: &str, path: &str, diff: &Value, lines: Vec<Value>) -> Result<Value, ApiError> {
        self.call("apply_lines", json!({ "path": path, "action": action, "token": diff["token"], "lines": lines }))
    }
}

fn codes(status: &Value, list: &str) -> Vec<String> {
    status[list].as_array().unwrap().iter().map(|e| format!("{}{}", e["code"].as_str().unwrap(), e["path"].as_str().unwrap())).collect()
}

const DIGITS_HEAD: &str = "one\ntwo\nTHREE\nfour\nfive\nsix\nseven\neight\nnine\nten\neleven\ntwelve\n";
/// Changes the first and last lines — far apart, so there are two hunks.
const DIGITS_EDIT: &str = "ONE\ntwo\nTHREE\nfour\nfive\nsix\nseven\neight\nnine\nten\neleven\nTWELVE\n";

#[test]
fn status_sorts_changes_into_staged_unstaged_untracked() {
    let r = open("w-status");
    assert_eq!(r.fixture.git_text(&["show", "HEAD:digits.txt"]), DIGITS_HEAD);
    r.write("digits.txt", DIGITS_EDIT);
    r.write("새 파일.txt", "x\n");
    std::fs::remove_file(r.fixture.dir.join("topic-a.txt")).unwrap();
    r.write("main.rs", "fn main() {}\n");
    r.fixture.git(&["add", "main.rs"]);
    r.fixture.git(&["mv", "topic-c.txt", "topic-z.txt"]);

    let s = r.call("status", json!({})).unwrap();
    assert_eq!(s["branch"], "main");
    assert_eq!(codes(&s, "staged"), ["Mmain.rs", "Rtopic-z.txt"]);
    assert_eq!(s["staged"][1]["oldPath"], "topic-c.txt");
    assert_eq!(codes(&s, "unstaged"), ["Mdigits.txt", "Dtopic-a.txt"]);
    assert_eq!(codes(&s, "untracked"), ["?새 파일.txt"]);
    assert_eq!((s["stagedTotal"].as_u64(), s["untrackedTotal"].as_u64()), (Some(2), Some(1)));
}

#[test]
fn whole_file_stage_and_unstage_round_trip() {
    let r = open("w-file");
    r.write("digits.txt", DIGITS_EDIT);
    r.write("new.txt", "x\n");
    std::fs::remove_file(r.fixture.dir.join("topic-a.txt")).unwrap();
    let paths = json!(["digits.txt", "new.txt", "topic-a.txt"]);
    let s = r.call("stage", json!({ "paths": paths })).unwrap();
    assert_eq!(codes(&s, "staged"), ["Mdigits.txt", "Anew.txt", "Dtopic-a.txt"]);
    assert!(s["unstaged"].as_array().unwrap().is_empty() && s["untracked"].as_array().unwrap().is_empty());

    let s = r.call("unstage", json!({ "paths": paths })).unwrap();
    assert!(s["staged"].as_array().unwrap().is_empty());
    assert_eq!(codes(&s, "unstaged"), ["Mdigits.txt", "Dtopic-a.txt"]);
    assert_eq!(codes(&s, "untracked"), ["?new.txt"]);
    // Working-folder contents were not touched.
    assert_eq!(r.worktree("digits.txt"), DIGITS_EDIT);
}

#[test]
fn staging_one_hunk_equals_git_add_p() {
    let ours = open("w-hunk-ours");
    ours.write("digits.txt", DIGITS_EDIT);
    let d = ours.diff("digits.txt", false);
    assert_eq!(d["hunks"].as_array().unwrap().len(), 2);
    let first_hunk = ours.pick(&d, |h, k, _| h == 0 && k != " ");
    ours.apply("stage", "digits.txt", &d, first_hunk).unwrap();

    // In the same repository, accept only the first hunk with git add -p (y, n).
    let theirs = support::Fixture::new("w-hunk-git");
    std::fs::write(theirs.dir.join("digits.txt"), DIGITS_EDIT).unwrap();
    let mut child = Command::new("git")
        .current_dir(&theirs.dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args(["add", "-p", "digits.txt"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"y\nn\n").unwrap();
    assert!(child.wait().unwrap().success());

    let expected = String::from_utf8(theirs.git(&["show", ":digits.txt"])).unwrap();
    assert_eq!(ours.index("digits.txt"), expected);
    assert_eq!(expected, DIGITS_EDIT.replace("TWELVE", "twelve"));
    // The remaining hunk is still an unstaged change.
    let s = ours.call("status", json!({})).unwrap();
    assert_eq!((codes(&s, "staged"), codes(&s, "unstaged")), (vec!["Mdigits.txt".to_owned()], vec!["Mdigits.txt".to_owned()]));
}

#[test]
fn staging_chosen_lines_only() {
    let r = open("w-lines");
    // Change three consecutive lines — 3 deletions and 3 additions in one hunk.
    r.write("digits.txt", &DIGITS_HEAD.replace("four\nfive\nsix\n", "FOUR\nFIVE\nSIX\n"));
    let d = r.diff("digits.txt", false);
    // Pick only "five → FIVE".
    let lines = r.pick(&d, |_, k, t| (k == "-" && t == "five") || (k == "+" && t == "FIVE"));
    assert_eq!(lines.len(), 2);
    r.apply("stage", "digits.txt", &d, lines).unwrap();
    assert_eq!(r.index("digits.txt"), DIGITS_HEAD.replace("five", "FIVE"));

    // Picking only an addition keeps the old line and puts the new one after the block — same as editing lines in git add -p.
    let d = r.diff("digits.txt", false);
    let lines = r.pick(&d, |_, k, t| k == "+" && t == "SIX");
    r.apply("stage", "digits.txt", &d, lines).unwrap();
    assert_eq!(r.index("digits.txt"), DIGITS_HEAD.replace("five", "FIVE").replace("six\n", "six\nSIX\n"));
}

#[test]
fn line_staging_survives_crlf_missing_newline_and_korean_paths() {
    let r = open("w-bytes");
    assert_eq!(r.index("crlf.txt"), "alpha\r\nBETA\r\ngamma\r\n");
    r.write("crlf.txt", "ALPHA\r\nBETA\r\nGAMMA\r\n");
    let d = r.diff("crlf.txt", false);
    let lines = r.pick(&d, |_, _, t| t.eq_ignore_ascii_case("alpha"));
    r.apply("stage", "crlf.txt", &d, lines).unwrap();
    assert_eq!(r.index("crlf.txt"), "ALPHA\r\nBETA\r\ngamma\r\n", "CRLF must be preserved");

    assert_eq!(r.index("no-eol.txt"), "no newline at end\nnow with one more line");
    r.write("no-eol.txt", "NO newline at end\nnow with one more line");
    let d = r.diff("no-eol.txt", false);
    let lines = r.pick(&d, |_, k, _| k != " ");
    r.apply("stage", "no-eol.txt", &d, lines).unwrap();
    assert_eq!(r.index("no-eol.txt"), "NO newline at end\nnow with one more line", "no trailing newline must appear");

    r.write("문서/읽어보기.md", "# 한글 경로\n\n내용을 고쳤다\n덧붙인 줄\n");
    let d = r.diff("문서/읽어보기.md", false);
    let lines = r.pick(&d, |_, _, t| t == "덧붙인 줄");
    r.apply("stage", "문서/읽어보기.md", &d, lines).unwrap();
    assert_eq!(r.index("문서/읽어보기.md"), "# 한글 경로\n\n내용\n덧붙인 줄\n");
}

#[test]
fn unstaging_and_discarding_chosen_lines() {
    let r = open("w-undo");
    r.write("digits.txt", DIGITS_EDIT);
    r.call("stage", json!({ "paths": ["digits.txt"] })).unwrap();
    assert_eq!(r.index("digits.txt"), DIGITS_EDIT);

    // Remove only the last-line change from what's staged.
    let d = r.diff("digits.txt", true);
    let lines = r.pick(&d, |_, _, t| t.eq_ignore_ascii_case("twelve"));
    r.apply("unstage", "digits.txt", &d, lines).unwrap();
    assert_eq!(r.index("digits.txt"), DIGITS_EDIT.replace("TWELVE", "twelve"));
    assert_eq!(r.worktree("digits.txt"), DIGITS_EDIT, "unstaging doesn't touch the working folder");

    // Discard the last-line change left in the working folder.
    let d = r.diff("digits.txt", false);
    let lines = r.pick(&d, |_, k, _| k != " ");
    r.apply("discard", "digits.txt", &d, lines).unwrap();
    assert_eq!(r.worktree("digits.txt"), DIGITS_EDIT.replace("TWELVE", "twelve"));
    let s = r.call("status", json!({})).unwrap();
    assert!(s["unstaged"].as_array().unwrap().is_empty());
}

#[test]
fn part_of_an_untracked_file_can_be_staged() {
    let r = open("w-new");
    r.write("notes.txt", "first\nsecond\nthird\n");
    let d = r.diff("notes.txt", false);
    assert_eq!(d["status"], "A");
    let lines = r.pick(&d, |_, _, t| t == "second");
    r.apply("stage", "notes.txt", &d, lines).unwrap();
    assert_eq!(r.index("notes.txt"), "second\n");
    assert_eq!(r.worktree("notes.txt"), "first\nsecond\nthird\n");
}

#[test]
fn a_changed_file_invalidates_the_picked_lines() {
    let r = open("w-stale");
    r.write("digits.txt", DIGITS_EDIT);
    let d = r.diff("digits.txt", false);
    let lines = r.pick(&d, |h, k, _| h == 0 && k != " ");
    // The file changed again while lines were being picked.
    r.write("digits.txt", &DIGITS_EDIT.replace("two", "2"));
    let err = r.apply("stage", "digits.txt", &d, lines).unwrap_err();
    assert_eq!(err.code, "stale");
    assert_eq!(r.index("digits.txt"), DIGITS_HEAD, "nothing should be staged");

    let d = r.diff("digits.txt", false);
    let context_only = r.pick(&d, |_, k, _| k == " ");
    let err = r.apply("stage", "digits.txt", &d, context_only).unwrap_err();
    assert_eq!(err.code, "bad-request", "picking only context lines leaves nothing to do");
}

#[test]
fn discarding_files_restores_tracked_and_removes_untracked() {
    let r = open("w-discard");
    r.write("digits.txt", DIGITS_EDIT);
    r.write("junk.txt", "x\n");
    let paths = json!(["digits.txt", "junk.txt"]);
    let token = r.call("discard_preview", json!({ "paths": paths })).unwrap();
    let original = std::fs::read(r.fixture.dir.join("junk.txt")).unwrap();
    std::fs::write(r.fixture.dir.join("junk.txt"), "later").unwrap();
    let request = json!({ "paths": paths, "token": token });
    assert_eq!(r.call("discard", request.clone()).unwrap_err().code, "preview-changed");
    std::fs::write(r.fixture.dir.join("junk.txt"), original).unwrap();
    let s = r.call("discard", request).unwrap();
    assert!(s["unstaged"].as_array().unwrap().is_empty() && s["untracked"].as_array().unwrap().is_empty());
    assert_eq!(r.worktree("digits.txt"), DIGITS_HEAD);
    assert!(!r.fixture.dir.join("junk.txt").exists());
    let log = std::fs::read_to_string(r.fixture.dir.join(".git/ctxcairn/oplog.jsonl")).unwrap();
    let last: Value = serde_json::from_str(log.lines().last().unwrap()).unwrap();
    assert_eq!((last["kind"].as_str(), last["irreversible"].as_bool()), (Some("discard"), Some(true)));
}

#[test]
fn commit_and_amend_move_head_and_refresh_the_graph() {
    let r = open("w-commit");
    let head = r.fixture.git_text(&["rev-parse", "HEAD"]);
    r.write("digits.txt", DIGITS_EDIT);
    r.call("stage", json!({ "paths": ["digits.txt"] })).unwrap();
    let done = r.call("commit", json!({ "message": "숫자를 대문자로\n\n본문 한 줄" })).unwrap();
    let id = done["id"].as_str().unwrap();
    assert_ne!(id, head.trim());
    assert_eq!(r.fixture.git_text(&["log", "-1", "--format=%s|%b|%P"]).trim(), format!("숫자를 대문자로|본문 한 줄\n|{}", head.trim()));
    assert!(done["status"]["staged"].as_array().unwrap().is_empty());

    // The graph was swapped right away — no waiting for the watcher.
    let s = r.call("summary", json!({})).unwrap();
    assert_eq!(s["commits"].as_u64().unwrap(), r.summary["commits"].as_u64().unwrap() + 1);
    let rows = r.call("graph_rows", json!({ "generation": s["generation"], "offset": 0, "limit": 3 })).unwrap();
    assert!(rows["rows"].as_array().unwrap().iter().any(|row| row["id"] == id && row["head"] == true));

    let amended = r.call("commit", json!({ "message": "고친 제목", "amend": true })).unwrap();
    assert_ne!(amended["id"], done["id"]);
    assert_eq!(r.fixture.git_text(&["log", "-1", "--format=%s|%P"]).trim(), format!("고친 제목|{}", head.trim()));
    assert_eq!(r.call("summary", json!({})).unwrap()["commits"], s["commits"]);

    assert_eq!(r.call("commit", json!({ "message": "  \n" })).unwrap_err().code, "bad-request");
    // With nothing staged git refuses. Its message is passed through as is.
    let nothing = r.call("commit", json!({ "message": "빈 커밋" })).unwrap_err();
    assert_eq!(nothing.code, "git");
    assert!(nothing.message.contains("nothing to commit") || nothing.message.contains("no changes added"), "{}", nothing.message);

    let kinds: Vec<String> = std::fs::read_to_string(r.fixture.dir.join(".git/ctxcairn/oplog.jsonl"))
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap()["kind"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(kinds, ["stage", "commit", "amend"]);
}

#[test]
fn hooks_run_and_their_refusal_is_shown() {
    let r = open("w-hooks");
    let hook = |name: &str, body: &str| {
        let path = r.fixture.dir.join(".git/hooks").join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        // Git for Windows runs a hook that exists; elsewhere it must be executable.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    };
    let head = r.fixture.git_text(&["rev-parse", "HEAD"]);
    r.write("digits.txt", DIGITS_EDIT);
    r.call("stage", json!({ "paths": ["digits.txt"] })).unwrap();

    hook("pre-commit", "echo '검사에서 막았다: 대문자 금지' >&2\nexit 1");
    let refused = r.call("commit", json!({ "message": "막힐 커밋" })).unwrap_err();
    assert_eq!(refused.code, "git");
    assert!(refused.message.contains("검사에서 막았다: 대문자 금지"), "{}", refused.message);
    assert_eq!(r.fixture.git_text(&["rev-parse", "HEAD"]), head, "nothing is committed when a hook blocks");

    hook("pre-commit", "exit 0");
    hook("commit-msg", "printf ' [훅이 붙임]' >> \"$1\"");
    r.call("commit", json!({ "message": "훅을 지나는 커밋" })).unwrap();
    // The commit-msg hook modified the message.
    assert!(r.fixture.git_text(&["log", "-1", "--format=%B"]).contains("[훅이 붙임]"));
}

#[test]
fn status_of_ten_thousand_tracked_files_is_within_budget() {
    let r = open("w-many");
    let dir = r.fixture.dir.join("many");
    for d in 0..100 {
        let sub = dir.join(format!("d{d:03}"));
        std::fs::create_dir_all(&sub).unwrap();
        for f in 0..100 {
            std::fs::write(sub.join(format!("f{f:03}.txt")), format!("{d} {f}\n")).unwrap();
        }
    }
    r.fixture.git(&["add", "many"]);
    r.fixture.git(&["commit", "-q", "-m", "파일 1만 개"]);
    r.write("many/d050/f050.txt", "changed\n");
    // The first call warms the disk cache. The next one is measured.
    r.call("status", json!({})).unwrap();
    let s = r.call("status", json!({})).unwrap();
    assert_eq!(codes(&s, "unstaged"), ["Mmany/d050/f050.txt"]);
    let ms = s["readMs"].as_f64().unwrap();
    eprintln!("status of 10,000 tracked files: {ms:.1} ms");
    assert!(ms < 300.0, "over the 300 ms budget: {ms:.1} ms");
}

#[test]
fn worktree_watch_reports_real_changes_only_and_can_be_turned_off() {
    use ctxcairn_session::Event;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    let fixture = support::Fixture::new("w-watch");
    std::fs::write(fixture.dir.join(".gitignore"), "build/\n").unwrap();
    fixture.git(&["add", ".gitignore"]);
    fixture.git(&["commit", "-q", "-m", "무시할 폴더"]);
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    let manager = Manager::new(move |e| sink.lock().unwrap().push(e));
    let summary = dispatch(&manager, "open_repo", json!({ "path": fixture.dir })).unwrap();
    let session = summary["session"].clone();
    let work_events = || events.lock().unwrap().iter().filter(|e| matches!(e, Event::WorkChanged { .. })).count();
    let wait_for = |more_than: usize| {
        let deadline = Instant::now() + Duration::from_secs(6);
        while work_events() <= more_than && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        work_events() > more_than
    };

    // When off, editing files produces no events.
    std::fs::write(fixture.dir.join("digits.txt"), "edited while off\n").unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(work_events(), 0);

    assert_eq!(dispatch(&manager, "set_work_watch", json!({ "session": session, "enabled": true })).unwrap(), true);
    std::thread::sleep(Duration::from_millis(300));

    // If only files git ignores change, the status is the same, so no event.
    std::fs::create_dir_all(fixture.dir.join("build")).unwrap();
    for i in 0..20 {
        std::fs::write(fixture.dir.join(format!("build/out{i}.o")), "x").unwrap();
    }
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(work_events(), 0, "an event arrived because of ignored files");

    // Editing a tracked file produces an event.
    std::fs::write(fixture.dir.join("main.rs"), "fn main() { /* edited */ }\n").unwrap();
    assert!(wait_for(0), "a file was edited but work-changed didn't arrive");
    // Editing an already modified file again also produces one (same status letter, different content).
    let before = work_events();
    std::fs::write(fixture.dir.join("main.rs"), "fn main() { /* edited again, longer */ }\n").unwrap();
    assert!(wait_for(before), "the same file was edited again but no event arrived");

    assert_eq!(dispatch(&manager, "set_work_watch", json!({ "session": session, "enabled": false })).unwrap(), false);
    std::thread::sleep(Duration::from_millis(300));
    let before = work_events();
    std::fs::write(fixture.dir.join("crlf.txt"), "edited after off\n").unwrap();
    std::thread::sleep(Duration::from_millis(2000));
    assert_eq!(work_events(), before, "events kept arriving after turning it off");
}

/// A worktree inside the working folder isn't watched: its own edits don't reach the main worktree's session. Folders
/// that appear later are still watched.
#[test]
fn working_folder_watch_skips_nested_worktrees() {
    use ctxcairn_session::Event;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    let fixture = support::Fixture::new("w-watch-nested");
    let nested = fixture.dir.join(".worktrees/inner");
    fixture.git(&["worktree", "add", "-q", "--detach", nested.to_str().unwrap()]);
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    let manager = Manager::new(move |e| sink.lock().unwrap().push(e));
    let summary = dispatch(&manager, "open_repo", json!({ "path": fixture.dir })).unwrap();
    let session = summary["session"].clone();
    let work_events = || events.lock().unwrap().iter().filter(|e| matches!(e, Event::WorkChanged { .. })).count();
    let wait_for = |more_than: usize| {
        let deadline = Instant::now() + Duration::from_secs(6);
        while work_events() <= more_than && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        work_events() > more_than
    };
    assert_eq!(dispatch(&manager, "set_work_watch", json!({ "session": session, "enabled": true })).unwrap(), true);
    std::thread::sleep(Duration::from_millis(300));
    events.lock().unwrap().clear();

    // Edits deep in the nested worktree: nothing.
    std::fs::create_dir_all(nested.join("deep/er")).unwrap();
    std::fs::write(nested.join("deep/er/file.txt"), "x").unwrap();
    std::fs::write(nested.join("main.rs"), "fn main() { /* nested */ }\n").unwrap();
    std::thread::sleep(Duration::from_millis(2000));
    assert_eq!(work_events(), 0, "the nested worktree's edits reached the main session");

    // The main worktree's own files still are watched.
    std::fs::write(fixture.dir.join("main.rs"), "fn main() { /* main */ }\n").unwrap();
    assert!(wait_for(0), "a file was edited but work-changed didn't arrive");

    // A folder created next to `.worktrees` after watching started is watched too.
    std::fs::create_dir_all(fixture.dir.join("later")).unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    let before = work_events();
    std::fs::write(fixture.dir.join("later/new.txt"), "x").unwrap();
    assert!(wait_for(before), "a file in a folder made later didn't raise work-changed");

    // A folder moved in from outside arrives as a rename alone, never as a creation. It is watched too.
    let outside = fixture.dir.with_file_name(format!("{}-outside", fixture.dir.file_name().unwrap().to_string_lossy()));
    let _ = std::fs::remove_dir_all(&outside);
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("first.txt"), "x").unwrap();
    std::fs::rename(&outside, fixture.dir.join("moved-in")).unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    let before = work_events();
    std::fs::write(fixture.dir.join("moved-in/second.txt"), "x").unwrap();
    assert!(wait_for(before), "a file in a folder moved in didn't raise work-changed");
}

#[test]
fn working_folder_watch_skips_repositories_inside_and_sees_new_ones() {
    use ctxcairn_session::Event;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    let fixture = support::Fixture::new("w-watch-own");
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    let manager = Manager::new(move |e| sink.lock().unwrap().push(e));
    let summary = dispatch(&manager, "open_repo", json!({ "path": fixture.dir })).unwrap();
    let r = Repo { fixture, manager, session: summary["session"].as_u64().unwrap(), summary };
    nested_repo(&r, "clones/tool");
    let count = |pick: fn(&Event) -> bool| events.lock().unwrap().iter().filter(|e| pick(e)).count();
    let wait = |pick: fn(&Event) -> bool| {
        let deadline = Instant::now() + Duration::from_secs(6);
        while count(pick) == 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        count(pick) > 0
    };
    assert_eq!(r.call("set_work_watch", json!({ "enabled": true })).unwrap(), true);
    std::thread::sleep(Duration::from_millis(300));
    events.lock().unwrap().clear();

    // Edits inside the repository of its own: nothing reaches this session.
    std::fs::create_dir_all(r.fixture.dir.join("clones/tool/build/out")).unwrap();
    std::fs::write(r.fixture.dir.join("clones/tool/build/out/a.o"), "x").unwrap();
    std::fs::write(r.fixture.dir.join("clones/tool/inner.txt"), "changed\n").unwrap();
    std::thread::sleep(Duration::from_millis(2000));
    assert_eq!(events.lock().unwrap().len(), 0, "{:?}", events.lock().unwrap());

    // A repository made in a watched folder is noticed.
    std::fs::create_dir_all(r.fixture.dir.join("later")).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    let ok = Command::new("git").current_dir(r.fixture.dir.join("later")).args(["init", "-q"]).status().unwrap().success();
    assert!(ok);
    assert!(wait(|e| matches!(e, Event::NestedChanged { .. })), "{:?}", events.lock().unwrap());
    let list = r.call("nested_list", json!({})).unwrap();
    let paths: Vec<&str> = list.as_array().unwrap().iter().map(|n| n["path"].as_str().unwrap()).collect();
    assert_eq!(paths, ["clones/tool", "later"]);

    // One moved in from outside: only its folder arriving is seen.
    let outside = std::env::temp_dir().join(format!("ctxcairn-moved-in-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&outside);
    std::fs::create_dir_all(&outside).unwrap();
    assert!(Command::new("git").current_dir(&outside).args(["init", "-q"]).status().unwrap().success());
    events.lock().unwrap().clear();
    std::fs::rename(&outside, r.fixture.dir.join("moved")).unwrap();
    assert!(wait(|e| matches!(e, Event::NestedChanged { .. })), "{:?}", events.lock().unwrap());
    let list = r.call("nested_list", json!({})).unwrap();
    assert!(list.as_array().unwrap().iter().any(|n| n["path"] == "moved"), "{list}");

    // One removed: its `.git` isn't watched, but the folder holding it is.
    events.lock().unwrap().clear();
    std::fs::remove_dir_all(r.fixture.dir.join("clones/tool")).unwrap();
    assert!(wait(|e| matches!(e, Event::NestedChanged { .. })), "{:?}", events.lock().unwrap());
    let list = r.call("nested_list", json!({})).unwrap();
    assert!(!list.as_array().unwrap().iter().any(|n| n["path"] == "clones/tool"), "{list}");
}

#[test]
fn open_files_inside_a_repository_inside_are_watched_through_replacements() {
    use ctxcairn_session::Event;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    let fixture = support::Fixture::new("w-open-files");
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    let manager = Manager::new(move |e| sink.lock().unwrap().push(e));
    let summary = dispatch(&manager, "open_repo", json!({ "path": fixture.dir })).unwrap();
    let r = Repo { fixture, manager, session: summary["session"].as_u64().unwrap(), summary };
    nested_repo(&r, "clones/tool");
    // Only the file inside the repository within is watched; the other is the folder watch's.
    r.call("watch_open_files", json!({ "paths": ["clones/tool/inner.txt", "digits.txt"] })).unwrap();
    let changed = || {
        events.lock().unwrap().iter().filter_map(|e| match e {
            Event::OpenFilesChanged { paths, .. } => Some(paths.clone()),
            _ => None,
        }).flatten().collect::<Vec<_>>()
    };
    let wait = || {
        let deadline = Instant::now() + Duration::from_secs(5);
        while changed().is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    // Saved the way many editors do: a new file renamed over the old one. Twice, so the watch outlived the first.
    for round in 0..2 {
        events.lock().unwrap().clear();
        let dir = r.fixture.dir.join("clones/tool");
        std::fs::write(dir.join(".inner.txt.tmp"), format!("round {round}\n")).unwrap();
        std::fs::rename(dir.join(".inner.txt.tmp"), dir.join("inner.txt")).unwrap();
        wait();
        assert_eq!(changed(), ["clones/tool/inner.txt"], "round {round}");
    }
    r.call("watch_open_files", json!({ "paths": [] })).unwrap();
    events.lock().unwrap().clear();
    std::fs::write(r.fixture.dir.join("clones/tool/inner.txt"), "after\n").unwrap();
    std::thread::sleep(Duration::from_millis(800));
    assert!(changed().is_empty());
}

/// A lock left by another git command (another worktree's fetch, an editor's git) is told apart from other failures,
/// so the UI can say to try again.
#[test]
fn a_held_lock_is_reported_as_such() {
    let r = open("w-lock-held");
    r.write("locked.txt", "x\n");
    let lock = r.fixture.dir.join(".git/index.lock");
    std::fs::write(&lock, "").unwrap();
    let err = r.call("stage", json!({ "paths": ["locked.txt"] })).unwrap_err();
    std::fs::remove_file(&lock).unwrap();
    assert_eq!(err.code, "lock-held", "{}", err.message);
    r.call("stage", json!({ "paths": ["locked.txt"] })).unwrap();
}

#[test]
fn all_changes_are_staged_past_the_list_limit_and_a_long_command_line() {
    let r = open("w-all");
    let dir = r.fixture.dir.join("many-new-files-with-rather-long-names-to-fill-the-command-line");
    std::fs::create_dir_all(&dir).unwrap();
    for i in 0..2500 {
        std::fs::write(dir.join(format!("generated-output-file-number-{i:05}.txt")), "x\n").unwrap();
    }
    let before = r.call("status", json!({})).unwrap();
    assert_eq!(before["untracked"].as_array().unwrap().len(), 2000, "the list stops at its limit");
    let staged = r.call("stage", json!({ "all": true })).unwrap();
    assert!(staged["stagedTotal"].as_u64().unwrap() >= 2500, "{}", staged["stagedTotal"]);
    assert_eq!(staged["untrackedTotal"], 0);
    let unstaged = r.call("unstage", json!({ "all": true })).unwrap();
    assert_eq!(unstaged["stagedTotal"], 0);
    assert!(r.call("stage", json!({ "paths": [] })).is_err());
}

#[test]
fn unstaging_an_am_file_without_head_keeps_working_edits() {
    let dir = std::env::temp_dir().join(format!("ctxcairn-unborn-unstage-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    struct Guard(std::path::PathBuf);
    impl Drop for Guard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _guard = Guard(dir.clone());

    let out = Command::new("git").current_dir(&dir).args(["init", "-q", "-b", "main"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));

    let manager = Manager::new(|_| {});
    let session = dispatch(&manager, "open_repo", json!({ "path": dir })).unwrap()["session"].as_u64().unwrap();
    let call = |cmd: &str, mut input: Value| {
        input["session"] = json!(session);
        dispatch(&manager, cmd, input)
    };

    std::fs::write(dir.join("a.txt"), "staged\n").unwrap();
    call("stage", json!({ "paths": ["a.txt"] })).unwrap();
    // Edit again so the file is `AM` with no HEAD commit.
    std::fs::write(dir.join("a.txt"), "working\n").unwrap();

    let s = call("unstage", json!({ "paths": ["a.txt"] })).unwrap();
    assert_eq!(codes(&s, "staged"), Vec::<String>::new());
    assert_eq!(codes(&s, "untracked"), ["?a.txt"]);
    assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "working\n");
}

#[test]
fn unstaging_a_single_rename_unstages_both_paths() {
    let r = open("w-unstage-rename");
    r.fixture.git(&["mv", "topic-c.txt", "topic-z.txt"]);
    r.write("topic-z.txt", "edited after rename\n");

    let s = r.call("unstage", json!({ "paths": ["topic-z.txt"] })).unwrap();
    assert_eq!(codes(&s, "staged"), Vec::<String>::new(), "old path must not stay staged as deleted");
    assert_eq!(codes(&s, "unstaged"), ["Dtopic-c.txt"]);
    assert_eq!(codes(&s, "untracked"), ["?topic-z.txt"]);
    assert_eq!(r.worktree("topic-z.txt"), "edited after rename\n");
}

#[test]
fn unstaging_a_copy_leaves_its_source_staged() {
    let r = open("w-unstage-copy");
    r.fixture.git(&["config", "status.renames", "copies"]);
    r.write("topic-a.txt", "staged change on the source\n");
    r.fixture.git(&["add", "topic-a.txt"]);
    r.write("topic-copy.txt", "staged change on the source\n");
    r.fixture.git(&["add", "topic-copy.txt"]);

    let s = r.call("unstage", json!({ "paths": ["topic-copy.txt"] })).unwrap();
    assert_eq!(codes(&s, "staged"), ["Mtopic-a.txt"], "the source's own staged change stays");
    assert_eq!(codes(&s, "untracked"), ["?topic-copy.txt"]);
}

#[test]
fn discarding_lines_of_an_untracked_file_is_rejected() {
    let r = open("w-discard-untracked-lines");
    r.write("notes.txt", "first\nsecond\nthird\n");
    let d = r.diff("notes.txt", false);
    assert_eq!(d["untracked"], json!(true), "the diff tells the screen to offer no line discard");
    let lines = r.pick(&d, |_, _, t| t == "second");
    let err = r.apply("discard", "notes.txt", &d, lines).unwrap_err();
    assert_eq!(err.code, "bad-request", "{}", err.message);
    assert_eq!(r.worktree("notes.txt"), "first\nsecond\nthird\n");
}

/// Makes `rel` (inside the fixture) a repository of its own with one commit, the way a cloned project would sit there.
fn nested_repo(r: &Repo, rel: &str) {
    let dir = r.fixture.dir.join(rel);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("inner.txt"), "inner\n").unwrap();
    for args in [&["init", "-q"][..], &["add", "-A"], &["-c", "user.name=Hana Kim", "-c", "user.email=hana@example.test", "commit", "-q", "-m", "inner"]] {
        let ok = Command::new("git").current_dir(&dir).env("GIT_CONFIG_GLOBAL", "/dev/null").args(args).status().unwrap().success();
        assert!(ok, "git {args:?}");
    }
}

#[test]
fn a_repository_inside_is_listed_once_and_never_staged_or_discarded() {
    let r = open("w-nested");
    nested_repo(&r, "vendor/other");
    r.write("new.txt", "new\n");
    let status = r.call("status", json!({})).unwrap();
    let untracked = status["untracked"].as_array().unwrap();
    let nested: Vec<&str> = untracked.iter().filter(|e| e["nestedRepo"] == true).map(|e| e["path"].as_str().unwrap()).collect();
    assert_eq!(nested, ["vendor/other/"]);
    assert!(untracked.iter().any(|e| e["path"] == "new.txt" && e["nestedRepo"] == false));

    for path in ["vendor/other/", "vendor/other", "vendor/other/inner.txt", "vendor", ".", "./"] {
        assert_eq!(r.call("stage", json!({ "paths": [path] })).unwrap_err().code, "nested-repository", "{path}");
        assert_eq!(r.call("discard", json!({ "paths": [path] })).unwrap_err().code, "nested-repository", "{path}");
    }
    assert_eq!(r.call("stage", json!({ "paths": ["sub/../vendor"] })).unwrap_err().code, "bad-request");
    // Staging everything leaves the repository out.
    r.call("stage", json!({ "all": true })).unwrap();
    let staged = r.fixture.git_text(&["ls-files", "-s"]);
    assert!(staged.contains("\tnew.txt"), "{staged}");
    assert!(!staged.contains("vendor/other"), "no gitlink was recorded: {staged}");
    assert!(r.fixture.dir.join("vendor/other/inner.txt").exists());
}

#[test]
fn a_submodule_can_be_staged_but_not_discarded() {
    let r = open("w-submodule");
    nested_repo(&r, "libs/foo");
    // Recorded as a gitlink the way `git submodule add` leaves it, without needing a remote to clone from.
    let inner = r.fixture.dir.join("libs/foo");
    let head = String::from_utf8(Command::new("git").current_dir(&inner).args(["rev-parse", "HEAD"]).output().unwrap().stdout).unwrap();
    r.fixture.git(&["update-index", "--add", "--cacheinfo", &format!("160000,{},libs/foo", head.trim())]);
    r.fixture.git(&["commit", "-q", "-m", "add submodule"]);
    std::fs::write(inner.join("inner.txt"), "changed\n").unwrap();

    let status = r.call("status", json!({})).unwrap();
    let entry = status["unstaged"].as_array().unwrap().iter().find(|e| e["path"] == "libs/foo").cloned().unwrap();
    assert_eq!(entry["submodule"], "S.M.");
    assert_eq!(entry["nestedRepo"], false);
    assert_eq!(r.call("discard", json!({ "paths": ["libs/foo"] })).unwrap_err().code, "submodule");
    assert_eq!(r.call("stage", json!({ "paths": ["libs/foo/inner.txt"] })).unwrap_err().code, "nested-repository");
    // Its diff is the commits it points to and what is going on inside, not file contents.
    let diff = r.diff("libs/foo", false);
    assert_eq!((diff["submodule"].as_bool(), diff["submoduleState"].as_str()), (Some(true), Some("S.M.")), "{diff}");
    assert_eq!(diff["submoduleOld"], head.trim());
    assert_eq!(diff["submoduleNew"], head.trim(), "checked out at the same commit");

    // Checked out at a new commit, then staged: the staged diff goes from the recorded commit to the new one.
    std::process::Command::new("git")
        .current_dir(&inner)
        .args(["-c", "user.name=Hana Kim", "-c", "user.email=hana@example.test", "commit", "-q", "-am", "next"])
        .status()
        .unwrap();
    let next = String::from_utf8(Command::new("git").current_dir(&inner).args(["rev-parse", "HEAD"]).output().unwrap().stdout).unwrap();
    assert_eq!(r.diff("libs/foo", false)["submoduleState"], "SC..");
    r.call("stage", json!({ "paths": ["libs/foo"] })).unwrap();
    let staged = r.diff("libs/foo", true);
    assert_eq!((staged["submoduleOld"].as_str(), staged["submoduleNew"].as_str()), (Some(head.trim()), Some(next.trim())), "{staged}");
}

#[test]
fn a_repository_inside_can_be_ignored() {
    let r = open("w-nested-ignore");
    nested_repo(&r, "clones/a[1]");
    std::fs::write(r.fixture.dir.join(".gitignore"), "*.log").unwrap();
    assert_eq!(r.call("ignore_nested", json!({ "path": "new.txt" })).unwrap_err().code, "bad-request");
    let status = r.call("ignore_nested", json!({ "path": "clones/a[1]/" })).unwrap();
    assert!(status["untracked"].as_array().unwrap().iter().all(|e| e["nestedRepo"] == false), "{status}");
    assert_eq!(std::fs::read_to_string(r.fixture.dir.join(".gitignore")).unwrap(), "*.log\n/clones/a\\[1]/\n");
}

#[test]
fn staging_or_committing_in_a_repository_inside_is_reported() {
    use ctxcairn_session::Event;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    let fixture = support::Fixture::new("w-nested-heads");
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    let manager = Manager::new(move |e| sink.lock().unwrap().push(e));
    let summary = dispatch(&manager, "open_repo", json!({ "path": fixture.dir })).unwrap();
    let r = Repo { fixture, manager, session: summary["session"].as_u64().unwrap(), summary };
    nested_repo(&r, "clones/tool");
    // A path that isn't a repository inside is passed over.
    r.call("watch_nested_heads", json!({ "paths": ["clones/tool", "digits.txt"] })).unwrap();
    let reported = || {
        events.lock().unwrap().iter().filter_map(|e| match e {
            Event::NestedReposChanged { paths, .. } => Some(paths.clone()),
            _ => None,
        }).flatten().collect::<Vec<_>>()
    };
    let dir = r.fixture.dir.join("clones/tool");
    std::fs::write(dir.join("inner.txt"), "changed\n").unwrap();
    std::thread::sleep(Duration::from_millis(500));
    assert!(reported().is_empty(), "editing a file there touches neither HEAD nor the index");
    assert!(Command::new("git").current_dir(&dir).env("GIT_CONFIG_GLOBAL", "/dev/null").args(["add", "-A"]).status().unwrap().success());
    let deadline = Instant::now() + Duration::from_secs(5);
    while reported().is_empty() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(reported(), ["clones/tool"]);

    // An empty list stops watching.
    r.call("watch_nested_heads", json!({ "paths": [] })).unwrap();
    events.lock().unwrap().clear();
    assert!(Command::new("git").current_dir(&dir).env("GIT_CONFIG_GLOBAL", "/dev/null").args(["-c", "user.name=Hana Kim", "-c", "user.email=hana@example.test", "commit", "-q", "-m", "two"]).status().unwrap().success());
    std::thread::sleep(Duration::from_millis(600));
    assert!(reported().is_empty());
}

#[test]
fn a_change_past_the_diff_limit_reports_its_sizes_without_a_diff() {
    let r = open("w-large");
    let big = "line\n".repeat(500_000); // 2.5 MB, past the 2 MB limit
    r.write("big.txt", &big);
    let d = r.diff("big.txt", false);
    assert_eq!(d["tooLarge"], true);
    assert_eq!(d["newSize"], big.len() as u64);
    assert!(d["hunks"].as_array().is_none_or(|h| h.is_empty()));
    // Staged, the sizes come from the objects.
    r.call("stage", json!({ "paths": ["big.txt"] })).unwrap();
    let d = r.diff("big.txt", true);
    assert_eq!(d["tooLarge"], true);
    assert_eq!(d["newSize"], big.len() as u64);
    // Asked for anyway, the diff is made.
    let d = r.call("work_diff", json!({ "path": "big.txt", "staged": true, "force": true })).unwrap();
    assert_ne!(d["tooLarge"], true);
    assert_eq!(d["added"], 500_000);
}

#[test]
fn all_lines_of_a_deleted_file_stage_unstage_and_discard_the_deletion() {
    let r = open("w-lines-deleted");
    std::fs::remove_file(r.fixture.dir.join("digits.txt")).unwrap();
    let all = |d: &Value| r.pick(d, |_, k, _| k == "-");

    // Staging every line stages the deletion, not an empty file.
    let d = r.diff("digits.txt", false);
    let status = r.apply("stage", "digits.txt", &d, all(&d)).unwrap();
    assert!(codes(&status, "staged").contains(&"Ddigits.txt".to_owned()), "{status}");
    assert!(r.fixture.git_text(&["ls-files", "--", "digits.txt"]).is_empty());

    // Unstaging every line puts it back in the index.
    let d = r.diff("digits.txt", true);
    r.apply("unstage", "digits.txt", &d, all(&d)).unwrap();
    assert_eq!(r.index("digits.txt"), DIGITS_HEAD);

    // Part of it can't be brought back; all of it brings the file back.
    let d = r.diff("digits.txt", false);
    let some = r.pick(&d, |_, k, t| k == "-" && t == "two");
    assert_eq!(r.apply("discard", "digits.txt", &d, some).unwrap_err().code, "bad-request");
    r.apply("discard", "digits.txt", &d, all(&d)).unwrap();
    assert_eq!(r.worktree("digits.txt"), DIGITS_HEAD);

    // Part of it can be staged: the file stays, without those lines.
    std::fs::remove_file(r.fixture.dir.join("digits.txt")).unwrap();
    let d = r.diff("digits.txt", false);
    let some = r.pick(&d, |_, k, t| k == "-" && t == "two");
    r.apply("stage", "digits.txt", &d, some).unwrap();
    assert_eq!(r.index("digits.txt"), DIGITS_HEAD.replace("two\n", ""));
}

#[test]
fn worktree_remove_preview_tracks_ignored_files_and_detached_unique_commits() {
    let r = open("w-wt-remove-guards");
    r.write(".gitignore", "ignored.txt\n");
    r.fixture.git(&["add", ".gitignore"]);
    r.fixture.git(&["commit", "-q", "-m", "add gitignore"]);

    let wt = r.fixture.dir.with_file_name(format!("{}-wt", r.fixture.dir.file_name().unwrap().to_string_lossy()));
    let _ = std::fs::remove_dir_all(&wt);
    r.fixture.git(&["branch", "side"]);
    r.fixture.git(&["checkout", "-q", "side"]);
    r.write("side.txt", "unique\n");
    r.fixture.git(&["add", "side.txt"]);
    r.fixture.git(&["commit", "-q", "-m", "side commit"]);
    r.fixture.git(&["checkout", "-q", "-"]);
    r.fixture.git(&["worktree", "add", "-q", "--detach", wt.to_str().unwrap(), "side"]);

    let wt_str = wt.to_string_lossy().into_owned();
    let p1 = r.call("worktree_remove_preview", json!({ "path": wt_str })).unwrap();
    assert_eq!(p1["ignoredTotal"], 0);
    assert_eq!(p1["unique"], 0);

    // Adding an ignored file invalidates the preview token and surfaces it in the new preview.
    std::fs::write(wt.join("ignored.txt"), "secret\n").unwrap();
    let err = r.call("worktree_remove", json!({ "path": wt_str, "force": false, "deleteBranch": false, "token": p1["token"] })).unwrap_err();
    assert_eq!(err.code, "preview-changed");
    assert!(wt.exists(), "worktree must not be removed when an ignored file appeared");

    let p2 = r.call("worktree_remove_preview", json!({ "path": wt_str })).unwrap();
    assert_eq!(p2["ignoredTotal"], 1);
    assert_eq!(p2["ignored"], json!(["ignored.txt"]));

    // Deleting the branch that shared the detached HEAD's commit increases `unique` from 0 to 1 and invalidates the token.
    r.fixture.git(&["branch", "-D", "side"]);
    let err = r.call("worktree_remove", json!({ "path": wt_str, "force": false, "deleteBranch": false, "token": p2["token"] })).unwrap_err();
    assert_eq!(err.code, "preview-changed");
    assert!(wt.exists(), "worktree must not be removed when detached HEAD gains unique commits");

    let p3 = r.call("worktree_remove_preview", json!({ "path": wt_str })).unwrap();
    assert_eq!(p3["unique"], 1);
    r.call("worktree_remove", json!({ "path": wt_str, "force": false, "deleteBranch": false, "token": p3["token"] })).unwrap();
    assert!(!wt.exists());
}

#[test]
fn discard_token_ignores_staging_unrelated_files() {
    let r = open("w-discard-scope");
    r.write("a.txt", "a0\n");
    r.write("b.txt", "b0\n");
    r.fixture.git(&["add", "a.txt", "b.txt"]);
    r.fixture.git(&["commit", "-q", "-m", "seed a and b"]);

    r.write("a.txt", "a1\n");
    r.write("b.txt", "b1\n");
    let token = r.call("discard_preview", json!({ "paths": ["a.txt"] })).unwrap();

    // Staging unrelated b.txt must not block discarding a.txt.
    r.call("stage", json!({ "paths": ["b.txt"] })).unwrap();
    r.call("discard", json!({ "paths": ["a.txt"], "token": token })).unwrap();
    assert_eq!(r.worktree("a.txt"), "a0\n");

    // Staging a.txt itself must still invalidate a.txt's discard token.
    r.write("a.txt", "a2\n");
    let token2 = r.call("discard_preview", json!({ "paths": ["a.txt"] })).unwrap();
    r.call("stage", json!({ "paths": ["a.txt"] })).unwrap();
    r.write("a.txt", "a3\n");
    let err = r.call("discard", json!({ "paths": ["a.txt"], "token": token2 })).unwrap_err();
    assert_eq!(err.code, "preview-changed");
    assert_eq!(r.worktree("a.txt"), "a3\n");
}
