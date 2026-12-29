//! Worktrees of the open repository — listed, added, and removed.
//!
//! The list itself comes from `ctxcairn_graph::worktrees`, the same reader the graph uses, so paths and ref names
//! agree. Only the change counts need git, one `git status` per other worktree.
//!
//! Adding and removing go through `git worktree`, take the session's write lock, and are recorded in the operation
//! log. Neither is undoable: removing a worktree can lose files.

use std::path::Path;

use ctxcairn_graph::Worktree;
use ctxcairn_write::{Git, status};
use serde::Deserialize;
use serde_json::Value;

use crate::api::{Api, ApiError, json};
use crate::dto::{WorktreeInfo, WorktreeRemovePreview};
use crate::remote::{classify, tip_of, valid_name};
use crate::session::{Manager, Session};
use crate::work::{Before, Extra, record_with};

/// Number of `git status` processes run at once.
const PARALLEL: usize = 6;

pub fn list(session: &Session) -> Vec<WorktreeInfo> {
    let repo = session.repo.to_thread_local();
    let all = ctxcairn_graph::worktrees::list(&repo);
    let snapshot = session.snapshot();
    let hidden = |wt: &Worktree| {
        let name = wt.ref_name();
        snapshot.pack.history.refs.iter().any(|r| r.full_name == name && r.hidden)
    };
    let main_dir = all.iter().find(|w| w.main && !w.bare).map(|w| w.path.clone());
    // Compared in one spelling: the main folder may be spelled through a link, the others as git wrote them.
    let main_real = main_dir.as_deref().map(crate::edit::real);
    let moved = main_dir.as_deref().map(moved_folders).unwrap_or_default();
    let changes = counts(&all);
    all.iter()
        .zip(changes)
        .map(|(wt, changes)| WorktreeInfo {
            path: wt.path.display().to_string(),
            name: wt.name(),
            branch: wt.head_ref.as_deref().map(|r| r.strip_prefix("refs/heads/").unwrap_or(r).to_owned()),
            head: wt.head.map(|id| id.to_string()),
            main: wt.main,
            current: wt.current,
            bare: wt.bare,
            locked: wt.locked.clone(),
            prunable: wt.prunable,
            moved_to: wt
                .prunable
                .then(|| wt.git_dir.file_name())
                .flatten()
                .and_then(|id| moved.iter().find(|(of, _)| of == id))
                .map(|(_, folder)| folder.display().to_string()),
            nested: !wt.main && main_real.as_deref().is_some_and(|m| crate::edit::real(&wt.path).starts_with(m)),
            hidden: hidden(wt),
            changes,
        })
        .collect()
}

/// Folders in `.worktrees/` whose `.git` file names a worktree id that doesn't point back at them: what's left when the
/// repository was moved with its worktrees inside. Each comes with the id from its `.git` file
/// (`gitdir: <old common>/worktrees/<id>`).
fn moved_folders(main: &Path) -> Vec<(std::ffi::OsString, std::path::PathBuf)> {
    let Ok(entries) = std::fs::read_dir(main.join(INSIDE)) else { return Vec::new() };
    entries
        .flatten()
        .filter_map(|e| {
            let text = std::fs::read_to_string(e.path().join(".git")).ok()?;
            let target = Path::new(text.strip_prefix("gitdir:")?.trim());
            // Still linked correctly: not moved. A relative link (`worktree.useRelativePaths`) is relative to the
            // worktree folder; joining leaves an absolute one as it is.
            if e.path().join(target).exists() {
                return None;
            }
            Some((target.file_name()?.to_owned(), e.path()))
        })
        .collect()
}

/// Changed-file counts of the other worktrees, in order. The current one is left out: the UI has its status already.
/// So is a prunable one: a folder still there without its link (`.git` file deleted) isn't a worktree any more, and
/// `git status` in it would walk up and count the repository around it.
fn counts(all: &[Worktree]) -> Vec<Option<u32>> {
    let wanted: Vec<Option<&Path>> =
        all.iter().map(|w| (!w.current && !w.bare && !w.prunable && w.path.is_dir()).then_some(w.path.as_path())).collect();
    let mut out = Vec::with_capacity(all.len());
    for chunk in wanted.chunks(PARALLEL) {
        let done: Vec<Option<u32>> = std::thread::scope(|scope| {
            let handles: Vec<_> = chunk.iter().map(|p| scope.spawn(move || p.and_then(count))).collect();
            handles.into_iter().map(|h| h.join().ok().flatten()).collect()
        });
        out.extend(done);
    }
    out
}

fn count(dir: &Path) -> Option<u32> {
    let s = status::read(&Git::new(dir)).ok()?;
    Some((s.staged.len() + s.unstaged.len() + s.untracked.len() + s.conflicted.len()) as u32)
}

/// Runs worktree commands. A bare repository has no working folder, so git runs in its git folder.
pub(crate) fn runner(session: &Session) -> Git {
    session.git.clone().unwrap_or_else(|| Git::new(&session.common))
}

/// The worktree at `path`, matched the way the list writes paths.
fn find(session: &Session, path: &str) -> Api<Worktree> {
    ctxcairn_graph::worktrees::list(&session.repo.to_thread_local())
        .into_iter()
        .find(|w| w.path.display().to_string() == path)
        .ok_or_else(|| ApiError::new("not-found", format!("not a worktree of this repository: {path}")))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SuggestIn {
    #[serde(default)]
    branch: String,
    /// `inside` (the default): `.worktrees/<branch>` in the repository. `sibling`: next to the repository.
    #[serde(default)]
    location: String,
    /// The folder to put worktrees in, chosen in settings. Overrides `location`.
    base: Option<String>,
}

/// The folder in the main worktree that holds worktrees made there.
pub(crate) const INSIDE: &str = ".worktrees";

/// Where the create dialog suggests a new worktree, numbered if that folder exists:
/// - `.worktrees/<branch>` inside the repository, by default. A bare repository has no working folder, so it falls
///   back to the next one.
/// - `<repository>-<branch>` next to the repository.
/// - `<repository>-<branch>` in the folder chosen in settings.
pub fn suggest(session: &Session, input: SuggestIn) -> Api<Value> {
    let chosen = input.base.as_deref().map(str::trim).filter(|b| !b.is_empty()).map(Path::new);
    if chosen.is_some_and(|b| !b.is_absolute()) {
        return Err(ApiError::new("bad-request", "the worktree folder in settings must be absolute"));
    }
    let repo = session.repo_name.strip_suffix(".git").unwrap_or(&session.repo_name);
    let slug = slug(&input.branch);
    let inside = session.main.as_deref().filter(|_| chosen.is_none() && input.location != "sibling").map(|m| m.join(INSIDE));
    let (parent, stem) = match inside {
        Some(dir) => (dir, if slug.is_empty() { "worktree".to_owned() } else { slug }),
        None => {
            let next_to = session.main.as_deref().unwrap_or(&session.common).parent();
            let parent = chosen.or(next_to).ok_or_else(|| ApiError::new("bad-request", "the repository has no parent folder"))?;
            (parent.to_owned(), if slug.is_empty() { format!("{repo}-worktree") } else { format!("{repo}-{slug}") })
        }
    };
    let mut path = parent.join(&stem);
    let mut n = 2;
    while path.exists() {
        path = parent.join(format!("{stem}-{n}"));
        n += 1;
    }
    json(path.display().to_string())
}

/// A branch name as one folder name: `/` and anything unsafe in file names become `-`.
fn slug(branch: &str) -> String {
    let mut out = String::new();
    for c in branch.trim().chars() {
        let keep = c.is_alphanumeric() || matches!(c, '-' | '_' | '.');
        if keep {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches(|c| c == '-' || c == '.').to_owned()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddIn {
    path: String,
    /// An existing branch to check out.
    branch: Option<String>,
    /// A new branch to create, starting at `start`.
    new_branch: Option<String>,
    /// Where a new branch or a detached worktree starts. `HEAD` when absent.
    start: Option<String>,
    #[serde(default)]
    detach: bool,
    /// The new branch follows `start` (a remote branch) as its upstream, whatever `branch.autoSetupMerge` says.
    #[serde(default)]
    track: bool,
}

/// `git worktree add`. Returns the new worktree's path.
pub fn add(session: &Session, input: AddIn) -> Api<Value> {
    let git = runner(session);
    let path = input.path.trim();
    if path.is_empty() || !Path::new(path).is_absolute() {
        return Err(ApiError::new("bad-request", "the worktree path must be absolute"));
    }
    let mut args: Vec<&str> = vec!["worktree", "add"];
    if let Some(name) = input.new_branch.as_deref() {
        valid_name(&git, name)?;
        args.extend(["-b", name]);
        if input.track {
            args.push("--track");
        }
    } else if input.detach {
        args.push("--detach");
    }
    args.push("--");
    args.push(path);
    match (&input.new_branch, &input.branch) {
        (None, Some(branch)) if !input.detach => args.push(branch),
        _ => args.extend(input.start.as_deref()),
    }
    let _writing = session.writing.lock().unwrap_or_else(|e| e.into_inner());
    // Without an ignore rule, the main worktree would list `.worktrees/` as untracked. Added before the folder exists.
    // Compared with links resolved: the path may be typed in its real spelling while the repository was opened through
    // a link, or the other way round.
    if let Some(main) = &session.main
        && crate::edit::real(Path::new(path)).starts_with(crate::edit::real(&main.join(INSIDE)))
    {
        ignore_inside(session, main).map_err(|e| ApiError::new("io", format!("info/exclude: {e}")))?;
    }
    let before = Before::take(&git);
    git.run(&args, None).map_err(classify)?;
    let extra = Extra { branch: input.new_branch.clone().or(input.branch.clone()), ..Default::default() };
    record_with(session, "worktree-add", &[], before, false, path.to_owned(), extra);
    json(path)
}

/// What removing a worktree would lose, for the confirmation.
pub fn remove_preview(session: &Session, input: PathIn) -> Api<Value> {
    let wt = find(session, &input.path)?;
    json(removal_state(&runner(session), &wt)?)
}

fn removal_state(git: &Git, wt: &Worktree) -> Api<WorktreeRemovePreview> {
    use std::hash::{Hash, Hasher};

    let branch = wt.head_ref.as_deref().and_then(|r| r.strip_prefix("refs/heads/")).map(str::to_owned);
    // A prunable worktree (its `.git` file gone) has no status of its own: `git status` there would list the
    // changes of the repository around it, which removing this worktree doesn't touch.
    let usable = wt.path.is_dir() && !wt.prunable;
    let target = Git::new(&wt.path);
    let state = if usable { status::read(&target).map_err(classify)? } else { status::Status::default() };
    let mut changes: Vec<_> = state.conflicted.iter().chain(&state.staged).chain(&state.unstaged).chain(&state.untracked)
        .map(|e| e.path.clone()).collect();
    changes.sort();
    changes.dedup();
    let mut ignored = if usable { status::ignored(&target).map_err(classify)? } else { Vec::new() };
    let unique = unique(git, wt)?;
    // Include reachability (`unique`), lock state, and ignored files in the token so removing fails with
    // `preview-changed` if another branch drops a detached HEAD's commit or new ignored files appear after preview.
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    (wt.head, &wt.head_ref, &wt.locked, wt.prunable, unique).hash(&mut hash);
    if usable {
        let mut tracked_and_ignored = changes.clone();
        tracked_and_ignored.extend(ignored.iter().cloned());
        tracked_and_ignored.sort();
        tracked_and_ignored.dedup();
        crate::work::change_token(&target, &state, &tracked_and_ignored, true)?.hash(&mut hash);
    }
    let token = format!("{:016x}", hash.finish());
    let total = changes.len() as u32;
    changes.truncate(MAX_LISTED);
    let ignored_total = ignored.len() as u32;
    ignored.truncate(MAX_LISTED);
    Ok(WorktreeRemovePreview {
        token,
        path: wt.path.display().to_string(),
        name: wt.name(),
        main: wt.main,
        current: wt.current,
        locked: wt.locked.clone(),
        unique,
        branch,
        changes,
        changes_total: total,
        ignored,
        ignored_total,
    })
}

/// Files listed in the remove confirmation. The total is given separately.
const MAX_LISTED: usize = 50;

/// Commits only this worktree reaches: on its branch but on no other branch or remote branch, or, when detached,
/// reachable from its `HEAD` alone. Removing the worktree (and deleting its branch) would leave them unreachable.
fn unique(git: &Git, wt: &Worktree) -> Api<u32> {
    let Some(head) = wt.head else { return Ok(0) };
    let tip = wt.head_ref.clone().unwrap_or_else(|| head.to_string());
    // For `--branches`, the pattern is the name without `refs/heads/`. It applies only to the `--branches` after it.
    let exclude = wt.head_ref.as_deref().and_then(|r| r.strip_prefix("refs/heads/")).map(|b| format!("--exclude={b}"));
    let mut args = vec!["rev-list", "--count", tip.as_str(), "--not"];
    args.extend(exclude.as_deref());
    args.extend(["--branches", "--remotes"]);
    let out = git.run(&args, None).map_err(classify)?;
    String::from_utf8_lossy(&out.stdout).trim().parse().map_err(|_| ApiError::new("git", "Cannot count unique commits"))
}

#[derive(Deserialize)]
pub struct PathIn {
    path: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoveIn {
    token: Option<String>,
    path: String,
    /// Remove even with changes. They are lost.
    #[serde(default)]
    force: bool,
    /// Also delete the worktree's branch. Refused if the branch has commits found nowhere else.
    #[serde(default)]
    delete_branch: bool,
}

/// `git worktree remove`. Not for the main worktree or the one this session shows, not for a locked one, and not
/// while that worktree's own session runs a fetch, pull, push, or a change such as a commit. Its session is closed
/// just before removing, once nothing else can refuse, so a refused removal leaves it open. Returns the worktree list.
pub fn remove(manager: &Manager, session: &Session, input: RemoveIn) -> Api<Value> {
    let wt = find(session, &input.path)?;
    if wt.main {
        return Err(ApiError::new("bad-request", "the main worktree can't be removed"));
    }
    if wt.current {
        return Err(ApiError::new("bad-request", "the worktree being viewed can't be removed from inside itself"));
    }
    if wt.locked.is_some() {
        return Err(ApiError::new("bad-request", "the worktree is locked; unlock it first"));
    }
    let git = runner(session);
    let branch = wt.head_ref.as_deref().and_then(|r| r.strip_prefix("refs/heads/")).map(str::to_owned);
    let doomed = input.delete_branch.then(|| branch.clone()).flatten();
    // git refuses to remove a worktree with changes unless forced. Asked here first, so that refusal too comes before
    // the worktree's session is closed. A status that can't be read is left for git to judge, and so is a prunable one,
    // where `git status` would read the repository around it.
    if !input.force
        && !wt.prunable
        && let Ok(s) = status::read(&Git::new(&wt.path))
        && !(s.staged.is_empty() && s.unstaged.is_empty() && s.untracked.is_empty() && s.conflicted.is_empty())
    {
        return Err(ApiError::new("local-changes", "the worktree has changes that removing it would lose"));
    }
    let path = wt.path.display().to_string();
    let _writing = session.writing.lock().unwrap_or_else(|e| e.into_inner());
    let open = manager.find(&wt.path);
    // Held until the removal is done, so no change in those sessions can start after the check.
    let mut held = Vec::new();
    for target in &open {
        if target.job.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
            return Err(ApiError::new("busy", "a remote operation is running in that worktree"));
        }
        // Only tried, never waited for: two sessions removing each other's worktrees would otherwise each hold their
        // own lock and wait for the other's.
        match target.writing.try_lock() {
            Ok(guard) => held.push(guard),
            Err(std::sync::TryLockError::Poisoned(e)) => held.push(e.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => return Err(ApiError::new("busy", "that worktree is being changed right now")),
        }
    }
    let unique_count = if let Some(expected) = input.token {
        let latest = find(session, &path)?;
        let current = removal_state(&git, &latest)?;
        if current.token != expected || latest.head != wt.head || latest.head_ref != wt.head_ref || latest.locked.is_some() {
            return Err(ApiError::new("preview-changed", "The worktree changed. Review it again before removing."));
        }
        current.unique
    } else if doomed.is_some() {
        unique(&git, &wt)?
    } else {
        0
    };
    if doomed.is_some() && unique_count > 0 {
        return Err(ApiError::new("bad-request", "the branch has commits found nowhere else, so it is kept"));
    }
    // Closed, and their watchers stopped, before git deletes the folder they watch. (`open` keeps the sessions
    // themselves alive until the end, so the watchers are stopped here rather than left to go with them.)
    for target in &open {
        manager.close(target.id);
        target.stop_watchers();
    }
    let before = Before::take(&git);
    let mut args = vec!["worktree", "remove"];
    if input.force {
        args.push("--force");
    }
    args.extend(["--", path.as_str()]);
    git.run(&args, None).map_err(classify)?;
    record_with(session, "worktree-remove", &[], before, input.force, path.clone(), Extra { branch: branch.clone(), ..Default::default() });
    drop(held);
    // Only if it still points where it did when checked for commits found nowhere else.
    let checked = wt.head.map(|h| h.to_string());
    // A worktree on a branch with no commit yet (`checked` None) has no branch to delete.
    if let Some(name) = doomed.filter(|name| checked.is_some() && tip_of(&git, name) == checked) {
        // Recorded like any branch deletion, so undo can bring it back.
        let before = Before::take(&git);
        let tip = tip_of(&git, &name);
        git.run(&["branch", "-D", "--", &name], None).map_err(classify)?;
        record_with(session, "branch-delete", &[], before, false, name.clone(), Extra { branch: Some(name), tip, ..Default::default() });
    }
    tidy_inside(session);
    json(list(session))
}

/// Adds `/.worktrees/` to `<common>/info/exclude` unless a rule already ignores it. That file is the repository's own,
/// never committed, and shared by all its worktrees. The rule is never taken out again: it may serve the user too.
fn ignore_inside(session: &Session, main: &Path) -> std::io::Result<()> {
    let probe = Git::new(main);
    // Asked with a trailing `/`, since the folder may not exist yet. A blank line in a CRLF `.gitignore` (the usual
    // checkout on Windows) becomes an empty rule that matches such a path without ignoring anything, so a match only
    // counts when its rule isn't empty. `-v -z` gives source, line, rule, and path, each ended by a NUL (`-z` needs
    // `--stdin`).
    let pattern = format!("{INSIDE}/");
    if let Ok((Some(0), out)) = probe.run_raw(&["check-ignore", "-v", "-z", "--no-index", "--stdin"], Some(pattern.as_bytes()))
        && out.stdout.split(|&b| b == 0).nth(2).is_some_and(|rule| !rule.is_empty())
    {
        return Ok(());
    }
    let file = session.common.join("info").join("exclude");
    std::fs::create_dir_all(file.parent().unwrap_or(&session.common))?;
    // As bytes: a file in another encoding is kept as it is, not replaced. Only a missing one starts empty.
    let mut text = match std::fs::read(&file) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e),
    };
    if !text.is_empty() && !text.ends_with(b"\n") {
        text.push(b'\n');
    }
    text.extend_from_slice(format!("/{INSIDE}/\n").as_bytes());
    std::fs::write(&file, text)
}

/// Removes `.worktrees/` once the last worktree in it is gone. A folder holding anything else is left alone.
fn tidy_inside(session: &Session) {
    if let Some(main) = &session.main {
        let dir = main.join(INSIDE);
        if std::fs::read_dir(&dir).is_ok_and(|mut entries| entries.next().is_none()) {
            let _ = std::fs::remove_dir(&dir);
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PruneIn {
    /// Only report what would be pruned.
    #[serde(default)]
    dry_run: bool,
}

/// `git worktree prune`: forgets worktrees whose folder is gone. Returns git's report, one line per worktree
/// (`Removing worktrees/<id>: <reason>`), so the UI can show what it would do before doing it.
pub fn prune(session: &Session, input: PruneIn) -> Api<Value> {
    let git = runner(session);
    let args: &[&str] = if input.dry_run { &["worktree", "prune", "--dry-run", "--verbose"] } else { &["worktree", "prune", "--verbose"] };
    let _writing = (!input.dry_run).then(|| session.writing.lock().unwrap_or_else(|e| e.into_inner()));
    let before = (!input.dry_run).then(|| Before::take(&git));
    let out = git.run(args, None).map_err(classify)?;
    // The report goes to stderr.
    let lines: Vec<String> = out.stderr.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_owned).collect();
    if let Some(before) = before
        && !lines.is_empty()
    {
        record_with(session, "worktree-prune", &[], before, false, lines.join("; "), Extra::default());
        tidy_inside(session);
    }
    json(lines)
}

#[derive(Deserialize)]
pub struct LockIn {
    path: String,
    /// Shown to whoever tries to remove or prune it.
    reason: Option<String>,
    lock: bool,
}

/// `git worktree lock` / `unlock`. A locked worktree isn't removed or pruned, for example while its folder is on a
/// disk that isn't always attached. Returns the worktree list.
pub fn lock(session: &Session, input: LockIn) -> Api<Value> {
    let wt = find(session, &input.path)?;
    if wt.main {
        return Err(ApiError::new("bad-request", "the main worktree can't be locked"));
    }
    let git = runner(session);
    let path = wt.path.display().to_string();
    let reason = input.reason.as_deref().map(str::trim).filter(|r| !r.is_empty());
    let mut args = vec!["worktree", if input.lock { "lock" } else { "unlock" }];
    if let (true, Some(reason)) = (input.lock, reason) {
        args.extend(["--reason", reason]);
    }
    args.extend(["--", path.as_str()]);
    let _writing = session.writing.lock().unwrap_or_else(|e| e.into_inner());
    let before = Before::take(&git);
    git.run(&args, None).map_err(classify)?;
    let kind = if input.lock { "worktree-lock" } else { "worktree-unlock" };
    record_with(session, kind, &[], before, false, path, Extra::default());
    json(list(session))
}

/// `git worktree repair` for a worktree whose folder was found in `.worktrees/` after the repository moved. It
/// rewrites the links both ways. Returns the worktree list.
pub fn repair(session: &Session, input: PathIn) -> Api<Value> {
    let listed = list(session);
    let folder = listed
        .iter()
        .find(|w| w.path == input.path)
        .and_then(|w| w.moved_to.clone())
        .ok_or_else(|| ApiError::new("not-found", format!("no moved folder found for {}", input.path)))?;
    let git = runner(session);
    let _writing = session.writing.lock().unwrap_or_else(|e| e.into_inner());
    let before = Before::take(&git);
    git.run(&["worktree", "repair", "--", &folder], None).map_err(classify)?;
    record_with(session, "worktree-repair", &[], before, false, folder, Extra::default());
    json(list(session))
}
