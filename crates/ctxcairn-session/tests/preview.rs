//! The preview app's view of the core: one file, read-only.

use std::path::PathBuf;

use ctxcairn_session::preview::Preview;
use serde_json::{Value, json};

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("ctxcairn-preview-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn file(&self, name: &str, data: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, data).unwrap();
        path
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn key(path: &str) -> Value {
    json!({ "commit": null, "path": path, "encoding": null })
}

#[test]
fn shows_code_with_colors() {
    let dir = Dir::new("code");
    let p = Preview::open(&dir.file("한글 이름.rs", b"fn main() {}\nlet x = 1;\n")).unwrap();
    assert_eq!(p.name(), "한글 이름.rs");
    let info = p.dispatch("file_open", json!({ "session": 0, "file": key("한글 이름.rs") })).unwrap();
    assert_eq!((info["kind"].as_str(), info["language"].as_str()), (Some("text"), Some("Rust")));
    let page = json!({ "session": 0, "file": key("한글 이름.rs"), "start": 0, "count": 10 });
    assert_eq!(p.dispatch("file_lines", page.clone()).unwrap()["lines"][0]["t"], "fn main() {}");
    assert!(!p.dispatch("file_tokens", page).unwrap()["tokens"][0].as_array().unwrap().is_empty());
    let found = p.dispatch("file_search", json!({ "session": 0, "file": key("한글 이름.rs"), "query": "x =" })).unwrap();
    assert_eq!(found["lines"], json!([1]));
}

#[test]
fn shows_a_picture() {
    let dir = Dir::new("picture");
    let p = Preview::open(&dir.file("a.png", b"\x89PNG\r\n\x1a\n")).unwrap();
    let info = p.dispatch("file_open", json!({ "file": key("a.png") })).unwrap();
    assert_eq!(info["kind"], "image");
    assert!(info["image"].as_str().unwrap().starts_with("data:image/png;base64,"));
}

#[test]
fn reads_only_the_file_it_was_opened_with() {
    let dir = Dir::new("other");
    dir.file("secret.txt", b"secret");
    let p = Preview::open(&dir.file("a.txt", b"a")).unwrap();
    for path in ["secret.txt", "./a.txt", "../a.txt", ""] {
        assert_eq!(p.dispatch("file_open", json!({ "file": key(path) })).unwrap_err().code, "bad-request", "{path}");
    }
    let committed = json!({ "file": { "commit": "HEAD", "path": "a.txt", "encoding": null } });
    assert_eq!(p.dispatch("file_open", committed).unwrap_err().code, "bad-request");
}

#[test]
fn refuses_everything_that_writes() {
    let dir = Dir::new("write");
    let path = dir.file("a.txt", b"a");
    let p = Preview::open(&path).unwrap();
    for command in ["text_write", "file_create", "file_rename", "file_delete", "replace_in_files", "draft_save", "open_repo", "dir_list"] {
        let err = p.dispatch(command, json!({ "path": "a.txt", "text": "b", "file": key("a.txt") })).unwrap_err();
        assert_eq!(err.code, "read-only", "{command}");
    }
    assert_eq!(std::fs::read(&path).unwrap(), b"a");
}

#[test]
fn a_folder_or_a_missing_file_is_an_error() {
    let dir = Dir::new("missing");
    assert_eq!(Preview::open(&dir.0).err().unwrap().code, "bad-request");
    assert_eq!(Preview::open(&dir.0.join("gone.txt")).err().unwrap().code, "not-found");
}

#[cfg(unix)]
#[test]
fn a_link_opens_under_its_own_name() {
    let dir = Dir::new("link");
    let other = Dir::new("link-target");
    // The blob stores of tools keep files under names without an extension; the link has the telling name.
    std::os::unix::fs::symlink(other.file("3f2a", b"fn main() {}\n"), dir.0.join("code.rs")).unwrap();
    let p = Preview::open(&dir.0.join("code.rs")).unwrap();
    assert_eq!(p.name(), "code.rs");
    let info = p.dispatch("file_open", json!({ "file": key("code.rs") })).unwrap();
    assert_eq!((info["kind"].as_str(), info["language"].as_str()), (Some("text"), Some("Rust")));
    assert_eq!(p.dispatch("file_open", json!({ "file": key("3f2a") })).unwrap_err().code, "bad-request");

    std::os::unix::fs::symlink(other.file("pic", b"\x89PNG\r\n\x1a\n"), dir.0.join("a.png")).unwrap();
    let p = Preview::open(&dir.0.join("a.png")).unwrap();
    assert_eq!(p.dispatch("file_open", json!({ "file": key("a.png") })).unwrap()["kind"], "image");

    // A link without an extension takes the target's name instead.
    std::os::unix::fs::symlink(other.file("real.py", b"x = 1\n"), dir.0.join("latest")).unwrap();
    assert_eq!(Preview::open(&dir.0.join("latest")).unwrap().name(), "real.py");
}

#[test]
fn renders_a_document_with_images_from_its_folder_only() {
    let dir = Dir::new("doc");
    std::fs::create_dir_all(dir.0.join("in/img")).unwrap();
    dir.file("outside.png", b"\x89PNG\r\n\x1a\n");
    dir.file("in/img/a.png", b"\x89PNG\r\n\x1a\n");
    dir.file("in/secret.txt", b"secret");
    dir.file("in/fake.html", b"<p>x</p>");
    let p = Preview::open(&dir.file("in/readme.md", b"# Title\n\n![a](img/a.png)\n")).unwrap();
    let html = p.dispatch("md_render", json!({ "session": 0, "path": "readme.md" })).unwrap()["html"].as_str().unwrap().to_owned();
    assert!(html.contains("<h1") && html.contains("data-path=\"img/a.png\""), "{html}");
    assert_eq!(p.dispatch("file_open", json!({ "file": key("img/a.png") })).unwrap()["kind"], "image");
    for path in ["../outside.png", "secret.txt", "fake.html", "img", "/etc/hosts", "img/none.png"] {
        assert!(p.dispatch("file_open", json!({ "file": key(path) })).is_err(), "{path}");
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(dir.0.join("outside.png"), dir.0.join("in/link.png")).unwrap();
        assert!(p.dispatch("file_open", json!({ "file": key("link.png") })).is_err());
    }
    // The document is still the open file, and other kinds of file get no images.
    assert_eq!(p.dispatch("file_search", json!({ "file": key("readme.md"), "query": "Title" })).unwrap()["lines"], json!([0]));
    let p = Preview::open(&dir.0.join("in/secret.txt")).unwrap();
    assert!(p.dispatch("file_open", json!({ "file": key("img/a.png") })).is_err());
}

#[test]
fn tidies_json_and_keeps_yaml_as_written() {
    let dir = Dir::new("pretty");
    let p = Preview::open(&dir.file("a.json", b"{\"a\":[1,2]}")).unwrap();
    let view = p.dispatch("text_view", json!({ "path": "a.json", "pretty": true })).unwrap();
    assert_eq!((view["kind"].as_str(), view["formatted"].as_bool()), (Some("json"), Some(true)));
    assert!(view["text"].as_str().unwrap().contains("\n  \"a\""), "{view}");
    assert!(p.dispatch("text_view", json!({ "path": "a.json", "pretty": true, "text": "{}" })).is_err());
    assert!(p.dispatch("text_view", json!({ "path": "../a.json", "pretty": true })).is_err());

    let yaml = "b:   1   # note\na: 2\n";
    let p = Preview::open(&dir.file("a.yaml", yaml.as_bytes())).unwrap();
    assert_eq!(p.dispatch("text_view", json!({ "path": "a.yaml", "pretty": true })).unwrap()["text"], yaml);
}

#[test]
fn only_web_and_mail_addresses_leave_the_app() {
    for url in ["file:///etc/passwd", "javascript:alert(1)", "/bin/sh", "-a Terminal"] {
        assert!(ctxcairn_session::preview::open_external(json!({ "url": url })).is_err(), "{url}");
    }
}
