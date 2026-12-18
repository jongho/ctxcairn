//! Moving by the graph's shape: the merge base with HEAD, the nearest commit where history parts, and the nearest
//! merge.

use std::path::PathBuf;
use std::process::Command;

use ctxcairn_session::{Manager, dispatch};
use serde_json::{Value, json};

/// A - B - C   main (HEAD)
///      \
///       D - E feature
fn repo() -> (PathBuf, Vec<String>) {
    repo_in("plain", false)
}

/// With `merged`, feature is then merged into main with a merge commit M, and F follows it:
///
/// A - B - C - M - F   main (HEAD)
///      \     /
///       D - E         feature
fn repo_in(name: &str, merged: bool) -> (PathBuf, Vec<String>) {
    let dir = std::env::temp_dir().join(format!("ctxcairn-nav-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .args(args)
            .current_dir(&dir)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.com")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.com")
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    };
    git(&["init", "-q", "-b", "main"]);
    let mut ids = Vec::new();
    let commit = |name: &str, time: u32| {
        let date = format!("2026-01-01T00:00:{time:02}Z");
        let out = Command::new("git")
            .args(["commit", "-q", "--allow-empty", "-m", name])
            .current_dir(&dir)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.com")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.com")
            .env("GIT_AUTHOR_DATE", &date)
            .env("GIT_COMMITTER_DATE", &date)
            .output()
            .unwrap();
        assert!(out.status.success());
    };
    commit("A", 1);
    ids.push(git(&["rev-parse", "HEAD"]));
    commit("B", 2);
    ids.push(git(&["rev-parse", "HEAD"]));
    commit("C", 3);
    ids.push(git(&["rev-parse", "HEAD"]));
    git(&["switch", "-q", "-c", "feature", "HEAD~1"]);
    commit("D", 4);
    ids.push(git(&["rev-parse", "HEAD"]));
    commit("E", 5);
    ids.push(git(&["rev-parse", "HEAD"]));
    git(&["switch", "-q", "main"]);
    if merged {
        let date = "2026-01-01T00:00:06Z";
        let out = Command::new("git")
            .args(["merge", "-q", "--no-ff", "--no-edit", "feature"])
            .current_dir(&dir)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.com")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.com")
            .env("GIT_AUTHOR_DATE", date)
            .env("GIT_COMMITTER_DATE", date)
            .output()
            .unwrap();
        assert!(out.status.success(), "merge: {}", String::from_utf8_lossy(&out.stderr));
        ids.push(git(&["rev-parse", "HEAD"]));
        commit("F", 7);
        ids.push(git(&["rev-parse", "HEAD"]));
    }
    (dir, ids)
}

#[test]
fn merge_base_and_forks() {
    let (dir, ids) = repo();
    let [a, b, c, d, e] = [0, 1, 2, 3, 4].map(|i| ids[i].clone());
    let manager = Manager::new(|_| {});
    let summary = dispatch(&manager, "open_repo", json!({ "path": dir })).unwrap();
    let session = summary["session"].as_u64().unwrap();
    let call = |command: &str, input: Value| {
        let mut input = input;
        input["session"] = json!(session);
        dispatch(&manager, command, input).unwrap()
    };
    assert_eq!(call("merge_base", json!({ "id": e })), json!(b));
    assert_eq!(call("merge_base", json!({ "id": a })), json!(a));
    assert_eq!(call("merge_base", json!({ "id": c })), json!(c));
    assert_eq!(call("fork", json!({ "id": e, "older": true })), json!(b));
    assert_eq!(call("fork", json!({ "id": c, "older": true })), json!(b));
    assert_eq!(call("fork", json!({ "id": b, "older": true })), Value::Null);
    assert_eq!(call("fork", json!({ "id": a, "older": false })), json!(b));
    assert_eq!(call("fork", json!({ "id": b, "older": false })), Value::Null);
    assert_eq!(call("fork", json!({ "id": d, "older": true })), json!(b));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn merges() {
    let (dir, ids) = repo_in("merged", true);
    let [a, b, c, d, e, m, f] = [0, 1, 2, 3, 4, 5, 6].map(|i| ids[i].clone());
    let manager = Manager::new(|_| {});
    let summary = dispatch(&manager, "open_repo", json!({ "path": dir })).unwrap();
    let session = summary["session"].as_u64().unwrap();
    let call = |command: &str, input: Value| {
        let mut input = input;
        input["session"] = json!(session);
        dispatch(&manager, command, input).unwrap()
    };
    let merge = |id: &str, older: bool| call("merge_nav", json!({ "id": id, "older": older }));
    // Older follows first parents.
    assert_eq!(merge(&f, true), json!(m));
    assert_eq!(merge(&m, true), Value::Null);
    assert_eq!(merge(&e, true), Value::Null);
    // Newer up main's line.
    assert_eq!(merge(&a, false), json!(m));
    assert_eq!(merge(&b, false), json!(m));
    assert_eq!(merge(&c, false), json!(m));
    // Newer from the merged branch: to the merge that brought it in.
    assert_eq!(merge(&d, false), json!(m));
    assert_eq!(merge(&e, false), json!(m));
    // Nothing newer past the last merge.
    assert_eq!(merge(&m, false), Value::Null);
    assert_eq!(merge(&f, false), Value::Null);
    let _ = std::fs::remove_dir_all(&dir);
}
