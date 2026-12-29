//! Patches — made from commits and working changes, and applied to the working folder, the index, or as commits.
//!
//! Each is checked by a round trip: take the change away with git, apply the patch, and compare with what was there.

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
    let manager = Manager::new(|_| {});
    let summary = dispatch(&manager, "open_repo", json!({ "path": fixture.dir })).unwrap();
    let session = summary["session"].as_u64().unwrap();
    Repo { fixture, manager, session }
}

impl Repo {
    fn call(&self, command: &str, mut input: Value) -> Result<Value, ApiError> {
        input["session"] = json!(self.session);
        dispatch(&self.manager, command, input)
    }

    fn read(&self, path: &str) -> Vec<u8> {
        std::fs::read(self.fixture.dir.join(path)).unwrap()
    }

    fn write(&self, path: &str, content: &[u8]) {
        std::fs::write(self.fixture.dir.join(path), content).unwrap();
    }

    fn file(&self, name: &str) -> std::path::PathBuf {
        self.fixture.dir.with_extension(name)
    }
}

#[test]
fn working_changes_saved_as_a_patch_come_back_when_applied() {
    let r = open("patch-work");
    r.write("digits.txt", b"1\ntwo\n");
    r.write("crlf.txt", b"alpha\r\nchanged\r\n");
    r.write("brand-new.txt", b"new file\n");
    let want = [r.read("digits.txt"), r.read("crlf.txt"), r.read("brand-new.txt")];

    let made = r.call("patch_text", json!({ "of": { "kind": "work", "staged": false } })).unwrap();
    assert_eq!(made["name"], "changes.patch");
    assert_eq!(made["exact"], true);
    let file = r.file("work.patch");
    r.call("patch_save", json!({ "of": { "kind": "work", "staged": false }, "to": file })).unwrap();
    assert!(r.call("patch_save", json!({ "of": { "kind": "work", "staged": false }, "to": r.file("work.txt") })).is_err());

    // Already there: it doesn't apply, but its reverse does.
    let info = r.call("patch_inspect", json!({ "source": { "file": file } })).unwrap();
    assert_eq!(info["applied"], true, "{info}");

    r.fixture.git(&["checkout", "--", "digits.txt", "crlf.txt"]);
    std::fs::remove_file(r.fixture.dir.join("brand-new.txt")).unwrap();
    let info = r.call("patch_inspect", json!({ "source": { "file": file } })).unwrap();
    let paths: Vec<&str> = info["files"].as_array().unwrap().iter().map(|f| f["path"].as_str().unwrap()).collect();
    assert_eq!(paths, ["crlf.txt", "digits.txt", "brand-new.txt"]);
    assert!(info["commits"].as_array().unwrap().is_empty(), "a plain diff has no commits");
    assert!(info["workError"].is_null(), "{info}");

    let original = std::fs::read(&file).unwrap();
    std::fs::write(&file, b"changed").unwrap();
    let apply = json!({ "source": { "file": file }, "to": "work", "token": info["token"] });
    assert_eq!(r.call("patch_apply", apply.clone()).unwrap_err().code, "preview-changed");
    std::fs::write(&file, original).unwrap();
    // Not as commits: it has none.
    assert_eq!(r.call("patch_apply", json!({ "source": { "file": file }, "to": "commit" })).unwrap_err().code, "bad-request");
    r.call("patch_apply", apply).unwrap();
    assert_eq!([r.read("digits.txt"), r.read("crlf.txt"), r.read("brand-new.txt")], want);
    assert!(r.fixture.git_text(&["diff", "--cached", "--name-only"]).is_empty(), "the index is left alone");
    let _ = std::fs::remove_file(file);
}

#[test]
fn a_pasted_patch_applies_to_the_index_too() {
    let r = open("patch-index");
    r.write("digits.txt", b"staged change\n");
    r.fixture.git(&["add", "digits.txt"]);
    let made = r.call("patch_text", json!({ "of": { "kind": "work", "staged": true, "paths": ["digits.txt"] } })).unwrap();
    assert_eq!(made["name"], "digits.txt.patch");
    r.fixture.git(&["reset", "-q", "--hard"]);
    r.call("patch_apply", json!({ "source": { "text": made["text"] }, "to": "index" })).unwrap();
    assert_eq!(r.fixture.git_text(&["show", ":digits.txt"]), "staged change\n");
    assert_eq!(r.read("digits.txt"), b"staged change\n");
    // What a patch changed isn't undone: discarding takes it back.
    let history = r.call("op_history", json!({})).unwrap();
    let last = history["entries"].as_array().unwrap().iter().find(|e| e["kind"] == "patch-apply-index").unwrap().clone();
    assert_eq!(last["reason"], "patch", "{last}");
    assert!(r.call("patch_apply", json!({ "source": { "text": "not a patch" }, "to": "work" })).is_err());
}

#[test]
fn a_commit_saved_as_a_patch_is_made_again_with_its_author_and_message() {
    let r = open("patch-commit");
    r.write("digits.txt", b"made by a commit\n");
    r.write("crlf.txt", b"alpha\r\nkept CRLF\r\n");
    r.fixture.git(&["commit", "-q", "-am", "숫자 바꾸기\n\n본문"]);
    let id = r.fixture.git_text(&["rev-parse", "HEAD"]).trim().to_owned();
    let tree = r.fixture.git_text(&["rev-parse", "HEAD^{tree}"]);

    let made = r.call("patch_text", json!({ "of": { "kind": "commit", "id": id } })).unwrap();
    assert!(made["text"].as_str().unwrap().starts_with(&format!("From {id}")), "mail form");
    assert_eq!(made["name"], "0001-숫자-바꾸기.patch");
    // One file of it is a plain diff.
    let one = r.call("patch_text", json!({ "of": { "kind": "commit", "id": id, "path": "digits.txt" } })).unwrap();
    assert!(one["text"].as_str().unwrap().starts_with("diff --git a/digits.txt b/digits.txt"));

    let file = r.file("commit.patch");
    r.call("patch_save", json!({ "of": { "kind": "commit", "id": id }, "to": file })).unwrap();
    r.fixture.git(&["reset", "-q", "--hard", "HEAD~1"]);
    let info = r.call("patch_inspect", json!({ "source": { "file": file } })).unwrap();
    assert_eq!(info["commits"], json!(["숫자 바꾸기"]));

    r.call("patch_apply", json!({ "source": { "file": file }, "to": "commit" })).unwrap();
    assert_eq!(r.fixture.git_text(&["rev-parse", "HEAD^{tree}"]), tree, "same content, CRLF kept");
    assert_eq!(r.fixture.git_text(&["log", "-1", "--format=%an|%B"]).trim(), "Hana Kim|숫자 바꾸기\n\n본문");
    // Undone as a commit is: HEAD goes back.
    let before = r.fixture.git_text(&["rev-parse", "HEAD~1"]);
    r.call("op_undo", json!({})).unwrap();
    assert_eq!(r.fixture.git_text(&["rev-parse", "HEAD"]), before);
    let _ = std::fs::remove_file(file);
}

#[test]
fn a_patch_that_does_not_apply_leaves_nothing_behind() {
    let r = open("patch-fail");
    r.write("digits.txt", b"from the patch\n");
    r.fixture.git(&["commit", "-q", "-am", "patch me"]);
    let id = r.fixture.git_text(&["rev-parse", "HEAD"]).trim().to_owned();
    let made = r.call("patch_text", json!({ "of": { "kind": "commit", "id": id } })).unwrap();
    r.fixture.git(&["reset", "-q", "--hard", "HEAD~1"]);
    r.write("digits.txt", b"something else\n");
    r.fixture.git(&["commit", "-q", "-am", "in the way"]);
    let head = r.fixture.git_text(&["rev-parse", "HEAD"]);

    let info = r.call("patch_inspect", json!({ "source": { "text": made["text"] } })).unwrap();
    assert!(info["workError"].is_string() && info["applied"] == false, "{info}");
    assert!(r.call("patch_apply", json!({ "source": { "text": made["text"] }, "to": "commit" })).is_err());
    assert_eq!(r.fixture.git_text(&["rev-parse", "HEAD"]), head);
    assert!(!r.fixture.dir.join(".git/rebase-apply").exists(), "git am was aborted");
    assert!(r.fixture.git_text(&["status", "--porcelain"]).is_empty());
}

#[test]
fn a_patch_of_one_file_holds_that_file_alone_in_the_form_git_applies() {
    let r = open("patch-literal");
    // `diff.noprefix` would write `diff --git x x`, which `git apply` can't place without `-p0`.
    r.fixture.git(&["config", "diff.noprefix", "true"]);
    r.write("a[1].txt", b"bracket\n");
    r.write("a1.txt", b"plain\n");
    r.fixture.git(&["add", "--", ":(literal)a[1].txt", "a1.txt"]);
    r.write("a[1].txt", b"bracket changed\n");
    r.write("a1.txt", b"plain changed\n");

    let made = r.call("patch_text", json!({ "of": { "kind": "work", "staged": false, "paths": ["a[1].txt"] } })).unwrap();
    let text = made["text"].as_str().unwrap();
    assert!(text.starts_with("diff --git a/a[1].txt b/a[1].txt"), "{text}");
    assert!(!text.contains("a1.txt"), "{text}");
}
