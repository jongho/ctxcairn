//! Undo and redo. For each write operation, checks "do → undo equals the original → redo equals after doing".
//!
//! "Equal" means the one-line summary (`state`) of all refs, HEAD, index, and working folder is equal.

#[path = "../../../fixtures/support.rs"]
mod support;

use std::path::PathBuf;

use ctxcairn_session::{ApiError, Manager, dispatch};
use serde_json::{Value, json};

struct Repo {
    fixture: support::Fixture,
    remote: PathBuf,
    manager: Manager,
    session: u64,
}

fn open(tag: &str) -> Repo {
    let fixture = support::Fixture::new(tag);
    fixture.git(&["config", "merge.conflictStyle", "merge"]);
    fixture.git(&["config", "pull.rebase", "false"]);
    // Remove the fixture repository's fake remote refs and attach a bare repository on this machine as the remote.
    fixture.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    let remote = std::env::temp_dir().join(format!("ctxcairn-undo-remote-{tag}-{}.git", std::process::id()));
    let _ = std::fs::remove_dir_all(&remote);
    fixture.git(&["clone", "-q", "--bare", ".", remote.to_str().unwrap()]);
    fixture.git(&["remote", "add", "origin", remote.to_str().unwrap()]);
    fixture.git(&["fetch", "-q", "origin"]);
    fixture.git(&["branch", "-q", "--set-upstream-to=origin/main", "main"]);
    let manager = Manager::new(|_| {});
    let summary = dispatch(&manager, "open_repo", json!({ "path": fixture.dir })).unwrap();
    Repo { session: summary["session"].as_u64().unwrap(), fixture, remote, manager }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.remote);
        let _ = std::fs::remove_dir_all(self.other_dir());
    }
}

const BASE: &str = "one\ntwo\nTHREE\nfour\nfive\nsix\nseven\neight\nnine\nten\neleven\ntwelve\n";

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

    fn commit_on(&self, branch: &str, path: &str, content: &str, message: &str) {
        self.fixture.git(&["switch", "-q", "-C", branch]);
        self.commit_here(path, content, message);
        self.fixture.git(&["switch", "-q", "main"]);
    }

    fn commit_here(&self, path: &str, content: &str, message: &str) {
        self.write(path, content);
        self.fixture.git(&["add", path]);
        self.fixture.git(&["commit", "-q", "-m", message]);
    }

    fn other_dir(&self) -> PathBuf {
        self.remote.with_extension("other")
    }

    fn someone_else_pushes(&self, file: &str) {
        let dir = self.other_dir();
        let _ = std::fs::remove_dir_all(&dir);
        let git = |args: &[&str], at: &std::path::Path| {
            let out = std::process::Command::new("git")
                .current_dir(at)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .args(["-c", "user.name=Other", "-c", "user.email=other@example.test", "-c", "commit.gpgsign=false"])
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        };
        git(&["clone", "-q", self.remote.to_str().unwrap(), dir.to_str().unwrap()], &std::env::temp_dir());
        std::fs::write(dir.join(file), "from someone else\n").unwrap();
        git(&["add", file], &dir);
        git(&["commit", "-q", "-m", "다른 사람의 커밋"], &dir);
        git(&["push", "-q", "origin", "main"], &dir);
    }

    /// The repository's current shape — all local refs, HEAD, index, working folder.
    fn state(&self) -> String {
        [
            self.git(&["for-each-ref", "--format=%(refname) %(objectname)", "refs/heads", "refs/tags"]),
            self.git(&["rev-parse", "--abbrev-ref", "HEAD"]),
            self.git(&["rev-parse", "HEAD"]),
            self.git(&["write-tree"]),
            self.git(&["status", "--porcelain"]),
            self.git(&["diff"]),
        ]
        .join("\n--\n")
    }

    fn history(&self) -> Value {
        self.call("op_history", json!({})).unwrap()
    }

    /// Does the operation, undoes, redoes, and undoes again, checking each time that the repository looks as expected.
    /// Leaves it in the state **after** the operation.
    fn round(&self, what: &str, act: impl FnOnce(&Repo)) {
        let before = self.state();
        act(self);
        let after = self.state();
        assert_ne!(before, after, "{what}: the operation changed nothing");
        let next = self.history()["undo"].clone();
        assert!(next.is_object(), "{what}: says there's nothing to undo — {}", self.history()["entries"][0]);

        self.call("op_undo", json!({})).unwrap_or_else(|e| panic!("{what}: undo failed — {} {}", e.code, e.message));
        assert_eq!(self.state(), before, "{what}: state after undo differs from the original");
        assert_eq!(self.history()["redo"]["id"], next["id"], "{what}");

        self.call("op_redo", json!({})).unwrap_or_else(|e| panic!("{what}: redo failed — {} {}", e.code, e.message));
        assert_eq!(self.state(), after, "{what}: state after redo differs from after the first run");

        self.call("op_undo", json!({})).unwrap();
        assert_eq!(self.state(), before, "{what}: state after the second undo differs from the original");
        self.call("op_redo", json!({})).unwrap();
        assert_eq!(self.state(), after, "{what}");
    }

    fn pick(&self, diff: &Value, want: impl Fn(&str, &str) -> bool) -> Vec<Value> {
        let mut out = Vec::new();
        for (h, hunk) in diff["hunks"].as_array().unwrap().iter().enumerate() {
            for (l, line) in hunk["lines"].as_array().unwrap().iter().enumerate() {
                if want(line["k"].as_str().unwrap(), line["t"].as_str().unwrap()) {
                    out.push(json!([h, l]));
                }
            }
        }
        out
    }
}

#[test]
fn staging_and_commits_round_trip() {
    let r = open("u-work");
    r.write("digits.txt", &BASE.replace("one", "ONE").replace("twelve", "TWELVE"));
    r.write("new.txt", "brand new\n");

    // By file — a modified file and a new file together.
    r.round("stage", |r| {
        r.call("stage", json!({ "paths": ["digits.txt", "new.txt"] })).unwrap();
    });
    r.round("unstage", |r| {
        r.call("unstage", json!({ "paths": ["new.txt"] })).unwrap();
    });
    r.call("unstage", json!({ "paths": ["digits.txt"] })).unwrap();

    // By line — just one line out of two hunks.
    r.round("stage-lines", |r| {
        let d = r.call("work_diff", json!({ "path": "digits.txt", "staged": false })).unwrap();
        let lines = r.pick(&d, |k, t| (k == "-" && t == "one") || (k == "+" && t == "ONE"));
        r.call("apply_lines", json!({ "path": "digits.txt", "action": "stage", "token": d["token"], "lines": lines })).unwrap();
    });
    assert_eq!(r.git(&["diff", "--cached", "--stat"]).lines().count(), 2, "only one file is staged");
    r.round("unstage-lines", |r| {
        let d = r.call("work_diff", json!({ "path": "digits.txt", "staged": true })).unwrap();
        let lines = r.pick(&d, |k, _| k != " ");
        r.call("apply_lines", json!({ "path": "digits.txt", "action": "unstage", "token": d["token"], "lines": lines })).unwrap();
    });

    // Commit — undoing returns to just before committing (still staged).
    r.call("stage", json!({ "paths": ["digits.txt"] })).unwrap();
    let staged = r.git(&["write-tree"]);
    r.round("commit", |r| {
        r.call("commit", json!({ "message": "digits 를 고친다" })).unwrap();
    });
    let made = r.git(&["rev-parse", "HEAD"]);
    r.call("op_undo", json!({})).unwrap();
    assert_eq!(r.git(&["write-tree"]), staged, "what went into the commit stays staged");
    assert_eq!(r.git(&["status", "--porcelain", "new.txt"]), "?? new.txt", "files unrelated to the commit are untouched");
    r.call("op_redo", json!({})).unwrap();
    assert_eq!(r.git(&["rev-parse", "HEAD"]), made, "redo returns to that commit instead of making a new one");

    // Amend — undoing goes back to the commit before the amend.
    r.call("stage", json!({ "paths": ["new.txt"] })).unwrap();
    r.round("amend", |r| {
        r.call("commit", json!({ "message": "digits 를 고치고 new 를 더한다", "amend": true })).unwrap();
    });
    assert_ne!(r.git(&["rev-parse", "HEAD"]), made);
    r.call("op_undo", json!({})).unwrap();
    assert_eq!(r.git(&["rev-parse", "HEAD"]), made);
}

#[test]
fn the_first_commit_of_a_branch_round_trips() {
    let r = open("u-first");
    // A branch with no commits — HEAD has no commit to point to yet.
    r.fixture.git(&["switch", "-q", "--orphan", "fresh"]);
    r.write("hello.txt", "hi\n");
    r.call("stage", json!({ "paths": ["hello.txt"] })).unwrap();
    r.call("commit", json!({ "message": "첫 커밋" })).unwrap();
    let first = r.git(&["rev-parse", "HEAD"]);

    r.call("op_undo", json!({})).unwrap();
    assert!(r.fixture.git_text(&["for-each-ref", "refs/heads/fresh"]).is_empty(), "returns to when the branch didn't exist yet");
    assert_eq!(r.git(&["symbolic-ref", "HEAD"]), "refs/heads/fresh");
    assert_eq!(r.git(&["status", "--porcelain"]), "A  hello.txt");

    r.call("op_redo", json!({})).unwrap();
    assert_eq!(r.git(&["rev-parse", "HEAD"]), first);
    assert_eq!(r.git(&["status", "--porcelain"]), "");
}

#[test]
fn branch_operations_round_trip() {
    let r = open("u-branch");
    r.round("branch-create", |r| {
        r.call("branch_create", json!({ "name": "topic/new" })).unwrap();
    });
    r.round("branch-create + switch", |r| {
        r.call("branch_create", json!({ "name": "work", "switch": true })).unwrap();
    });
    assert_eq!(r.git(&["rev-parse", "--abbrev-ref", "HEAD"]), "work");
    r.round("branch-switch", |r| {
        r.call("branch_switch", json!({ "name": "main" })).unwrap();
    });
    r.round("branch-rename", |r| {
        r.call("branch_rename", json!({ "name": "work", "to": "work-2" })).unwrap();
    });
    // Delete a branch with unmerged commits, then restore it.
    r.commit_on("lonely", "lonely.txt", "x\n", "혼자 있는 커밋");
    let tip = r.git(&["rev-parse", "lonely"]);
    r.round("branch-delete", |r| {
        r.call("branch_delete", json!({ "name": "lonely", "force": true })).unwrap();
    });
    r.call("op_undo", json!({})).unwrap();
    assert_eq!(r.git(&["rev-parse", "lonely"]), tip);

    // Even with working changes, undoing a switch carries the changes along.
    r.write("carry.txt", "가져갈 것\n");
    r.round("branch-switch (carrying changes)", |r| {
        r.call("branch_switch", json!({ "name": "work-2" })).unwrap();
    });
    assert_eq!(std::fs::read_to_string(r.fixture.dir.join("carry.txt")).unwrap(), "가져갈 것\n");

    // A switch made from a detached HEAD is undone too.
    r.fixture.git(&["switch", "-q", "--detach", "HEAD~1"]);
    r.round("branch-switch (from detached HEAD)", |r| {
        r.call("branch_switch", json!({ "name": "main" })).unwrap();
    });
}

#[test]
fn merge_rebase_and_pull_round_trip() {
    // A merge that creates a merge commit
    let r = open("u-merge");
    r.commit_on("feat", "feat.txt", "feature\n", "feat 추가");
    r.commit_here("main.txt", "main\n", "main 추가");
    r.round("merge", |r| {
        r.call("merge", json!({ "name": "feat" })).unwrap();
    });
    assert!(r.fixture.dir.join("feat.txt").exists());
    r.call("op_undo", json!({})).unwrap();
    assert!(!r.fixture.dir.join("feat.txt").exists(), "the file brought in by the merge is removed from the working folder too");

    // A merge that only moves forward
    r.commit_on("ahead", "ahead.txt", "x\n", "앞선 커밋");
    r.round("merge (fast-forward)", |r| {
        r.call("merge", json!({ "name": "ahead" })).unwrap();
    });

    // rebase — undoing makes the branch point to the commit before it was moved.
    let r = open("u-rebase");
    r.commit_on("feat", "feat.txt", "feature\n", "feat 추가");
    r.commit_here("main.txt", "main\n", "main 추가");
    r.fixture.git(&["switch", "-q", "feat"]);
    let original = r.git(&["rev-parse", "feat"]);
    r.round("rebase", |r| {
        r.call("rebase", json!({ "name": "main" })).unwrap();
    });
    r.call("op_undo", json!({})).unwrap();
    assert_eq!(r.git(&["rev-parse", "feat"]), original);

    // pull — fast-forward, and a pull that merges after diverging
    let r = open("u-pull");
    r.call("push", json!({})).unwrap();
    r.someone_else_pushes("theirs.txt");
    r.round("pull", |r| {
        r.call("pull", json!({})).unwrap();
    });
    r.call("op_undo", json!({})).unwrap();
    r.commit_here("mine.txt", "mine\n", "내 커밋");
    r.round("pull (merge)", |r| {
        r.call("pull", json!({ "mode": "merge" })).unwrap();
    });
}

#[test]
fn a_merge_or_rebase_finished_after_conflicts_is_undone_as_a_whole() {
    let diverge = |r: &Repo| {
        r.commit_on("side", "digits.txt", &BASE.replace("five", "FIVE-side"), "side: five");
        r.commit_here("digits.txt", &BASE.replace("five", "FIVE-main"), "main: five");
    };

    let r = open("u-conflict-merge");
    diverge(&r);
    let before = r.state();
    let stopped = r.call("merge", json!({ "name": "side" })).unwrap();
    assert_eq!(stopped["status"]["state"]["kind"], "merge");
    // A stopped merge isn't undoable. Then "abort" is the undo.
    assert_eq!(r.history()["entries"][0]["reason"], "in-progress");
    r.call("conflict_side", json!({ "path": "digits.txt", "side": "theirs" })).unwrap();
    assert_eq!(r.history()["entries"][0]["reason"], "conflict");
    r.call("op_continue", json!({})).unwrap();
    assert_eq!(r.git(&["log", "-1", "--format=%P"]).split_whitespace().count(), 2);
    let merged = r.state();
    assert_eq!(r.history()["undo"]["kind"], "merge-continue");
    r.call("op_undo", json!({})).unwrap();
    assert_eq!(r.state(), before, "returns to before the merge started");
    r.call("op_redo", json!({})).unwrap();
    assert_eq!(r.state(), merged);

    let r = open("u-conflict-rebase");
    diverge(&r);
    r.fixture.git(&["switch", "-q", "side"]);
    let before = r.state();
    let stopped = r.call("rebase", json!({ "name": "main" })).unwrap();
    assert_eq!(stopped["status"]["state"]["kind"], "rebase");
    r.call("conflict_side", json!({ "path": "digits.txt", "side": "theirs" })).unwrap();
    let done = r.call("op_continue", json!({})).unwrap();
    assert_eq!(done["status"]["state"]["kind"], "none");
    let rebased = r.state();
    assert_ne!(rebased, before);
    r.call("op_undo", json!({})).unwrap();
    assert_eq!(r.state(), before, "returns to the branch and commit before the rebase started");
    r.call("op_redo", json!({})).unwrap();
    assert_eq!(r.state(), rebased);

    // An aborted operation changed nothing, so there's nothing to undo.
    let r = open("u-conflict-abort");
    diverge(&r);
    r.call("merge", json!({ "name": "side" })).unwrap();
    r.call("op_abort", json!({})).unwrap();
    assert!(r.history()["undo"].is_null(), "{}", r.history());
    assert_eq!(r.history()["entries"][0]["reason"], "nothing");
}

#[test]
fn nothing_is_touched_when_the_repository_changed_outside() {
    // After committing, the commit was amended externally.
    let r = open("u-outside-commit");
    r.write("a.txt", "a\n");
    r.call("stage", json!({ "paths": ["a.txt"] })).unwrap();
    r.call("commit", json!({ "message": "a" })).unwrap();
    r.fixture.git(&["commit", "-q", "--amend", "-m", "밖에서 고친 메시지"]);
    let state = r.state();
    let refused = r.call("op_undo", json!({})).unwrap_err();
    assert_eq!(refused.code, "changed", "{}", refused.message);
    assert_eq!(r.state(), state);
    // A refused undo isn't recorded. The same operation stays the target next time.
    assert_eq!(r.history()["undo"]["kind"], "commit");
    assert!(r.history()["redo"].is_null());

    // After staging, something else was staged externally.
    let r = open("u-outside-index");
    r.write("a.txt", "a\n");
    r.write("b.txt", "b\n");
    r.call("stage", json!({ "paths": ["a.txt"] })).unwrap();
    r.fixture.git(&["add", "b.txt"]);
    let state = r.state();
    assert_eq!(r.call("op_undo", json!({})).unwrap_err().code, "changed");
    assert_eq!(r.state(), state);

    // After creating a branch, a commit was made on it externally — deleting it would lose that commit.
    let r = open("u-outside-branch");
    r.call("branch_create", json!({ "name": "grown" })).unwrap();
    r.commit_on("grown", "g.txt", "g\n", "밖에서 한 커밋");
    let state = r.state();
    assert_eq!(r.call("op_undo", json!({})).unwrap_err().code, "changed");
    assert_eq!(r.state(), state);

    // After deleting a branch, one with the same name was recreated externally.
    let r = open("u-outside-recreate");
    r.fixture.git(&["branch", "gone"]);
    r.call("branch_delete", json!({ "name": "gone" })).unwrap();
    r.fixture.git(&["branch", "gone", "HEAD~1"]);
    assert_eq!(r.call("op_undo", json!({})).unwrap_err().code, "changed");

    // After merging, another branch was checked out externally.
    let r = open("u-outside-switch");
    r.commit_on("feat", "feat.txt", "feature\n", "feat 추가");
    r.commit_here("main.txt", "main\n", "main 추가");
    r.call("merge", json!({ "name": "feat" })).unwrap();
    r.fixture.git(&["switch", "-q", "feat"]);
    let state = r.state();
    assert_eq!(r.call("op_undo", json!({})).unwrap_err().code, "changed");
    assert_eq!(r.state(), state);
}

#[test]
fn undoing_a_merge_never_overwrites_uncommitted_work() {
    let r = open("u-keep");
    r.commit_on("feat", "feat.txt", "feature\n", "feat 추가");
    r.commit_here("main.txt", "main\n", "main 추가");
    r.call("merge", json!({ "name": "feat" })).unwrap();
    // A file brought in by the merge was edited. Undoing would remove the file, losing the edit.
    r.write("feat.txt", "feature, 그리고 내가 고친 것\n");
    let state = r.state();
    let refused = r.call("op_undo", json!({})).unwrap_err();
    assert_eq!(refused.code, "local-changes", "{}", refused.message);
    assert_eq!(r.state(), state);

    // Changes to unrelated files are carried along through the undo.
    r.fixture.git(&["checkout", "-q", "--", "feat.txt"]);
    r.write("unrelated.txt", "남아야 한다\n");
    r.call("op_undo", json!({})).unwrap();
    assert_eq!(std::fs::read_to_string(r.fixture.dir.join("unrelated.txt")).unwrap(), "남아야 한다\n");
    assert!(!r.fixture.dir.join("feat.txt").exists());
}

#[test]
fn undoing_a_fast_forward_never_drops_a_staged_version() {
    let r = open("u-staged");
    r.commit_on("ahead", "ahead.txt", "x\n", "앞선 커밋");
    r.call("merge", json!({ "name": "ahead" })).unwrap();
    // Staged once, then changed again: the staged version exists only in the index.
    r.write("digits.txt", &BASE.replace("one", "STAGED"));
    r.fixture.git(&["add", "digits.txt"]);
    r.write("digits.txt", &BASE.replace("one", "STAGED").replace("twelve", "WORKING"));
    let state = r.state();
    let refused = r.call("op_undo", json!({})).unwrap_err();
    assert_eq!(refused.code, "local-changes", "{}", refused.message);
    assert_eq!(r.state(), state);

    // Staged as it is in the working folder, nothing is lost: the content stays, only unstaged.
    r.fixture.git(&["add", "digits.txt"]);
    r.call("op_undo", json!({})).unwrap();
    assert!(!r.fixture.dir.join("ahead.txt").exists());
    assert!(std::fs::read_to_string(r.fixture.dir.join("digits.txt")).unwrap().contains("WORKING"));
}

#[test]
fn what_cannot_be_undone_says_so_and_does_not_block_the_rest() {
    let r = open("u-reasons");
    r.write("keep.txt", "keep\n");
    r.call("stage", json!({ "paths": ["keep.txt"] })).unwrap();
    r.call("commit", json!({ "message": "keep 추가" })).unwrap();
    // An unpushed commit gets no warning.
    assert_eq!(r.history()["undo"]["warning"], "");

    r.write("digits.txt", "버릴 내용\n");
    r.call("discard", json!({ "paths": ["digits.txt"] })).unwrap();
    r.call("fetch", json!({})).unwrap();
    let h = r.history();
    let reasons: Vec<(&str, &str)> =
        h["entries"].as_array().unwrap().iter().take(3).map(|e| (e["kind"].as_str().unwrap(), e["reason"].as_str().unwrap())).collect();
    assert_eq!(reasons, [("fetch", "nothing"), ("discard", "discard"), ("commit", "")]);
    // Discard and fetch are skipped; the commit is the next target.
    assert_eq!(h["undo"]["kind"], "commit");

    // After pushing, a warning comes before undoing. The push itself can't be undone.
    r.call("push", json!({})).unwrap();
    let h = r.history();
    assert_eq!(h["entries"][0]["reason"], "pushed-out");
    assert_eq!(h["undo"]["kind"], "commit");
    assert_eq!(h["undo"]["warning"], "pushed");

    // An undone operation shows as undone in the history.
    r.call("op_undo", json!({})).unwrap();
    let h = r.history();
    let commit = h["entries"].as_array().unwrap().iter().find(|e| e["kind"] == "commit").unwrap();
    assert_eq!(commit["undone"], true);
    assert!(h["entries"].as_array().unwrap().iter().all(|e| e["kind"] != "undo"), "undo records themselves don't appear as history rows");

    // After a new operation, undone ones can't be redone.
    assert_eq!(h["redo"]["kind"], "commit");
    r.write("other.txt", "x\n");
    r.call("stage", json!({ "paths": ["other.txt"] })).unwrap();
    let h = r.history();
    assert!(h["redo"].is_null());
    assert_eq!(h["undo"]["kind"], "stage");
    assert_eq!(r.call("op_redo", json!({})).unwrap_err().code, "bad-request");
}

#[test]
fn several_operations_unwind_in_order() {
    let r = open("u-chain");
    let s0 = r.state();
    r.write("a.txt", "a\n");
    let s1 = r.state();
    r.call("stage", json!({ "paths": ["a.txt"] })).unwrap();
    let s2 = r.state();
    r.call("commit", json!({ "message": "a" })).unwrap();
    let s3 = r.state();
    r.call("branch_create", json!({ "name": "next", "switch": true })).unwrap();
    let s4 = r.state();
    assert_ne!(s0, s1);

    for expected in [&s3, &s2, &s1] {
        r.call("op_undo", json!({})).unwrap();
        assert_eq!(&r.state(), expected);
    }
    assert!(r.history()["undo"].is_null());
    assert_eq!(r.call("op_undo", json!({})).unwrap_err().code, "bad-request");
    for expected in [&s2, &s3, &s4] {
        r.call("op_redo", json!({})).unwrap();
        assert_eq!(&r.state(), expected);
    }
    assert!(r.history()["redo"].is_null());

    // History continues across close and reopen — the log lives inside the repository.
    drop(dispatch(&r.manager, "close_repo", json!({ "session": r.session })));
    let again = Manager::new(|_| {});
    let session = dispatch(&again, "open_repo", json!({ "path": r.fixture.dir })).unwrap()["session"].as_u64().unwrap();
    let h = dispatch(&again, "op_history", json!({ "session": session })).unwrap();
    assert_eq!(h["undo"]["kind"], "branch-create");
    dispatch(&again, "op_undo", json!({ "session": session })).unwrap();
    assert_eq!(r.state(), s3);
}

#[test]
fn undoing_stage_preserves_index_stat_cache_and_skip_worktree() {
    let r = open("u-index-meta");
    // Refresh the index stat cache and mark an unrelated tracked file skip-worktree.
    r.fixture.git(&["update-index", "--refresh"]);
    r.fixture.git(&["update-index", "--skip-worktree", "topic-a.txt"]);
    assert_eq!(r.git(&["diff-files", "--name-only"]), "");

    r.write("digits.txt", &BASE.replace("one", "ONE"));
    r.call("stage", json!({ "paths": ["digits.txt"] })).unwrap();
    r.call("op_undo", json!({})).unwrap();

    // Only the actually modified file should appear in `diff-files` (stat cache on unchanged files is intact).
    assert_eq!(r.git(&["diff-files", "--name-only"]), "digits.txt");
    let flags = r.git(&["ls-files", "-v", "topic-a.txt"]);
    assert!(flags.starts_with('S'), "skip-worktree bit lost after undo: {flags}");

    r.call("op_redo", json!({})).unwrap();
    // Redoing only changes `digits.txt`'s index entry; all unchanged tracked files stay stat-clean and content matches.
    assert_eq!(r.git(&["diff-files", "--name-only"]), "digits.txt");
    assert_eq!(r.git(&["diff", "--name-only"]), "");
    let flags = r.git(&["ls-files", "-v", "topic-a.txt"]);
    assert!(flags.starts_with('S'), "skip-worktree bit lost after redo: {flags}");
}
