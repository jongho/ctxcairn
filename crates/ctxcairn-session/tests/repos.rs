//! Multiple repositories — session reuse and limits, badges read without sessions, folder scanning, clone.

#[path = "../../../fixtures/support.rs"]
mod support;

use ctxcairn_session::{Manager, dispatch};
use serde_json::{Value, json};

fn open(manager: &Manager, fixture: &support::Fixture) -> Value {
    dispatch(manager, "open_repo", json!({ "path": fixture.dir })).unwrap()
}

#[test]
fn reopening_gives_back_the_same_session_with_its_view() {
    let a = support::Fixture::new("multi-a");
    let b = support::Fixture::new("multi-b");
    let manager = Manager::new(|_| {});
    let first = open(&manager, &a);
    let id = first["session"].as_u64().unwrap();
    // Hide one ref and filter by text.
    let filtered = dispatch(&manager, "set_view", json!({ "session": id, "hidden": ["refs/heads/pages"], "filter": { "text": "topic" } })).unwrap();
    assert!(filtered["rows"].as_u64().unwrap() < first["rows"].as_u64().unwrap());

    let other = open(&manager, &b);
    assert_ne!(other["session"], first["session"]);

    // Coming back gives the same session, with hidden refs and filter intact.
    let back = open(&manager, &a);
    assert_eq!(back["session"], first["session"]);
    assert_eq!(back["rows"], filtered["rows"]);
    assert_eq!(back["filter"]["text"], "topic");
    let pages = back["refs"].as_array().unwrap().iter().find(|r| r["name"] == "pages").unwrap();
    assert_eq!(pages["hidden"], true);

    // A subfolder is the same repository too.
    std::fs::create_dir_all(a.dir.join("deep/er")).unwrap();
    let sub = dispatch(&manager, "open_repo", json!({ "path": a.dir.join("deep/er") })).unwrap();
    assert_eq!(sub["session"], first["session"]);

    // A commit made externally while away at another repository shows up on return.
    dispatch(&manager, "set_view", json!({ "session": id, "hidden": [], "filter": {} })).unwrap();
    let before = open(&manager, &a)["commits"].as_u64().unwrap();
    open(&manager, &b);
    std::fs::write(a.dir.join("late.txt"), "x\n").unwrap();
    a.git(&["add", "late.txt"]);
    a.git(&["commit", "-q", "-m", "밖에서 한 커밋"]);
    assert_eq!(open(&manager, &a)["commits"].as_u64().unwrap(), before + 1);
    assert_eq!(dispatch(&manager, "open_sessions", json!({})).unwrap().as_array().unwrap().len(), 2);
}

#[test]
fn the_least_recently_used_session_is_dropped_past_the_limit() {
    let limit = ctxcairn_session::MAX_SESSIONS;
    let fixtures: Vec<_> = (0..=limit).map(|i| support::Fixture::new(&format!("multi-lru-{i}"))).collect();
    let manager = Manager::new(|_| {});
    let first = open(&manager, &fixtures[0])["session"].as_u64().unwrap();
    let second = open(&manager, &fixtures[1])["session"].as_u64().unwrap();
    // Use the first repository again so the second becomes the oldest.
    open(&manager, &fixtures[0]);
    for f in &fixtures[2..] {
        open(&manager, f);
    }
    assert_eq!(dispatch(&manager, "open_sessions", json!({})).unwrap().as_array().unwrap().len(), limit);
    assert!(dispatch(&manager, "summary", json!({ "session": first })).is_ok(), "the one just used is kept");
    assert_eq!(dispatch(&manager, "summary", json!({ "session": second })).unwrap_err().code, "not-found");
    // An evicted repository can simply be reopened. It's a new session.
    assert_ne!(open(&manager, &fixtures[1])["session"].as_u64().unwrap(), second);
}

#[test]
fn badges_are_read_without_opening_a_session() {
    let clean = support::Fixture::new("multi-badge-clean");
    let dirty = support::Fixture::new("multi-badge-dirty");
    std::fs::write(dirty.dir.join("digits.txt"), "changed\n").unwrap();
    std::fs::write(dirty.dir.join("untracked.txt"), "new\n").unwrap();
    dirty.git(&["switch", "-q", "-c", "work"]);
    let manager = Manager::new(|_| {});
    let gone = std::env::temp_dir().join("ctxcairn-no-such-folder");
    let not_repo = std::env::temp_dir();
    // A bare repository has no working folder for `git status`, but it isn't missing.
    let bare = clean.dir.with_file_name(format!("{}-bare.git", clean.dir.file_name().unwrap().to_string_lossy()));
    let _ = std::fs::remove_dir_all(&bare);
    clean.git(&["clone", "-q", "--bare", ".", bare.to_str().unwrap()]);
    let badges = dispatch(&manager, "repo_badges", json!({ "paths": [clean.dir, dirty.dir, gone, not_repo, bare] })).unwrap();
    let _ = std::fs::remove_dir_all(&bare);
    let badges = badges.as_array().unwrap();
    assert_eq!(badges.len(), 5);
    assert_eq!((badges[0]["ok"].as_bool(), badges[0]["branch"].as_str(), badges[0]["changes"].as_u64()), (Some(true), Some("main"), Some(0)));
    assert_eq!((badges[1]["branch"].as_str(), badges[1]["changes"].as_u64()), (Some("work"), Some(2)));
    assert_eq!(badges[2]["ok"], false);
    // A folder that is no repository opens in folder mode, so it isn't a failure either.
    assert_eq!((badges[3]["ok"].as_bool(), badges[3]["folder"].as_bool()), (Some(true), Some(true)), "{}", badges[3]);
    assert_eq!(badges[0]["folder"], false);
    assert_eq!((badges[4]["ok"].as_bool(), badges[4]["bare"].as_bool(), badges[4]["branch"].as_str()), (Some(true), Some(true), Some("main")));
    assert_eq!(badges[0]["bare"], false);
    assert!(dispatch(&manager, "open_sessions", json!({})).unwrap().as_array().unwrap().is_empty(), "no sessions are opened");
}

#[test]
fn a_folder_not_open_lists_its_repositories_relative_to_it_without_a_session() {
    let root = std::env::temp_dir().join(format!("ctxcairn-nested-scan-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    for dir in ["one/.git", "group/two/.git", "group/two/inner/.git", "plain/sub", "node_modules/three/.git"] {
        std::fs::create_dir_all(root.join(dir)).unwrap();
    }
    let manager = Manager::new(|_| {});
    let found = dispatch(&manager, "nested_scan", json!({ "dir": root })).unwrap();
    assert_eq!(found, json!(["group/two", "one"]));
    assert!(dispatch(&manager, "open_sessions", json!({})).unwrap().as_array().unwrap().is_empty(), "no sessions are opened");
    assert_eq!(dispatch(&manager, "nested_scan", json!({ "dir": root.join("nope") })).unwrap_err().code, "not-found");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn scanning_a_folder_finds_repositories_but_does_not_look_inside_them() {
    let root = std::env::temp_dir().join(format!("ctxcairn-scan-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    for dir in ["one/.git", "group/two/.git", "group/two/nested/.git", "plain/sub", ".hidden/three/.git", "node_modules/four/.git"] {
        std::fs::create_dir_all(root.join(dir)).unwrap();
    }
    let manager = Manager::new(|_| {});
    let found = dispatch(&manager, "repo_scan", json!({ "dir": root })).unwrap();
    // Compared with `/` separators, since paths are reported in the platform's own form.
    let found: Vec<String> = found
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.as_str().unwrap().strip_prefix(root.to_str().unwrap()).unwrap().replace(std::path::MAIN_SEPARATOR, "/"))
        .collect();
    assert_eq!(found, ["/group/two", "/one"]);
    assert_eq!(dispatch(&manager, "repo_scan", json!({ "dir": root.join("nope") })).unwrap_err().code, "not-found");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn clone_brings_a_repository_into_a_folder() {
    let source = support::Fixture::new("multi-clone-src");
    let parent = std::env::temp_dir().join(format!("ctxcairn-clone-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&parent);
    std::fs::create_dir_all(&parent).unwrap();
    let manager = Manager::new(|_| {});
    let url = source.dir.to_str().unwrap();
    let cloned = dispatch(&manager, "repo_clone", json!({ "url": url, "dir": parent })).unwrap();
    let path = cloned.as_str().unwrap();
    assert!(std::path::Path::new(path).join(".git").exists());
    let opened = dispatch(&manager, "open_repo", json!({ "path": path })).unwrap();
    assert!(opened["commits"].as_u64().unwrap() > 0);

    // A folder with the same name isn't overwritten.
    assert_eq!(dispatch(&manager, "repo_clone", json!({ "url": url, "dir": parent })).unwrap_err().code, "bad-request");
    // URLs that look like options are refused.
    assert_eq!(dispatch(&manager, "repo_clone", json!({ "url": "--upload-pack=x", "dir": parent })).unwrap_err().code, "bad-request");
    let _ = std::fs::remove_dir_all(&parent);
}

#[test]
fn remotes_are_gathered_by_server_and_a_connection_is_checked_without_asking() {
    let fixture = support::Fixture::new("connections");
    let bare = std::env::temp_dir().join(format!("ctxcairn-connections-{}.git", std::process::id()));
    let _ = std::fs::remove_dir_all(&bare);
    fixture.git(&["clone", "-q", "--bare", ".", bare.to_str().unwrap()]);
    fixture.git(&["remote", "add", "here", bare.to_str().unwrap()]);
    fixture.git(&["remote", "add", "hub", "https://me:secret@example.invalid/team/x.git"]);
    fixture.git(&["remote", "set-url", "--push", "hub", "git@push.example.invalid:team/x.git"]);
    let manager = Manager::new(|_| {});
    let path = fixture.dir.to_str().unwrap();

    let listed = dispatch(&manager, "repo_remotes", json!({ "paths": [path, "/no/such/folder"] })).unwrap();
    assert!(!listed.to_string().contains("secret"), "{listed}");
    let remotes = listed[0]["remotes"].as_array().unwrap();
    let hub = remotes.iter().find(|r| r["name"] == "hub").unwrap();
    assert_eq!(hub["site"], "https://example.invalid");
    assert_eq!(hub["pushSite"], "ssh:push.example.invalid");
    assert_eq!(hub["protocol"], "https");
    let here = remotes.iter().find(|r| r["name"] == "here").unwrap();
    assert_eq!(here["site"], Value::Null);
    assert_eq!(listed[1]["remotes"], json!([]));

    let ok = dispatch(&manager, "connection_check", json!({ "path": path, "remote": "here" })).unwrap();
    assert_eq!(ok["status"], "ok", "{ok}");
    assert!(ok["head"].is_string(), "{ok}");
    let gone = dispatch(&manager, "connection_check", json!({ "path": path, "remote": "hub" })).unwrap();
    assert_eq!(gone["status"], "unreachable", "{gone}");
    assert!(!gone.to_string().contains("secret"), "{gone}");
    let _ = std::fs::remove_dir_all(&bare);
}

#[test]
fn a_browsing_copy_fetches_contents_when_shown_and_changes_nothing() {
    let fixture = support::Fixture::new("browse");
    let tmp = std::env::temp_dir().join(format!("ctxcairn-browse-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let source = tmp.join("source.git");
    let cache = tmp.join("cache");
    std::fs::create_dir_all(cache.join("browse")).unwrap();
    fixture.git(&["clone", "-q", "--bare", ".", source.to_str().unwrap()]);
    let git = |args: &[&str], at: &std::path::Path| {
        let out = std::process::Command::new("git").current_dir(at).env("GIT_CONFIG_GLOBAL", "/dev/null").args(args).output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    };
    git(&["config", "uploadpack.allowFilter", "true"], &source);
    git(&["config", "uploadpack.allowAnySHA1InWant", "true"], &source);
    // As browse_open makes it, but from a file:// address (which browse_open itself turns away as local).
    let copy = cache.join("browse").join("0000000000000000.git");
    let url = format!("file://{}", source.display());
    git(&["clone", "-q", "--bare", "--filter=blob:none", "--depth", "1000", "--no-single-branch", &url, copy.to_str().unwrap()], &tmp);
    git(&["config", "ctxcairn.browseurl", "https://example.test/team/x"], &copy);
    // The server's branches as remote branches, HEAD on the default one (as browse_open lays a copy out).
    let default = git(&["symbolic-ref", "HEAD"], &copy);
    for line in git(&["for-each-ref", "--format=%(objectname) %(refname)", "refs/heads"], &copy).lines() {
        let (id, full) = line.split_once(' ').unwrap();
        let name = full.strip_prefix("refs/heads/").unwrap();
        git(&["update-ref", &format!("refs/remotes/origin/{name}"), id], &copy);
        git(&["update-ref", "-d", full], &copy);
    }
    let default = default.replace("refs/heads/", "refs/remotes/origin/");
    git(&["symbolic-ref", "HEAD", &default], &copy);
    git(&["config", "remote.origin.fetch", "+refs/heads/*:refs/remotes/origin/*"], &copy);
    let head = git(&["rev-parse", "HEAD"], &copy);
    let missing = |c: &str| git(&["rev-list", "--objects", "--missing=print", c], &copy).lines().filter(|l| l.starts_with('?')).count();
    let before = missing(&head);
    assert!(before > 0);

    let manager = Manager::new(|_| {});
    manager.set_cache_dir(cache.clone());
    let summary = dispatch(&manager, "open_repo", json!({ "path": copy })).unwrap();
    assert_eq!(summary["browse"], "https://example.test/team/x");
    assert_eq!(summary["name"], "x");
    let refs = summary["refs"].as_array().unwrap();
    assert!(refs.iter().all(|r| r["kind"] != "branch"), "no branch of this computer: {refs:?}");
    assert!(refs.iter().any(|r| r["kind"] == "remote" && r["head"] == true && r["fullName"] == default.as_str()), "{refs:?}");
    let session = summary["session"].as_u64().unwrap();
    let call = |command: &str, mut input: Value| {
        input["session"] = json!(session);
        dispatch(&manager, command, input)
    };

    let files = call("commit_files", json!({ "id": head })).unwrap();
    let first = files["files"][0]["path"].as_str().unwrap().to_owned();
    assert!(missing(&head) < before, "contents of the commit's changes were fetched");
    let diff = call("file_diff", json!({ "id": head, "path": first })).unwrap();
    assert!(diff.is_object());
    let tracked = git(&["-c", "core.quotePath=false", "ls-tree", "-r", "--name-only", &head], &copy);
    let changed: Vec<&str> = files["files"].as_array().unwrap().iter().filter_map(|f| f["path"].as_str()).collect();
    let any = tracked.lines().find(|l| l.is_ascii() && !changed.contains(l)).unwrap().to_owned();
    let still = missing(&head);
    call("file_open", json!({ "file": { "commit": head, "path": any } })).unwrap();
    assert_eq!(missing(&head), still - 1, "one file's content fetched");
    let lines = call("file_lines", json!({ "file": { "commit": head, "path": any }, "start": 0, "count": 5 })).unwrap();
    assert!(lines["lines"].is_array(), "{lines}");

    // Folders list without fetching anything; changes are turned away.
    let still = missing(&head);
    let top = call("tree_list", json!({ "commit": head })).unwrap();
    assert!(top.as_array().unwrap().iter().any(|e| e["kind"] == "file"));
    if let Some(dir) = top.as_array().unwrap().iter().find(|e| e["kind"] == "dir") {
        let inner = call("tree_list", json!({ "commit": head, "dir": dir["path"] })).unwrap();
        assert!(inner.as_array().unwrap().iter().all(|e| e["path"].as_str().unwrap().starts_with(dir["path"].as_str().unwrap())));
    }
    assert_eq!(missing(&head), still);
    assert_eq!(call("branch_create", json!({ "name": "x", "start": head })).unwrap_err().code, "read-only");

    // Listed, and kept while open.
    let list = dispatch(&manager, "browse_list", json!({})).unwrap();
    assert_eq!(list[0]["url"], "https://example.test/team/x");
    assert!(list[0]["size"].as_u64().unwrap() > 0);
    assert_eq!(dispatch(&manager, "browse_remove", json!({ "dir": copy })).unwrap_err().code, "busy");
    // Updating from the server goes through.
    call("browse_fetch", json!({})).unwrap();
    // Local addresses are opened as folders, not browsed.
    assert_eq!(dispatch(&manager, "browse_open", json!({ "url": url })).unwrap_err().code, "bad-request");
    let _ = std::fs::remove_dir_all(&tmp);
}

/// A file past the contents fetched for a commit's line counts still shows its diff, and a copy one app has open
/// is not removed by another app's clean-up until it is closed.
#[test]
fn a_browsing_copy_shows_any_file_of_a_large_commit_and_is_kept_while_another_app_has_it_open() {
    let tmp = std::env::temp_dir().join(format!("ctxcairn-browse-large-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let work = tmp.join("work");
    std::fs::create_dir_all(&work).unwrap();
    let git = |args: &[&str], at: &std::path::Path| {
        let out = std::process::Command::new("git")
            .current_dir(at)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.test")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.test")
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    };
    git(&["init", "-q", "-b", "main"], &work);
    // More files than the contents fetched for one commit (3000).
    for i in 0..3100 {
        std::fs::write(work.join(format!("f{i:04}.txt")), format!("file {i}\n")).unwrap();
    }
    git(&["add", "."], &work);
    git(&["commit", "-q", "-m", "many"], &work);
    let source = tmp.join("source.git");
    git(&["clone", "-q", "--bare", work.to_str().unwrap(), source.to_str().unwrap()], &tmp);
    git(&["config", "uploadpack.allowFilter", "true"], &source);
    git(&["config", "uploadpack.allowAnySHA1InWant", "true"], &source);
    let cache = tmp.join("cache");
    std::fs::create_dir_all(cache.join("browse")).unwrap();
    let copy = cache.join("browse").join("0000000000000001.git");
    let url = format!("file://{}", source.display());
    git(&["clone", "-q", "--bare", "--filter=blob:none", "--depth", "1000", "--no-single-branch", &url, copy.to_str().unwrap()], &tmp);
    git(&["config", "ctxcairn.browseurl", "https://example.test/team/many"], &copy);
    let head = git(&["rev-parse", "HEAD"], &copy);

    let manager = Manager::new(|_| {});
    manager.set_cache_dir(cache.clone());
    let summary = dispatch(&manager, "open_repo", json!({ "path": copy })).unwrap();
    let session = summary["session"].as_u64().unwrap();
    let call = |command: &str, mut input: Value| {
        input["session"] = json!(session);
        dispatch(&manager, command, input)
    };
    call("commit_files", json!({ "id": head })).unwrap();
    let diff = call("file_diff", json!({ "id": head, "path": "f3099.txt" })).unwrap();
    assert!(diff.is_object(), "{diff}");
    assert_eq!(call("cancel_job", json!({})).unwrap(), json!(false), "nothing running to stop");

    // Another app with the same cache: it can't remove the copy while this one has it open.
    let other = Manager::new(|_| {});
    other.set_cache_dir(cache.clone());
    assert_eq!(dispatch(&other, "browse_remove", json!({ "dir": copy })).unwrap_err().code, "busy");
    dispatch(&manager, "close_repo", json!({ "session": session })).unwrap();
    dispatch(&other, "browse_remove", json!({ "dir": copy })).unwrap();
    assert!(!copy.exists());
    let _ = std::fs::remove_dir_all(&tmp);
}

/// A content fetch that hangs is stopped by `cancel_job`, as the job bar's Cancel does.
#[cfg(unix)]
#[test]
fn a_hanging_content_fetch_is_stopped_by_cancel() {
    use std::os::unix::fs::PermissionsExt;
    let fixture = support::Fixture::new("browse-hang");
    let tmp = std::env::temp_dir().join(format!("ctxcairn-browse-hang-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let source = tmp.join("source.git");
    let cache = tmp.join("cache");
    std::fs::create_dir_all(cache.join("browse")).unwrap();
    fixture.git(&["clone", "-q", "--bare", ".", source.to_str().unwrap()]);
    let git = |args: &[&str], at: &std::path::Path| {
        let out = std::process::Command::new("git").current_dir(at).env("GIT_CONFIG_GLOBAL", "/dev/null").args(args).output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    };
    git(&["config", "uploadpack.allowFilter", "true"], &source);
    git(&["config", "uploadpack.allowAnySHA1InWant", "true"], &source);
    let copy = cache.join("browse").join("0000000000000002.git");
    let url = format!("file://{}", source.display());
    git(&["clone", "-q", "--bare", "--filter=blob:none", "--depth", "1000", "--no-single-branch", &url, copy.to_str().unwrap()], &tmp);
    git(&["config", "ctxcairn.browseurl", "https://example.test/team/hang"], &copy);
    // A server that never answers.
    let hang = tmp.join("hang.sh");
    std::fs::write(&hang, "#!/bin/sh\nexec sleep 60\n").unwrap();
    std::fs::set_permissions(&hang, std::fs::Permissions::from_mode(0o755)).unwrap();
    git(&["config", "remote.origin.uploadpack", hang.to_str().unwrap()], &copy);
    let head = git(&["rev-parse", "HEAD"], &copy);
    let file = git(&["ls-tree", "--name-only", &head], &copy).lines().next().unwrap().to_owned();

    let manager = Manager::new(|_| {});
    manager.set_cache_dir(cache.clone());
    let summary = dispatch(&manager, "open_repo", json!({ "path": copy })).unwrap();
    let session = summary["session"].as_u64().unwrap();
    let started = std::time::Instant::now();
    let error = std::thread::scope(|scope| {
        let reading = scope.spawn(|| dispatch(&manager, "file_open", json!({ "session": session, "file": { "commit": head, "path": file } })));
        let mut stopped = false;
        for _ in 0..100 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            if dispatch(&manager, "cancel_job", json!({ "session": session })).unwrap() == json!(true) {
                stopped = true;
                break;
            }
        }
        assert!(stopped, "the fetch was running to stop");
        reading.join().unwrap().unwrap_err()
    });
    assert!(started.elapsed() < std::time::Duration::from_secs(20), "stopped well before the server would answer");
    assert_eq!(error.code, "cancelled", "{error:?}");
    let _ = std::fs::remove_dir_all(&tmp);
}
