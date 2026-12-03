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
            nested: !wt.main && main_dir.as_deref().is_some_and(|m| wt.path.starts_with(m)),
            hidden: hidden(wt),
            changes,
        })
        .collect()
}

/// Changed-file counts of the other worktrees, in order. The current one is left out: the UI has its status already.
fn counts(all: &[Worktree]) -> Vec<Option<u32>> {
    let wanted: Vec<Option<&Path>> =
        all.iter().map(|w| (!w.current && !w.bare && w.path.is_dir()).then_some(w.path.as_path())).collect();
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
fn runner(session: &Session) -> Git {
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
    /// The folder to put worktrees in, chosen in settings. Next to the repository when absent.
    base: Option<String>,
}

/// Where the create dialog suggests a new worktree: a folder named `<repository>-<branch>` next to the repository, or
/// in the folder chosen in settings, numbered if that folder exists.
pub fn suggest(session: &Session, input: SuggestIn) -> Api<Value> {
    let chosen = input.base.as_deref().map(str::trim).filter(|b| !b.is_empty()).map(Path::new);
    if chosen.is_some_and(|b| !b.is_absolute()) {
        return Err(ApiError::new("bad-request", "the worktree folder in settings must be absolute"));
    }
    let next_to = session.main.as_deref().unwrap_or(&session.common).parent();
    let parent = chosen.or(next_to).ok_or_else(|| ApiError::new("bad-request", "the repository has no parent folder"))?;
    let repo = session.repo_name.strip_suffix(".git").unwrap_or(&session.repo_name);
    let slug = slug(&input.branch);
    let stem = if slug.is_empty() { format!("{repo}-worktree") } else { format!("{repo}-{slug}") };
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
    let before = Before::take(&git);
    git.run(&args, None).map_err(classify)?;
    let extra = Extra { branch: input.new_branch.clone().or(input.branch.clone()), ..Default::default() };
    record_with(session, "worktree-add", &[], before, false, path.to_owned(), extra);
    json(path)
}

/// What removing a worktree would lose, for the confirmation.
pub fn remove_preview(session: &Session, input: PathIn) -> Api<Value> {
    let wt = find(session, &input.path)?;
    let git = runner(session);
    let branch = wt.head_ref.as_deref().and_then(|r| r.strip_prefix("refs/heads/")).map(str::to_owned);
    let (changes, total) = match status::read(&Git::new(&wt.path)) {
        Ok(s) if wt.path.is_dir() => {
            let all: Vec<String> =
                s.conflicted.iter().chain(&s.staged).chain(&s.unstaged).chain(&s.untracked).map(|e| e.path.clone()).collect();
            let total = all.len() as u32;
            (all.into_iter().take(MAX_LISTED).collect(), total)
        }
        _ => (Vec::new(), 0),
    };
    json(WorktreeRemovePreview {
        path: wt.path.display().to_string(),
        name: wt.name(),
        main: wt.main,
        current: wt.current,
        locked: wt.locked.clone(),
        unique: unique(&git, &wt),
        branch,
        changes,
        changes_total: total,
    })
}

/// Files listed in the remove confirmation. The total is given separately.
const MAX_LISTED: usize = 50;

/// Commits only this worktree reaches: on its branch but on no other branch or remote branch, or, when detached,
/// reachable from its `HEAD` alone. Removing the worktree (and deleting its branch) would leave them unreachable.
fn unique(git: &Git, wt: &Worktree) -> u32 {
    let Some(head) = wt.head else { return 0 };
    let tip = wt.head_ref.clone().unwrap_or_else(|| head.to_string());
    // For `--branches`, the pattern is the name without `refs/heads/`. It applies only to the `--branches` after it.
    let exclude = wt.head_ref.as_deref().and_then(|r| r.strip_prefix("refs/heads/")).map(|b| format!("--exclude={b}"));
    let mut args = vec!["rev-list", "--count", tip.as_str(), "--not"];
    args.extend(exclude.as_deref());
    args.extend(["--branches", "--remotes"]);
    match git.run_raw(&args, None) {
        Ok((Some(0), out)) => String::from_utf8_lossy(&out.stdout).trim().parse().unwrap_or(0),
        _ => 0,
    }
}

#[derive(Deserialize)]
pub struct PathIn {
    path: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoveIn {
    path: String,
    /// Remove even with changes. They are lost.
    #[serde(default)]
    force: bool,
    /// Also delete the worktree's branch. Refused if the branch has commits found nowhere else.
    #[serde(default)]
    delete_branch: bool,
}

/// `git worktree remove`. Not for the main worktree or the one this session shows, and not while that worktree's
/// own session runs a fetch, pull, or push. Its session is closed first. Returns the worktree list.
pub fn remove(manager: &Manager, session: &Session, input: RemoveIn) -> Api<Value> {
    let wt = find(session, &input.path)?;
    if wt.main {
        return Err(ApiError::new("bad-request", "the main worktree can't be removed"));
    }
    if wt.current {
        return Err(ApiError::new("bad-request", "the worktree being viewed can't be removed from inside itself"));
    }
    if let Some(open) = manager.find(&wt.path) {
        if open.job.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
            return Err(ApiError::new("busy", "a remote operation is running in that worktree"));
        }
        manager.close(open.id);
    }
    let git = runner(session);
    let branch = wt.head_ref.as_deref().and_then(|r| r.strip_prefix("refs/heads/")).map(str::to_owned);
    let doomed = input.delete_branch.then(|| branch.clone()).flatten();
    if doomed.is_some() && unique(&git, &wt) > 0 {
        return Err(ApiError::new("bad-request", "the branch has commits found nowhere else, so it is kept"));
    }
    let path = wt.path.display().to_string();
    let _writing = session.writing.lock().unwrap_or_else(|e| e.into_inner());
    let before = Before::take(&git);
    let mut args = vec!["worktree", "remove"];
    if input.force {
        args.push("--force");
    }
    args.extend(["--", path.as_str()]);
    git.run(&args, None).map_err(classify)?;
    record_with(session, "worktree-remove", &[], before, input.force, path.clone(), Extra { branch: branch.clone(), ..Default::default() });
    if let Some(name) = doomed {
        // Recorded like any branch deletion, so undo can bring it back.
        let before = Before::take(&git);
        let tip = tip_of(&git, &name);
        git.run(&["branch", "-D", "--", &name], None).map_err(classify)?;
        record_with(session, "branch-delete", &[], before, false, name.clone(), Extra { branch: Some(name), tip, ..Default::default() });
    }
    json(list(session))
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
