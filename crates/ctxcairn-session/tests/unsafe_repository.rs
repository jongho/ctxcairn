//! A repository git won't trust because its folder belongs to someone else (a WSL folder opened from Windows, a
//! network share). Kept in its own test binary: it sets an environment variable for the whole process.

#[path = "../../../fixtures/support.rs"]
mod support;

use ctxcairn_session::{Manager, dispatch};
use serde_json::json;

#[test]
fn a_repository_git_does_not_trust_is_told_apart_from_a_missing_folder() {
    let fixture = support::Fixture::new("unsafe-repository");
    let manager = Manager::new(|_| {});
    let missing = fixture.dir.with_file_name("no-such-folder-here");
    // git's own switch for testing the ownership check: every repository counts as someone else's.
    // SAFETY: the only test in this binary, so no other thread reads the environment meanwhile.
    unsafe { std::env::set_var("GIT_TEST_ASSUME_DIFFERENT_OWNER", "1") };

    let badges = dispatch(&manager, "repo_badges", json!({ "paths": [fixture.dir, missing] })).unwrap();
    let (repo, gone) = (&badges[0], &badges[1]);
    assert_eq!((repo["ok"].as_bool(), repo["problem"].as_str()), (Some(false), Some("unsafe-repository")), "{repo}");
    assert!(repo["detail"].as_str().unwrap().contains("dubious ownership"), "{repo}");
    let fix = repo["fix"].as_str().unwrap();
    assert!(fix.starts_with("git config --global --add safe.directory"), "{fix}");
    assert_eq!(gone["problem"], "missing");
    assert!(gone["fix"].is_null());

    // Commands on an open session say so too.
    let opened = dispatch(&manager, "open_repo", json!({ "path": fixture.dir })).unwrap();
    let error = dispatch(&manager, "status", json!({ "session": opened["session"] })).unwrap_err();
    assert_eq!(error.code, "unsafe-repository", "{}", error.message);
    // Still a repository: it is never quietly shown as a plain folder, though the user may ask for that.
    assert_eq!(opened["kind"], "repo");
    let folder = dispatch(&manager, "open_repo", json!({ "path": fixture.dir, "asFolder": true })).unwrap();
    assert_eq!(folder["kind"], "folder");

    // SAFETY: as above.
    unsafe { std::env::remove_var("GIT_TEST_ASSUME_DIFFERENT_OWNER") };
    let badges = dispatch(&manager, "repo_badges", json!({ "paths": [fixture.dir] })).unwrap();
    assert_eq!((badges[0]["ok"].as_bool(), badges[0]["problem"].is_null()), (Some(true), true), "{}", badges[0]);
}
