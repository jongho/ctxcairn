//! Patches: what a diff shows, written out as a patch, and patches applied to the working folder, the index, or as
//! commits.
//!
//! Patches are made and applied by git itself (`format-patch`, `diff`, `apply`, `am`), so they are what any git takes.
//! A commit is written in mail form (`format-patch`), keeping its author, date, and message, so applying it can make
//! the same commit again; a file of a commit, or changes not committed, as a plain diff.

use std::path::Path;

use ctxcairn_write::Git;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

use crate::api::{Api, ApiError, git as git_error, json};
use crate::merge::idle;
use crate::session::Session;
use crate::work::{Before, read_status, record, runner};

/// The tree with nothing in it: the old side of a commit without a parent.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
/// A patch read from a file larger than this is refused.
const MAX_PATCH: u64 = 64 * 1024 * 1024;

/// What a patch is made of: a commit (or one of its files), or changes not committed yet.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PatchOf {
    Commit {
        id: String,
        #[serde(default)]
        path: Option<String>,
    },
    Work {
        staged: bool,
        /// Only these files. Empty: all of them.
        #[serde(default)]
        paths: Vec<String>,
    },
}

#[derive(Deserialize)]
pub struct MakeIn {
    of: PatchOf,
}

#[derive(Deserialize)]
pub struct SaveIn {
    of: PatchOf,
    /// The file to write, chosen by the user.
    to: String,
}

#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PatchText {
    pub text: String,
    /// A file name to suggest when saving.
    pub name: String,
    /// False when the patch isn't UTF-8 text throughout, so the text differs from it: save it to a file instead.
    pub exact: bool,
}

/// Makes the patch, with a name for its file.
fn make(git: &Git, of: &PatchOf) -> Api<(Vec<u8>, String)> {
    let out = match of {
        PatchOf::Commit { id, path } => commit_patch(git, id, path.as_deref())?,
        PatchOf::Work { staged, paths } => work_patch(git, *staged, paths)?,
    };
    if out.0.is_empty() {
        return Err(ApiError::new("bad-request", "there are no changes to write as a patch"));
    }
    Ok(out)
}

/// Diff options that keep a patch in the form `git apply` and `git am` take, whatever the user's git config says:
/// `a/` and `b/` prefixes (not `diff.noprefix` or `diff.mnemonicPrefix`), whole-repository paths (not `diff.relative`),
/// git's own diff (not `diff.external`), and no color codes.
const PATCH_FORM: &[&str] = &["--no-ext-diff", "--no-color", "--no-relative", "--src-prefix=a/", "--dst-prefix=b/"];

/// A path as a pathspec that means that path alone: `a[1].txt` would otherwise also match `a1.txt`.
fn literal(path: &str) -> String {
    format!(":(literal){path}")
}

fn text(git: &Git, args: &[&str]) -> Api<String> {
    Ok(String::from_utf8_lossy(&git.run(args, None).map_err(git_error)?.stdout).trim().to_owned())
}

fn commit_patch(git: &Git, id: &str, path: Option<&str>) -> Api<(Vec<u8>, String)> {
    if id.starts_with('-') {
        return Err(ApiError::new("bad-request", "not a commit"));
    }
    let full = text(git, &["rev-parse", "--verify", "--quiet", &format!("{id}^{{commit}}")])
        .map_err(|_| ApiError::new("not-found", format!("no such commit: {id}")))?;
    let line = text(git, &["rev-list", "--parents", "-n", "1", &full])?;
    let parents: Vec<&str> = line.split_whitespace().skip(1).collect();
    let short = &full[..full.len().min(8)];
    // The whole of a commit with one parent (or none) in mail form, which `git am` makes into the same commit again.
    // A merge has no such form: its changes against the first parent, as the screen shows them.
    if path.is_none() && parents.len() <= 1 {
        let mut args = vec!["format-patch", "-1", "--stdout", "--binary", "-M"];
        args.extend_from_slice(PATCH_FORM);
        if parents.is_empty() {
            args.push("--root");
        }
        args.push(&full);
        let out = git.run(&args, None).map_err(git_error)?.stdout;
        let subject = text(git, &["log", "-1", "--format=%s", &full])?;
        return Ok((out, format!("0001-{}.patch", slug(&subject).unwrap_or_else(|| short.to_owned()))));
    }
    let base = parents.first().copied().unwrap_or(EMPTY_TREE);
    let spec = path.map(literal);
    let mut args = vec!["diff", "--binary", "-M"];
    args.extend_from_slice(PATCH_FORM);
    args.extend([base, &full, "--"]);
    if let Some(spec) = &spec {
        args.push(spec);
    }
    let out = git.run(&args, None).map_err(git_error)?.stdout;
    let name = match path {
        Some(path) => format!("{short}-{}.patch", file_name(path)),
        None => format!("{short}.patch"),
    };
    Ok((out, name))
}

fn work_patch(git: &Git, staged: bool, paths: &[String]) -> Api<(Vec<u8>, String)> {
    let specs: Vec<String> = paths.iter().map(|p| literal(p)).collect();
    let mut args = vec!["diff", "--binary", "-M"];
    args.extend_from_slice(PATCH_FORM);
    if staged {
        args.push("--cached");
    }
    args.push("--");
    args.extend(specs.iter().map(String::as_str));
    let mut out = git.run(&args, None).map_err(git_error)?.stdout;
    if !staged {
        // Files git doesn't track yet show as changes too, but `git diff` leaves them out: each is written as new.
        let mut args = vec!["ls-files", "-z", "--others", "--exclude-standard", "--"];
        args.extend(specs.iter().map(String::as_str));
        let listed = git.run(&args, None).map_err(git_error)?.stdout;
        for new in listed.split(|b| *b == 0).filter(|p| !p.is_empty()) {
            let new = String::from_utf8_lossy(new).into_owned();
            // A repository of its own inside is listed as a folder. It has no patch.
            if new.ends_with('/') {
                continue;
            }
            let mut args = vec!["diff", "--no-index", "--binary"];
            args.extend_from_slice(PATCH_FORM);
            args.extend(["--", "/dev/null", &new]);
            // Exit 1 means "there are differences", which there always are.
            match git.run_raw(&args, None) {
                Ok((Some(0 | 1), part)) => out.extend_from_slice(&part.stdout),
                Ok((_, part)) => return Err(ApiError::new("git", part.stderr)),
                Err(e) => return Err(git_error(e)),
            }
        }
    }
    let name = match paths {
        [one] => format!("{}.patch", file_name(one)),
        _ if staged => "staged.patch".to_owned(),
        _ => "changes.patch".to_owned(),
    };
    Ok((out, name))
}

fn file_name(path: &str) -> String {
    let name = path.trim_end_matches('/').rsplit('/').next().unwrap_or(path);
    slug(name).unwrap_or_else(|| "file".to_owned())
}

/// A subject or name made fit for a file name, as `format-patch` does: letters, digits, `.` and `_` kept, the rest
/// turned into single dashes.
fn slug(text: &str) -> Option<String> {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_alphanumeric() || c == '.' || c == '_' {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
        if out.chars().count() >= 52 {
            break;
        }
    }
    let out = out.trim_matches(|c| c == '-' || c == '.').to_owned();
    (!out.is_empty()).then_some(out)
}

pub fn patch_text(session: &Session, input: MakeIn) -> Api<Value> {
    let (bytes, name) = make(runner(session)?, &input.of)?;
    let (text, exact) = match String::from_utf8(bytes) {
        Ok(text) => (text, true),
        Err(e) => (String::from_utf8_lossy(e.as_bytes()).into_owned(), false),
    };
    json(PatchText { text, name, exact })
}

pub fn patch_save(session: &Session, input: SaveIn) -> Api<Value> {
    let to = Path::new(&input.to);
    // Only a patch is written here, so this can't be used to write anything else anywhere.
    let ext = to.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
    if !matches!(ext.as_deref(), Some("patch" | "diff")) {
        return Err(ApiError::new("bad-request", "a patch file name must end in .patch or .diff"));
    }
    let (bytes, _) = make(runner(session)?, &input.of)?;
    std::fs::write(to, bytes).map_err(|e| ApiError::new("io", format!("{}: {e}", input.to)))?;
    Ok(Value::Null)
}

/// Where a patch to apply comes from: text (pasted or copied), or a file.
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Source {
    text: Option<String>,
    file: Option<String>,
}

impl Source {
    fn bytes(&self) -> Api<Vec<u8>> {
        if let Some(file) = &self.file {
            let size = std::fs::metadata(file).map_err(|e| ApiError::new("not-found", format!("{file}: {e}")))?.len();
            if size > MAX_PATCH {
                return Err(ApiError::new("too-large", format!("{file}: the patch is too large ({size} bytes)")));
            }
            return std::fs::read(file).map_err(|e| ApiError::new("io", format!("{file}: {e}")));
        }
        match &self.text {
            Some(text) if !text.trim().is_empty() => Ok(text.clone().into_bytes()),
            _ => Err(ApiError::new("bad-request", "the patch is empty")),
        }
    }
}

#[derive(Deserialize)]
pub struct InspectIn {
    source: Source,
}

#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PatchFile {
    pub path: String,
    /// For a rename, the path before.
    pub old_path: Option<String>,
    /// Lines added and removed. `None` for a binary file.
    pub added: Option<u32>,
    pub removed: Option<u32>,
}

#[derive(Debug, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PatchInfo {
    pub files: Vec<PatchFile>,
    /// Subjects of the commits, for a patch in mail form (`format-patch`). Empty for a plain diff, which can't be
    /// made into commits.
    pub commits: Vec<String>,
    /// Why it doesn't apply to the working folder, if it doesn't.
    pub work_error: Option<String>,
    /// Why it doesn't apply to the working folder and the index together, if it doesn't.
    pub index_error: Option<String>,
    /// It doesn't apply, but its reverse does: the changes are already here.
    pub applied: bool,
    pub token: String,
}

/// The first lines of what git said, enough to show.
fn said(e: ctxcairn_write::GitError) -> String {
    let text = match e {
        ctxcairn_write::GitError::Failed { output, .. } => output,
        other => other.to_string(),
    };
    text.lines().filter(|l| !l.trim().is_empty()).take(6).collect::<Vec<_>>().join("\n")
}

/// The files a patch changes, from `git apply --numstat -z`.
fn files(git: &Git, bytes: &[u8]) -> Api<Vec<PatchFile>> {
    let out = git
        .run(&["apply", "--numstat", "-z", "-"], Some(bytes))
        .map_err(|e| ApiError::new("bad-request", format!("not a patch git can read:\n{}", said(e))))?
        .stdout;
    let mut parts = out.split(|b| *b == 0).map(|p| String::from_utf8_lossy(p).into_owned());
    let mut list = Vec::new();
    while let Some(head) = parts.next() {
        let mut cols = head.splitn(3, '\t');
        let (Some(added), Some(removed), Some(path)) = (cols.next(), cols.next(), cols.next()) else { continue };
        // A rename leaves the path empty and gives the old and new paths after it.
        let (path, old_path) = if path.is_empty() {
            let old = parts.next().unwrap_or_default();
            (parts.next().unwrap_or_default(), Some(old))
        } else {
            (path.to_owned(), None)
        };
        list.push(PatchFile { path, old_path, added: added.parse().ok(), removed: removed.parse().ok() });
    }
    if list.is_empty() {
        return Err(ApiError::new("bad-request", "the text holds no changes git can read as a patch"));
    }
    Ok(list)
}

/// Subjects of the commits in a patch in mail form: each starts with a `From <id>` line and has a `Subject:`, which
/// may go on over several lines and be encoded (`=?UTF-8?q?…?=`), as `format-patch` writes one that isn't ASCII.
fn commits(bytes: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(bytes);
    let mut subjects = Vec::new();
    let mut open = false;
    let mut subject: Option<String> = None;
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if let Some(s) = subject.as_mut() {
            if line.starts_with([' ', '\t']) {
                s.push_str(line);
                continue;
            }
            subjects.push(decode_header(&subject.take().unwrap_or_default()));
        }
        if let Some(rest) = line.strip_prefix("From ") {
            let id = rest.split_whitespace().next().unwrap_or_default();
            open = id.len() >= 40 && id.chars().all(|c| c.is_ascii_hexdigit());
        } else if open && let Some(rest) = line.strip_prefix("Subject: ") {
            subject = Some(rest.to_owned());
            open = false;
        }
    }
    if let Some(s) = subject {
        subjects.push(decode_header(&s));
    }
    // `[PATCH 2/3] Subject` is shown as the subject alone, as `git am` takes it.
    subjects
        .into_iter()
        .map(|s| s.strip_prefix('[').and_then(|s| s.split_once("] ")).map_or(s.clone(), |(_, rest)| rest.to_owned()))
        .collect()
}

/// A mail header with encoded words (RFC 2047) decoded. Space between two encoded words goes, as the RFC says.
fn decode_header(raw: &str) -> String {
    let mut out = String::new();
    let mut last_encoded = false;
    for word in raw.split_whitespace() {
        let decoded = decode_word(word);
        if !out.is_empty() && !(last_encoded && decoded.is_some()) {
            out.push(' ');
        }
        last_encoded = decoded.is_some();
        out.push_str(&decoded.unwrap_or_else(|| word.to_owned()));
    }
    out
}

/// One `=?charset?q|b?text?=` word as text, if it is one in UTF-8 (or ASCII), which is what git writes.
fn decode_word(word: &str) -> Option<String> {
    let inner = word.strip_prefix("=?")?.strip_suffix("?=")?;
    let mut parts = inner.splitn(3, '?');
    let (charset, encoding, text) = (parts.next()?, parts.next()?, parts.next()?);
    if !(charset.eq_ignore_ascii_case("utf-8") || charset.eq_ignore_ascii_case("us-ascii")) {
        return None;
    }
    let bytes = match encoding {
        "q" | "Q" => {
            let mut out = Vec::new();
            let mut it = text.bytes();
            while let Some(b) = it.next() {
                match b {
                    b'_' => out.push(b' '),
                    b'=' => {
                        let hex = [it.next()?, it.next()?];
                        out.push(u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?);
                    }
                    other => out.push(other),
                }
            }
            out
        }
        "b" | "B" => base64(text)?,
        _ => return None,
    };
    String::from_utf8(bytes).ok()
}

fn base64(text: &str) -> Option<Vec<u8>> {
    const ABC: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::new();
    let (mut acc, mut bits) = (0u32, 0);
    for b in text.bytes().filter(|b| *b != b'=') {
        acc = (acc << 6) | ABC.iter().position(|c| *c == b)? as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

pub fn patch_inspect(session: &Session, input: InspectIn) -> Api<Value> {
    let git = runner(session)?;
    let bytes = input.source.bytes()?;
    let files = files(git, &bytes)?;
    let check = |flags: &[&str]| {
        let mut args = vec!["apply", "--check", "--whitespace=nowarn"];
        args.extend_from_slice(flags);
        args.push("-");
        git.run(&args, Some(&bytes)).err().map(said)
    };
    let work_error = check(&[]);
    let index_error = check(&["--index"]);
    let applied = work_error.is_some() && check(&["--reverse"]).is_none();
    json(PatchInfo { token: crate::edit::token(&bytes), files, commits: commits(&bytes), work_error, index_error, applied })
}

#[derive(Deserialize)]
pub struct ApplyIn {
    token: Option<String>,
    source: Source,
    /// `work`: the working folder. `index`: the working folder and the index. `commit`: as commits (`git am`).
    to: String,
}

pub fn patch_apply(session: &Session, input: ApplyIn) -> Api<Value> {
    let git = runner(session)?;
    let bytes = input.source.bytes()?;
    if input.token.is_some_and(|expected| expected != crate::edit::token(&bytes)) {
        return Err(ApiError::new("preview-changed", "The patch changed. Preview it again before applying."));
    }
    let paths: Vec<String> = files(git, &bytes)?.into_iter().map(|f| f.path).collect();
    let _writing = session.writing.lock().unwrap_or_else(|e| e.into_inner());
    if input.to != "work" {
        // The index is in use by a merge or rebase stopped on conflicts.
        idle(session)?;
    }
    let before = Before::take(git);
    match input.to.as_str() {
        "work" | "index" => {
            let mut args = vec!["apply", "--whitespace=nowarn"];
            if input.to == "index" {
                args.push("--index");
            }
            args.push("-");
            git.run(&args, Some(&bytes)).map_err(|e| ApiError::new("git", said(e)))?;
            let summary = match paths.as_slice() {
                [one] => one.clone(),
                _ => format!("{} files", paths.len()),
            };
            record(session, if input.to == "index" { "patch-apply-index" } else { "patch-apply" }, &paths, before, true, summary);
        }
        "commit" => {
            let subjects = commits(&bytes);
            if subjects.is_empty() {
                return Err(ApiError::new("bad-request", "only a patch made from commits (format-patch) can be applied as commits"));
            }
            // Line ends inside the changes are kept as written; a patch whose every line end was turned into CRLF on
            // its way (by mail) is tried again with them taken off, as `git am` does by default.
            let mut result = Ok(());
            for keep in [true, false] {
                let mut args = vec!["am", "--whitespace=nowarn", "--no-3way"];
                if keep {
                    args.push("--keep-cr");
                }
                result = git.run(&args, Some(&bytes)).map(|_| ());
                if result.is_ok() {
                    break;
                }
                // A failed `git am` stops in the middle and waits. Nothing it did stays.
                let _ = git.run_raw(&["am", "--abort"], None);
            }
            result.map_err(|e| ApiError::new("git", said(e)))?;
            let summary = match subjects.as_slice() {
                [one] => one.clone(),
                _ => format!("{} commits", subjects.len()),
            };
            record(session, "patch-commit", &paths, before, false, summary);
            let _ = session.refresh_if_changed();
        }
        other => return Err(ApiError::new("bad-request", format!("unknown target: {other}"))),
    }
    json(read_status(session)?.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subjects_are_read_from_mail_form_only() {
        let mail = b"From 0123456789abcdef0123456789abcdef01234567 Mon Sep 17 00:00:00 2001\nFrom: A <a@b>\nSubject: [PATCH 1/2] First\n\nbody\nFrom 1123456789abcdef0123456789abcdef01234567 Mon Sep 17 00:00:00 2001\nSubject: Second\n";
        assert_eq!(commits(mail), ["First", "Second"]);
        assert!(commits(b"diff --git a/x b/x\nSubject: not mail\n").is_empty());
        // Encoded, and folded over two lines, as `format-patch` writes a subject that isn't ASCII.
        let folded = "From 0123456789abcdef0123456789abcdef01234567 Mon Sep 17 00:00:00 2001\nSubject: [PATCH]\n =?UTF-8?q?=EC=88=AB=EC=9E=90=20?=\n =?UTF-8?q?=EB=B0=94=EA=BE=B8=EA=B8=B0?=\n\nbody\n";
        assert_eq!(commits(folded.as_bytes()), ["숫자 바꾸기"]);
        assert_eq!(decode_header("=?UTF-8?b?7ZWc6riA?= and more"), "한글 and more");
    }

    #[test]
    fn names_are_fit_for_files() {
        assert_eq!(slug("Fix: the thing (again)").as_deref(), Some("Fix-the-thing-again"));
        assert_eq!(slug("--").as_deref(), None);
        assert_eq!(file_name("src/ui/App.tsx"), "App.tsx");
    }
}
