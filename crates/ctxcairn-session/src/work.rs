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
        .map(|e| WorkEntry {
            path: e.path.clone(),
            old_path: e.old_path.clone(),
            code: e.code.to_string(),
            submodule: e.submodule.clone(),
            nested_repo: e.nested_repo,
        })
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

/// `git cat-file -s <name>`: the size of an object without reading it. 0 if absent.
fn blob_size(git: &Git, spec: &str) -> u64 {
    match git.run_raw(&["cat-file", "-s", spec], None) {
        Ok((Some(0), out)) => String::from_utf8_lossy(&out.stdout).trim().parse().unwrap_or(0),
        _ => 0,
    }
}

/// The size [`working_bytes`] would read, without reading it.
fn working_size(file: &std::path::Path) -> u64 {
    match std::fs::symlink_metadata(file) {
        Ok(m) if m.file_type().is_symlink() => std::fs::read_link(file).map(|t| t.as_os_str().len() as u64).unwrap_or(0),
        Ok(m) if m.is_file() => m.len(),
        _ => 0,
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
    /// A submodule: its state flags. `old` and `new` then hold the commit ids it points to, not file contents.
    submodule: Option<String>,
    /// Both sides together were past the limit asked for: their sizes, and `old` and `new` left empty.
    too_large: Option<(u64, u64)>,
}

/// With `limit`, contents larger together than it are not read (a log of gigabytes would be held in memory whole);
/// only their sizes are given, in `too_large`.
fn sides(session: &Session, path: &str, staged: bool, limit: Option<u64>) -> Api<Sides> {
    let over = |old: u64, new: u64| limit.is_some_and(|l| old.saturating_add(new) > l).then_some((old, new));
    let git = runner(session)?;
    let all = status::read(git).map_err(git_error)?;
    let find = |list: &[Entry]| list.iter().find(|e| e.path == path).cloned();
    if staged {
        let entry = find(&all.staged).ok_or_else(|| gone(path))?;
        let from = entry.old_path.as_deref().unwrap_or(path);
        if entry.submodule.is_some() {
            return Ok(Sides {
                old: object_id(git, &format!("HEAD:{from}")),
                new: object_id(git, &format!(":{path}")),
                code: entry.code,
                old_path: entry.old_path,
                untracked: false,
                submodule: entry.submodule,
                too_large: None,
            });
        }
        let (old_spec, new_spec) = (format!("HEAD:{from}"), format!(":{path}"));
        let too_large = if limit.is_some() { over(blob_size(git, &old_spec), blob_size(git, &new_spec)) } else { None };
        Ok(Sides {
            old: if too_large.is_some() { Vec::new() } else { blob(git, &old_spec) },
            new: if too_large.is_some() { Vec::new() } else { blob(git, &new_spec) },
            code: entry.code,
            old_path: entry.old_path,
            untracked: false,
            submodule: None,
            too_large,
        })
    } else {
        let (entry, untracked) = match find(&all.unstaged) {
            Some(e) => (e, false),
            None => (find(&all.untracked).ok_or_else(|| gone(path))?, true),
        };
        let file = git.workdir().join(path);
        if entry.submodule.is_some() {
            // What it is checked out at now, if it is checked out at all.
            let now = if file.join(".git").exists() { Git::new(&file).head().map(String::into_bytes).unwrap_or_default() } else { Vec::new() };
            return Ok(Sides {
                old: object_id(git, &format!(":{path}")),
                new: now,
                code: entry.code,
                old_path: None,
                untracked: false,
                submodule: entry.submodule,
                too_large: None,
            });
        }
        let old_spec = format!(":{path}");
        let too_large = if limit.is_some() { over(if untracked { 0 } else { blob_size(git, &old_spec) }, working_size(&file)) } else { None };
        Ok(Sides {
            old: if untracked || too_large.is_some() { Vec::new() } else { blob(git, &old_spec) },
            // For a deleted file the new side is empty.
            new: if too_large.is_some() { Vec::new() } else { working_bytes(&file) },
            code: if untracked { 'A' } else { entry.code },
            old_path: None,
            untracked,
            submodule: None,
            too_large,
        })
    }
}

/// `git rev-parse` of `spec` (a gitlink in a tree or the index gives the commit it points to). Empty if there is none.
fn object_id(git: &Git, spec: &str) -> Vec<u8> {
    match git.run_raw(&["rev-parse", "-q", "--verify", spec], None) {
        Ok((Some(0), out)) => String::from_utf8_lossy(&out.stdout).trim().as_bytes().to_vec(),
        _ => Vec::new(),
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
    let limit = (!input.force).then_some(crate::api::DIFF_MAX_BYTES as u64);
    let sides = sides(session, &input.path, input.staged, limit)?;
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
    if sides.submodule.is_some() {
        let id = |bytes: &[u8]| (!bytes.is_empty()).then(|| String::from_utf8_lossy(bytes).into_owned());
        dto.submodule = true;
        dto.submodule_old = id(&sides.old);
        dto.submodule_new = id(&sides.new);
        // The flags describe the working folder against the index, so they belong to the unstaged side only.
        dto.submodule_state = if input.staged { None } else { sides.submodule.clone() };
        return json(dto);
    }
    if let Some((old_size, new_size)) = sides.too_large {
        dto.old_size = old_size;
        dto.new_size = new_size;
        dto.too_large = true;
        return json(dto);
    }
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
    token: Option<String>,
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

/// Refuses a path that is, or is inside, a folder holding a repository of its own that this repository doesn't track
/// as a submodule. `git add` would record such a folder as a gitlink, an embedded repository nobody else can check
/// out, and `git clean -f` silently leaves it be. The status is read only when a path passes a `.git` on its way or
/// is a folder.
fn no_nested_repo(git: &Git, now: Option<&status::Status>, paths: &[String]) -> Api<()> {
    let root = git.workdir();
    // A path's folders, as git takes them: `./` and doubled slashes dropped, and on Windows `\` separating too.
    // Absolute paths and `..` can't be matched reliably by component prefixes, so refuse them outright.
    let mut hits: Vec<(&String, Vec<String>, Vec<usize>)> = Vec::with_capacity(paths.len());
    for path in paths {
        if std::path::Path::new(path).is_absolute() {
            return Err(ApiError::new("bad-request", format!("the path points outside the working tree: {path}")));
        }
        let parts: Vec<String> = path
            .split(|c| c == '/' || (cfg!(windows) && c == '\\'))
            .filter(|p| !p.is_empty() && *p != ".")
            .map(str::to_owned)
            .collect();
        if parts.iter().any(|p| p == "..") {
            return Err(ApiError::new("bad-request", format!("the path points outside the working tree: {path}")));
        }
        let depths = (1..=parts.len()).filter(|&d| root.join(parts[..d].join("/")).join(".git").exists()).collect();
        hits.push((path, parts, depths));
    }
    // A folder staged whole (including `.` for the whole working tree) takes in a repository anywhere below it too.
    // The status lists such a repository as an untracked entry of its own, so it is read for any folder asked.
    let folders = hits.iter().any(|(_, parts, _)| parts.is_empty() || root.join(parts.join("/")).is_dir());
    if !folders && hits.iter().all(|(_, _, d)| d.is_empty()) {
        return Ok(());
    }
    let read;
    let now = match now {
        Some(now) => now,
        None => {
            read = status::read(git).map_err(git_error)?;
            &read
        }
    };
    for (path, parts, depths) in hits {
        let joined = parts.join("/");
        // A folder on the way with a `.git` of its own (inside a submodule too: its files are its repository's), or the
        // path itself when it is such a folder but not one of our submodules; or one below the folder asked.
        let refused = depths.iter().any(|&d| d < parts.len() || !tracked_gitlink(git, now, &parts[..d].join("/")))
            || now.untracked.iter().any(|e| {
                let inner = e.path.trim_end_matches('/');
                e.nested_repo && (joined.is_empty() || (inner != joined && crate::nested::rel_within(inner, &joined)))
            });
        if refused {
            return Err(ApiError::new(
                "nested-repository",
                format!("{path} is a separate git repository: open it on its own, add it as a submodule, or ignore it"),
            ));
        }
    }
    Ok(())
}

/// Whether `rel` is a submodule: a gitlink in the index (or one the status lists as changed or staged).
fn tracked_gitlink(git: &Git, now: &status::Status, rel: &str) -> bool {
    if now.staged.iter().chain(&now.unstaged).any(|e| e.submodule.is_some() && e.path == rel) {
        return true;
    }
    git.run(&["--literal-pathspecs", "ls-files", "-s", "--", rel], None)
        .is_ok_and(|out| String::from_utf8_lossy(&out.stdout).lines().any(|l| l.starts_with("160000 ")))
}

/// Refuses a submodule. Taking one back to the commit recorded for it would change the submodule's own repository.
fn no_submodule(git: &Git, now: &status::Status, paths: &[String]) -> Api<()> {
    let root = git.workdir();
    let submodule = |p: &String| {
        let rel = p.trim_end_matches('/');
        root.join(rel).join(".git").exists() && tracked_gitlink(git, now, rel)
    };
    if let Some(path) = paths.iter().find(|p| submodule(p)) {
        return Err(ApiError::new("submodule", format!("{path} is a submodule: open it to discard changes inside it")));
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
    let mut now = None;
    if input.all {
        // Conflicted files stay out: staging one marks it resolved. So do repositories of their own (see `no_nested_repo`).
        let read = status::read(git).map_err(git_error)?;
        let untracked: Vec<status::Entry> = read.untracked.iter().filter(|e| !e.nested_repo).cloned().collect();
        input.paths = all_paths([&read.unstaged, &untracked]);
        now = Some(read);
    }
    checked(&input.paths)?;
    no_nested_repo(git, now.as_ref(), &input.paths)?;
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

/// Bind a confirmation to the file contents, including changes that keep the same status letter.
/// When `all_staged` is true, hashes the whole repository's staged diff (for worktree removal);
/// otherwise limits the staged diff to `paths` so staging an unrelated file does not block discarding them.
pub(crate) fn change_token(git: &Git, state: &status::Status, paths: &[String], all_staged: bool) -> Api<String> {
    use std::io::Read;
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    (&state.head, &state.branch).hash(&mut hash);
    if all_staged {
        let staged = git.run(&["diff", "--cached", "--raw", "--no-abbrev", "-z"], None).map_err(git_error)?;
        staged.stdout.hash(&mut hash);
    } else {
        for chunk in paths.chunks(200) {
            let mut args = vec!["--literal-pathspecs", "diff", "--cached", "--raw", "--no-abbrev", "-z", "--"];
            args.extend(chunk.iter().map(String::as_str));
            let staged = git.run(&args, None).map_err(git_error)?;
            staged.stdout.hash(&mut hash);
        }
    }
    let mut buffer = [0; 65536];
    for rel in paths {
        rel.hash(&mut hash);
        let path = git.workdir().join(rel);
        let io = |e: std::io::Error| ApiError::new("io", format!("{rel}: {e}"));
        let meta = match path.symlink_metadata() {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                "missing".hash(&mut hash);
                continue;
            }
            Err(e) => return Err(io(e)),
        };
        meta.file_type().hash(&mut hash);
        meta.permissions().readonly().hash(&mut hash);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            meta.permissions().mode().hash(&mut hash);
        }
        if meta.is_symlink() {
            path.read_link().map_err(io)?.hash(&mut hash);
        } else if meta.is_file() {
            meta.len().hash(&mut hash);
            let mut file = std::fs::File::open(path).map_err(io)?;
            loop {
                let n = file.read(&mut buffer).map_err(io)?;
                if n == 0 {
                    break;
                }
                hash.write(&buffer[..n]);
            }
        }
    }
    Ok(format!("{:016x}", hash.finish()))
}

fn discard_token(git: &Git, state: &status::Status, paths: &[String]) -> Api<String> {
    let changed: std::collections::HashSet<_> = state.unstaged.iter().chain(&state.untracked).map(|e| &e.path).collect();
    if !paths.iter().all(|path| changed.contains(path)) {
        return Err(ApiError::new("preview-changed", "The selection changed. Review the files again."));
    }
    change_token(git, state, paths, false)
}

pub fn discard_preview(session: &Session, input: PathsIn) -> Api<Value> {
    checked(&input.paths)?;
    let git = runner(session)?;
    let state = status::read(git).map_err(git_error)?;
    no_nested_repo(git, Some(&state), &input.paths)?;
    no_submodule(git, &state, &input.paths)?;
    json(discard_token(git, &state, &input.paths)?)
}

/// Discards working-folder changes. **Cannot be undone** — the UI shows a preview and gets confirmation before calling this.
pub fn discard(session: &Session, input: PathsIn) -> Api<Value> {
    checked(&input.paths)?;
    let git = runner(session)?;
    let _writing = session.writing.lock().unwrap_or_else(|e| e.into_inner());
    let before = Before::take(git);
    let all = status::read(git).map_err(git_error)?;
    no_nested_repo(git, Some(&all), &input.paths)?;
    no_submodule(git, &all, &input.paths)?;
    if let Some(expected) = input.token
        && expected != discard_token(git, &all, &input.paths)?
    {
        return Err(ApiError::new("preview-changed", "The files changed. Review them again before discarding."));
    }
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
pub struct IgnoreIn {
    path: String,
}

/// Adds a repository of its own inside this one to the top `.gitignore`, so it stops showing as an untracked change.
/// Like saving a file in edit mode, this isn't an operation of the log.
pub fn ignore_nested(session: &Session, input: IgnoreIn) -> Api<Value> {
    let git = runner(session)?;
    let _writing = session.writing.lock().unwrap_or_else(|e| e.into_inner());
    let now = status::read(git).map_err(git_error)?;
    let rel = input.path.trim_end_matches('/');
    if !now.untracked.iter().any(|e| e.nested_repo && e.path.trim_end_matches('/') == rel) {
        return Err(ApiError::new("bad-request", format!("{} is not a repository inside this one", input.path)));
    }
    // A line break would end the line early and add a second rule of whatever follows.
    if rel.contains(['\n', '\r']) {
        return Err(ApiError::new("bad-request", format!("{rel:?}: a name with a line break can't be added to .gitignore")));
    }
    let file = git.workdir().join(".gitignore");
    let meta = std::fs::symlink_metadata(&file).ok();
    // A link or anything but a regular file is left alone: writing would go wherever it points.
    if meta.as_ref().is_some_and(|m| !m.is_file()) {
        return Err(ApiError::new("bad-request", ".gitignore is not a regular file"));
    }
    // As bytes: lines in another encoding stay as they were, not replaced by `�`.
    let mut text = match meta {
        Some(_) => std::fs::read(&file).map_err(|e| ApiError::new("io", e.to_string()))?,
        None => Vec::new(),
    };
    let newline: &[u8] = if memchr::memmem::find(&text, b"\r\n").is_some() { b"\r\n" } else { b"\n" };
    if !text.is_empty() && !text.ends_with(b"\n") {
        text.extend_from_slice(newline);
    }
    text.extend_from_slice(ignore_line(rel).as_bytes());
    text.extend_from_slice(newline);
    crate::edit::write_atomic(&file, &text).map_err(|e| ApiError::new("io", e.to_string()))?;
    // Which repositories inside are ignored has changed.
    session.nested.clear();
    status(session)
}

/// A `.gitignore` line matching exactly the folder `rel` (relative to the top): anchored with a leading `/` (which also
/// keeps a leading `#` or `!` from meaning a comment or a negation), a trailing `/` for folders only, and the wildcard
/// characters escaped.
fn ignore_line(rel: &str) -> String {
    let mut line = String::from("/");
    for c in rel.chars() {
        if matches!(c, '*' | '?' | '[' | '\\') {
            line.push('\\');
        }
        line.push(c);
    }
    // Also keeps a name ending in spaces whole: trailing spaces are dropped only at the end of the line.
    line.push('/');
    line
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
    let sides = sides(session, &input.path, staged, None)?;
    if token(&sides, input.context) != input.token {
        return Err(ApiError::new("stale", "the file changed in the meantime; review the diff and select again"));
    }
    // Its sides are commit ids, not lines of a file: a patch made of them would not apply.
    if sides.submodule.is_some() {
        return Err(ApiError::new("bad-request", "a submodule cannot be handled line by line; use the whole entry"));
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
    let picked = |h: usize, l: usize| input.lines.contains(&(h, l));
    // A deleted file: every line is a deletion. Taking all of them is the deletion itself, which a patch must say as
    // such — written as a plain change, staging it would leave an empty file in the index, and unstaging or discarding
    // it would look for a file that isn't there. Only staging can take part of it: the file stays, without those lines.
    let deleted = !sides.untracked && sides.code == 'D';
    let all = d.hunks.iter().enumerate().all(|(h, hunk)| {
        hunk.lines.iter().enumerate().all(|(l, line)| line.kind != diff::LineKind::Del || picked(h, l))
    });
    if deleted && !all && input.action != "stage" {
        return Err(ApiError::new("bad-request", "part of a deleted file cannot be brought back line by line; select all its lines or use the whole file"));
    }
    let mut patch = format!("diff --git a/{path} b/{path}\n").into_bytes();
    if sides.untracked {
        // Stage part of a file not in the index — it goes in as a new file containing only the selected lines.
        patch.extend_from_slice(format!("new file mode {}\n--- /dev/null\n+++ b/{path}\n", mode(git, path)).as_bytes());
    } else if deleted && all {
        // The mode it had: in the index while the deletion isn't staged, in HEAD once it is.
        let had = recorded_mode(git, path, staged);
        patch.extend_from_slice(format!("deleted file mode {had}\n--- a/{path}\n+++ /dev/null\n").as_bytes());
    } else {
        patch.extend_from_slice(format!("--- a/{path}\n+++ b/{path}\n").as_bytes());
    }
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

/// The mode git recorded for `path`: in HEAD if `in_head`, otherwise in the index. `100644` if it can't be read.
fn recorded_mode(git: &Git, path: &str, in_head: bool) -> String {
    let out = if in_head {
        git.run(&["ls-tree", "-z", "HEAD", "--", path], None)
    } else {
        git.run(&["ls-files", "-z", "--stage", "--", &format!(":(literal){path}")], None)
    };
    // "<mode> <type or id> …\t<path>" for each.
    out.ok()
        .and_then(|o| {
            o.stdout.split(|&b| b == 0).find_map(|rec| {
                let (head, name) = rec.split_at(rec.iter().position(|&b| b == b'\t')?);
                (&name[1..] == path.as_bytes()).then(|| String::from_utf8_lossy(head.split(|&b| b == b' ').next().unwrap_or_default()).into_owned())
            })
        })
        .filter(|m| m.len() == 6 && m.bytes().all(|b| b.is_ascii_digit()))
        .unwrap_or_else(|| "100644".to_owned())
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
