//! Branches and remotes — run against a bare repository on this machine acting as the remote. No network is used.

#[path = "../../../fixtures/support.rs"]
mod support;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ctxcairn_session::{ApiError, Event, Manager, dispatch};
use serde_json::{Value, json};

struct Repo {
    fixture: support::Fixture,
    /// Bare repository acting as the remote.
    remote: PathBuf,
    manager: Arc<Manager>,
    events: Arc<Mutex<Vec<Event>>>,
    session: u64,
    summary: Value,
}

fn open(tag: &str) -> Repo {
    let fixture = support::Fixture::new(tag);
    // Remove the fixture repository's fake remote refs and attach a real remote.
    fixture.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    let remote = std::env::temp_dir().join(format!("ctxcairn-remote-{tag}-{}.git", std::process::id()));
    let _ = std::fs::remove_dir_all(&remote);
    fixture.git(&["clone", "-q", "--bare", ".", remote.to_str().unwrap()]);
    fixture.git(&["remote", "add", "origin", remote.to_str().unwrap()]);
    fixture.git(&["fetch", "-q", "origin"]);
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    let manager = Arc::new(Manager::new(move |e| sink.lock().unwrap().push(e)));
    let summary = dispatch(&manager, "open_repo", json!({ "path": fixture.dir })).unwrap();
    let session = summary["session"].as_u64().unwrap();
    Repo { fixture, remote, manager, events, session, summary }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.remote);
        let _ = std::fs::remove_dir_all(self.other_dir());
    }
}

impl Repo {
    fn call(&self, command: &str, mut input: Value) -> Result<Value, ApiError> {
        input["session"] = json!(self.session);
        dispatch(&self.manager, command, input)
    }

    fn other_dir(&self) -> PathBuf {
        self.remote.with_extension("other")
    }

    /// Simulates someone else's work on the same remote — clone separately, commit, and push.
    fn someone_else_pushes(&self, branch: &str, file: &str) {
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
        git(&["switch", "-q", "-C", branch], &dir);
        std::fs::write(dir.join(file), "from someone else\n").unwrap();
        git(&["add", file], &dir);
        git(&["commit", "-q", "-m", &format!("{branch}: 다른 사람의 커밋")], &dir);
        git(&["push", "-q", "origin", branch], &dir);
    }

    fn branch<'a>(&self, list: &'a Value, name: &str) -> &'a Value {
        list["branches"].as_array().unwrap().iter().find(|b| b["name"] == name).unwrap_or_else(|| panic!("{name} missing: {list}"))
    }

    fn head(&self) -> String {
        self.fixture.git_text(&["rev-parse", "HEAD"]).trim().to_owned()
    }
}

#[test]
fn branches_can_be_created_switched_renamed_and_deleted() {
    let r = open("r-branch");
    let list = r.call("branches", json!({})).unwrap();
    assert_eq!(r.branch(&list, "main")["current"], true);
    assert_eq!(list["remotes"][0]["name"], "origin");

    // Only create, at a specific commit.
    let at = r.fixture.git_text(&["rev-parse", "v0.1.0^{commit}"]);
    let made = r.call("branch_create", json!({ "name": "fix/old", "at": at.trim() })).unwrap();
    assert_eq!(r.branch(&made["branches"], "fix/old")["current"], false);
    assert_eq!(r.fixture.git_text(&["rev-parse", "fix/old"]), at);
    assert!(made["generation"].as_u64().unwrap() > r.summary["generation"].as_u64().unwrap(), "the new ref must show in the graph");

    // Create and switch right away.
    let made = r.call("branch_create", json!({ "name": "feature/new", "switch": true })).unwrap();
    assert_eq!(made["status"]["branch"], "feature/new");

    let renamed = r.call("branch_rename", json!({ "name": "fix/old", "to": "fix/older" })).unwrap();
    assert!(renamed["branches"]["branches"].as_array().unwrap().iter().all(|b| b["name"] != "fix/old"));

    let back = r.call("branch_switch", json!({ "name": "main" })).unwrap();
    assert_eq!(back["status"]["branch"], "main");

    // An unmerged branch isn't deleted without force.
    let refused = r.call("branch_delete", json!({ "name": "pages" })).unwrap_err();
    assert!(refused.message.contains("not fully merged"), "{}", refused.message);
    r.call("branch_delete", json!({ "name": "pages", "force": true })).unwrap();
    r.call("branch_delete", json!({ "name": "feature/new" })).unwrap();
    assert!(r.fixture.git_text(&["branch", "--list", "pages", "feature/new"]).trim().is_empty());

    for bad in ["bad name", "-rf", "a..b", "ends.lock", ""] {
        let err = r.call("branch_create", json!({ "name": bad })).unwrap_err();
        assert_eq!(err.code, "bad-request", "{bad:?}");
    }
    assert_eq!(r.call("branch_switch", json!({ "name": "no-such" })).unwrap_err().code, "not-found");
}

#[test]
fn switching_carries_changes_or_refuses_without_touching_them() {
    let r = open("r-switch");
    // pages is a branch with a different root and has no digits.txt — switching with it modified collides.
    std::fs::write(r.fixture.dir.join("digits.txt"), "my local edit\n").unwrap();
    let head = r.head();
    let refused = r.call("branch_switch", json!({ "name": "pages" })).unwrap_err();
    assert_eq!(refused.code, "local-changes");
    assert!(refused.message.contains("would be overwritten"), "{}", refused.message);
    assert_eq!(r.head(), head);
    assert_eq!(std::fs::read_to_string(r.fixture.dir.join("digits.txt")).unwrap(), "my local edit\n");

    // Non-colliding changes are carried along.
    r.fixture.git(&["checkout", "-q", "--", "digits.txt"]);
    std::fs::write(r.fixture.dir.join("scratch.txt"), "carry me\n").unwrap();
    let switched = r.call("branch_switch", json!({ "name": "topic/a" })).unwrap();
    assert_eq!(switched["status"]["branch"], "topic/a");
    assert_eq!(switched["status"]["untracked"][0]["path"], "scratch.txt");
}

#[test]
fn first_push_sets_upstream_and_later_pushes_reach_the_remote() {
    let r = open("r-push");
    let list = r.call("branches", json!({})).unwrap();
    assert_eq!(r.branch(&list, "main")["upstream"], Value::Null);

    let pushed = r.call("push", json!({})).unwrap();
    assert_eq!(r.branch(&pushed["branches"], "main")["upstream"], "origin/main");
    assert_eq!((pushed["status"]["ahead"].as_u64(), pushed["status"]["behind"].as_u64()), (Some(0), Some(0)));

    std::fs::write(r.fixture.dir.join("pushed.txt"), "x\n").unwrap();
    r.call("stage", json!({ "paths": ["pushed.txt"] })).unwrap();
    r.call("commit", json!({ "message": "올릴 커밋" })).unwrap();
    assert_eq!(r.call("status", json!({})).unwrap()["ahead"], 1);
    r.call("push", json!({})).unwrap();
    let remote_head = r.fixture.git_text(&["--git-dir", r.remote.to_str().unwrap(), "rev-parse", "main"]);
    assert_eq!(remote_head.trim(), r.head());

    // Pushing is recorded as a non-undoable operation.
    let log = std::fs::read_to_string(r.fixture.dir.join(".git/ctxcairn/oplog.jsonl")).unwrap();
    let pushes: Vec<Value> = log.lines().map(|l| serde_json::from_str(l).unwrap()).filter(|o: &Value| o["kind"] == "push").collect();
    assert_eq!(pushes.len(), 2);
    assert!(pushes.iter().all(|o| o["irreversible"] == true));

    // Nothing to push from a detached HEAD.
    r.fixture.git(&["checkout", "-q", "--detach"]);
    assert_eq!(r.call("push", json!({})).unwrap_err().code, "bad-request");
}

#[test]
fn fetch_shows_incoming_commits_and_pull_fast_forwards() {
    let r = open("r-fetch");
    r.call("push", json!({})).unwrap();
    r.someone_else_pushes("main", "theirs.txt");
    r.someone_else_pushes("feature/x", "x.txt");

    let before = r.call("summary", json!({})).unwrap();
    let fetched = r.call("fetch", json!({})).unwrap();
    assert_eq!(fetched["status"]["behind"], 1);
    assert_eq!(r.branch(&fetched["branches"], "main")["behind"], 1);
    let after = r.call("summary", json!({})).unwrap();
    assert_eq!(after["commits"].as_u64().unwrap(), before["commits"].as_u64().unwrap() + 2, "new commits on both branches show in the graph");
    assert!(after["refs"].as_array().unwrap().iter().any(|x| x["name"] == "origin/feature/x"));

    let head = r.head();
    let pulled = r.call("pull", json!({})).unwrap();
    assert_ne!(r.head(), head);
    assert_eq!((pulled["status"]["ahead"].as_u64(), pulled["status"]["behind"].as_u64()), (Some(0), Some(0)));
    assert!(r.fixture.dir.join("theirs.txt").exists());

    // Picking a remote branch goes to a local branch tracking it.
    let switched = r.call("branch_switch", json!({ "name": "origin/feature/x" })).unwrap();
    assert_eq!(switched["status"]["branch"], "feature/x");
    assert_eq!(r.branch(&switched["branches"], "feature/x")["upstream"], "origin/feature/x");

    // A branch deleted on the remote disappears here too with prune.
    r.fixture.git(&["--git-dir", r.remote.to_str().unwrap(), "branch", "-D", "topic/b"]);
    let pruned = r.call("fetch", json!({ "remote": "origin", "prune": true })).unwrap();
    let refs = r.call("summary", json!({})).unwrap();
    assert!(refs["refs"].as_array().unwrap().iter().all(|x| x["name"] != "origin/topic/b"), "{}", pruned["output"]);
    eprintln!("progress events: {}", r.events.lock().unwrap().iter().filter(|e| matches!(e, Event::JobProgress { .. })).count());
}

#[test]
fn push_behind_the_remote_is_refused_with_a_kind_and_the_git_words() {
    let r = open("r-reject");
    r.call("push", json!({})).unwrap();
    r.someone_else_pushes("main", "theirs.txt");
    std::fs::write(r.fixture.dir.join("mine.txt"), "x\n").unwrap();
    r.call("stage", json!({ "paths": ["mine.txt"] })).unwrap();
    r.call("commit", json!({ "message": "내 커밋" })).unwrap();
    let refused = r.call("push", json!({})).unwrap_err();
    assert_eq!(refused.code, "push-rejected");
    assert!(refused.message.contains("rejected"), "{}", refused.message);
}

#[test]
fn a_hanging_fetch_can_be_cancelled() {
    let r = open("r-cancel");
    // An unreachable remote. A command sleeping 30 s replaces ssh to create a "stalled connection".
    r.fixture.git(&["remote", "add", "slow", "ssh://example.invalid/x.git"]);
    r.fixture.git(&["config", "core.sshCommand", "sleep 30 #"]);
    let (manager, session) = (r.manager.clone(), r.session);
    let started = Instant::now();
    let worker = std::thread::spawn(move || dispatch(&manager, "fetch", json!({ "session": session, "remote": "slow" })));
    std::thread::sleep(Duration::from_millis(600));
    // While it runs, another request on the same repository is refused.
    assert_eq!(r.call("fetch", json!({ "remote": "origin" })).unwrap_err().code, "busy");
    assert_eq!(r.call("cancel_job", json!({})).unwrap(), true);
    let err = worker.join().unwrap().unwrap_err();
    assert_eq!(err.code, "cancelled");
    assert!(started.elapsed() < Duration::from_secs(5), "cancelling took {:?}", started.elapsed());
    // After it ends it can run again, and there's nothing to cancel.
    assert_eq!(r.call("cancel_job", json!({})).unwrap(), false);
    r.call("fetch", json!({ "remote": "origin" })).unwrap();
}

#[test]
fn credentials_in_urls_never_reach_errors_lists_or_the_log() {
    let r = open("r-secret");
    // A port nobody listens on, so it fails immediately.
    r.fixture.git(&["remote", "add", "private", "http://hana:s3cr3t-t0ken@127.0.0.1:9/repo.git"]);
    let list = r.call("branches", json!({})).unwrap();
    let url = list["remotes"].as_array().unwrap().iter().find(|x| x["name"] == "private").unwrap()["url"].as_str().unwrap();
    assert_eq!(url, "http://***@127.0.0.1:9/repo.git");

    let err = r.call("fetch", json!({ "remote": "private" })).unwrap_err();
    assert!(!err.message.contains("s3cr3t-t0ken"), "{}", err.message);
    r.call("fetch", json!({ "remote": "origin" })).unwrap();
    let log = std::fs::read_to_string(r.fixture.dir.join(".git/ctxcairn/oplog.jsonl")).unwrap_or_default();
    assert!(!log.contains("s3cr3t-t0ken"));
}

#[test]
fn diverged_pull_asks_for_a_way_and_then_merges_or_rebases() {
    for mode in ["merge", "rebase"] {
        let r = open(&format!("r-diverge-{mode}"));
        // Even if the user's global config sets a reconcile method, this test leaves it "unset".
        r.fixture.git(&["config", "pull.rebase", "false"]);
        r.fixture.git(&["config", "--unset", "pull.rebase"]);
        r.fixture.git(&["config", "pull.ff", "only"]);
        r.call("push", json!({})).unwrap();
        r.someone_else_pushes("main", "theirs.txt");
        std::fs::write(r.fixture.dir.join("mine.txt"), "x\n").unwrap();
        r.call("stage", json!({ "paths": ["mine.txt"] })).unwrap();
        let mine = r.call("commit", json!({ "message": "내 커밋" })).unwrap()["id"].as_str().unwrap().to_owned();

        let refused = r.call("pull", json!({})).unwrap_err();
        assert_eq!(refused.code, "pull-diverged", "{}", refused.message);
        assert_eq!(r.head(), mine, "nothing changes when refused");

        let pulled = r.call("pull", json!({ "mode": mode })).unwrap();
        assert_eq!(pulled["status"]["behind"], 0);
        assert!(r.fixture.dir.join("theirs.txt").exists() && r.fixture.dir.join("mine.txt").exists());
        let parents = r.fixture.git_text(&["log", "-1", "--format=%P"]).split_whitespace().count();
        // A merge creates a commit with two parents; a rebase moves my commit on top of the remote commit.
        assert_eq!(parents, if mode == "merge" { 2 } else { 1 });
        r.call("push", json!({})).unwrap();
        assert_eq!(r.call("status", json!({})).unwrap()["ahead"], 0);
    }
    let r = open("r-diverge-bad");
    assert_eq!(r.call("pull", json!({ "mode": "squash" })).unwrap_err().code, "bad-request");
}

#[test]
fn auto_pull_fast_forwards_only_when_nothing_here_is_in_the_way() {
    let r = open("r-auto");
    r.call("push", json!({})).unwrap();

    // Up to date: nothing to do.
    let quiet = r.call("auto_pull", json!({})).unwrap();
    assert_eq!((quiet["received"].as_u64(), &quiet["held"]), (Some(0), &Value::Null));

    // New commits on the remote come in, carrying an unrelated working change along.
    std::fs::write(r.fixture.dir.join("mine-only.txt"), "stays\n").unwrap();
    r.someone_else_pushes("main", "theirs.txt");
    let pulled = r.call("auto_pull", json!({})).unwrap();
    assert_eq!((pulled["received"].as_u64(), &pulled["held"]), (Some(1), &Value::Null));
    assert_eq!(pulled["result"]["status"]["behind"], 0);
    assert!(r.fixture.dir.join("theirs.txt").exists());
    assert_eq!(std::fs::read_to_string(r.fixture.dir.join("mine-only.txt")).unwrap(), "stays\n");
    let log = std::fs::read_to_string(r.fixture.dir.join(".git/ctxcairn/oplog.jsonl")).unwrap();
    let kinds: Vec<Value> = log.lines().map(|l| serde_json::from_str::<Value>(l).unwrap()["kind"].clone()).collect();
    assert_eq!(kinds.iter().filter(|k| *k == "pull").count(), 1, "only the fast-forward is recorded, not the fetches: {kinds:?}");
    assert!(!kinds.iter().any(|k| k == "fetch"));

    // An incoming file that is unsaved in the app, or changed in the working folder, holds it back untouched.
    r.someone_else_pushes("main", "shared.txt");
    let head = r.head();
    let fetched = r.call("auto_pull", json!({ "prepare": true })).unwrap();
    assert!(fetched.is_array());
    assert_eq!(head, r.head());
    let held = r.call("auto_pull", json!({ "fetched": fetched, "unsaved": ["shared.txt"] })).unwrap();
    assert_eq!((held["received"].as_u64(), held["held"].as_str()), (Some(0), Some("overlap")));
    assert_eq!(held["files"], json!(["shared.txt"]));
    assert_eq!(held["result"]["status"]["behind"], 1, "the fetch still shows what is waiting");
    std::fs::write(r.fixture.dir.join("shared.txt"), "my own\n").unwrap();
    assert_eq!(r.call("auto_pull", json!({})).unwrap()["held"], "overlap");
    assert_eq!(r.head(), head);
    assert_eq!(std::fs::read_to_string(r.fixture.dir.join("shared.txt")).unwrap(), "my own\n");
    std::fs::remove_file(r.fixture.dir.join("shared.txt")).unwrap();
    assert_eq!(r.call("auto_pull", json!({})).unwrap()["received"], 1);

    // Diverged branches are the user's call.
    r.someone_else_pushes("main", "later.txt");
    std::fs::write(r.fixture.dir.join("mine.txt"), "x\n").unwrap();
    r.call("stage", json!({ "paths": ["mine.txt"] })).unwrap();
    let mine = r.call("commit", json!({ "message": "내 커밋" })).unwrap()["id"].as_str().unwrap().to_owned();
    assert_eq!(r.call("auto_pull", json!({})).unwrap()["held"], "diverged");
    assert_eq!(r.head(), mine);

    // Nothing to follow without a branch or an upstream.
    r.call("branch_create", json!({ "name": "local-only", "switch": true })).unwrap();
    assert_eq!(r.call("auto_pull", json!({})).unwrap()["held"], "no-upstream");
    r.fixture.git(&["checkout", "-q", "--detach"]);
    assert_eq!(r.call("auto_pull", json!({})).unwrap()["held"], "detached");
}

#[test]
fn auto_pull_waits_its_turn_behind_another_remote_operation() {
    let r = open("r-auto-busy");
    r.call("push", json!({})).unwrap();
    r.fixture.git(&["remote", "add", "slow", "ssh://example.invalid/x.git"]);
    r.fixture.git(&["config", "core.sshCommand", "sleep 30 #"]);
    let (manager, session) = (r.manager.clone(), r.session);
    let worker = std::thread::spawn(move || dispatch(&manager, "fetch", json!({ "session": session, "remote": "slow" })));
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(r.call("auto_pull", json!({})).unwrap_err().code, "busy");
    r.call("cancel_job", json!({})).unwrap();
    worker.join().unwrap().unwrap_err();
    r.call("auto_pull", json!({})).unwrap();
}

#[test]
fn remotes_are_listed_added_renamed_readdressed_and_removed_none_undoably() {
    let repo = open("remotes-manage");
    let list = repo.call("remote_list", json!({})).unwrap();
    let origin = &list["remotes"][0];
    assert_eq!(origin["name"], "origin");
    assert_eq!(origin["protocol"], "local");
    assert_eq!(origin["pushUrl"], Value::Null);
    assert!(origin["branches"].as_u64().unwrap() >= 1, "{list}");
    let settings = origin["settings"].as_array().unwrap();
    assert!(settings.iter().any(|s| s["key"] == "fetch" && s["value"] == "+refs/heads/*:refs/remotes/origin/*"), "{list}");

    // Adding: only the setting. Fetching from it is the separate `fetch` with its name.
    let other = repo.remote.to_str().unwrap().to_owned();
    repo.call("remote_add", json!({ "name": "upstream", "url": other })).unwrap();
    repo.call("fetch", json!({ "remote": "upstream" })).unwrap();
    let list = repo.call("remote_list", json!({})).unwrap();
    let upstream = list["remotes"].as_array().unwrap().iter().find(|r| r["name"] == "upstream").unwrap().clone();
    assert!(upstream["branches"].as_u64().unwrap() >= 1, "{list}");
    assert!(list["fetchedAt"].as_i64().is_some(), "{list}");

    // Names git refuses, options, and programs as addresses are turned away before git runs.
    assert_eq!(repo.call("remote_add", json!({ "name": "-x", "url": other })).unwrap_err().code, "bad-request");
    assert_eq!(repo.call("remote_add", json!({ "name": "a..b", "url": other })).unwrap_err().code, "bad-request");
    assert_eq!(repo.call("remote_add", json!({ "name": "ext", "url": "ext::sh -c id" })).unwrap_err().code, "bad-request");

    // Renaming moves its branches along.
    repo.call("remote_rename", json!({ "name": "upstream", "to": "mirror" })).unwrap();
    let refs = repo.fixture.git(&["for-each-ref", "--format=%(refname)", "refs/remotes/mirror"]);
    assert!(!refs.is_empty());

    // A separate push address, with a token in it: listed masked, kept as typed when another part changes.
    repo.call("remote_set_url", json!({ "name": "mirror", "url": "https://me:secret@example.test/a.git", "push": true })).unwrap();
    let list = repo.call("remote_list", json!({})).unwrap();
    let mirror = list["remotes"].as_array().unwrap().iter().find(|r| r["name"] == "mirror").unwrap().clone();
    assert_eq!(mirror["pushUrl"], "https://***@example.test/a.git");
    assert!(!list.to_string().contains("secret"));
    repo.call("remote_set_url", json!({ "name": "mirror", "url": "https://***@example.test/b.git", "push": true })).unwrap();
    let pushurl = repo.fixture.git(&["config", "--get-all", "remote.mirror.pushurl"]);
    assert_eq!(String::from_utf8_lossy(&pushurl).trim(), "https://me:secret@example.test/b.git");
    repo.call("remote_set_url", json!({ "name": "mirror", "url": "", "push": true })).unwrap();
    let list = repo.call("remote_list", json!({})).unwrap();
    let mirror = list["remotes"].as_array().unwrap().iter().find(|r| r["name"] == "mirror").unwrap().clone();
    assert_eq!(mirror["pushUrl"], Value::Null);

    // Removing takes its branches here with it.
    repo.call("remote_remove", json!({ "name": "mirror" })).unwrap();
    assert!(repo.fixture.git(&["for-each-ref", "refs/remotes/mirror"]).is_empty());

    // Recorded, but none of it is undone.
    let history = repo.call("op_history", json!({})).unwrap();
    let text = history.to_string();
    assert!(!text.contains("secret"), "{text}");
    for entry in history["entries"].as_array().unwrap().iter().filter(|e| e["kind"].as_str().unwrap().starts_with("remote-")) {
        assert_eq!(entry["reason"], "remote", "{entry}");
    }
}

#[test]
fn branches_and_tags_go_to_a_chosen_remote_track_it_and_leave_it_again() {
    let repo = open("remotes-refs");
    let on_remote = |full: &str| {
        let out = std::process::Command::new("git").arg("-C").arg(&repo.remote).args(["show-ref", "--verify", "-q", full]).status().unwrap();
        out.success()
    };
    repo.call("branch_create", json!({ "name": "side", "at": null, "switch": false })).unwrap();
    repo.call("push_to", json!({ "remote": "origin", "name": "side", "upstream": true })).unwrap();
    assert!(on_remote("refs/heads/side"));
    let list = repo.call("branches", json!({})).unwrap();
    assert_eq!(repo.branch(&list, "side")["upstream"], "origin/side");

    repo.call("branch_set_upstream", json!({ "branch": "side", "upstream": null })).unwrap();
    let list = repo.call("branches", json!({})).unwrap();
    assert_eq!(repo.branch(&list, "side")["upstream"], Value::Null);
    repo.call("branch_set_upstream", json!({ "branch": "side", "upstream": "origin/side" })).unwrap();
    let list = repo.call("branches", json!({})).unwrap();
    assert_eq!(repo.branch(&list, "side")["upstream"], "origin/side");

    repo.fixture.git(&["tag", "v9"]);
    repo.call("push_to", json!({ "remote": "origin", "name": "v9", "tag": true })).unwrap();
    assert!(on_remote("refs/tags/v9"));
    repo.call("remote_ref_delete", json!({ "remote": "origin", "name": "v9", "tag": true })).unwrap();
    assert!(!on_remote("refs/tags/v9"));
    repo.call("remote_ref_delete", json!({ "remote": "origin", "name": "side" })).unwrap();
    assert!(!on_remote("refs/heads/side"));

    repo.call("remote_set_head", json!({ "name": "origin" })).unwrap();
    let list = repo.call("remote_list", json!({})).unwrap();
    assert!(list["remotes"][0]["head"].is_string(), "{list}");

    assert_eq!(repo.call("push_to", json!({ "remote": "-x", "name": "side" })).unwrap_err().code, "bad-request");
    assert_eq!(repo.call("remote_ref_delete", json!({ "remote": "origin", "name": "a..b" })).unwrap_err().code, "bad-request");
    let history = repo.call("op_history", json!({})).unwrap();
    for entry in history["entries"].as_array().unwrap() {
        match entry["kind"].as_str().unwrap() {
            "push-delete" | "push" => assert_eq!(entry["reason"], "pushed-out", "{entry}"),
            "branch-upstream" | "remote-set-head" => assert_eq!(entry["reason"], "remote", "{entry}"),
            _ => {}
        }
    }
}
