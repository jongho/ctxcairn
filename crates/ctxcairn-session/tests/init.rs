//! Making a folder a repository (`init_preview`, `repo_init`) and making new folders (`folder_create`). Kept in its own
//! test binary: it points git at an empty global configuration for the whole process, so the results don't depend on
//! the developer's own git settings.

use std::path::{Path, PathBuf};
use std::sync::Once;

use ctxcairn_session::{Manager, dispatch};
use serde_json::{Value, json};

static SETUP: Once = Once::new();

/// A plain folder, removed when dropped.
struct Plain {
    dir: PathBuf,
}

impl Plain {
    fn new(tag: &str) -> Self {
        SETUP.call_once(|| {
            // No identity, and no guessing one from the user and host names: committing without one must fail.
            let config = std::env::temp_dir().join(format!("ctxcairn-init-gitconfig-{}", std::process::id()));
            std::fs::write(&config, "[user]\n\tuseConfigOnly = true\n").unwrap();
            // SAFETY: set once, before any test of this binary runs git.
            unsafe {
                std::env::set_var("GIT_CONFIG_GLOBAL", &config);
                std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");
            }
        });
        let dir = std::env::temp_dir().join(format!("ctxcairn-init-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self { dir }
    }

    fn put(&self, path: &str, bytes: &[u8]) {
        let full = self.dir.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, bytes).unwrap();
    }

    fn read(&self, path: &str) -> String {
        String::from_utf8(std::fs::read(self.dir.join(path)).unwrap()).unwrap()
    }

    fn git(&self, args: &[&str]) -> String {
        let out = std::process::Command::new("git").args(args).current_dir(&self.dir).output().unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }
}

impl Drop for Plain {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn preview(manager: &Manager, dir: &Path) -> Value {
    dispatch(manager, "init_preview", json!({ "path": dir })).unwrap()
}

const HANA: fn() -> Value = || json!({ "name": "Hana Kim", "email": "hana@example.test", "global": false });

#[test]
fn the_preview_suggests_templates_and_flags_files_to_keep_out() {
    let plain = Plain::new("preview");
    plain.put("package.json", b"{}");
    plain.put("src/main.py", b"print(1)\n");
    plain.put(".env", b"TOKEN=x\n");
    plain.put(".env.example", b"TOKEN=\n");
    plain.put("keys/id_ed25519", b"key");
    plain.put("keys/id_ed25519.pub", b"key");
    plain.put("logs/old.env", b"x");
    plain.put(".gitignore", b"logs/\n");
    let manager = Manager::new(|_| {});
    let p = preview(&manager, &plain.dir);
    assert_eq!(p["alreadyRepo"], false);
    assert_eq!(p["defaultBranch"], "main");
    assert!(p["identity"]["name"].is_null());
    assert_eq!(p["gitignoreExists"], true);
    assert_eq!(p["templates"], json!(["os", "node", "python"]), "{p}");
    let risky: Vec<&str> = p["risky"].as_array().unwrap().iter().map(|r| r["path"].as_str().unwrap()).collect();
    assert_eq!(risky, [".env", "keys/id_ed25519"], "ignored files and examples aren't flagged");
    assert_eq!(p["firstCommit"], false, "files to keep out turn the first commit off");

    let clean = Plain::new("preview-clean");
    clean.put("notes.md", b"# Notes\n");
    let p = preview(&manager, &clean.dir);
    assert_eq!(p["firstCommit"], true);
    assert_eq!(p["files"]["count"], 1);
    assert!(p["warnings"].as_array().unwrap().is_empty(), "{p}");

    // Inside a repository: said so. A repository already: nothing to make.
    plain.git(&["init", "-q"]);
    std::fs::create_dir_all(plain.dir.join("sub")).unwrap();
    let inner = preview(&manager, &plain.dir.join("sub"));
    assert_eq!(inner["insideRepo"], plain.dir.canonicalize().unwrap().display().to_string());
    assert!(inner["warnings"].as_array().unwrap().contains(&json!("inside-repo")));
    assert_eq!(preview(&manager, &plain.dir)["alreadyRepo"], true);
}

#[test]
fn a_folder_becomes_a_repository_with_its_first_commit() {
    let plain = Plain::new("make");
    plain.put("notes.md", b"# Notes\n");
    plain.put(".gitignore", b"*.log\r\n");
    let manager = Manager::new(|_| {});
    let folder = dispatch(&manager, "open_repo", json!({ "path": plain.dir })).unwrap();
    assert_eq!(folder["kind"], "folder");

    let made = dispatch(
        &manager,
        "repo_init",
        json!({ "path": plain.dir, "branch": "trunk", "templates": ["os"], "identity": HANA(), "firstCommit": { "message": "Start" }, "remote": "https://example.test/notes.git" }),
    )
    .unwrap();
    assert_eq!((made["committed"].as_bool(), made["failedStep"].as_str()), (Some(true), None), "{made}");
    assert_eq!(plain.git(&["branch", "--show-current"]), "trunk");
    assert_eq!(plain.git(&["log", "--format=%s %an"]), "Start Hana Kim");
    assert_eq!(plain.git(&["remote", "get-url", "origin"]), "https://example.test/notes.git");
    // Only missing lines are added, with the file's own line endings.
    assert_eq!(plain.read(".gitignore"), "*.log\r\n\r\n# os\r\n.DS_Store\r\nThumbs.db\r\ndesktop.ini\r\n*~\r\n");
    assert_eq!(plain.git(&["status", "--porcelain"]), "", "everything went into the first commit");

    // The folder session gave way to the repository.
    let gone = dispatch(&manager, "summary", json!({ "session": folder["session"] })).unwrap_err();
    assert_eq!(gone.code, "not-found");
    let repo = dispatch(&manager, "open_repo", json!({ "path": plain.dir })).unwrap();
    assert_eq!((repo["kind"].as_str(), repo["commits"].as_u64()), (Some("repo"), Some(1)));
    // Recorded, and not something to undo.
    let history = dispatch(&manager, "op_history", json!({ "session": repo["session"] })).unwrap();
    let entry = &history["entries"][0];
    assert_eq!((entry["kind"].as_str(), entry["reason"].as_str()), (Some("repo-init"), Some("init")), "{history}");
    assert!(history["undo"].is_null());

    let again = dispatch(&manager, "repo_init", json!({ "path": plain.dir, "branch": "main" })).unwrap_err();
    assert_eq!(again.code, "bad-request");
    let other = Plain::new("make-option");
    let option = dispatch(&manager, "repo_init", json!({ "path": other.dir, "branch": "main", "remote": "  --mirror=fetch" })).unwrap_err();
    assert_eq!(option.code, "bad-request", "a remote that reads as an option is refused");
    assert!(!other.dir.join(".git").exists());
    assert_eq!(again.code, "bad-request");
}

#[test]
fn a_failed_step_after_init_leaves_the_repository() {
    let plain = Plain::new("partial");
    plain.put("a.txt", b"a\n");
    let manager = Manager::new(|_| {});
    let bad_branch = dispatch(&manager, "repo_init", json!({ "path": plain.dir, "branch": "no..good" })).unwrap_err();
    assert_eq!(bad_branch.code, "bad-request");
    assert!(!plain.dir.join(".git").exists(), "nothing made when the branch name is refused");

    // No identity: the commit fails, but the repository stays.
    let made = dispatch(&manager, "repo_init", json!({ "path": plain.dir, "branch": "main", "firstCommit": { "message": "" } })).unwrap();
    assert_eq!((made["committed"].as_bool(), made["failedStep"].as_str()), (Some(false), Some("commit")), "{made}");
    assert!(made["message"].as_str().is_some_and(|m| !m.is_empty()));
    assert!(plain.dir.join(".git").is_dir());
    let repo = dispatch(&manager, "open_repo", json!({ "path": plain.dir })).unwrap();
    assert_eq!(repo["commits"], 0);
}

#[test]
fn new_folders_are_checked_and_never_replace_one() {
    let plain = Plain::new("mkdir");
    let manager = Manager::new(|_| {});
    let made = dispatch(&manager, "folder_create", json!({ "parent": plain.dir, "name": "새 노트" })).unwrap();
    assert!(Path::new(made["path"].as_str().unwrap()).is_dir());
    for name in ["새 노트", "", "a/b", "CON", "dot."] {
        let error = dispatch(&manager, "folder_create", json!({ "parent": plain.dir, "name": name })).unwrap_err();
        assert_eq!(error.code, "bad-request", "{name:?}");
    }
}

#[test]
fn the_first_commit_leaves_repositories_inside_out() {
    let plain = Plain::new("nested");
    plain.put("notes.md", b"# Notes\n");
    plain.put("clones/tool/readme.md", b"tool\n");
    let tool = plain.dir.join("clones/tool");
    let ok = std::process::Command::new("git").args(["init", "-q"]).current_dir(&tool).status().unwrap().success();
    assert!(ok);
    let manager = Manager::new(|_| {});
    let p = preview(&manager, &plain.dir);
    assert_eq!(p["nested"], json!(["clones/tool"]));
    assert!(p["warnings"].as_array().unwrap().contains(&json!("nested-repos")));
    let made = dispatch(
        &manager,
        "repo_init",
        json!({ "path": plain.dir, "branch": "main", "identity": HANA(), "firstCommit": { "message": "Start" } }),
    )
    .unwrap();
    assert_eq!(made["committed"], true, "{made}");
    let tracked = plain.git(&["ls-files", "-s"]);
    assert!(tracked.contains("\tnotes.md"), "{tracked}");
    assert!(!tracked.contains("clones/tool"), "no gitlink for the repository inside: {tracked}");
    assert!(tool.join(".git").is_dir());
}
