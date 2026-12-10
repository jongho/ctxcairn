//! Merge, rebase, and conflict resolution. Checks "is the result the same as doing it by hand with git".

#[path = "../../../fixtures/support.rs"]
mod support;

use ctxcairn_session::{ApiError, Manager, dispatch};
use serde_json::{Value, json};

struct Repo {
    fixture: support::Fixture,
    manager: Manager,
    session: u64,
}

fn open(tag: &str) -> Repo {
    let fixture = support::Fixture::new(tag);
    // Make results the same regardless of the user's global config.
    fixture.git(&["config", "merge.conflictStyle", "merge"]);
    fixture.git(&["config", "pull.rebase", "false"]);
    let manager = Manager::new(|_| {});
    let summary = dispatch(&manager, "open_repo", json!({ "path": fixture.dir })).unwrap();
    Repo { session: summary["session"].as_u64().unwrap(), fixture, manager }
}

impl Repo {
    fn call(&self, command: &str, mut input: Value) -> Result<Value, ApiError> {
        input["session"] = json!(self.session);
        dispatch(&self.manager, command, input)
    }

    fn git(&self, args: &[&str]) -> String {
        self.fixture.git_text(args).trim().to_owned()
    }

    fn write(&self, path: &str, content: &str) {
        std::fs::write(self.fixture.dir.join(path), content).unwrap();
    }

    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.fixture.dir.join(path)).unwrap()
    }

    /// Creates `branch` (at the current position), writes and commits one file, then returns to main.
    fn commit_on(&self, branch: &str, path: &str, content: &str, message: &str) {
        self.fixture.git(&["switch", "-q", "-C", branch]);
        self.write(path, content);
        self.fixture.git(&["add", path]);
        self.fixture.git(&["commit", "-q", "-m", message]);
        self.fixture.git(&["switch", "-q", "main"]);
    }

    fn commit_here(&self, path: &str, content: &str, message: &str) {
        self.write(path, content);
        self.fixture.git(&["add", path]);
        self.fixture.git(&["commit", "-q", "-m", message]);
    }

    fn state(&self) -> Value {
        self.call("status", json!({})).unwrap()["state"].clone()
    }

    fn tree(&self) -> String {
        self.git(&["rev-parse", "HEAD^{tree}"])
    }
}

const BASE: &str = "one\ntwo\nTHREE\nfour\nfive\nsix\nseven\neight\nnine\nten\neleven\ntwelve\n";

/// main and side change the same line (five) of digits.txt differently, and each changes one separate distant line.
fn diverge(r: &Repo) {
    r.commit_on("side", "digits.txt", &BASE.replace("five", "FIVE-side").replace("twelve", "TWELVE-side"), "side: five 와 twelve");
    r.commit_here("digits.txt", &BASE.replace("five", "FIVE-main").replace("one", "ONE-main"), "main: five 와 one");
}

#[test]
fn preview_tells_fast_forward_clean_merge_and_conflicts_apart() {
    let r = open("m-preview");
    r.commit_on("ahead", "new.txt", "x\n", "앞선 브랜치");
    let p = r.call("merge_preview", json!({ "name": "ahead" })).unwrap();
    assert_eq!((p["incoming"].as_u64(), p["mine"].as_u64(), p["fastForward"].as_bool()), (Some(1), Some(0), Some(true)));

    let p = r.call("merge_preview", json!({ "name": "topic/a" })).unwrap();
    assert_eq!(p["upToDate"], true, "an already merged branch has nothing to bring in");

    diverge(&r);
    let p = r.call("merge_preview", json!({ "name": "side" })).unwrap();
    assert_eq!((p["incoming"].as_u64(), p["mine"].as_u64(), p["fastForward"].as_bool()), (Some(1), Some(1), Some(false)));
    assert_eq!(p["checked"], true);
    assert_eq!(p["conflicts"], json!(["digits.txt"]));
    // Previewing doesn't touch the repository.
    assert_eq!(r.state()["kind"], "none");
    assert!(r.git(&["status", "--porcelain"]).is_empty());

    assert_eq!(r.call("merge_preview", json!({ "name": "no-such" })).unwrap_err().code, "not-found");
    assert_eq!(r.call("merge", json!({ "name": "--abort" })).unwrap_err().code, "not-found");
}

#[test]
fn clean_merge_and_rebase_equal_what_git_does() {
    // Merge
    let ours = open("m-clean");
    ours.commit_on("feat", "feat.txt", "feature\n", "feat 추가");
    ours.commit_here("main.txt", "main\n", "main 추가");
    let done = ours.call("merge", json!({ "name": "feat" })).unwrap();
    assert_eq!(done["status"]["state"]["kind"], "none");
    assert_eq!(ours.git(&["log", "-1", "--format=%P"]).split_whitespace().count(), 2);

    let theirs = open("m-clean-git");
    theirs.commit_on("feat", "feat.txt", "feature\n", "feat 추가");
    theirs.commit_here("main.txt", "main\n", "main 추가");
    theirs.fixture.git(&["merge", "-q", "--no-edit", "feat"]);
    assert_eq!(ours.tree(), theirs.tree());

    // A merge that only needs to move forward creates no commit.
    ours.commit_on("ahead", "ahead.txt", "x\n", "앞선 커밋");
    ours.call("merge", json!({ "name": "ahead" })).unwrap();
    assert_eq!(ours.git(&["rev-parse", "HEAD"]), ours.git(&["rev-parse", "ahead"]));

    // rebase
    let ours = open("m-rebase");
    ours.commit_on("feat", "feat.txt", "feature\n", "feat 추가");
    ours.commit_here("main.txt", "main\n", "main 추가");
    ours.fixture.git(&["switch", "-q", "feat"]);
    let done = ours.call("rebase", json!({ "name": "main" })).unwrap();
    assert_eq!(done["status"]["state"]["kind"], "none");
    // Becomes one straight line — feat's parent is main.
    assert_eq!(ours.git(&["rev-parse", "HEAD~1"]), ours.git(&["rev-parse", "main"]));
    assert_eq!(ours.git(&["log", "-1", "--format=%s"]), "feat 추가");
    assert!(ours.fixture.dir.join("main.txt").exists() && ours.fixture.dir.join("feat.txt").exists());
}

#[test]
fn conflicted_merge_is_resolved_piece_by_piece_and_matches_a_hand_merge() {
    let r = open("m-conflict");
    diverge(&r);
    let stopped = r.call("merge", json!({ "name": "side" })).unwrap();
    assert_eq!(stopped["status"]["state"]["kind"], "merge");
    assert!(stopped["status"]["state"]["label"].as_str().unwrap().contains("side"));
    assert_eq!(stopped["status"]["conflicted"][0]["path"], "digits.txt");
    // Mid-way, another merge can't start, and it can't continue with conflicts left.
    assert_eq!(r.call("merge", json!({ "name": "pages" })).unwrap_err().code, "busy");
    assert_eq!(r.call("op_continue", json!({})).unwrap_err().code, "bad-request");

    let file = r.call("conflict_file", json!({ "path": "digits.txt" })).unwrap();
    assert_eq!((file["editable"].as_bool(), file["conflicts"].as_u64()), (Some(true), Some(1)));
    let segments = file["segments"].as_array().unwrap();
    let conflict = segments.iter().find(|s| s["conflict"] == true).unwrap();
    assert_eq!((conflict["ours"].as_str(), conflict["base"].as_str(), conflict["theirs"].as_str()), (Some("FIVE-main\n"), Some("five\n"), Some("FIVE-side\n")));
    // Non-colliding changes (one, twelve) are already merged into the content segments.
    let plain: String = segments.iter().filter(|s| s["conflict"] == false).map(|s| s["text"].as_str().unwrap()).collect();
    assert!(plain.contains("ONE-main") && plain.contains("TWELVE-side"));

    // Rejected if the count doesn't match or the stamp differs.
    let bad = r.call("conflict_resolve", json!({ "path": "digits.txt", "token": file["token"], "choices": [] })).unwrap_err();
    assert_eq!(bad.code, "bad-request");
    let stale = r.call("conflict_resolve", json!({ "path": "digits.txt", "token": "0", "choices": [{ "pick": "ours" }] })).unwrap_err();
    assert_eq!(stale.code, "stale");

    let resolved = r.call("conflict_resolve", json!({ "path": "digits.txt", "token": file["token"], "choices": [{ "pick": "both" }] })).unwrap();
    assert!(resolved["status"]["conflicted"].as_array().unwrap().is_empty());
    let expected = BASE.replace("one", "ONE-main").replace("five\n", "FIVE-main\nFIVE-side\n").replace("twelve", "TWELVE-side");
    assert_eq!(r.read("digits.txt"), expected);

    let done = r.call("op_continue", json!({})).unwrap();
    assert_eq!(done["status"]["state"]["kind"], "none");
    assert_eq!(r.git(&["log", "-1", "--format=%P"]).split_whitespace().count(), 2);
    assert!(r.git(&["status", "--porcelain"]).is_empty());

    // The tree matches resolving by hand with the same content and committing.
    let hand = open("m-conflict-hand");
    diverge(&hand);
    let _ = std::process::Command::new("git").current_dir(&hand.fixture.dir).env("GIT_CONFIG_GLOBAL", "/dev/null").args(["merge", "-q", "--no-edit", "side"]).output();
    hand.write("digits.txt", &expected);
    hand.fixture.git(&["add", "digits.txt"]);
    hand.fixture.git(&["commit", "-q", "--no-edit"]);
    assert_eq!(r.tree(), hand.tree());
}

#[test]
fn every_way_of_choosing_a_conflict_writes_what_it_says() {
    for (pick, text, expected) in [
        ("ours", "", "FIVE-main\n"),
        ("theirs", "", "FIVE-side\n"),
        ("base", "", "five\n"),
        ("both-theirs-first", "", "FIVE-side\nFIVE-main\n"),
        // Hand-written text without a trailing newline still doesn't join the next line.
        ("text", "다섯 (손으로 고침)", "다섯 (손으로 고침)\n"),
        ("text", "", ""),
    ] {
        let r = open(&format!("m-pick-{pick}-{}", text.len()));
        diverge(&r);
        r.call("merge", json!({ "name": "side" })).unwrap();
        let file = r.call("conflict_file", json!({ "path": "digits.txt" })).unwrap();
        r.call("conflict_resolve", json!({ "path": "digits.txt", "token": file["token"], "choices": [{ "pick": pick, "text": text }] })).unwrap();
        let want = BASE.replace("one", "ONE-main").replace("five\n", expected).replace("twelve", "TWELVE-side");
        assert_eq!(r.read("digits.txt"), want, "{pick}");
    }
}

#[test]
fn abort_returns_to_where_it_started() {
    let r = open("m-abort");
    diverge(&r);
    r.write("scratch.txt", "작업 중이던 파일\n");
    let (head, tree) = (r.git(&["rev-parse", "HEAD"]), r.tree());
    r.call("merge", json!({ "name": "side" })).unwrap();
    assert_eq!(r.state()["kind"], "merge");
    let aborted = r.call("op_abort", json!({})).unwrap();
    assert_eq!(aborted["status"]["state"]["kind"], "none");
    assert_eq!((r.git(&["rev-parse", "HEAD"]), r.tree()), (head, tree));
    assert_eq!(r.read("digits.txt"), BASE.replace("five", "FIVE-main").replace("one", "ONE-main"));
    assert_eq!(r.read("scratch.txt"), "작업 중이던 파일\n", "untracked files are left as is");
    assert_eq!(r.call("op_abort", json!({})).unwrap_err().code, "bad-request");
}

#[test]
fn a_merge_in_progress_survives_closing_and_reopening() {
    let r = open("m-resume");
    diverge(&r);
    r.call("merge", json!({ "name": "side" })).unwrap();
    // Open a new session as if the app was restarted.
    let manager = Manager::new(|_| {});
    let reopened = dispatch(&manager, "open_repo", json!({ "path": r.fixture.dir })).unwrap();
    let call = |command: &str, mut input: Value| {
        input["session"] = reopened["session"].clone();
        dispatch(&manager, command, input)
    };
    let status = call("status", json!({})).unwrap();
    assert_eq!(status["state"]["kind"], "merge");
    assert_eq!(status["conflicted"][0]["path"], "digits.txt");
    let file = call("conflict_file", json!({ "path": "digits.txt" })).unwrap();
    call("conflict_resolve", json!({ "path": "digits.txt", "token": file["token"], "choices": [{ "pick": "theirs" }] })).unwrap();
    assert_eq!(call("op_continue", json!({})).unwrap()["status"]["state"]["kind"], "none");
}

#[test]
fn conflicted_rebase_steps_through_commits_and_can_skip() {
    let r = open("m-rebase-conflict");
    // Two commits on feat — the first collides with main, the second doesn't.
    r.fixture.git(&["switch", "-q", "-c", "feat"]);
    r.commit_here("digits.txt", &BASE.replace("five", "FIVE-feat"), "feat: five");
    r.commit_here("feat.txt", "x\n", "feat: 새 파일");
    r.fixture.git(&["switch", "-q", "main"]);
    r.commit_here("digits.txt", &BASE.replace("five", "FIVE-main"), "main: five");
    r.fixture.git(&["switch", "-q", "feat"]);

    let stopped = r.call("rebase", json!({ "name": "main" })).unwrap();
    let state = &stopped["status"]["state"];
    assert_eq!((state["kind"].as_str(), state["label"].as_str()), (Some("rebase"), Some("feat")));
    assert_eq!((state["step"].as_u64(), state["total"].as_u64()), (Some(1), Some(2)));

    // In a rebase "ours" is where it's moving to (main) and "theirs" is my commit being moved.
    let file = r.call("conflict_file", json!({ "path": "digits.txt" })).unwrap();
    let conflict = file["segments"].as_array().unwrap().iter().find(|s| s["conflict"] == true).unwrap().clone();
    assert_eq!((conflict["ours"].as_str(), conflict["theirs"].as_str()), (Some("FIVE-main\n"), Some("FIVE-feat\n")));
    r.call("conflict_resolve", json!({ "path": "digits.txt", "token": file["token"], "choices": [{ "pick": "theirs" }] })).unwrap();
    let done = r.call("op_continue", json!({})).unwrap();
    assert_eq!(done["status"]["state"]["kind"], "none");
    assert_eq!(r.git(&["log", "-3", "--format=%s"]), "feat: 새 파일\nfeat: five\nmain: five");
    assert!(r.read("digits.txt").contains("FIVE-feat"));

    // Skip — drop the colliding commit and move only the rest.
    let r = open("m-rebase-skip");
    r.fixture.git(&["switch", "-q", "-c", "feat"]);
    r.commit_here("digits.txt", &BASE.replace("five", "FIVE-feat"), "feat: five");
    r.commit_here("feat.txt", "x\n", "feat: 새 파일");
    r.fixture.git(&["switch", "-q", "main"]);
    r.commit_here("digits.txt", &BASE.replace("five", "FIVE-main"), "main: five");
    r.fixture.git(&["switch", "-q", "feat"]);
    r.call("rebase", json!({ "name": "main" })).unwrap();
    assert_eq!(r.call("op_skip", json!({})).unwrap()["status"]["state"]["kind"], "none");
    assert_eq!(r.git(&["log", "-2", "--format=%s"]), "feat: 새 파일\nmain: five");
    assert!(r.read("digits.txt").contains("FIVE-main"));
    assert_eq!(r.call("op_skip", json!({})).unwrap_err().code, "bad-request");
}

#[test]
fn one_side_deleting_the_file_is_settled_by_choosing_a_side() {
    for (side, exists) in [("ours", false), ("theirs", true)] {
        let r = open(&format!("m-delete-{side}"));
        r.commit_on("side", "digits.txt", &BASE.replace("five", "FIVE-side"), "side: 고침");
        r.fixture.git(&["rm", "-q", "digits.txt"]);
        r.fixture.git(&["commit", "-q", "-m", "main: 지움"]);
        r.call("merge", json!({ "name": "side" })).unwrap();
        let file = r.call("conflict_file", json!({ "path": "digits.txt" })).unwrap();
        assert_eq!((file["editable"].as_bool(), file["deletedBy"].as_str()), (Some(false), Some("ours")));
        let settled = r.call("conflict_side", json!({ "path": "digits.txt", "side": side })).unwrap();
        assert!(settled["status"]["conflicted"].as_array().unwrap().is_empty());
        assert_eq!(r.fixture.dir.join("digits.txt").exists(), exists, "{side}");
        assert_eq!(r.call("op_continue", json!({})).unwrap()["status"]["state"]["kind"], "none");
    }
}

#[test]
fn crlf_and_cp949_files_keep_their_bytes_through_a_resolution() {
    let r = open("m-bytes");
    // Put the CP949 bytes of "값" (B0 AA) where `#` is.
    let cp949 = |text: &str| -> Vec<u8> { text.as_bytes().split(|&b| b == b'#').collect::<Vec<_>>().join(&[0xB0u8, 0xAA][..]) };
    let base = cp949("a\r\n# = 1\r\nc\r\n");
    std::fs::write(r.fixture.dir.join("win.txt"), &base).unwrap();
    r.fixture.git(&["add", "win.txt"]);
    r.fixture.git(&["commit", "-q", "-m", "CRLF · CP949 파일"]);
    r.fixture.git(&["switch", "-q", "-c", "side"]);
    std::fs::write(r.fixture.dir.join("win.txt"), cp949("a\r\n# = 3\r\nc\r\n")).unwrap();
    r.fixture.git(&["commit", "-q", "-am", "side"]);
    r.fixture.git(&["switch", "-q", "main"]);
    std::fs::write(r.fixture.dir.join("win.txt"), cp949("a\r\n# = 2\r\nc\r\n")).unwrap();
    r.fixture.git(&["commit", "-q", "-am", "main"]);

    r.call("merge", json!({ "name": "side" })).unwrap();
    let file = r.call("conflict_file", json!({ "path": "win.txt" })).unwrap();
    assert_eq!(file["encoding"], "EUC-KR");
    let conflict = file["segments"].as_array().unwrap().iter().find(|s| s["conflict"] == true).unwrap().clone();
    assert_eq!(conflict["ours"], "값 = 2\r\n");
    // Hand-written Hangul goes in with the file's encoding and line endings.
    r.call("conflict_resolve", json!({ "path": "win.txt", "token": file["token"], "choices": [{ "pick": "text", "text": "값 = 23" }] })).unwrap();
    assert_eq!(std::fs::read(r.fixture.dir.join("win.txt")).unwrap(), cp949("a\r\n# = 23\r\nc\r\n"));
}

#[test]
fn conflicts_read_at_the_same_time_keep_their_own_contents() {
    let r = open("m-parallel");
    r.write("other.txt", BASE);
    r.fixture.git(&["add", "other.txt"]);
    r.fixture.git(&["commit", "-q", "-m", "other"]);
    r.fixture.git(&["switch", "-q", "-C", "side"]);
    r.write("digits.txt", &BASE.replace("five", "FIVE-side"));
    r.write("other.txt", &BASE.replace("two", "TWO-side"));
    r.fixture.git(&["commit", "-qam", "side"]);
    r.fixture.git(&["switch", "-q", "main"]);
    r.write("digits.txt", &BASE.replace("five", "FIVE-main"));
    r.write("other.txt", &BASE.replace("two", "TWO-main"));
    r.fixture.git(&["commit", "-qam", "main"]);
    r.call("merge", json!({ "name": "side" })).unwrap();
    let r = &r;
    std::thread::scope(|scope| {
        for (path, mark) in [("digits.txt", "FIVE"), ("other.txt", "TWO")] {
            scope.spawn(move || {
                for _ in 0..20 {
                    let file = r.call("conflict_file", json!({ "path": path })).unwrap();
                    let text = file["segments"].to_string();
                    assert!(text.contains(&format!("{mark}-main")) && text.contains(&format!("{mark}-side")), "{path}: {text}");
                }
            });
        }
    });
    assert!(!r.fixture.dir.join(".git/ctxcairn/tmp").read_dir().is_ok_and(|mut d| d.next().is_some()), "temporary files are removed");
}

#[test]
fn content_with_marker_like_lines_is_resolved_whole() {
    // A file whose own lines look like the markers asked of git: a resolution keeps everything after them.
    let marks = "<<<<<<<<<<<<< not a conflict\n||||||||||||| nor this\n============= nor this\n>>>>>>>>>>>>> nor this\n";
    let base = format!("{BASE}{marks}tail\n");
    let r = open("m-marker-lines");
    r.commit_here("digits.txt", &base, "base with marker-like lines");
    r.commit_on("side", "digits.txt", &base.replace("five", "FIVE-side"), "side: five");
    r.commit_here("digits.txt", &base.replace("five", "FIVE-main"), "main: five");
    r.call("merge", json!({ "name": "side" })).unwrap();
    let file = r.call("conflict_file", json!({ "path": "digits.txt" })).unwrap();
    r.call("conflict_resolve", json!({ "path": "digits.txt", "token": file["token"], "choices": [{ "pick": "ours" }] })).unwrap();
    assert_eq!(r.read("digits.txt"), base.replace("five", "FIVE-main"));
}
