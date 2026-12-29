//! Edit mode — reading folders, Markdown preview, reading and saving text, search, file operations.

#[path = "../../../fixtures/support.rs"]
mod support;

use ctxcairn_session::{ApiError, Manager, dispatch};
use serde_json::{Value, json};
#[cfg(unix)]
use std::os::unix::fs::FileTypeExt;

struct Repo {
    fixture: support::Fixture,
    manager: Manager,
    session: u64,
}

fn open(tag: &str) -> Repo {
    let fixture = support::Fixture::new(tag);
    let manager = Manager::new(|_| {});
    let summary = dispatch(&manager, "open_repo", json!({ "path": fixture.dir })).unwrap();
    Repo { session: summary["session"].as_u64().unwrap(), fixture, manager }
}

impl Repo {
    fn call(&self, command: &str, mut input: Value) -> Result<Value, ApiError> {
        input["session"] = json!(self.session);
        dispatch(&self.manager, command, input)
    }

    fn bytes(&self, path: &str) -> Vec<u8> {
        std::fs::read(self.fixture.dir.join(path)).unwrap()
    }

    fn put(&self, path: &str, bytes: &[u8]) {
        let full = self.fixture.dir.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, bytes).unwrap();
    }

    /// Edits the read text with `edit` and saves it with the settings it was opened with.
    fn edit(&self, path: &str, edit: impl FnOnce(&str) -> String) -> Result<Value, ApiError> {
        let file = self.call("text_read", json!({ "path": path })).unwrap();
        assert_eq!(file["reason"], "", "{path} must be editable");
        self.call(
            "text_write",
            json!({
                "path": path,
                "text": edit(file["text"].as_str().unwrap()),
                "encoding": file["encoding"],
                "eol": file["eol"],
                "bom": file["bom"],
                "token": file["token"],
            }),
        )
    }

    fn temp_files(&self) -> Vec<String> {
        let mut found = Vec::new();
        let mut stack = vec![self.fixture.dir.clone()];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name == ".git" {
                    continue;
                }
                if entry.path().is_dir() {
                    stack.push(entry.path());
                } else if name.contains(".ctxcairn-") {
                    found.push(name);
                }
            }
        }
        found
    }
}

#[test]
fn a_folder_is_read_one_level_at_a_time() {
    let r = open("e-dir");
    // CRLF with a blank line, as checked out on Windows: the blank line must not end up matching every folder.
    r.put(".gitignore", b"build/\r\n\r\n*.log\r\n");
    r.put("build/out.bin", b"x");
    r.put("debug.log", b"x");
    r.put("src/deep/a.txt", b"x");
    let listed = r.call("dir_list", json!({ "path": "" })).unwrap();
    let names: Vec<(String, bool, bool)> = listed["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e["name"].as_str().unwrap().to_owned(), e["dir"].as_bool().unwrap(), e["ignored"].as_bool().unwrap()))
        .collect();
    assert!(!names.iter().any(|(n, _, _)| n == ".git"), ".git is not shown");
    // Folders first.
    let first_file = names.iter().position(|(_, dir, _)| !dir).unwrap();
    assert!(names[..first_file].iter().all(|(_, dir, _)| *dir) && names[first_file..].iter().all(|(_, dir, _)| !dir), "{names:?}");
    let flag = |name: &str| names.iter().find(|(n, _, _)| n == name).unwrap().2;
    assert!(flag("build") && flag("debug.log"), "ignored entries are flagged: {names:?}");
    assert!(!flag("src") && !flag("digits.txt") && !flag(".gitignore"));

    // Only expanded folders are read. Paths are from the working folder.
    let inner = r.call("dir_list", json!({ "path": "src" })).unwrap();
    assert_eq!(inner["entries"][0]["path"], "src/deep");
    let korean = r.call("dir_list", json!({ "path": "문서" })).unwrap();
    assert_eq!(korean["entries"][0]["path"], "문서/읽어보기.md");
    assert_eq!(r.call("dir_list", json!({ "path": "없는 폴더" })).unwrap_err().code, "not-found");
}

#[test]
fn paths_cannot_leave_the_working_folder() {
    let r = open("e-escape");
    let outside = std::env::temp_dir().join(format!("ctxcairn-outside-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&outside);
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("secret.txt"), "밖의 파일\n").unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside, r.fixture.dir.join("link-dir")).unwrap();
        std::os::unix::fs::symlink(outside.join("secret.txt"), r.fixture.dir.join("link-file")).unwrap();
    }
    let absolute = outside.join("secret.txt");
    let mut tries: Vec<String> = vec!["../x.txt".into(), "a/../../x.txt".into(), absolute.to_str().unwrap().into(), ".git/config".into(), ".GIT/config".into()];
    if cfg!(unix) {
        tries.push("link-dir/secret.txt".into());
        tries.push("link-dir/new.txt".into());
    }
    for path in &tries {
        for command in ["text_read", "md_render", "dir_list", "file_delete"] {
            let error = r.call(command, json!({ "path": path })).unwrap_err();
            assert_eq!(error.code, "bad-request", "{command} {path}: {}", error.message);
        }
        let write = r.call("text_write", json!({ "path": path, "text": "덮어쓰기", "force": true })).unwrap_err();
        assert_eq!(write.code, "bad-request", "text_write {path}");
        assert_eq!(r.call("file_create", json!({ "path": path })).unwrap_err().code, "bad-request");
        assert_eq!(r.call("file_rename", json!({ "from": "digits.txt", "to": path })).unwrap_err().code, "bad-request");
    }
    // A link pointing to a file can't be read (it's outside) or overwritten.
    #[cfg(unix)]
    assert_eq!(r.call("text_write", json!({ "path": "link-file", "text": "x", "force": true })).unwrap_err().code, "bad-request");
    // A named pipe is no file to save over: it would be replaced by one.
    #[cfg(unix)]
    {
        assert!(std::process::Command::new("mkfifo").arg(r.fixture.dir.join("pipe")).status().unwrap().success());
        assert_eq!(r.call("text_write", json!({ "path": "pipe", "text": "x", "force": true })).unwrap_err().code, "bad-request");
        assert!(std::fs::symlink_metadata(r.fixture.dir.join("pipe")).unwrap().file_type().is_fifo());
    }
    assert_eq!(std::fs::read_to_string(outside.join("secret.txt")).unwrap(), "밖의 파일\n");
    assert!(!outside.join("new.txt").exists() && !outside.join("x.txt").exists());
    assert!(r.fixture.dir.join("digits.txt").exists());
    let _ = std::fs::remove_dir_all(&outside);
}

#[test]
fn saving_one_changed_character_changes_one_line_whatever_the_file() {
    let r = open("e-save");
    // Also check UTF-8 with a BOM, and a file with several trailing newlines.
    r.put("bom.txt", b"\xEF\xBB\xBFfirst\nsecond\n");
    r.put("tail.txt", b"a\nb\n\n\n");
    r.fixture.git(&["add", "bom.txt", "tail.txt"]);
    r.fixture.git(&["commit", "-q", "-m", "더 본다"]);

    for path in ["crlf.txt", "legacy.c", "no-eol.txt", "bom.txt", "tail.txt", "digits.txt", "문서/읽어보기.md"] {
        let before = r.bytes(path);
        // Saving without edits must not change a single byte.
        r.edit(path, |text| text.to_owned()).unwrap();
        assert_eq!(r.bytes(path), before, "{path}: changed even though saved as is");

        // Change the first character of the first line.
        r.edit(path, |text| {
            let mut chars = text.chars();
            let first = chars.next().unwrap();
            format!("{}{}", if first == 'X' { 'Y' } else { 'X' }, chars.as_str())
        })
        .unwrap();
        let stat = r.fixture.git_text(&["diff", "--numstat", "--", path]);
        let mut cells = stat.split_whitespace();
        assert_eq!((cells.next(), cells.next()), (Some("1"), Some("1")), "{path}: only one line should change — {stat:?}");
        // Line endings, trailing newlines, and BOM are unchanged.
        let after = r.bytes(path);
        assert_eq!(after.len(), before.len(), "{path}: length changed");
        assert_eq!(after.ends_with(b"\n"), before.ends_with(b"\n"), "{path}");
        assert_eq!(after.windows(2).filter(|w| w == b"\r\n").count(), before.windows(2).filter(|w| w == b"\r\n").count(), "{path}");
        assert_eq!(after.starts_with(b"\xEF\xBB\xBF"), before.starts_with(b"\xEF\xBB\xBF"), "{path}");
    }
    assert!(r.temp_files().is_empty(), "temp files were left behind: {:?}", r.temp_files());

    // Adding Hangul to a CP949 file keeps it CP949.
    r.edit("legacy.c", |text| format!("{text}// 더한 줄\n")).unwrap();
    let bytes = r.bytes("legacy.c");
    assert!(std::str::from_utf8(&bytes).is_err(), "must not turn into UTF-8");
    let read = r.call("text_read", json!({ "path": "legacy.c" })).unwrap();
    assert!(read["text"].as_str().unwrap().ends_with("// 더한 줄\n"));
}

#[test]
fn a_failed_save_leaves_the_original_whole() {
    let r = open("e-atomic");
    let before = r.bytes("legacy.c");
    // A character CP949 can't represent. Saving is refused and the file is unchanged.
    let refused = r.edit("legacy.c", |text| format!("{text}// 🦑\n")).unwrap_err();
    assert_eq!(refused.code, "encoding", "{}", refused.message);
    assert_eq!(r.bytes("legacy.c"), before);
    assert!(r.temp_files().is_empty());

    // A temp file left by a crash mid-save doesn't block the next save, and is never taken for the file. The original
    // stays intact until then.
    let stale = format!(".ctxcairn-{}-0.tmp", std::process::id());
    r.put(&stale, b"half written");
    let original = r.bytes("digits.txt");
    assert!(!original.starts_with(b"half"));
    r.edit("digits.txt", |text| text.replacen("one", "ONE", 1)).unwrap();
    assert!(r.bytes("digits.txt").starts_with(b"ONE\n"));
    // (Gone already if this save happened to pick the same name, which it then wrote over whole.)
    let _ = std::fs::remove_file(r.fixture.dir.join(&stale));
    assert!(r.temp_files().is_empty(), "the save left {:?}", r.temp_files());

    // The executable bit isn't lost.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        r.put("run.sh", b"#!/bin/sh\necho hi\n");
        std::fs::set_permissions(r.fixture.dir.join("run.sh"), std::fs::Permissions::from_mode(0o755)).unwrap();
        r.edit("run.sh", |text| text.replace("hi", "hello")).unwrap();
        let mode = std::fs::metadata(r.fixture.dir.join("run.sh")).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o755);
    }
}

#[test]
fn a_file_changed_outside_is_not_overwritten() {
    let r = open("e-outside");
    let opened = r.call("text_read", json!({ "path": "digits.txt" })).unwrap();
    r.put("digits.txt", "밖에서 고친 내용\n".as_bytes());
    let mine = json!({ "path": "digits.txt", "text": "내가 고친 내용\n", "encoding": opened["encoding"], "eol": opened["eol"], "token": opened["token"] });
    let refused = r.call("text_write", mine.clone()).unwrap_err();
    assert_eq!(refused.code, "changed-on-disk");
    assert_eq!(String::from_utf8(r.bytes("digits.txt")).unwrap(), "밖에서 고친 내용\n");

    // Asking to overwrite with mine does overwrite. Saving can continue with the returned stamp.
    let mut forced = mine;
    forced["force"] = json!(true);
    let saved = r.call("text_write", forced).unwrap();
    assert_eq!(String::from_utf8(r.bytes("digits.txt")).unwrap(), "내가 고친 내용\n");
    let again = json!({ "path": "digits.txt", "text": "이어서\n", "token": saved["token"] });
    r.call("text_write", again).unwrap();

    // A file deleted in the meantime also counts as "changed".
    let opened = r.call("text_read", json!({ "path": "crlf.txt" })).unwrap();
    std::fs::remove_file(r.fixture.dir.join("crlf.txt")).unwrap();
    let gone = r.call("text_write", json!({ "path": "crlf.txt", "text": "x", "token": opened["token"] })).unwrap_err();
    assert_eq!(gone.code, "changed-on-disk");
    assert!(!r.fixture.dir.join("crlf.txt").exists());
}

#[test]
fn files_that_cannot_be_edited_say_why() {
    let r = open("e-reasons");
    r.put("mixed.txt", b"unix\nwindows\r\nunix again\n");
    r.put("old-mac.txt", b"one\rtwo\r");
    r.put("broken.txt", b"good \xFF\xFE\xFD bad \x80\x81 bytes that are no encoding \xC3\x28");
    let big = vec![b'a'; 5 * 1024 * 1024 + 1];
    r.put("big.txt", &big);
    let reason = |path: &str| r.call("text_read", json!({ "path": path })).unwrap()["reason"].as_str().unwrap().to_owned();
    // Mixed and CR-only line endings are editable; saving keeps them (see `line_endings_are_kept_as_they_were`).
    assert_eq!(reason("mixed.txt"), "");
    assert_eq!(reason("old-mac.txt"), "");
    assert_eq!(reason("blob.bin"), "binary");
    assert_eq!(reason("big.txt"), "too-large");
    assert_eq!(reason("digits.txt"), "");
    assert_eq!(reason("crlf.txt"), "");
    assert_eq!(r.call("text_read", json!({ "path": "crlf.txt" })).unwrap()["eol"], "crlf");
    assert_eq!(r.call("text_read", json!({ "path": "문서" })).unwrap_err().code, "bad-request");
}

#[test]
fn markdown_from_a_file_is_rendered_safely() {
    let r = open("e-md");
    r.put("docs/a#b.md", b"file");
    let resolve = |path| r.call("document_path", json!({ "path": path }));
    assert_eq!(resolve("docs/a#b").unwrap(), "docs/a#b.md");
    assert!(resolve("other/a#b.md").unwrap().is_null());
    assert!(resolve("../a#b.md").is_err());
    r.put("docs/guide.md", "# 안내\n\n<script>alert(1)</script>\n\n![그림](../pic.png) ![밖](https://example.test/x.png)\n\n[다른 문서](other.md) · [[위키]]\n".as_bytes());
    let rendered = r.call("md_render", json!({ "path": "docs/guide.md" })).unwrap();
    let html = rendered["html"].as_str().unwrap();
    assert!(!html.contains("<script"), "{html}");
    assert!(html.contains("<img class=\"md-image\" data-path=\"../pic.png\""), "{html}");
    assert_eq!(html.matches("<img").count(), 1, "internet images are not made into images:\n{html}");
    assert_eq!(rendered["headings"][0]["text"], "안내");
    assert_eq!(rendered["links"], json!(["other.md", "위키"]));
    // Documents written in CP949 are read too.
    let (cp949, _, _) = ctxcairn_read::text::Encoding::for_label(b"euc-kr").unwrap().encode("# 한글 제목\n\n본문입니다. 충분히 긴 한글 문장이어야 인코딩을 맞게 짐작한다.\n");
    r.put("docs/old.md", &cp949);
    assert_eq!(r.call("md_render", json!({ "path": "docs/old.md" })).unwrap()["headings"][0]["text"], "한글 제목");
}

#[test]
fn markdown_in_a_commit_is_rendered_from_the_commit() {
    let r = open("e-md-at");
    r.put("docs/guide.md", "# 예전 제목\n\n<script>alert(1)</script>\n\n![그림](pic.png)\n".as_bytes());
    r.put("page.html", "<h1>쪽</h1><script>alert(1)</script>".as_bytes());
    r.fixture.git(&["add", "docs/guide.md", "page.html"]);
    r.fixture.git(&["commit", "-q", "-m", "문서"]);
    let head = r.fixture.git_text(&["rev-parse", "HEAD"]).trim().to_owned();
    // The working folder changes afterwards: what is rendered is the commit's.
    r.put("docs/guide.md", "# 새 제목\n".as_bytes());
    let at = |path: &str| r.call("md_render_at", json!({ "file": { "commit": head, "path": path, "encoding": null } }));
    let rendered = at("docs/guide.md").unwrap();
    let html = rendered["html"].as_str().unwrap();
    assert_eq!(rendered["headings"][0]["text"], "예전 제목");
    assert!(!html.contains("<script"), "{html}");
    assert!(html.contains("<img class=\"md-image\" data-path=\"pic.png\""), "{html}");
    let page = at("page.html").unwrap();
    assert!(page["html"].as_str().unwrap().contains("쪽") && !page["html"].as_str().unwrap().contains("<script"));
    assert!(at("docs/none.md").is_err());
    assert_eq!(r.call("md_render_at", json!({ "file": { "commit": null, "path": "docs/guide.md", "encoding": null } })).unwrap_err().code, "bad-request");
}

#[test]
fn html_files_are_rendered_as_a_clean_reading_view() {
    let r = open("e-html");
    let page = "<html><head><title>T</title><script>alert(1)</script></head>\n<body><h1 onclick=\"alert(2)\">안내</h1>\n<p># not a heading <a href=\"other.html\">다른 쪽</a></p></body></html>\n";
    r.put("docs/page.HTML", page.as_bytes());
    let rendered = r.call("md_render", json!({ "path": "docs/page.HTML" })).unwrap();
    let html = rendered["html"].as_str().unwrap();
    assert!(!html.contains("alert"), "{html}");
    assert!(html.contains("<p># not a heading <a class=\"md-link in\" data-path=\"other.html\">"), "read as HTML, not Markdown:\n{html}");
    assert_eq!(rendered["headings"][0]["text"], "안내");
    assert_eq!(rendered["links"], json!(["other.html"]));
    // Unsaved text is told apart the same way.
    let preview = |html: bool| r.call("md_preview", json!({ "text": "<h2>a</h2>\n\n# b", "html": html })).unwrap()["headings"].clone();
    assert_eq!(preview(true), json!([{ "level": 2, "text": "a", "id": "h-1" }]));
    assert_eq!(preview(false).as_array().map(Vec::len), Some(1), "Markdown escapes the tag and finds `# b`");
}

#[test]
fn names_and_search_agree_with_git() {
    let r = open("e-find");
    r.put(".gitignore", b"ignored/\n");
    r.put("ignored/secret.txt", b"five here too\n");
    r.put("new/untracked.txt", b"line one\nfive is here\n");
    let names = r.call("file_names", json!({})).unwrap();
    let names: Vec<&str> = names["names"].as_array().unwrap().iter().map(|n| n.as_str().unwrap()).collect();
    let mut expected: Vec<String> =
        r.fixture.git_text(&["-c", "core.quotePath=false", "ls-files", "--cached", "--others", "--exclude-standard"]).lines().map(str::to_owned).collect();
    expected.sort();
    assert_eq!(names, expected);
    assert!(names.contains(&"new/untracked.txt") && names.contains(&"문서/읽어보기.md") && !names.contains(&"ignored/secret.txt"));

    // Finds the same lines as `git grep`.
    for (query, case_sensitive) in [("five", true), ("FIVE", false), ("THREE", true), ("없는 글", true), ("a.b", true)] {
        let found = r.call("find_in_files", json!({ "query": query, "caseSensitive": case_sensitive })).unwrap();
        let ours: Vec<String> = found["hits"].as_array().unwrap().iter().map(|h| format!("{}:{}:{}", h["path"].as_str().unwrap(), h["line"], h["text"].as_str().unwrap())).collect();
        let mut args = vec!["-c", "core.quotePath=false", "grep", "-n", "-I", "--untracked", "--no-color", "-F"];
        if !case_sensitive {
            args.push("-i");
        }
        args.extend(["-e", query]);
        // With no matching line git exits with 1 and the helper treats it as failure. Then the result is empty.
        let theirs: Vec<String> = std::process::Command::new("git")
            .current_dir(&r.fixture.dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("LC_ALL", "C")
            .args(&args)
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).lines().map(str::to_owned).collect())
            .unwrap();
        assert_eq!(ours, theirs, "{query}");
    }
    let five = r.call("find_in_files", json!({ "query": "five", "caseSensitive": true })).unwrap();
    let paths: Vec<&str> = five["hits"].as_array().unwrap().iter().map(|h| h["path"].as_str().unwrap()).collect();
    assert!(paths.contains(&"new/untracked.txt") && !paths.contains(&"ignored/secret.txt"), "{paths:?}");
    // Given a folder, searches only under it.
    let scoped = r.call("find_in_files", json!({ "query": "five", "dir": "new" })).unwrap();
    assert_eq!(scoped["hits"].as_array().unwrap().len(), 1);

    // Beyond `git grep -i`: accents, widths, and full case folding are ignored unless case-sensitive.
    r.put("new/words.txt", "Un café crème\nDie STRASSE\nＡＢＣ\n".as_bytes());
    let lines = |query: &str, case_sensitive: bool| -> Vec<u64> {
        let found = r.call("find_in_files", json!({ "query": query, "caseSensitive": case_sensitive, "dir": "new" })).unwrap();
        found["hits"].as_array().unwrap().iter().filter(|h| h["path"] == "new/words.txt").map(|h| h["line"].as_u64().unwrap()).collect()
    };
    assert_eq!(lines("CAFE CREME", false), [1]);
    assert_eq!(lines("straße", false), [2]);
    assert_eq!(lines("abc", false), [3]);
    assert!(lines("cafe", true).is_empty());
}

#[test]
fn folded_search_keeps_to_what_git_grep_searches() {
    let r = open("e-find-bounds");
    // A link out of the repository is not followed.
    let outside = std::env::temp_dir().join(format!("ctxcairn-find-outside-{}", std::process::id()));
    std::fs::write(&outside, "Needle outside\n").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, r.fixture.dir.join("link.txt")).unwrap();
    // A large file is searched whole.
    let mut big = "x".repeat(1023);
    big.push('\n');
    let mut text = big.repeat(6 * 1024);
    text.push_str("Needle at the end\n");
    r.put("big/large.log", text.as_bytes());
    // More hits than the limit: the first files in path order are kept, every time.
    for i in 0..30 {
        r.put(&format!("many/{i:02}.txt"), "needle\n".repeat(50).as_bytes());
    }
    let paths = || -> Vec<String> {
        let found = r.call("find_in_files", json!({ "query": "NEEDLE" })).unwrap();
        assert_eq!(found["truncated"], true);
        found["hits"].as_array().unwrap().iter().map(|h| h["path"].as_str().unwrap().to_owned()).collect()
    };
    let first = paths();
    assert_eq!(first.len(), 1000);
    assert_eq!(first[0], "big/large.log", "{:?}", &first[..3]);
    assert!(!first.iter().any(|p| p == "link.txt"));
    let mut sorted = first.clone();
    sorted.sort();
    assert_eq!(first, sorted);
    assert_eq!(first.last().unwrap(), "many/19.txt");
    assert_eq!(paths(), first);
    let _ = std::fs::remove_file(&outside);
}

#[test]
fn files_are_created_renamed_moved_and_sent_to_the_trash() {
    let r = open("e-files");
    r.call("file_create", json!({ "path": "notes/새 문서.md" })).unwrap();
    assert_eq!(r.bytes("notes/새 문서.md"), b"");
    assert_eq!(r.call("file_create", json!({ "path": "notes/새 문서.md" })).unwrap_err().code, "bad-request");
    r.call("file_create", json!({ "path": "empty-dir", "dir": true })).unwrap();
    assert!(r.fixture.dir.join("empty-dir").is_dir());

    // Rename and move to another folder. Existing ones are not overwritten.
    r.call("file_rename", json!({ "from": "notes/새 문서.md", "to": "notes/고친 이름.md" })).unwrap();
    r.call("file_rename", json!({ "from": "notes/고친 이름.md", "to": "moved/deep/doc.md" })).unwrap();
    assert!(r.fixture.dir.join("moved/deep/doc.md").exists() && !r.fixture.dir.join("notes/고친 이름.md").exists());
    let clash = r.call("file_rename", json!({ "from": "digits.txt", "to": "crlf.txt" })).unwrap_err();
    assert_eq!(clash.code, "bad-request");
    assert!(r.fixture.dir.join("digits.txt").exists());
    assert_eq!(r.call("file_rename", json!({ "from": "moved", "to": "moved/deep/inside" })).unwrap_err().code, "bad-request");
    assert_eq!(r.call("file_rename", json!({ "from": "없는 파일", "to": "x" })).unwrap_err().code, "not-found");

    // Deleting removes it from the working folder and it's in the OS trash.
    let unique = format!("ctxcairn-trash-test-{}.txt", std::process::id());
    r.put(&unique, b"trash me\n");
    r.call("file_delete", json!({ "path": unique })).unwrap();
    assert!(!r.fixture.dir.join(&unique).exists());
    #[cfg(target_os = "macos")]
    {
        let trashed = std::path::PathBuf::from(std::env::var("HOME").unwrap()).join(".Trash").join(&unique);
        assert!(trashed.exists(), "not in the trash: {}", trashed.display());
        // Clean up so the test doesn't clutter the user's trash.
        let _ = std::fs::remove_file(trashed);
    }
    assert_eq!(r.call("file_delete", json!({ "path": "" })).unwrap_err().code, "bad-request");
    assert_eq!(r.call("file_delete", json!({ "path": unique })).unwrap_err().code, "not-found");

    // What was done stays in the operation history. It isn't undoable.
    let history = r.call("op_history", json!({})).unwrap();
    let kinds: Vec<(&str, &str)> =
        history["entries"].as_array().unwrap().iter().map(|e| (e["kind"].as_str().unwrap(), e["reason"].as_str().unwrap())).collect();
    assert_eq!(&kinds[..3], [("file-delete", "trash"), ("file-rename", "file"), ("file-rename", "file")]);
    assert!(history["undo"].is_null());
}

#[test]
fn json_and_xml_are_shown_indented_without_changing_the_file() {
    let r = open("e-pretty");
    let minified = "{\"name\":\"ctxcairn\",\"n\":1.0,\"list\":[1,2]}";
    r.put("data/min.json", minified.as_bytes());
    r.put("data/doc.xml", b"<root><item>one</item><empty/></root>");
    r.put("data/conf.yaml", b"a:\n  - 1\n");
    r.put("data/broken.json", b"{\"a\": [1, 2}");
    r.put("data/win.json", b"{\r\n\"a\":1\r\n}\r\n");

    let pretty = r.call("text_view", json!({ "path": "data/min.json", "pretty": true })).unwrap();
    assert_eq!((pretty["kind"].as_str(), pretty["formatted"].as_bool()), (Some("json"), Some(true)));
    assert_eq!(pretty["text"], "{\n  \"name\": \"ctxcairn\",\n  \"n\": 1.0,\n  \"list\": [\n    1,\n    2\n  ]\n}\n");
    // Display only. The file is unchanged.
    assert_eq!(r.bytes("data/min.json"), minified.as_bytes());

    // With prettifying off, the original comes as is (for wrapped viewing).
    let plain = r.call("text_view", json!({ "path": "data/min.json" })).unwrap();
    assert_eq!((plain["text"].as_str(), plain["formatted"].as_bool()), (Some(minified), Some(false)));

    let xml = r.call("text_view", json!({ "path": "data/doc.xml", "pretty": true })).unwrap();
    assert_eq!(xml["text"], "<root>\n  <item>one</item>\n  <empty/>\n</root>\n");
    // YAML stays as is since indentation is its syntax. Only the kind is reported.
    let yaml = r.call("text_view", json!({ "path": "data/conf.yaml", "pretty": true })).unwrap();
    assert_eq!((yaml["kind"].as_str(), yaml["text"].as_str()), (Some("yaml"), Some("a:\n  - 1\n")));

    // With invalid syntax, the original is shown and the reason given.
    let broken = r.call("text_view", json!({ "path": "data/broken.json", "pretty": true })).unwrap();
    assert_eq!(broken["formatted"], false);
    assert!(!broken["note"].as_str().unwrap().is_empty());
    assert_eq!(broken["text"], "{\"a\": [1, 2}");

    // A file of no supported kind, a file with CRLF line endings, a file that can't be returned whole.
    let other = r.call("text_view", json!({ "path": "digits.txt", "pretty": true })).unwrap();
    assert_eq!((other["kind"].as_str(), other["formatted"].as_bool()), (Some(""), Some(false)));
    assert_eq!(r.call("text_view", json!({ "path": "data/win.json" })).unwrap()["text"], "{\n\"a\":1\n}\n");
    assert_eq!(r.call("text_view", json!({ "path": "blob.bin" })).unwrap()["reason"], "binary");
    assert_eq!(r.call("text_view", json!({ "path": "../x.json" })).unwrap_err().code, "bad-request");

    // In-memory text override lets View show unsaved edits (even if the file is missing on disk).
    let live = r.call("text_view", json!({ "path": "data/draft-only.json", "pretty": true, "text": "{\"live\":true}" })).unwrap();
    assert_eq!((live["kind"].as_str(), live["formatted"].as_bool()), (Some("json"), Some(true)));
    assert_eq!(live["text"], "{\n  \"live\": true\n}\n");
}

#[test]
fn a_files_history_follows_renames_and_agrees_with_git() {
    let r = open("e-history");
    // In the fixture repository `digits.txt` was renamed from `numbers.txt`.
    let history = r.call("file_history", json!({ "path": "digits.txt" })).unwrap();
    let commits = history["commits"].as_array().unwrap();
    let ours: Vec<String> = commits.iter().map(|c| c["id"].as_str().unwrap().to_owned()).collect();
    let theirs: Vec<String> = r.fixture.git_text(&["log", "--follow", "--date-order", "--format=%H", "--", "digits.txt"]).lines().map(str::to_owned).collect();
    assert_eq!(ours, theirs);
    assert!(ours.len() >= 3, "commits from before the rename are included: {history}");
    assert_eq!(history["more"], false);

    // The renaming commit has the old path, and older commits appear under the old name.
    let renamed = commits.iter().find(|c| c["status"] == "R").unwrap_or_else(|| panic!("no renaming commit: {history}"));
    assert_eq!((renamed["path"].as_str(), renamed["oldPath"].as_str()), (Some("digits.txt"), Some("numbers.txt")));
    let first = commits.last().unwrap();
    assert_eq!((first["status"].as_str(), first["path"].as_str()), (Some("A"), Some("numbers.txt")));
    assert!(first["subject"].as_str().unwrap().contains("첫 커밋"));
    assert_eq!(first["author"], "Hana Kim");
    assert!(first["time"].as_i64().unwrap() > 1_600_000_000);

    // The diff can be viewed with that commit's path.
    let diff = r.call("file_diff", json!({ "id": first["id"], "path": first["path"] })).unwrap();
    assert!(!diff["hunks"].as_array().unwrap().is_empty());

    // A Hangul path, a never-committed file, outside the working folder.
    let korean = r.call("file_history", json!({ "path": "문서/읽어보기.md" })).unwrap();
    assert!(!korean["commits"].as_array().unwrap().is_empty());
    assert_eq!(korean["commits"][0]["path"], "문서/읽어보기.md");
    // Names git would quote (`"`, `\`, a tab), across a rename.
    #[cfg(unix)]
    {
        r.put("q\"a\\b\tc.txt", b"one\n");
        r.fixture.git(&["add", "--", "q\"a\\b\tc.txt"]);
        r.fixture.git(&["commit", "-q", "-m", "quoted"]);
        r.fixture.git(&["mv", "--", "q\"a\\b\tc.txt", "q \"moved\".txt"]);
        r.fixture.git(&["commit", "-q", "-m", "moved"]);
        let quoted = r.call("file_history", json!({ "path": "q \"moved\".txt" })).unwrap();
        let commits = quoted["commits"].as_array().unwrap();
        assert_eq!(commits.len(), 2, "{quoted}");
        assert_eq!(commits[0]["path"], "q \"moved\".txt");
        assert_eq!(commits[0]["oldPath"], "q\"a\\b\tc.txt");
        assert_eq!(commits[1]["path"], "q\"a\\b\tc.txt");
    }
    r.put("brand-new.txt", b"x");
    assert!(r.call("file_history", json!({ "path": "brand-new.txt" })).unwrap()["commits"].as_array().unwrap().is_empty());
    assert_eq!(r.call("file_history", json!({ "path": "../x" })).unwrap_err().code, "bad-request");

    // Skipping returns from the next one on.
    let skipped = r.call("file_history", json!({ "path": "digits.txt", "skip": 1 })).unwrap();
    assert_eq!(skipped["commits"][0]["id"], commits[1]["id"]);
}

#[test]
fn replacing_in_files_keeps_each_files_shape_and_skips_what_cannot_be_edited() {
    let r = open("e-replace");
    r.put("a.txt", b"apple Apple APPLE\nsecond apple\n");
    r.put("b.txt", b"no match here\n");
    r.put("crlf2.txt", b"apple one\r\napple two\r\n");
    r.put("mixed.txt", b"apple\nline\r\n");
    r.fixture.git(&["add", "a.txt", "b.txt", "crlf2.txt"]);
    r.fixture.git(&["commit", "-q", "-m", "바꾸기 시험"]);
    let paths = json!(["a.txt", "b.txt", "crlf2.txt", "mixed.txt", "blob.bin", "legacy.c"]);

    // Counting first — nothing changes.
    let before = r.bytes("a.txt");
    let dry = r.call("replace_in_files", json!({ "query": "apple", "replacement": "pear", "paths": paths, "dryRun": true })).unwrap();
    assert_eq!(dry["total"], 7, "{dry}");
    assert_eq!(r.bytes("a.txt"), before);
    let counts: Vec<(String, u64)> = dry["files"].as_array().unwrap().iter().map(|f| (f["path"].as_str().unwrap().to_owned(), f["count"].as_u64().unwrap())).collect();
    assert_eq!(counts, [("a.txt".to_owned(), 4), ("crlf2.txt".to_owned(), 2), ("mixed.txt".to_owned(), 1)]);
    let skipped: Vec<(String, String)> = dry["skipped"].as_array().unwrap().iter().map(|f| (f["path"].as_str().unwrap().to_owned(), f["reason"].as_str().unwrap().to_owned())).collect();
    assert!(skipped.contains(&("blob.bin".to_owned(), "binary".to_owned())), "{skipped:?}");

    // Case-sensitive changes only the lowercase ones.
    let done = r.call("replace_in_files", json!({ "query": "apple", "replacement": "pear", "caseSensitive": true, "paths": ["a.txt", "crlf2.txt"] })).unwrap();
    assert_eq!(done["total"], 4);
    assert_eq!(String::from_utf8(r.bytes("a.txt")).unwrap(), "pear Apple APPLE\nsecond pear\n");
    // Line endings stay CRLF. git diff shows only the changed lines.
    assert_eq!(r.bytes("crlf2.txt"), b"pear one\r\npear two\r\n");
    let stat = r.fixture.git_text(&["diff", "--numstat", "--", "crlf2.txt"]);
    assert!(stat.starts_with("2\t2\t"), "{stat}");

    // A file with mixed line endings keeps each line's own.
    r.call("replace_in_files", json!({ "query": "apple", "replacement": "pear", "paths": ["mixed.txt"] })).unwrap();
    assert_eq!(r.bytes("mixed.txt"), b"pear\nline\r\n");

    // Case-insensitive changes the rest too. Hangul and replacements of different length work.
    r.call("replace_in_files", json!({ "query": "APPLE", "replacement": "배", "paths": ["a.txt"] })).unwrap();
    assert_eq!(String::from_utf8(r.bytes("a.txt")).unwrap(), "pear 배 배\nsecond pear\n");

    // CP949 file — Hangul representable in that encoding is replaced and it stays CP949. Unrepresentable characters are skipped.
    let legacy = r.call("text_read", json!({ "path": "legacy.c" })).unwrap();
    let word = legacy["text"].as_str().unwrap().split_whitespace().find(|w| w.chars().any(|c| ('가'..='힣').contains(&c))).unwrap().to_owned();
    let refused = r.call("replace_in_files", json!({ "query": word, "replacement": "🦑", "paths": ["legacy.c"] })).unwrap();
    assert_eq!(refused["skipped"][0]["reason"], "encoding", "{refused}");
    r.call("replace_in_files", json!({ "query": word, "replacement": "바꾼말", "paths": ["legacy.c"] })).unwrap();
    assert!(std::str::from_utf8(&r.bytes("legacy.c")).is_err(), "must not turn into UTF-8");
    assert!(r.call("text_read", json!({ "path": "legacy.c" })).unwrap()["text"].as_str().unwrap().contains("바꾼말"));

    // Empty query, outside the working folder.
    assert_eq!(r.call("replace_in_files", json!({ "query": "", "replacement": "x", "paths": ["a.txt"] })).unwrap_err().code, "bad-request");
    assert_eq!(r.call("replace_in_files", json!({ "query": "a", "replacement": "x", "paths": ["../x.txt"] })).unwrap_err().code, "bad-request");
    assert!(r.temp_files().is_empty());
    // Recorded in the operation log. Not undoable.
    let history = r.call("op_history", json!({})).unwrap();
    assert_eq!(history["entries"][0]["kind"], "file-replace");
    assert_eq!(history["entries"][0]["reason"], "file");
}

#[test]
fn replace_finds_the_same_places_git_grep_finds() {
    let r = open("e-replace-grep");
    r.put("x.txt", "Straße STRASSE Ärger ärger İstanbul istanbul ünlü ÜNLÜ\n".as_bytes());
    for query in ["ärger", "ÜNLÜ", "straße", "ab"] {
        let counted = r.call("replace_in_files", json!({ "query": query, "replacement": "_", "paths": ["x.txt"], "dryRun": true })).unwrap();
        let found = r.call("find_in_files", json!({ "query": query, "caseSensitive": false })).unwrap();
        let grep_lines = found["hits"].as_array().unwrap().iter().filter(|h| h["path"] == "x.txt").count();
        let replace_files = counted["files"].as_array().unwrap().len();
        // With one line, "found / not found" must agree.
        assert_eq!(grep_lines > 0, replace_files > 0, "{query}: grep {grep_lines} · replace {counted}");
    }
}

#[test]
fn uncommitted_lines_are_marked_against_the_last_commit() {
    let r = open("e-marks");
    let marks = |text: Option<&str>, path: &str| {
        let mut input = json!({ "path": path });
        if let Some(text) = text {
            input["text"] = json!(text);
        }
        let out = r.call("line_marks", input).unwrap();
        let list: Vec<(u64, String)> = out["marks"].as_array().unwrap().iter().map(|m| (m["line"].as_u64().unwrap(), m["kind"].as_str().unwrap().to_owned())).collect();
        (out["state"].as_str().unwrap().to_owned(), list)
    };
    let base = r.call("text_read", json!({ "path": "digits.txt" })).unwrap()["text"].as_str().unwrap().to_owned();
    // No changes, no marks.
    assert_eq!(marks(None, "digits.txt"), ("tracked".to_owned(), vec![]));
    // Change one line, add one line, delete one line.
    let lines: Vec<&str> = base.lines().collect();
    let mut edited: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
    edited[1] = "TWO".into(); // change line 2
    edited.insert(4, "new line".into()); // add as line 5
    edited.remove(8); // delete original line 8 (now line 9)
    let text = edited.join("\n") + "\n";
    let (state, list) = marks(Some(&text), "digits.txt");
    assert_eq!(state, "tracked");
    assert!(list.contains(&(2, "mod".to_owned())), "{list:?}");
    assert!(list.contains(&(5, "add".to_owned())), "{list:?}");
    assert!(list.iter().any(|(_, k)| k == "del"), "{list:?}");
    assert_eq!(list.len(), 3, "{list:?}");
    // Deleting the first line gives 0.
    let without_first = lines[1..].join("\n") + "\n";
    assert_eq!(marks(Some(&without_first), "digits.txt").1, vec![(0, "del".to_owned())]);

    // CRLF file — editor text uses `\n`. Line-ending differences don't count as changes.
    let crlf = r.call("text_read", json!({ "path": "crlf.txt" })).unwrap()["text"].as_str().unwrap().to_owned();
    assert_eq!(marks(Some(&crlf), "crlf.txt").1, vec![]);
    // CP949 files are compared in the same encoding too.
    let legacy = r.call("text_read", json!({ "path": "legacy.c" })).unwrap();
    let out = r.call("line_marks", json!({ "path": "legacy.c", "text": legacy["text"], "encoding": legacy["encoding"] })).unwrap();
    assert_eq!(out["marks"].as_array().unwrap().len(), 0, "{out}");

    // A never-committed file, binary, outside the working folder.
    r.put("fresh.txt", b"a\nb\n");
    assert_eq!(marks(None, "fresh.txt").0, "new");
    assert_eq!(marks(None, "blob.bin").0, "binary");
    assert_eq!(r.call("line_marks", json!({ "path": "../x" })).unwrap_err().code, "bad-request");
}

#[test]
fn backlinks_find_the_documents_that_point_here() {
    let r = open("e-back");
    r.put("notes/target.md", b"# Target\n");
    r.put("notes/a.md", b"see [[target]] and more\n");
    r.put("notes/b.md", b"a [link](target.md) and [[Target|shown]]\n");
    r.put("notes/c.md", b"just the word target.md in passing, no link\n");
    r.put("notes/d.md", b"[deep](../notes/target.md#section)\n");
    let found = r.call("backlinks", json!({ "path": "notes/target.md" })).unwrap();
    let mut from: Vec<&str> = found["hits"].as_array().unwrap().iter().map(|h| h["path"].as_str().unwrap()).collect();
    from.sort();
    from.dedup();
    assert_eq!(from, ["notes/a.md", "notes/b.md", "notes/d.md"]);
}

/// A worktree inside the working folder is marked in the tree, and its `.git` file is git's like the top-level one.
#[test]
fn nested_worktrees_are_marked_and_their_git_file_is_off_limits() {
    let r = open("e-nested-worktree");
    let nested = r.fixture.dir.join(".worktrees/inner");
    r.fixture.git(&["worktree", "add", "-q", "--detach", nested.to_str().unwrap()]);

    let listed = r.call("dir_list", json!({ "path": ".worktrees" })).unwrap();
    let inner = &listed["entries"][0];
    assert_eq!((inner["name"].as_str(), inner["dir"].as_bool()), (Some("inner"), Some(true)));
    assert_eq!(inner["worktree"].as_str().map(std::path::Path::new), Some(nested.as_path()));
    // Ordinary folders aren't marked.
    let top = r.call("dir_list", json!({ "path": "" })).unwrap();
    assert!(top["entries"].as_array().unwrap().iter().filter(|e| e["name"] != ".worktrees").all(|e| e["worktree"].is_null()));

    // Inside it, `.git` isn't listed, read, or written.
    let inside = r.call("dir_list", json!({ "path": ".worktrees/inner" })).unwrap();
    assert!(inside["entries"].as_array().unwrap().iter().all(|e| e["name"] != ".git"));
    assert_eq!(r.call("text_read", json!({ "path": ".worktrees/inner/.git" })).unwrap_err().code, "bad-request");
    let write = r.call("text_write", json!({ "path": ".worktrees/inner/.git", "text": "gitdir: /elsewhere", "force": true })).unwrap_err();
    assert_eq!(write.code, "bad-request");
    // Its other files are ordinary files of this working folder.
    assert!(r.call("text_read", json!({ "path": ".worktrees/inner/digits.txt" })).is_ok());

    // The worktree, and any folder holding it, is removed through the worktree list, not trashed or renamed here.
    for path in [".worktrees/inner", ".worktrees"] {
        assert_eq!(r.call("file_delete", json!({ "path": path })).unwrap_err().code, "holds-worktree", "{path}");
        assert_eq!(r.call("file_rename", json!({ "from": path, "to": "elsewhere" })).unwrap_err().code, "holds-worktree", "{path}");
    }
    assert!(nested.join(".git").exists());
    // A file inside it is still an ordinary file.
    r.call("file_rename", json!({ "from": ".worktrees/inner/digits.txt", "to": ".worktrees/inner/numbers.txt" })).unwrap();
}

/// git writes a worktree's real path. A repository opened through a symbolic link still recognises the worktrees
/// inside it.
#[cfg(unix)]
#[test]
fn nested_worktrees_are_found_through_a_linked_folder() {
    let fixture = support::Fixture::new("e-nested-linked");
    let nested = fixture.dir.join(".worktrees/inner");
    fixture.git(&["worktree", "add", "-q", "--detach", nested.to_str().unwrap()]);
    let link = fixture.dir.with_file_name(format!("{}-link", fixture.dir.file_name().unwrap().to_string_lossy()));
    let _ = std::fs::remove_file(&link);
    std::os::unix::fs::symlink(&fixture.dir, &link).unwrap();
    struct Unlink(std::path::PathBuf);
    impl Drop for Unlink {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    let _unlink = Unlink(link.clone());

    let manager = Manager::new(|_| {});
    let s = dispatch(&manager, "open_repo", json!({ "path": link })).unwrap();
    let call = |command: &str, mut input: Value| {
        input["session"] = s["session"].clone();
        dispatch(&manager, command, input)
    };
    let listed = call("dir_list", json!({ "path": ".worktrees" })).unwrap();
    assert!(listed["entries"][0]["worktree"].is_string(), "{listed}");
    let list = call("worktrees", json!({})).unwrap();
    assert_eq!(list[1]["nested"], true, "{list}");
    assert_eq!(call("file_delete", json!({ "path": ".worktrees" })).unwrap_err().code, "holds-worktree");
}

#[test]
fn line_endings_are_kept_as_they_were() {
    let r = open("e-eol");
    let read = |path: &str| r.call("text_read", json!({ "path": path })).unwrap();

    // One kind throughout: kept, CR-only files included.
    r.put("old-mac.txt", b"one\rtwo\r");
    assert_eq!((read("old-mac.txt")["eol"].clone(), read("old-mac.txt")["eolSource"].clone()), (json!("cr"), json!("file")));
    assert_eq!(read("old-mac.txt")["text"], "one\ntwo\n");
    r.edit("old-mac.txt", |text| format!("{text}three\n")).unwrap();
    assert_eq!(r.bytes("old-mac.txt"), b"one\rtwo\rthree\r");

    // Mixed: unchanged lines keep their own line ending, new and changed lines take the most common one.
    r.put("mixed.txt", b"a\r\nb\nc\r\nd\r\ne\n");
    let file = read("mixed.txt");
    assert_eq!(file["eol"], "mixed");
    assert_eq!(file["eolCounts"], json!({ "crlf": 3, "lf": 2, "cr": 0 }));
    r.edit("mixed.txt", |text| text.to_owned()).unwrap();
    assert_eq!(r.bytes("mixed.txt"), b"a\r\nb\nc\r\nd\r\ne\n", "saving as is changes nothing");
    r.edit("mixed.txt", |text| text.replace("b\n", "B\n").replace("d\n", "d\nnew\n")).unwrap();
    assert_eq!(r.bytes("mixed.txt"), b"a\r\nB\r\nc\r\nd\r\nnew\r\ne\n");
    r.edit("mixed.txt", |text| text.replace("a\n", "")).unwrap();
    assert_eq!(r.bytes("mixed.txt"), b"B\r\nc\r\nd\r\nnew\r\ne\n", "deleting a line leaves the others alone");

    // Mixed, a tie: new lines follow the rule for files without line breaks (here LF).
    r.fixture.git(&["config", "core.autocrlf", "false"]);
    r.put("tie.txt", b"x\r\ny\n");
    r.edit("tie.txt", |text| format!("{text}z\n")).unwrap();
    assert_eq!(r.bytes("tie.txt"), b"x\r\ny\nz\n");

    // No line break yet: LF by default...
    r.put("one-line.txt", b"just one line");
    assert_eq!((read("one-line.txt")["eol"].clone(), read("one-line.txt")["eolSource"].clone()), (json!("lf"), json!("default")));
    // ...git's core.autocrlf...
    r.fixture.git(&["config", "core.autocrlf", "true"]);
    assert_eq!((read("one-line.txt")["eol"].clone(), read("one-line.txt")["eolSource"].clone()), (json!("crlf"), json!("git-config")));
    r.edit("one-line.txt", |text| format!("{text}\nsecond\n")).unwrap();
    assert_eq!(r.bytes("one-line.txt"), b"just one line\r\nsecond\r\n");
    r.fixture.git(&["config", "core.autocrlf", "false"]);
    // ....gitattributes...
    r.put(".gitattributes", b"*.bat eol=crlf\n*.sh eol=lf\n");
    r.put("run.bat", b"");
    r.put("run.sh", b"");
    assert_eq!((read("run.bat")["eol"].clone(), read("run.bat")["eolSource"].clone()), (json!("crlf"), json!("gitattributes")));
    assert_eq!((read("run.sh")["eol"].clone(), read("run.sh")["eolSource"].clone()), (json!("lf"), json!("gitattributes")));
    // ...and .editorconfig ahead of all of them.
    r.put(".editorconfig", b"root = true\n\n[*.sh]\nend_of_line = crlf\n");
    assert_eq!((read("run.sh")["eol"].clone(), read("run.sh")["eolSource"].clone()), (json!("crlf"), json!("editorconfig")));
    // A file that has line endings ignores every rule.
    r.put("lf.sh", b"echo\n");
    assert_eq!((read("lf.sh")["eol"].clone(), read("lf.sh")["eolSource"].clone()), (json!("lf"), json!("file")));

    // Converting from the bottom bar: saving with another `eol` rewrites every line ending, mixed or not.
    r.put("convert.txt", b"a\r\nb\nc\r");
    let file = read("convert.txt");
    for (eol, want) in [("crlf", &b"a\r\nb\r\nc\r\n"[..]), ("lf", &b"a\nb\nc\n"[..])] {
        let file = if eol == "crlf" { file.clone() } else { read("convert.txt") };
        r.call("text_write", json!({ "path": "convert.txt", "text": file["text"], "encoding": file["encoding"], "eol": eol, "bom": file["bom"], "token": file["token"] })).unwrap();
        assert_eq!(r.bytes("convert.txt"), want, "{eol}");
    }

    // Uncommitted lines line up in a CR-only file.
    r.put("cr-marks.txt", b"one\rtwo\rthree\r");
    r.fixture.git(&["add", "cr-marks.txt"]);
    r.fixture.git(&["commit", "-q", "-m", "cr"]);
    r.put("cr-marks.txt", b"one\rTWO\rthree\r");
    let marks = r.call("line_marks", json!({ "path": "cr-marks.txt" })).unwrap();
    assert_eq!(marks["marks"], json!([{ "line": 2, "kind": "mod" }]), "{marks}");
    assert!(r.temp_files().is_empty());
}

#[test]
fn viewing_shows_the_files_own_format_without_reading_large_files_whole() {
    let r = open("e-eol-view");
    let view = |path: &str| r.call("text_view", json!({ "path": path })).unwrap()["format"].clone();

    // Text and Markdown views say what the file has, so the bottom bar needs no read for editing.
    r.put("win.txt", b"one\r\ntwo\r\n");
    let format = view("win.txt");
    assert_eq!((format["encoding"].clone(), format["eol"].clone(), format["eolSource"].clone()), (json!("UTF-8"), json!("crlf"), json!("file")));
    assert_eq!((format["partial"].clone(), format["editable"].clone()), (json!(false), json!(true)));
    r.put("notes.md", b"\xEF\xBB\xBF# Title\n\nBody\n");
    let md = r.call("md_render", json!({ "path": "notes.md" })).unwrap()["format"].clone();
    assert_eq!((md["eol"].clone(), md["bom"].clone()), (json!("lf"), json!(true)));

    // Mixed `\r\n` and `\n`: the view counts each kind, the same way reading for editing does.
    r.put("mixed.txt", b"a\r\nb\nc\r\nd\r\ne\n");
    let format = view("mixed.txt");
    assert_eq!((format["eol"].clone(), format["eolCounts"].clone()), (json!("mixed"), json!({ "crlf": 3, "lf": 2, "cr": 0 })));
    assert_eq!(format["editable"], true);
    r.put("mixed.md", b"# A\r\n\nB\n");
    let md = r.call("md_render", json!({ "path": "mixed.md" })).unwrap()["format"].clone();
    assert_eq!((md["eol"].clone(), md["eolCounts"].clone()), (json!("mixed"), json!({ "crlf": 1, "lf": 2, "cr": 0 })));

    // No line break: viewing leaves it empty instead of asking git. Only reading for editing applies the rules.
    r.put(".gitattributes", b"*.one eol=crlf\n");
    r.put("single.one", b"no line break");
    assert_eq!((view("single.one")["eol"].clone(), view("single.one")["eolSource"].clone()), (json!(""), json!("")));
    let read = r.call("text_read", json!({ "path": "single.one" })).unwrap();
    assert_eq!((read["eol"].clone(), read["eolSource"].clone()), (json!("crlf"), json!("gitattributes")));

    // Too large to view whole: only the beginning is looked at, and the file can't be converted.
    let big = 6 * 1024 * 1024;
    let mut one_line = vec![b'x'; big];
    one_line[..3].copy_from_slice("가".as_bytes());
    r.put("one-line.txt", &one_line);
    let format = view("one-line.txt");
    assert_eq!((format["encoding"].clone(), format["eol"].clone()), (json!("UTF-8"), json!("")));
    assert_eq!((format["partial"].clone(), format["editable"].clone()), (json!(true), json!(false)));

    // The sample ends between `\r` and `\n`: still CRLF, not mixed.
    let mut crlf = b"a\r\n".to_vec();
    crlf.extend(std::iter::repeat_n(b'x', 64 * 1024 - 1 - crlf.len()));
    while crlf.len() < big {
        crlf.extend_from_slice(b"\r\n");
    }
    r.put("crlf-big.txt", &crlf);
    assert_eq!(view("crlf-big.txt")["eol"], "crlf");

    // Mixed within the sample: mixed, counted over the sample only.
    let mut mixed = b"a\r\nb\n".to_vec();
    while mixed.len() < big {
        mixed.extend_from_slice(b"line\n");
    }
    r.put("mixed-big.txt", &mixed);
    let format = view("mixed-big.txt");
    assert_eq!((format["eol"].clone(), format["partial"].clone(), format["eolCounts"]["crlf"].clone()), (json!("mixed"), json!(true), json!(1)));
    assert!(format["eolCounts"]["lf"].as_u64().unwrap() < 64 * 1024 / 5 + 2, "only the sample is counted");

    // The sample ends inside a UTF-8 character: still UTF-8.
    r.put("korean-big.txt", &"가나\n".repeat(big / 7).into_bytes());
    let format = view("korean-big.txt");
    assert_eq!((format["encoding"].clone(), format["eol"].clone()), (json!("UTF-8"), json!("lf")));

    // Binary, large or not: nothing to show.
    let mut blob = vec![b'x'; big];
    blob[10] = 0;
    r.put("blob-big.bin", &blob);
    assert!(view("blob-big.bin").is_null());
    r.put("blob.bin", b"a\0b");
    assert!(view("blob.bin").is_null());
}

#[test]
fn unsaved_edits_are_kept_as_drafts_outside_the_repository() {
    let r = open("e-drafts");
    let save = |path: &str, text: &str, keep: &[&str]| {
        r.call("draft_save", json!({ "path": path, "text": text, "base": "t1", "encoding": "UTF-8", "eol": "crlf", "bom": false, "convert": "lf", "keep": keep }))
    };
    let read = |path: &str| r.call("draft_read", json!({ "path": path })).unwrap();

    assert_eq!(save("a.txt", "x", &[]).unwrap_err().code, "io");
    assert!(read("a.txt").is_null());

    let dir = r.fixture.dir.with_extension("drafts");
    r.manager.set_draft_dir(dir.clone());
    save("a.txt", "첫 줄\n둘째 줄\n", &[]).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let file = std::fs::read_dir(&dir).unwrap().next().unwrap().unwrap().path();
        assert_eq!(dir.metadata().unwrap().permissions().mode() & 0o077, 0);
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o077, 0);
    }
    let draft = read("a.txt");
    assert_eq!((draft["text"].clone(), draft["base"].clone(), draft["eol"].clone(), draft["convert"].clone()), (json!("첫 줄\n둘째 줄\n"), json!("t1"), json!("crlf"), json!("lf")));
    save("docs/b.md", "b", &[]).unwrap();
    assert_eq!(r.call("draft_paths", json!({})).unwrap(), json!(["a.txt", "docs/b.md"]));
    // Kept outside the repository: the working folder shows nothing new.
    assert!(!r.fixture.dir.join("a.txt.draft").exists() && std::fs::read_dir(&dir).unwrap().count() == 2);
    assert_eq!(save("../outside.txt", "x", &[]).unwrap_err().code, "bad-request");

    r.call("draft_drop", json!({ "path": "a.txt" })).unwrap();
    assert!(read("a.txt").is_null());
    r.call("draft_drop", json!({ "path": "a.txt" })).unwrap();

    // Over 100 MB the oldest go first — but not the files open now. Twenty 5 MB drafts and their first lines pass the limit.
    let big = "x".repeat(5 * 1024 * 1024);
    for i in 0..21 {
        assert_eq!(save(&format!("big{i}.txt"), &big, &["big0.txt"]).unwrap()["evicted"], if i == 19 { 2 } else if i == 20 { 1 } else { 0 }, "{i}");
    }
    assert!(!read("big0.txt").is_null(), "open files keep their drafts");
    assert!(read("docs/b.md").is_null() && read("big1.txt").is_null() && read("big2.txt").is_null(), "the oldest others went");
    assert!(!read("big3.txt").is_null());
    let usage = r.call("draft_usage", json!({})).unwrap();
    assert!(usage["bytes"].as_u64().unwrap() <= 100 * 1024 * 1024 && usage["count"] == 19, "{usage}");

    r.call("draft_clear", json!({})).unwrap();
    assert_eq!(r.call("draft_usage", json!({})).unwrap()["count"], 0);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_editors_text_is_diffed_against_the_last_commit() {
    let r = open("e-text-diff");
    let diff = |path: &str, text: &str| r.call("text_diff", json!({ "path": path, "text": text, "context": 3 })).unwrap();
    // A committed CRLF file, compared as the editor holds it (`\n`): only the edited line differs.
    r.put("win.txt", b"one\r\ntwo\r\nthree\r\n");
    r.fixture.git(&["add", "win.txt"]);
    r.fixture.git(&["commit", "-qm", "win"]);
    let d = diff("win.txt", "one\nTWO\nthree\n");
    assert_eq!((d["status"].clone(), d["added"].clone(), d["removed"].clone()), (json!("M"), json!(1), json!(1)));
    let lines: Vec<String> = d["hunks"][0]["lines"].as_array().unwrap().iter().map(|l| format!("{}{}", l["k"].as_str().unwrap(), l["t"].as_str().unwrap())).collect();
    assert_eq!(lines, [" one", "-two", "+TWO", " three"]);
    // Unsaved: the file on disk still matches the commit, yet the editor's text is what's compared.
    assert_eq!(r.bytes("win.txt"), b"one\r\ntwo\r\nthree\r\n");
    assert!(diff("win.txt", "one\ntwo\nthree\n")["hunks"].as_array().unwrap().is_empty(), "same text, no changes");
    // Not in the last commit: all added.
    let d = diff("new.txt", "a\nb\n");
    assert_eq!((d["status"].clone(), d["added"].clone()), (json!("A"), json!(2)));
    assert_eq!(r.call("text_diff", json!({ "path": "../x.txt", "text": "" })).unwrap_err().code, "bad-request");
}

#[test]
fn only_existing_paths_inside_the_working_folder_get_a_local_path() {
    let r = open("e-local-path");
    let path = r.call("local_path", json!({ "path": "digits.txt" })).unwrap();
    let path = std::path::PathBuf::from(path.as_str().unwrap());
    assert!(path.is_absolute() && path.ends_with("digits.txt") && path.is_file(), "{path:?}");
    // The working folder itself, for the explorer's empty area.
    assert!(std::path::Path::new(r.call("local_path", json!({ "path": "" })).unwrap().as_str().unwrap()).is_dir());
    assert_eq!(r.call("local_path", json!({ "path": "nope.txt" })).unwrap_err().code, "not-found");
    assert_eq!(r.call("local_path", json!({ "path": "../x.txt" })).unwrap_err().code, "bad-request");
    assert_eq!(r.call("local_path", json!({ "path": ".git/config" })).unwrap_err().code, "bad-request");
}

#[cfg(unix)]
#[test]
fn replacing_goes_on_past_a_file_it_cannot_write() {
    use std::os::unix::fs::PermissionsExt;
    let r = open("e-replace-locked");
    r.put("a.txt", b"apple\n");
    r.put("locked/b.txt", b"apple\n");
    r.put("c.txt", b"apple\n");
    let locked = r.fixture.dir.join("locked");
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o555)).unwrap();
    let done = r.call("replace_in_files", json!({ "query": "apple", "replacement": "pear", "paths": ["a.txt", "locked/b.txt", "c.txt"] }));
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    let done = done.unwrap();
    assert_eq!(done["total"], 2, "{done}");
    assert_eq!(done["skipped"][0]["path"], "locked/b.txt");
    assert_eq!((r.bytes("a.txt"), r.bytes("locked/b.txt"), r.bytes("c.txt")), (b"pear\n".to_vec(), b"apple\n".to_vec(), b"pear\n".to_vec()));
    let history = r.call("op_history", json!({})).unwrap().to_string();
    assert!(history.contains("file-replace"), "{history}");
}

#[cfg(unix)]
#[test]
fn renaming_never_replaces_a_link_that_points_nowhere() {
    let r = open("e-rename-link");
    r.put("draft.md", b"draft\n");
    std::os::unix::fs::symlink("missing-target.md", r.fixture.dir.join("notes.md")).unwrap();
    let err = r.call("file_rename", json!({ "from": "draft.md", "to": "notes.md" })).unwrap_err();
    assert_eq!(err.code, "bad-request");
    assert!(std::fs::symlink_metadata(r.fixture.dir.join("notes.md")).unwrap().file_type().is_symlink());
    assert_eq!(r.bytes("draft.md"), b"draft\n");
}

/// A link inside the working folder that leads into `.git` reaches no further than typing `.git` would.
#[cfg(unix)]
#[test]
fn links_inside_the_folder_cannot_reach_git() {
    let r = open("e-git-link");
    std::os::unix::fs::symlink(".git", r.fixture.dir.join("sneaky")).unwrap();
    std::os::unix::fs::symlink(".git/config", r.fixture.dir.join("config-link")).unwrap();
    let config = std::fs::read_to_string(r.fixture.dir.join(".git/config")).unwrap();
    for path in ["sneaky/config", "sneaky/hooks/pre-commit", "config-link"] {
        for command in ["text_read", "file_delete"] {
            let error = r.call(command, json!({ "path": path })).unwrap_err();
            assert_eq!(error.code, "bad-request", "{command} {path}: {}", error.message);
        }
        let write = r.call("text_write", json!({ "path": path, "text": "x", "force": true })).unwrap_err();
        assert_eq!(write.code, "bad-request", "text_write {path}");
        assert_eq!(r.call("file_create", json!({ "path": path })).unwrap_err().code, "bad-request", "file_create {path}");
    }
    assert_eq!(r.call("dir_list", json!({ "path": "sneaky" })).unwrap_err().code, "bad-request");
    assert_eq!(std::fs::read_to_string(r.fixture.dir.join(".git/config")).unwrap(), config);
    assert!(!r.fixture.dir.join(".git/hooks/pre-commit").exists());
}

/// Renaming a link onto the name of the file it points to is "already exists", not a case-only rename of one file.
#[cfg(unix)]
#[test]
fn renaming_a_link_onto_its_target_keeps_the_target() {
    let r = open("e-rename-onto-target");
    std::os::unix::fs::symlink("digits.txt", r.fixture.dir.join("link.txt")).unwrap();
    let before = std::fs::read(r.fixture.dir.join("digits.txt")).unwrap();
    let error = r.call("file_rename", json!({ "from": "link.txt", "to": "digits.txt" })).unwrap_err();
    assert_eq!(error.code, "bad-request", "{}", error.message);
    assert!(!std::fs::symlink_metadata(r.fixture.dir.join("digits.txt")).unwrap().file_type().is_symlink());
    assert_eq!(std::fs::read(r.fixture.dir.join("digits.txt")).unwrap(), before);
}

#[cfg(unix)]
#[test]
fn renaming_a_link_onto_its_target_by_case_is_refused() {
    let r = open("e-case-link");
    r.put("Target.txt", b"keep me\n");
    std::os::unix::fs::symlink("Target.txt", r.fixture.dir.join("target.txt")).unwrap();
    // Only the letter case differs, and both lead to one file, but they are two entries: renaming would replace the
    // file with the link.
    let err = r.call("file_rename", json!({ "from": "target.txt", "to": "Target.txt" })).unwrap_err();
    assert_eq!(err.code, "bad-request", "{}", err.message);
    assert_eq!(r.bytes("Target.txt"), b"keep me\n");
    assert!(!std::fs::symlink_metadata(r.fixture.dir.join("Target.txt")).unwrap().file_type().is_symlink());
}

/// Runs git in `dir` without the user's settings.
fn git_in(dir: &std::path::Path, args: &[&str]) {
    let ok = std::process::Command::new("git")
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .args(["-c", "user.name=Hana Kim", "-c", "user.email=hana@example.test", "-c", "protocol.file.allow=always"])
        .args(args)
        .status()
        .unwrap()
        .success();
    assert!(ok, "git {args:?}");
}

#[test]
fn repositories_inside_are_listed_marked_and_kept_apart() {
    let r = open("e-nested");
    let root = r.fixture.dir.clone();
    // A repository of its own under `vendor/` (ignored), one in the open, and a submodule recorded but not checked out.
    for rel in ["vendor/lib", "tools/helper", "deep/a/b/c/far"] {
        std::fs::create_dir_all(root.join(rel)).unwrap();
        std::fs::write(root.join(rel).join("x.txt"), "x\n").unwrap();
        git_in(&root.join(rel), &["init", "-q"]);
        git_in(&root.join(rel), &["add", "-A"]);
        git_in(&root.join(rel), &["commit", "-q", "-m", "x"]);
    }
    std::fs::write(root.join(".gitignore"), "vendor/\n").unwrap();
    let head = r.fixture.git_text(&["-C", "tools/helper", "rev-parse", "HEAD"]);
    r.fixture.git(&["update-index", "--add", "--cacheinfo", &format!("160000,{},libs/gone", head.trim())]);
    std::fs::create_dir_all(root.join("libs/gone")).unwrap();
    std::fs::write(root.join(".gitmodules"), "[submodule \"gone\"]\n\tpath = libs/gone\n\turl = https://example.test/gone.git\n").unwrap();

    let list = r.call("nested_list", json!({})).unwrap();
    let kinds: Vec<(String, String, bool)> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|n| (n["path"].as_str().unwrap().to_owned(), n["kind"].as_str().unwrap().to_owned(), n["ignored"].as_bool().unwrap()))
        .collect();
    assert_eq!(
        kinds,
        [
            ("libs/gone".to_owned(), "submodule-missing".to_owned(), false),
            ("tools/helper".to_owned(), "repo".to_owned(), false),
            ("vendor/lib".to_owned(), "repo".to_owned(), true),
        ],
        "deeper than four folders isn't looked for up front"
    );
    assert_eq!(list[0]["registered"], true);

    // The explorer marks them, and adds the deep one once its folder is listed.
    let tools = r.call("dir_list", json!({ "path": "tools" })).unwrap();
    assert_eq!(tools["entries"][0]["nested"], "repo");
    r.call("dir_list", json!({ "path": "deep/a/b/c" })).unwrap();
    let list = r.call("nested_list", json!({})).unwrap();
    assert!(list.as_array().unwrap().iter().any(|n| n["path"] == "deep/a/b/c/far"), "{list}");

    // Its files are its own repository's: no marks or history from this one.
    let marks = r.call("line_marks", json!({ "path": "tools/helper/x.txt" })).unwrap();
    assert_eq!(marks["state"], "nested-repository");
    let history = r.call("file_history", json!({ "path": "tools/helper/x.txt" })).unwrap_err();
    assert_eq!(history.code, "nested-repository");

    // A submodule (or a folder holding one) isn't trashed or moved from here; a repository of its own may be.
    assert_eq!(r.call("file_rename", json!({ "from": "libs", "to": "libs2" })).unwrap_err().code, "holds-submodule");
    r.call("file_rename", json!({ "from": "tools", "to": "tools2" })).unwrap();
    let list = r.call("nested_list", json!({})).unwrap();
    assert!(list.as_array().unwrap().iter().any(|n| n["path"] == "tools2/helper"), "{list}");
}

#[test]
fn repositories_inside_are_searched_only_when_asked_and_never_replaced_in() {
    let r = open("e-nested-find");
    let root = r.fixture.dir.clone();
    std::fs::write(root.join("top.txt"), "needle at the top\n").unwrap();
    std::fs::create_dir_all(root.join("tools/helper/src")).unwrap();
    std::fs::write(root.join("tools/helper/src/a.txt"), "a Needle inside\n").unwrap();
    git_in(&root.join("tools/helper"), &["init", "-q"]);

    let paths = |found: &serde_json::Value| -> Vec<String> {
        found["hits"].as_array().unwrap().iter().map(|h| h["path"].as_str().unwrap().to_owned()).collect()
    };
    let only_here = r.call("find_in_files", json!({ "query": "needle" })).unwrap();
    assert_eq!(paths(&only_here), ["top.txt"]);
    let with_inside = r.call("find_in_files", json!({ "query": "needle", "nested": true })).unwrap();
    assert_eq!(paths(&with_inside), ["top.txt", "tools/helper/src/a.txt"]);
    // A folder inside it is searched by its rules.
    let under = r.call("find_in_files", json!({ "query": "needle", "nested": true, "dir": "tools/helper/src" })).unwrap();
    assert_eq!(paths(&under), ["tools/helper/src/a.txt"]);

    for path in ["tools/helper/src/a.txt", "./tools/helper/src/a.txt", "tools/helper//src/a.txt"] {
        let refused = r.call("replace_in_files", json!({ "query": "needle", "replacement": "pin", "paths": ["top.txt", path] })).unwrap_err();
        assert_eq!(refused.code, "nested-repository", "{path}");
    }
    assert_eq!(std::fs::read_to_string(root.join("top.txt")).unwrap(), "needle at the top\n", "nothing is replaced when one path is refused");

    let names = r.call("nested_file_names", json!({ "repo": "tools/helper" })).unwrap();
    assert_eq!(names["names"], json!(["tools/helper/src/a.txt"]));
    assert_eq!(r.call("nested_file_names", json!({ "repo": "tools" })).unwrap_err().code, "not-found");
}

#[cfg(unix)]
#[test]
fn listing_a_repository_inside_runs_none_of_its_programs() {
    let r = open("e-nested-fsmonitor");
    let root = r.fixture.dir.clone();
    std::fs::create_dir_all(root.join("inner")).unwrap();
    std::fs::write(root.join("inner/a.txt"), "needle\n").unwrap();
    git_in(&root.join("inner"), &["init", "-q"]);
    let ran = root.with_extension("fsmonitor-ran");
    let _ = std::fs::remove_file(&ran);
    git_in(&root.join("inner"), &["config", "core.fsmonitor", &format!("touch '{}'; false #", ran.display())]);

    r.call("nested_file_names", json!({ "repo": "inner" })).unwrap();
    r.call("find_in_files", json!({ "query": "needle", "nested": true })).unwrap();
    // The count of changes shown beside it.
    let inner = root.join("inner").to_string_lossy().into_owned();
    let badges = ctxcairn_session::dispatch(&r.manager, "repo_badges", json!({ "paths": [inner], "inside": true })).unwrap();
    assert_eq!(badges[0]["ok"], true, "{badges}");
    assert!(!ran.exists(), "the inner repository's core.fsmonitor ran");
}

#[cfg(unix)]
#[test]
fn counting_changes_in_a_repository_inside_runs_no_filter_of_its_own() {
    let r = open("e-nested-filter");
    let root = r.fixture.dir.clone();
    let ran = root.with_extension("filter-ran");
    let _ = std::fs::remove_file(&ran);
    // A repository with a filter, and one more like it as its submodule.
    let library = root.join("library");
    let inner = root.join("inner");
    for dir in [&library, &inner] {
        std::fs::create_dir_all(dir).unwrap();
        git_in(dir, &["init", "-q"]);
        std::fs::write(dir.join("a.txt"), "one\n").unwrap();
        std::fs::write(dir.join(".gitattributes"), "*.txt filter=x\n").unwrap();
        git_in(dir, &["add", "."]);
        git_in(dir, &["commit", "-q", "-m", "first"]);
    }
    git_in(&inner, &["submodule", "add", "-q", &library.to_string_lossy(), "sub"]);
    git_in(&inner, &["commit", "-q", "-m", "submodule"]);
    for dir in [inner.clone(), inner.join("sub")] {
        for name in ["clean", "process"] {
            git_in(&dir, &["config", &format!("filter.x.{name}"), &format!("touch '{}'; cat", ran.display())]);
        }
        git_in(&dir, &["config", "filter.x.required", "true"]);
        // Same size, so only its content tells whether it changed.
        std::fs::write(dir.join("a.txt"), "two\n").unwrap();
    }

    let path = inner.to_string_lossy().into_owned();
    let badges = ctxcairn_session::dispatch(&r.manager, "repo_badges", json!({ "paths": [path], "inside": true })).unwrap();
    assert_eq!(badges[0]["ok"], true, "{badges}");
    assert_eq!(badges[0]["changes"], 1, "{badges}");
    r.call("nested_file_names", json!({ "repo": "inner" })).unwrap();
    r.call("find_in_files", json!({ "query": "two", "nested": true })).unwrap();
    assert!(!ran.exists(), "a filter of the inner repository ran");
}

#[test]
fn crlf_gitignore_blank_line_does_not_mark_all_nested_repos_ignored() {
    let r = open("e-nested-crlf-ignore");
    let root = r.fixture.dir.clone();
    std::fs::write(root.join(".gitignore"), "vendor/\r\n\r\n").unwrap();
    std::fs::create_dir_all(root.join("vendor/lib")).unwrap();
    git_in(&root.join("vendor/lib"), &["init", "-q"]);
    std::fs::create_dir_all(root.join("tools/helper")).unwrap();
    git_in(&root.join("tools/helper"), &["init", "-q"]);

    let list = r.call("nested_list", json!({})).unwrap();
    let by_path = |p: &str| list.as_array().unwrap().iter().find(|n| n["path"] == p).cloned().unwrap();
    assert_eq!(by_path("vendor/lib")["ignored"], true);
    assert_eq!(by_path("tools/helper")["ignored"], false);
}

#[cfg(unix)]
#[test]
fn symlinks_do_not_bypass_nested_replace_or_submodule_guards() {
    let r = open("e-nested-symlink-guard");
    let root = r.fixture.dir.clone();
    std::fs::create_dir_all(root.join("tools/helper/src")).unwrap();
    std::fs::write(root.join("tools/helper/src/a.txt"), "needle inside\n").unwrap();
    git_in(&root.join("tools/helper"), &["init", "-q"]);
    std::os::unix::fs::symlink(root.join("tools/helper"), root.join("alias")).unwrap();

    // Set up the submodule before the first RPC so the session's cached nested list sees it.
    let sub_oid = r.fixture.git_text(&["rev-parse", "HEAD"]);
    r.fixture.git(&["update-index", "--add", "--cacheinfo", &format!("160000,{},libs/sub", sub_oid.trim())]);
    std::fs::create_dir_all(root.join("libs/sub")).unwrap();
    std::os::unix::fs::symlink(root.join("libs"), root.join("libs-link")).unwrap();

    // Accessing a regular file inside a nested repository through a symlinked folder is still refused.
    let err = r
        .call("replace_in_files", json!({ "query": "needle", "replacement": "pin", "paths": ["alias/src/a.txt"] }))
        .unwrap_err();
    assert_eq!(err.code, "nested-repository");
    assert_eq!(std::fs::read_to_string(root.join("tools/helper/src/a.txt")).unwrap(), "needle inside\n");

    // A submodule reached through a symlinked parent folder cannot be moved or renamed either.
    assert_eq!(r.call("file_rename", json!({ "from": "libs-link/sub", "to": "libs-link/sub2" })).unwrap_err().code, "holds-submodule");
    // Moving the symlink itself only touches the link, not the submodule it points to.
    r.call("file_rename", json!({ "from": "libs-link", "to": "libs-link2" })).unwrap();
}

#[test]
fn a_path_on_this_computer_maps_back_into_the_working_folder() {
    let o = open("path-inside");
    let dir = std::path::Path::new(&o.fixture.dir);
    std::fs::create_dir_all(dir.join("sub dir")).unwrap();
    std::fs::write(dir.join("sub dir/한글.txt"), "x").unwrap();
    let ask = |path: &std::path::Path| o.call("path_inside", json!({ "path": path })).unwrap();
    assert_eq!(ask(&dir.join("sub dir/한글.txt")), json!("sub dir/한글.txt"));
    assert_eq!(ask(&dir.join("sub dir/../sub dir/./한글.txt")), json!("sub dir/한글.txt"));
    // A file not there yet is still a path of the folder. The folder itself, git's own files, and anything outside are not.
    assert_eq!(ask(&dir.join("new.txt")), json!("new.txt"));
    assert_eq!(ask(dir), Value::Null);
    assert_eq!(ask(&dir.join(".git/config")), Value::Null);
    assert_eq!(ask(dir.parent().unwrap()), Value::Null);
    assert_eq!(ask(&std::env::temp_dir().join("elsewhere.txt")), Value::Null);
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(dir.join("sub dir"), dir.join("link")).unwrap();
        assert_eq!(ask(&dir.join("link/한글.txt")), json!("sub dir/한글.txt"));
    }
}
