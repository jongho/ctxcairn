//! Checking out a submodule recorded but not checked out.

#[path = "../../../fixtures/support.rs"]
mod support;

use std::process::Command;

use ctxcairn_session::{Manager, dispatch};
use serde_json::{Value, json};

#[test]
fn a_submodule_not_checked_out_can_be_fetched_if_gitmodules_has_it() {
    // The clone git starts for the submodule reads no settings of the repository: allowing local paths as submodule
    // sources is passed down this way. Set before anything runs, in a test binary of its own.
    unsafe {
        std::env::set_var("GIT_CONFIG_COUNT", "1");
        std::env::set_var("GIT_CONFIG_KEY_0", "protocol.file.allow");
        std::env::set_var("GIT_CONFIG_VALUE_0", "always");
    }
    let fixture = support::Fixture::new("w-submodule-update");
    let manager = Manager::new(|_| {});
    let summary = dispatch(&manager, "open_repo", json!({ "path": fixture.dir })).unwrap();
    let session = summary["session"].as_u64().unwrap();
    let call = |command: &str, mut input: Value| {
        input["session"] = json!(session);
        dispatch(&manager, command, input)
    };
    // Where the submodule comes from: a repository next to the fixture.
    let source = std::env::temp_dir().join(format!("ctxcairn-submodule-source-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&source);
    std::fs::create_dir_all(&source).unwrap();
    std::fs::write(source.join("lib.txt"), "lib\n").unwrap();
    for args in [&["init", "-q"][..], &["add", "-A"], &["-c", "user.name=Hana Kim", "-c", "user.email=hana@example.test", "commit", "-q", "-m", "lib"]] {
        assert!(Command::new("git").current_dir(&source).env("GIT_CONFIG_GLOBAL", "/dev/null").args(args).status().unwrap().success());
    }
    let head = String::from_utf8(Command::new("git").current_dir(&source).args(["rev-parse", "HEAD"]).output().unwrap().stdout).unwrap();
    for rel in ["libs/up", "libs/stray"] {
        fixture.git(&["update-index", "--add", "--cacheinfo", &format!("160000,{},{rel}", head.trim())]);
    }
    std::fs::write(fixture.dir.join(".gitmodules"), format!("[submodule \"up\"]\n\tpath = libs/up\n\turl = {}\n", source.display())).unwrap();

    assert_eq!(call("submodule_update", json!({ "path": "libs/stray" })).unwrap_err().code, "submodule-unregistered");
    assert_eq!(call("submodule_update", json!({ "path": "digits.txt" })).unwrap_err().code, "bad-request");
    call("submodule_update", json!({ "path": "libs/up" })).unwrap();
    assert_eq!(std::fs::read_to_string(fixture.dir.join("libs/up/lib.txt")).unwrap(), "lib\n");
    let list = call("nested_list", json!({})).unwrap();
    let up = list.as_array().unwrap().iter().find(|n| n["path"] == "libs/up").cloned().unwrap();
    assert_eq!(up["kind"], "submodule");
    let _ = std::fs::remove_dir_all(&source);
}
