//! Merge, rebase, and conflict resolution.
//!
//! git does the actual combining. Here we (1) preview what will happen beforehand,
//! (2) read how far it got when it stops midway, and (3) split conflicted files into segments and rebuild
//! them as chosen. In-progress state is read from files in `.git`, so it continues even after restarting the app.

use std::hash::{Hash, Hasher};

use ctxcairn_read::{diff, text};
use ctxcairn_write::{Git, status};
use serde::Deserialize;
use serde_json::Value;

use crate::api::{Api, ApiError, json};
use crate::dto::{ConflictFile, ConflictSegment, MergePreview, RepoState};
use crate::remote::{classify, finish};
use crate::session::Session;
use crate::work::{Before, Extra, blob, record, record_with, runner};

/// Shortest length of conflict marker lines. Long, so a `<<<<<<<` in the content isn't confused with one; longer still
/// when the content has lines starting with that many (see [`marker_size`]).
const MARKER: usize = 13;

/// A marker length no line of `texts` starts with: longer than the longest run of `<`, `|`, `=`, or `>` that starts one.
fn marker_size(texts: &[&[u8]]) -> usize {
    let longest = texts
        .iter()
        .flat_map(|text| text.split(|&c| c == b'\n'))
        .filter_map(|line| {
            let first = *line.first()?;
            matches!(first, b'<' | b'|' | b'=' | b'>').then(|| line.iter().take_while(|&&c| c == first).count())
        })
        .max()
        .unwrap_or(0);
    MARKER.max(longest + 1)
}
/// Files larger than this aren't split into segments. Only picking one side whole works.
const MAX_EDITABLE: usize = 1024 * 1024;

fn first_line(path: &std::path::Path) -> Option<String> {
    std::fs::read_to_string(path).ok().and_then(|t| t.lines().next().map(|l| l.trim().to_owned()))
}

/// Whether a merge or rebase is in progress is known from files in `.git`. git knows it from the same files.
pub fn repo_state(session: &Session) -> RepoState {
    let dir = session.repo.to_thread_local().path().to_owned();
    let none = RepoState { kind: "none".to_owned(), ..Default::default() };
    for (folder, step_file, total_file) in [("rebase-merge", "msgnum", "end"), ("rebase-apply", "next", "last")] {
        let rebase = dir.join(folder);
        if rebase.is_dir() {
            let number = |name: &str| first_line(&rebase.join(name)).and_then(|n| n.parse().ok()).unwrap_or(0);
            let branch = first_line(&rebase.join("head-name")).unwrap_or_default();
            return RepoState {
                kind: "rebase".to_owned(),
                label: branch.trim_start_matches("refs/heads/").to_owned(),
                step: number(step_file),
                total: number(total_file),
            };
        }
    }
    for (file, kind) in [("MERGE_HEAD", "merge"), ("CHERRY_PICK_HEAD", "cherry-pick"), ("REVERT_HEAD", "revert")] {
        if dir.join(file).exists() {
            // The first line of MERGE_MSG is "Merge branch 'x'". Shows what was being merged as is.
            let label = first_line(&dir.join("MERGE_MSG")).unwrap_or_default();
            return RepoState { kind: kind.to_owned(), label, ..Default::default() };
        }
    }
    none
}

/// Whether the name can be used as a merge target. Blocks names that look like options and refs that don't exist.
fn target(git: &Git, name: &str) -> Api<()> {
    let known = !name.starts_with('-')
        && git.run_raw(&["rev-parse", "--verify", "-q", &format!("{name}^{{commit}}")], None).is_ok_and(|(c, _)| c == Some(0));
    if known { Ok(()) } else { Err(ApiError::new("not-found", format!("no such branch or commit: {name}"))) }
}

#[derive(Deserialize)]
pub struct NameIn {
    name: String,
}

/// What would happen on merge or rebase. The repository is not touched.
pub fn preview(session: &Session, input: NameIn) -> Api<Value> {
    let git = runner(session)?;
    target(git, &input.name)?;
    let count = |range: String| {
        git.run(&["rev-list", "--count", &range], None)
            .ok()
            .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<u32>().ok())
            .unwrap_or(0)
    };
    let incoming = count(format!("HEAD..{}", input.name));
    let mine = count(format!("{}..HEAD", input.name));
    let mut out = MergePreview {
        name: input.name.clone(),
        incoming,
        mine,
        up_to_date: incoming == 0,
        fast_forward: mine == 0 && incoming > 0,
        ..Default::default()
    };
    if incoming > 0 && mine > 0 {
        // A command that tries the merge without touching the working folder (git 2.38+). If missing, treat as undetermined.
        if let Ok((code, output)) = git.run_raw(&["merge-tree", "--write-tree", "--name-only", "HEAD", &input.name], None)
            && (code == Some(0) || code == Some(1))
        {
            {
                out.checked = true;
                // The first line is the tree id; after it, up to the blank line, are the conflicted file names.
                out.conflicts = String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .skip(1)
                    .take_while(|l| !l.is_empty())
                    .map(str::to_owned)
                    .collect();
            }
        }
    } else {
        out.checked = true;
    }
    json(out)
}

/// Stopping on conflicts is not a failure — it has entered a state that needs resolving.
pub(crate) fn stopped_on_conflict(error: &ctxcairn_write::GitError) -> bool {
    let text = error.to_string();
    text.contains("CONFLICT") || text.contains("Automatic merge failed") || text.contains("could not apply") || text.contains("Resolve all conflicts")
}

fn run(session: &Session, kind: &str, args: &[&str], summary: String) -> Api<Value> {
    let git = runner(session)?;
    let _writing = session.writing.lock().unwrap_or_else(|e| e.into_inner());
    let mut before = Before::take(git);
    // During a rebase, HEAD is the commit being moved. Where to go back to (the branch and commit before starting)
    // is in files git wrote. When the rebase finishes via continue or skip, it must be possible to undo back there.
    if let Some((head, branch)) = rebase_origin(session) {
        before.head = Some(head);
        before.head_ref = branch;
    }
    let output = match git.run(args, None) {
        Ok(out) => format!("{}{}", String::from_utf8_lossy(&out.stdout), out.stderr),
        Err(e) if stopped_on_conflict(&e) => e.to_string(),
        Err(e) => return Err(classify(e)),
    };
    // Stopped on conflicts means the operation isn't finished. Exclude it from undo (then "abort" is the undo).
    let partial = repo_state(session).kind != "none";
    record_with(session, kind, &[], before, false, summary, Extra { partial, ..Default::default() });
    finish(session, output)
}

/// The commit and branch before the rebase started. `None` if no rebase is in progress.
fn rebase_origin(session: &Session) -> Option<(String, Option<String>)> {
    let dir = session.repo.to_thread_local().path().to_owned();
    ["rebase-merge", "rebase-apply"].iter().find_map(|folder| {
        let head = first_line(&dir.join(folder).join("orig-head"))?;
        let branch = first_line(&dir.join(folder).join("head-name")).filter(|name| name.starts_with("refs/"));
        Some((head, branch))
    })
}

pub(crate) fn idle(session: &Session) -> Api<()> {
    let state = repo_state(session);
    if state.kind == "none" {
        Ok(())
    } else {
        Err(ApiError::new("busy", format!("{} in progress; finish or abort it first", state.kind)))
    }
}

/// Merges `name` into the current branch.
pub fn merge(session: &Session, input: NameIn) -> Api<Value> {
    target(runner(session)?, &input.name)?;
    idle(session)?;
    run(session, "merge", &["merge", "--no-edit", &input.name], input.name.clone())
}

/// Moves the current branch's commits onto `name`.
pub fn rebase(session: &Session, input: NameIn) -> Api<Value> {
    target(runner(session)?, &input.name)?;
    idle(session)?;
    run(session, "rebase", &["rebase", &input.name], input.name.clone())
}

pub fn continue_op(session: &Session) -> Api<Value> {
    let git = runner(session)?;
    let state = repo_state(session);
    let left = status::read(git).map_err(classify)?.conflicted.len();
    if left > 0 {
        return Err(ApiError::new("bad-request", format!("{left} conflicts are still unresolved")));
    }
    match state.kind.as_str() {
        "merge" => run(session, "merge-continue", &["commit", "--no-edit"], state.label),
        "rebase" => run(session, "rebase-continue", &["rebase", "--continue"], state.label),
        "cherry-pick" => run(session, "cherry-pick-continue", &["cherry-pick", "--continue"], state.label),
        "revert" => run(session, "revert-continue", &["revert", "--continue"], state.label),
        _ => Err(ApiError::new("bad-request", "no merge or rebase to continue")),
    }
}

/// Skips the current commit in a rebase. That commit's changes are discarded.
pub fn skip(session: &Session) -> Api<Value> {
    let state = repo_state(session);
    if state.kind != "rebase" {
        return Err(ApiError::new("bad-request", "skip is only possible during a rebase"));
    }
    run(session, "rebase-skip", &["rebase", "--skip"], state.label)
}

/// Goes back to before it started. Conflicts resolved in the meantime are discarded.
pub fn abort(session: &Session) -> Api<Value> {
    let state = repo_state(session);
    let command = match state.kind.as_str() {
        "merge" => "merge",
        "rebase" => "rebase",
        "cherry-pick" => "cherry-pick",
        "revert" => "revert",
        _ => return Err(ApiError::new("bad-request", "no merge or rebase to abort")),
    };
    run(session, &format!("{command}-abort"), &[command, "--abort"], state.label)
}

/// The three contents of a conflicted file — common ancestor (1), ours (2), theirs (3). `None` if the file doesn't exist on that side.
struct Stages {
    base: Option<Vec<u8>>,
    ours: Option<Vec<u8>>,
    theirs: Option<Vec<u8>>,
}

fn stages(git: &Git, path: &str) -> Api<Stages> {
    // Literal: `[id]` or `*` in a name is that name, not a pattern matching other files.
    let listed = git.run(&["--literal-pathspecs", "ls-files", "-u", "-z", "--", path], None).map_err(classify)?;
    let present: Vec<u8> = String::from_utf8_lossy(&listed.stdout)
        .split('\0')
        .filter_map(|entry| {
            let (info, name) = entry.split_once('\t')?;
            // A folder's name would list the conflicts inside it: only this very file counts.
            (name == path).then_some(())?;
            info.split(' ').nth(2)?.parse().ok()
        })
        .collect();
    if present.is_empty() {
        return Err(ApiError::new("stale", format!("{path}: not in conflict (it may already be resolved)")));
    }
    let read = |n: u8| present.contains(&n).then(|| blob(git, &format!(":{n}:{path}")));
    Ok(Stages { base: read(1), ours: read(2), theirs: read(3) })
}

fn token(stages: &Stages) -> String {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (&stages.base, &stages.ours, &stages.theirs).hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// Segments as raw bytes. Display text is decoded from these.
enum Piece {
    Text(Vec<u8>),
    Conflict { ours: Vec<u8>, base: Vec<u8>, theirs: Vec<u8> },
}

/// Gets segments by having git re-merge the three contents. Regardless of the user's `merge.conflictStyle`,
/// markers including the common ancestor are requested, with long marker lines so they aren't confused with content.
fn pieces(session: &Session, git: &Git, stages: &Stages) -> Api<Vec<Piece>> {
    // A folder of its own per call: conflicts can be read while another is being resolved.
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = session.repo.to_thread_local().path().join("ctxcairn").join("tmp").join(format!("{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| ApiError::new("git", e.to_string()))?;
    // Removed however this returns.
    struct Remove<'a>(&'a std::path::Path);
    impl Drop for Remove<'_> {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(self.0);
        }
    }
    let _remove = Remove(&dir);
    let file = |name: &str, data: &Option<Vec<u8>>| -> Api<String> {
        let path = dir.join(name);
        std::fs::write(&path, data.as_deref().unwrap_or_default()).map_err(|e| ApiError::new("git", e.to_string()))?;
        Ok(path.to_string_lossy().into_owned())
    };
    let (ours, base, theirs) = (file("ours", &stages.ours)?, file("base", &stages.base)?, file("theirs", &stages.theirs)?);
    let marker_len = marker_size(&[stages.ours.as_deref().unwrap_or_default(), stages.base.as_deref().unwrap_or_default(), stages.theirs.as_deref().unwrap_or_default()]);
    let size = format!("--marker-size={marker_len}");
    // The exit code is the number of conflicts, up to 127 (nonzero is not a failure); above that, or none (a signal),
    // git failed and what it printed is not the merged file.
    let (code, out) = git
        .run_raw(&["merge-file", "-p", "--diff3", &size, &ours, &base, &theirs], None)
        .map_err(classify)?;
    if !code.is_some_and(|c| (0..=127).contains(&c)) {
        return Err(ApiError::new("git", format!("git merge-file failed: {}", out.stderr.trim())));
    }

    let marker = |c: u8| vec![c; marker_len];
    let (start, middle, split, end) = (marker(b'<'), marker(b'|'), marker(b'='), marker(b'>'));
    let mut list = Vec::new();
    let mut plain = Vec::new();
    let (mut o, mut b, mut t) = (Vec::new(), Vec::new(), Vec::new());
    // 0 content, 1 ours, 2 common ancestor, 3 theirs
    let mut zone = 0;
    for line in out.stdout.split_inclusive(|&c| c == b'\n') {
        let is = |m: &[u8]| line.starts_with(m) && line.get(m.len()).is_none_or(|&c| c == b' ' || c == b'\n' || c == b'\r');
        match zone {
            0 if is(&start) => {
                if !plain.is_empty() {
                    list.push(Piece::Text(std::mem::take(&mut plain)));
                }
                zone = 1;
            }
            1 if is(&middle) => zone = 2,
            1 | 2 if is(&split) => zone = 3,
            3 if is(&end) => {
                list.push(Piece::Conflict {
                    ours: std::mem::take(&mut o),
                    base: std::mem::take(&mut b),
                    theirs: std::mem::take(&mut t),
                });
                zone = 0;
            }
            0 => plain.extend_from_slice(line),
            1 => o.extend_from_slice(line),
            2 => b.extend_from_slice(line),
            _ => t.extend_from_slice(line),
        }
    }
    // A conflict left open at the end would drop what follows its start; refuse rather than save a shortened file.
    if zone != 0 {
        return Err(ApiError::new("git", "the merged text ends inside a conflict".to_owned()));
    }
    if !plain.is_empty() {
        list.push(Piece::Text(plain));
    }
    Ok(list)
}

#[derive(Deserialize)]
pub struct PathIn {
    path: String,
}

pub fn conflict_file(session: &Session, input: PathIn) -> Api<Value> {
    let git = runner(session)?;
    let stages = stages(git, &input.path)?;
    let mut out = ConflictFile { path: input.path.clone(), token: token(&stages), ..Default::default() };
    out.deleted_by = match (&stages.ours, &stages.theirs) {
        (None, _) => Some("ours".to_owned()),
        (_, None) => Some("theirs".to_owned()),
        _ => None,
    };
    let all = [&stages.base, &stages.ours, &stages.theirs];
    out.binary = all.iter().any(|s| s.as_deref().is_some_and(diff::is_binary));
    let largest = all.iter().map(|s| s.as_ref().map_or(0, Vec::len)).max().unwrap_or(0);
    if out.binary || out.deleted_by.is_some() || largest > MAX_EDITABLE {
        return json(out);
    }
    // Shown on screen decoded with the encoding of our side's content.
    let encoding = text::decode(stages.ours.as_deref().unwrap_or_default(), None).encoding;
    let show = |bytes: &[u8]| text::decode(bytes, Some(encoding)).text;
    out.encoding = encoding.to_owned();
    out.editable = true;
    for piece in pieces(session, git, &stages)? {
        out.segments.push(match piece {
            Piece::Text(bytes) => ConflictSegment { text: show(&bytes), ..Default::default() },
            Piece::Conflict { ours, base, theirs } => {
                out.conflicts += 1;
                ConflictSegment { conflict: true, text: String::new(), ours: show(&ours), base: show(&base), theirs: show(&theirs) }
            }
        });
    }
    json(out)
}

#[derive(Deserialize)]
pub struct Choice {
    /// `ours` · `theirs` · `both` (ours first) · `both-theirs-first` · `base` · `text`
    pick: String,
    /// The hand-written content when `text`.
    #[serde(default)]
    text: String,
}

#[derive(Deserialize)]
pub struct ResolveIn {
    path: String,
    token: String,
    /// One per conflict segment, in the order they appear in the file.
    choices: Vec<Choice>,
}

/// Rebuilds and writes the file as chosen per segment, and marks it resolved (`git add`).
pub fn conflict_resolve(session: &Session, input: ResolveIn) -> Api<Value> {
    let git = runner(session)?;
    let _writing = session.writing.lock().unwrap_or_else(|e| e.into_inner());
    let stages = stages(git, &input.path)?;
    if token(&stages) != input.token {
        return Err(ApiError::new("stale", "the file changed in the meantime; reopen the conflict and choose again"));
    }
    let ours_blob = stages.ours.as_deref().unwrap_or_default();
    // Hand-written text is inserted matching the file's line endings and encoding.
    let crlf = memchr::memmem::find(ours_blob, b"\r\n").is_some();
    let encoding = text::decode(ours_blob, None).encoding;
    let list = pieces(session, git, &stages)?;
    let wanted = list.iter().filter(|p| matches!(p, Piece::Conflict { .. })).count();
    if wanted != input.choices.len() {
        return Err(ApiError::new("bad-request", format!("{wanted} conflicts but {} choices were given", input.choices.len())));
    }
    let mut result = Vec::new();
    let mut choices = input.choices.iter();
    for piece in list {
        match piece {
            Piece::Text(bytes) => result.extend_from_slice(&bytes),
            Piece::Conflict { ours, base, theirs } => {
                let choice = choices.next().expect("counts were matched above");
                match choice.pick.as_str() {
                    "ours" => result.extend_from_slice(&ours),
                    "theirs" => result.extend_from_slice(&theirs),
                    "base" => result.extend_from_slice(&base),
                    "both" => {
                        result.extend_from_slice(&ours);
                        result.extend_from_slice(&theirs);
                    }
                    "both-theirs-first" => {
                        result.extend_from_slice(&theirs);
                        result.extend_from_slice(&ours);
                    }
                    "text" => {
                        let mut written = choice.text.replace("\r\n", "\n");
                        // This text goes where a line used to end. Without the trailing newline it would join the next line.
                        if !written.is_empty() && !written.ends_with('\n') && (ours.ends_with(b"\n") || theirs.ends_with(b"\n")) {
                            written.push('\n');
                        }
                        if crlf {
                            written = written.replace('\n', "\r\n");
                        }
                        // As saving a file does: an encoding with no write path (UTF-16), or characters it can't hold,
                        // refuse rather than put in other bytes or `&#...;` in their place.
                        let encoder = encoding_for(encoding);
                        if encoder.output_encoding() != encoder {
                            return Err(ApiError::new("encoding", format!("text can't be written in {}; choose a side instead", encoder.name())));
                        }
                        let (bytes, _, lossy) = encoder.encode(&written);
                        if lossy {
                            return Err(ApiError::new("encoding", format!("some characters cannot be written in {}; nothing was saved", encoder.name())));
                        }
                        result.extend_from_slice(&bytes);
                    }
                    other => return Err(ApiError::new("bad-request", format!("unknown choice: {other}"))),
                }
            }
        }
    }
    // A folder on the way that became a link (to outside, or into `.git`) is refused like any edit's path.
    let target = crate::edit::inside(&session.workdir()?, &input.path)?;
    // Written through, a link in the conflicted file's place would change whatever it points to — even outside.
    if std::fs::symlink_metadata(&target).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(ApiError::new("bad-request", format!("{}: is a symbolic link; resolve it with git", input.path)));
    }
    crate::edit::write_atomic(&target, &result).map_err(|e| ApiError::new("git", e.to_string()))?;
    let before = Before::take(git);
    git.run(&["--literal-pathspecs", "add", "--", &input.path], None).map_err(classify)?;
    record(session, "conflict-resolve", std::slice::from_ref(&input.path), before, false, input.path.clone());
    finish(session, String::new())
}

fn encoding_for(name: &str) -> &'static ctxcairn_read::text::Encoding {
    ctxcairn_read::text::Encoding::for_label(name.as_bytes()).unwrap_or(ctxcairn_read::text::UTF_8)
}

#[derive(Deserialize)]
pub struct SideIn {
    path: String,
    /// `ours` · `theirs`
    side: String,
}

/// Picks one side's file whole. If that side deleted the file, deletes it.
pub fn conflict_side(session: &Session, input: SideIn) -> Api<Value> {
    let git = runner(session)?;
    let _writing = session.writing.lock().unwrap_or_else(|e| e.into_inner());
    let stages = stages(git, &input.path)?;
    let (kept, flag) = match input.side.as_str() {
        "ours" => (stages.ours.is_some(), "--ours"),
        "theirs" => (stages.theirs.is_some(), "--theirs"),
        other => return Err(ApiError::new("bad-request", format!("unknown side: {other}"))),
    };
    let before = Before::take(git);
    if kept {
        git.run(&["--literal-pathspecs", "checkout", flag, "--", &input.path], None).map_err(classify)?;
        git.run(&["--literal-pathspecs", "add", "--", &input.path], None).map_err(classify)?;
    } else {
        git.run(&["--literal-pathspecs", "rm", "-q", "--", &input.path], None).map_err(classify)?;
    }
    record(session, "conflict-side", std::slice::from_ref(&input.path), before, false, format!("{} ({})", input.path, input.side));
    finish(session, String::new())
}
