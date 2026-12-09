//! Working changes — status, diff, staging, commit, discard.
//!
//! Everything that changes the repository goes through the git CLI (`ctxcairn-write`), one at a time.
//! What was done is recorded in the operation log.

use std::hash::{Hash, Hasher};
use std::time::Instant;

use ctxcairn_read::diff::{self, Direction};
use ctxcairn_write::{Entry, Git, Operation, OpLog, status};
use serde::Deserialize;
use serde_json::Value;

use crate::api::{Api, ApiError, fill_diff, git, json};
use crate::dto::{CommitResult, FileDiffDto, WorkEntry, WorkStatus};
use crate::session::Session;

/// Limit per list sent. Keeps the screen from freezing in folders with tens of thousands of untracked files.
const MAX_ENTRIES: usize = 2000;
/// Name identifying a working-change diff. Used in place of a commit id.
const STAGED: &str = "work:staged";
const UNSTAGED: &str = "work:unstaged";

pub(crate) fn runner(session: &Session) -> Api<&Git> {
    session.git.as_ref().ok_or_else(|| ApiError::new("no-worktree", "the repository has no working tree, so it cannot be changed"))
}

fn entries(list: &[Entry]) -> Vec<WorkEntry> {
    list.iter()
        .take(MAX_ENTRIES)
        .map(|e| WorkEntry { path: e.path.clone(), old_path: e.old_path.clone(), code: e.code.to_string() })
        .collect()
}

pub(crate) fn read_status(session: &Session) -> Api<(status::Status, WorkStatus)> {
    let started = Instant::now();
    let s = status::read(runner(session)?).map_err(git)?;
    let dto = WorkStatus {
        branch: s.branch.clone(),
        head: s.head.clone(),
        upstream: s.upstream.clone(),
        ahead: s.ahead,
        behind: s.behind,
        staged: entries(&s.staged),
        unstaged: entries(&s.unstaged),
        untracked: entries(&s.untracked),
        conflicted: entries(&s.conflicted),
        staged_total: s.staged.len() as u32,
        unstaged_total: s.unstaged.len() as u32,
        untracked_total: s.untracked.len() as u32,
        read_ms: started.elapsed().as_secs_f64() * 1000.0,
        state: crate::merge::repo_state(session),
    };
    Ok((s, dto))
}

pub fn status(session: &Session) -> Api<Value> {
    json(read_status(session)?.1)
}

/// `git cat-file blob <name>`. Empty content if absent (the old side of a new file, etc.).
pub(crate) fn blob(git: &Git, spec: &str) -> Vec<u8> {
    match git.run_raw(&["cat-file", "blob", spec], None) {
        Ok((Some(0), out)) => out.stdout,
        _ => Vec::new(),
    }
}

/// Both sides of a diff. Staged changes are HEAD ↔ index; unstaged ones are index ↔ working folder.
struct Sides {
    old: Vec<u8>,
    new: Vec<u8>,
    code: char,
    old_path: Option<String>,
    /// The file isn't in the index (untracked). The patch needs a "new file" header.
    untracked: bool,
}

fn sides(session: &Session, path: &str, staged: bool) -> Api<Sides> {
    let git = runner(session)?;
    let all = status::read(git).map_err(git_error)?;
    let find = |list: &[Entry]| list.iter().find(|e| e.path == path).cloned();
    if staged {
        let entry = find(&all.staged).ok_or_else(|| gone(path))?;
        let from = entry.old_path.as_deref().unwrap_or(path);
        Ok(Sides {
            old: blob(git, &format!("HEAD:{from}")),
            new: blob(git, &format!(":{path}")),
            code: entry.code,
            old_path: entry.old_path,
            untracked: false,
        })
    } else {
        let (entry, untracked) = match find(&all.unstaged) {
            Some(e) => (e, false),
            None => (find(&all.untracked).ok_or_else(|| gone(path))?, true),
        };
        let file = git.workdir().join(path);
        Ok(Sides {
            old: if untracked { Vec::new() } else { blob(git, &format!(":{path}")) },
            // For a deleted file the new side is empty.
            new: working_bytes(&file),
            code: if untracked { 'A' } else { entry.code },
            old_path: None,
            untracked,
        })
    }
}

/// A working file as git sees it: a symbolic link is its target path (what git stores), never the file it points to —
/// which may be anywhere, even outside the repository. Anything else that isn't a plain file (a pipe) reads as empty.
fn working_bytes(file: &std::path::Path) -> Vec<u8> {
    match std::fs::symlink_metadata(file) {
        Ok(m) if m.file_type().is_symlink() => {
            std::fs::read_link(file).map(|t| t.to_string_lossy().replace('\\', "/").into_bytes()).unwrap_or_default()
        }
        Ok(m) if m.is_file() => std::fs::read(file).unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// Only a held lock is told apart. Everything else stays `git`: `classify` reads words such as "Authentication
/// failed" in the output, and here that output includes whatever a commit hook printed.
fn git_error(e: ctxcairn_write::GitError) -> ApiError {
    match &e {
        ctxcairn_write::GitError::Failed { output, .. } if crate::remote::lock_held(output) => {
            ApiError::new("lock-held", e.to_string())
        }
        _ => git(e),
    }
}

fn gone(path: &str) -> ApiError {
    ApiError::new("stale", format!("{path}: its state changed in the meantime"))
}

/// Stamp built from both sides and the context size. Checks "looking at the same diff" when staging selected lines.
fn token(sides: &Sides, context: u32) -> String {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (&sides.old, &sides.new, context).hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkDiffIn {
    path: String,
    staged: bool,
    #[serde(default = "three")]
    context: u32,
    #[serde(default)]
    force: bool,
}

fn three() -> u32 {
    3
}

pub fn work_diff(session: &Session, input: WorkDiffIn) -> Api<Value> {
    let sides = sides(session, &input.path, input.staged)?;
    let mut dto = FileDiffDto {
        path: input.path.clone(),
        old_path: sides.old_path.clone(),
        status: match sides.code {
            '?' => "A".to_owned(),
            c => c.to_string(),
        },
        token: token(&sides, input.context),
        untracked: sides.untracked,
        ..Default::default()
    };
    let owner = if input.staged { STAGED } else { UNSTAGED };
    fill_diff(session, &mut dto, &sides.old, &sides.new, owner, &input.path, input.context, input.force);
    json(dto)
}

/// Repository state before and after an operation. Undo compares against this to check "exactly as recorded".
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Before {
    pub head: Option<String>,
    /// The branch HEAD points to (`refs/heads/x`). None for a detached HEAD.
    pub head_ref: Option<String>,
    /// The index's tree. None during conflicts.
    pub index: Option<String>,
}

impl Before {
    pub fn take(git: &Git) -> Self {
        let text = |args: &[&str]| match git.run_raw(args, None) {
            Ok((Some(0), out)) => Some(String::from_utf8_lossy(&out.stdout).trim().to_owned()).filter(|s| !s.is_empty()),
            _ => None,
        };
        Self { head: git.head(), head_ref: text(&["symbolic-ref", "-q", "HEAD"]), index: text(&["write-tree"]) }
    }
}

/// Used when there's more to record than HEAD and the index, as with branch operations.
#[derive(Default)]
pub(crate) struct Extra {
    pub branch: Option<String>,
    pub branch_to: Option<String>,
    pub tip: Option<String>,
    pub switched: bool,
    pub partial: bool,
    pub target: Option<u64>,
}

pub(crate) fn record(session: &Session, kind: &str, paths: &[String], before: Before, irreversible: bool, summary: String) {
    record_with(session, kind, paths, before, irreversible, summary, Extra::default());
}

pub(crate) fn record_with(session: &Session, kind: &str, paths: &[String], before: Before, irreversible: bool, summary: String, extra: Extra) {
    append(&session.oplog, session.git.as_ref(), kind, paths, before, irreversible, summary, extra);
}

/// Records an edit-mode operation. A plain folder keeps no history, so there nothing is written.
pub(crate) fn record_in(w: &crate::workdir::Workdir, kind: &str, paths: &[String], before: Before, irreversible: bool, summary: String, extra: Extra) {
    if let Some(oplog) = w.oplog {
        append(oplog, w.git, kind, paths, before, irreversible, summary, extra);
    }
}

#[allow(clippy::too_many_arguments)]
fn append(oplog: &OpLog, git: Option<&Git>, kind: &str, paths: &[String], before: Before, irreversible: bool, summary: String, extra: Extra) {
    let after = git.map(Before::take).unwrap_or_default();
    // Failing to record doesn't turn an already finished operation into a failure.
    let _ = oplog.append(&Operation {
        time: OpLog::now(),
        kind: kind.to_owned(),
        summary,
        paths: paths.to_vec(),
        head_before: before.head,
        head_after: after.head,
        irreversible,
        ref_before: before.head_ref,
        ref_after: after.head_ref,
        index_before: before.index,
        index_after: after.index,
        branch: extra.branch,
        branch_to: extra.branch_to,
        tip: extra.tip,
        switched: extra.switched,
        partial: extra.partial,
        target: extra.target,
    });
}

fn summarize(paths: &[String]) -> String {
    match paths {
        [one] => one.clone(),
        [first, rest @ ..] => format!("{first} (+{})", rest.len()),
        [] => String::new(),
    }
}

#[derive(Deserialize)]
pub struct PathsIn {
    #[serde(default)]
    paths: Vec<String>,
    /// Every entry of the list, not only the ones sent to the screen (which stops at `MAX_ENTRIES`).
    #[serde(default)]
    all: bool,
}

/// Characters of paths per git run. Windows starts a program with at most 32,767 characters of command line; a long
/// list is split into several runs well below that.
const ARGS_PER_RUN: usize = 16_000;

/// Runs `head` on `paths`, in as many runs as the list needs. `--literal-pathspecs` makes names containing `*` or `:` be
/// taken literally.
fn run_paths(git: &Git, head: &[&str], paths: &[String]) -> Api<()> {
    let mut start = 0;
    while start < paths.len() {
        let mut end = start;
        let mut length = 0;
        while end < paths.len() && (end == start || length + paths[end].len() < ARGS_PER_RUN) {
            length += paths[end].len() + 1;
            end += 1;
        }
        let mut args = vec!["--literal-pathspecs"];
        args.extend_from_slice(head);
        args.push("--");
        args.extend(paths[start..end].iter().map(String::as_str));
        git.run(&args, None).map_err(git_error)?;
        start = end;
    }
    Ok(())
}

fn checked(paths: &[String]) -> Api<()> {
    if paths.is_empty() {
        return Err(ApiError::new("bad-request", "no paths given"));
    }
    Ok(())
}

/// The paths an "all" request means: every entry of the lists, with a rename's old path too.
fn all_paths<'a>(lists: impl IntoIterator<Item = &'a Vec<status::Entry>>) -> Vec<String> {
    let mut paths: Vec<String> =
        lists.into_iter().flatten().flat_map(|e| std::iter::once(e.path.clone()).chain(e.old_path.clone())).collect();
    paths.sort();
    paths.dedup();
    paths
}

pub fn stage(session: &Session, mut input: PathsIn) -> Api<Value> {
    let git = runner(session)?;
    let _writing = session.writing.lock().unwrap_or_else(|e| e.into_inner());
    if input.all {
        // Conflicted files stay out: staging one marks it resolved.
        let now = status::read(git).map_err(git_error)?;
        input.paths = all_paths([&now.unstaged, &now.untracked]);
    }
    checked(&input.paths)?;
    let before = Before::take(git);
    // -A is needed so deletions of removed files are staged too.
    // Recorded even if a later run of a long list failed: the earlier runs changed the index, and undo must see that.
    let done = run_paths(git, &["add", "-A"], &input.paths);
    record(session, "stage", &input.paths, before, false, summarize(&input.paths));
    done?;
    status(session)
}

/// Staged renames as (new path, old path), read from HEAD and the index only. That is cheaper than a full status, which
/// also scans the working folder for untracked files. Copies are left out on purpose: a copy's source is an entry of its
/// own, and unstaging the copy must not unstage changes staged on the source.
fn staged_renames(git: &Git) -> Vec<(String, String)> {
    let Ok((Some(0), out)) = git.run_raw(&["diff", "--cached", "--name-status", "-M", "-z", "--no-ext-diff"], None) else {
        return Vec::new();
    };
    let mut fields = out.stdout.split(|&b| b == 0).filter(|f| !f.is_empty()).map(|f| String::from_utf8_lossy(f).into_owned());
    let mut renames = Vec::new();
    while let Some(code) = fields.next() {
        match code.as_bytes().first() {
            Some(b'R') | Some(b'C') => {
                let (Some(old), Some(new)) = (fields.next(), fields.next()) else { break };
                if code.starts_with('R') {
                    renames.push((new, old));
                }
            }
            _ => {
                fields.next();
            }
        }
    }
    renames
}

pub fn unstage(session: &Session, mut input: PathsIn) -> Api<Value> {
    let git = runner(session)?;
    let _writing = session.writing.lock().unwrap_or_else(|e| e.into_inner());
    if input.all {
        let now = status::read(git).map_err(git_error)?;
        input.paths = all_paths([&now.staged]);
    } else {
        checked(&input.paths)?;
        // Unstaging a rename by its new path alone would leave the old path staged as deleted.
        let mut extra = Vec::new();
        for (new, old) in staged_renames(git) {
            if input.paths.contains(&new) && !input.paths.contains(&old) && !extra.contains(&old) {
                extra.push(old);
            }
        }
        input.paths.extend(extra);
    }
    checked(&input.paths)?;
    let before = Before::take(git);
    // With no commits there's no HEAD to go back to, so it's done by removing from the index.
    // `-f` lets `--cached` remove an index entry whose staged content differs from the working file without touching the file.
    let head: &[&str] = if before.head.is_some() { &["restore", "--staged"] } else { &["rm", "--cached", "-f", "-q"] };
    let done = run_paths(git, head, &input.paths);
    record(session, "unstage", &input.paths, before, false, summarize(&input.paths));
    done?;
    status(session)
}

/// Discards working-folder changes. **Cannot be undone** — the UI shows a preview and gets confirmation before calling this.
pub fn discard(session: &Session, input: PathsIn) -> Api<Value> {
    checked(&input.paths)?;
    let git = runner(session)?;
    let _writing = session.writing.lock().unwrap_or_else(|e| e.into_inner());
    let before = Before::take(git);
    let all = status::read(git).map_err(git_error)?;
    let (untracked, tracked): (Vec<String>, Vec<String>) =
        input.paths.iter().cloned().partition(|p| all.untracked.iter().any(|e| &e.path == p));
    let mut done = Ok(());
    if !tracked.is_empty() {
        done = run_paths(git, &["restore", "--worktree"], &tracked);
    }
    if done.is_ok() && !untracked.is_empty() {
        done = run_paths(git, &["clean", "-f", "-q"], &untracked);
    }
    record(session, "discard", &input.paths, before, true, summarize(&input.paths));
    done?;
    status(session)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinesIn {
    path: String,
    /// `stage` · `unstage` · `discard`
    action: String,
    #[serde(default = "three")]
    context: u32,
    /// Stamp of the diff being viewed (`FileDiffDto.token`).
    token: String,
    /// Selected lines — `[hunk index, line index]`.
    lines: Vec<(usize, usize)>,
}

/// Stages only the selected lines, unstages them, or discards them from the working folder.
pub fn apply_lines(session: &Session, input: LinesIn) -> Api<Value> {
    let (staged, direction, flags): (bool, Direction, &[&str]) = match input.action.as_str() {
        "stage" => (false, Direction::Forward, &["--cached"]),
        "unstage" => (true, Direction::Reverse, &["--cached", "--reverse"]),
        "discard" => (false, Direction::Reverse, &["--reverse"]),
        other => return Err(ApiError::new("bad-request", format!("unknown action: {other}"))),
    };
    // The path is written into the patch header as is. Names with characters that need quoting are not handled.
    if input.path.chars().any(|c| c.is_control() || c == '"' || c == '\\') {
        return Err(ApiError::new("bad-request", "files with this name cannot be handled line by line; use the whole file"));
    }
    let git = runner(session)?;
    let _writing = session.writing.lock().unwrap_or_else(|e| e.into_inner());
    let sides = sides(session, &input.path, staged)?;
    if token(&sides, input.context) != input.token {
        return Err(ApiError::new("stale", "the file changed in the meantime; review the diff and select again"));
    }
    if diff::is_binary(&sides.old) || diff::is_binary(&sides.new) {
        return Err(ApiError::new("bad-request", "binary files cannot be handled line by line"));
    }
    if sides.untracked && input.action == "discard" {
        return Err(ApiError::new(
            "bad-request",
            "untracked files cannot be discarded line by line; discard or edit the file instead",
        ));
    }
    let d = diff::diff_lines(&sides.old, &sides.new, input.context);
    let path = &input.path;
    let mut patch = format!("diff --git a/{path} b/{path}\n").into_bytes();
    if sides.untracked {
        // Stage part of a file not in the index — it goes in as a new file containing only the selected lines.
        patch.extend_from_slice(format!("new file mode {}\n--- /dev/null\n+++ b/{path}\n", mode(git, path)).as_bytes());
    } else {
        patch.extend_from_slice(format!("--- a/{path}\n+++ b/{path}\n").as_bytes());
    }
    let picked = |h: usize, l: usize| input.lines.contains(&(h, l));
    if !d.write_partial(&sides.old, &sides.new, &picked, direction, &mut patch) {
        return Err(ApiError::new("bad-request", "none of the selected lines are changes"));
    }
    let before = Before::take(git);
    let mut args = vec!["apply", "--whitespace=nowarn"];
    args.extend_from_slice(flags);
    args.push("-");
    git.run(&args, Some(&patch)).map_err(git_error)?;
    let paths = [input.path.clone()];
    let summary = format!("{} ({} lines)", input.path, input.lines.len());
    record(session, &format!("{}-lines", input.action), &paths, before, input.action == "discard", summary);
    status(session)
}

/// Mode for a new file. `100755` for executables.
fn mode(git: &Git, path: &str) -> &'static str {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if std::fs::metadata(git.workdir().join(path)).is_ok_and(|m| m.permissions().mode() & 0o111 != 0) {
            return "100755";
        }
    }
    let _ = (git, path);
    "100644"
}

#[derive(Deserialize)]
pub struct CommitIn {
    message: String,
    #[serde(default)]
    amend: bool,
}

pub fn commit(session: &Session, input: CommitIn) -> Api<Value> {
    if input.message.trim().is_empty() {
        return Err(ApiError::new("bad-request", "the commit message is empty"));
    }
    let git = runner(session)?;
    let _writing = session.writing.lock().unwrap_or_else(|e| e.into_inner());
    let before = Before::take(git);
    // The message is passed on stdin. As an argument it would run into length and special-character issues.
    let mut args = vec!["commit", "-q", "-F", "-"];
    if input.amend {
        args.push("--amend");
    }
    // Hooks (pre-commit, commit-msg) run as usual. If a hook rejects, its output becomes the error message.
    git.run(&args, Some(input.message.as_bytes())).map_err(git_error)?;
    let id = git.head().ok_or_else(|| ApiError::new("git", "committed, but HEAD could not be read"))?;
    let subject = input.message.lines().next().unwrap_or_default().to_owned();
    record(session, if input.amend { "amend" } else { "commit" }, &[], before, false, subject);
    // Swap the graph right away rather than waiting for the watcher to notice.
    let _ = session.refresh_if_changed();
    json(CommitResult { id, status: read_status(session)?.1 })
}
