//! Undo and redo.
//!
//! Restores the repository to an earlier state using the before/after states recorded in the operation log (`oplog`). Two principles.
//!
//! - **Only undo when things are exactly as recorded.** If HEAD, branches, or the index differ from the recorded "after" state, the
//!   repository was changed outside the app (or by another non-undoable operation). Then nothing is done and the user is told.
//! - **Only use commands that lose nothing.** Refs are moved with `update-ref` checking the old value; when the working folder
//!   must move too, `reset --keep` — git refuses by itself if either condition fails. `reset --hard` is never used.
//!
//! Undone commits aren't deleted. They remain in the reflog, and "redo" restores them exactly.

use std::collections::HashSet;

use ctxcairn_write::{Git, Operation};
use serde_json::Value;

use crate::api::{Api, ApiError, json};
use crate::dto::{OpEntry, OpHistory, OpNext, UndoResult};
use crate::merge::idle;
use crate::remote::{branch_list, classify, tip_of};
use crate::session::Session;
use crate::work::{Before, Extra, read_status, record_with, runner};

/// Number of records sent to the screen. The log file itself is not trimmed.
const MAX_ENTRIES: usize = 200;
const ZERO: &str = "0000000000000000000000000000000000000000";

#[derive(Clone, Copy, PartialEq)]
enum Way {
    Undo,
    Redo,
}

/// Kinds of undo method.
enum Plan {
    /// Only staging changed — read the previous tree into the index.
    Index,
    /// Commit or amend — move only HEAD. The index and working folder stay, leaving things just before the commit.
    Commit,
    /// Merge, rebase, or pull — move HEAD and the working folder together.
    Move,
    BranchCreate,
    BranchDelete,
    BranchRename,
    Switch,
}

/// Returns the method if it can be undone, otherwise the reason (a short tag the screen turns into a sentence).
fn plan(op: &Operation) -> Result<Plan, &'static str> {
    // Records without before/after states can't be undone.
    let modern = op.index_after.is_some() || op.ref_after.is_some();
    let old = |ok: bool| if ok { Ok(()) } else { Err("old-record") };
    match op.kind.as_str() {
        "stage" | "unstage" | "stage-lines" | "unstage-lines" => {
            old(op.index_before.is_some() && op.index_after.is_some())?;
            if op.index_before == op.index_after { Err("nothing") } else { Ok(Plan::Index) }
        }
        "commit" | "amend" | "patch-commit" => {
            old(op.index_after.is_some() && op.head_after.is_some())?;
            if op.head_before == op.head_after { Err("nothing") } else { Ok(Plan::Commit) }
        }
        "merge" | "rebase" | "pull" | "merge-continue" | "rebase-continue" | "rebase-skip" | "cherry-pick-continue" | "revert-continue" => {
            if op.partial {
                return Err("in-progress");
            }
            old(modern)?;
            if op.head_before.is_none() || op.head_before == op.head_after { Err("nothing") } else { Ok(Plan::Move) }
        }
        "branch-create" => old(op.branch.is_some() && op.tip.is_some()).map(|()| Plan::BranchCreate),
        "branch-delete" => old(op.branch.is_some() && op.tip.is_some()).map(|()| Plan::BranchDelete),
        "branch-rename" => old(op.branch.is_some() && op.branch_to.is_some()).map(|()| Plan::BranchRename),
        "branch-switch" => {
            old(modern)?;
            if op.ref_before == op.ref_after && op.head_before == op.head_after { Err("nothing") } else { Ok(Plan::Switch) }
        }
        // Content discarded from the working folder isn't kept anywhere.
        "discard" | "discard-lines" => Err("discard"),
        // What a patch changed in the working folder isn't kept anywhere either. Discarding the changes takes it back.
        "patch-apply" | "patch-apply-index" => Err("patch"),
        // What was pushed stays on the remote even if undone here.
        "push" => Err("pushed-out"),
        "fetch" | "merge-abort" | "rebase-abort" | "cherry-pick-abort" | "revert-abort" => Err("nothing"),
        // Resolved conflicts are rolled back entirely by aborting the merge or rebase.
        "conflict-resolve" | "conflict-side" => Err("conflict"),
        // Deleted files are in the OS trash. The app doesn't restore them.
        "file-delete" => Err("trash"),
        "file-create" | "file-rename" | "file-replace" => Err("file"),
        // Removing a worktree can lose files, so neither direction is undone.
        // Undoing it would mean deleting `.git`, and with it the whole history.
        "repo-init" => Err("init"),
        // A remote's settings, and its branches here that renaming and removing move or delete, are not kept.
        "remote-add" | "remote-rename" | "remote-set-url" | "remote-remove" | "remote-set-head" | "branch-upstream" => Err("remote"),
        // A branch or tag deleted on the remote stays deleted there.
        "push-delete" => Err("pushed-out"),
        "worktree-add" | "worktree-remove" | "worktree-prune" | "worktree-lock" | "worktree-unlock" | "worktree-repair" => Err("worktree"),
        _ => Err("unsupported"),
    }
}

/// Scans the log from the start and sorts out which operations can be undone and redone now.
struct Stacks {
    /// In the order performed. The last is the next to undo.
    undo: Vec<usize>,
    /// In the order undone. The last is the next to redo.
    redo: Vec<usize>,
    undone: HashSet<usize>,
}

fn replay(ops: &[Operation]) -> Stacks {
    let mut stacks = Stacks { undo: Vec::new(), redo: Vec::new(), undone: HashSet::new() };
    for (i, op) in ops.iter().enumerate() {
        let target = op.target.map(|t| t as usize).filter(|t| *t < i);
        match (op.kind.as_str(), target) {
            ("undo", Some(t)) => {
                stacks.undo.retain(|x| *x != t);
                // An entry unreadable since can't be redone; on the redo stack it would stand before the rest.
                if ops[t].kind != ctxcairn_write::oplog::UNREADABLE {
                    stacks.redo.push(t);
                }
                stacks.undone.insert(t);
            }
            ("redo", Some(t)) => {
                stacks.redo.retain(|x| *x != t);
                if ops[t].kind != ctxcairn_write::oplog::UNREADABLE {
                    stacks.undo.push(t);
                }
                stacks.undone.remove(&t);
            }
            ("undo" | "redo", None) => {}
            _ => {
                if plan(op).is_ok() {
                    stacks.undo.push(i);
                    // A new operation makes earlier undone ones non-redoable — history has branched.
                    stacks.redo.clear();
                }
            }
        }
    }
    stacks
}

fn text(git: &Git, args: &[&str]) -> Option<String> {
    match git.run_raw(args, None) {
        Ok((Some(0), out)) => Some(String::from_utf8_lossy(&out.stdout).trim().to_owned()).filter(|s| !s.is_empty()),
        _ => None,
    }
}

/// Whether this commit is already pushed. If so, undoing it diverges from the remote.
fn pushed(git: &Git, id: &str) -> bool {
    text(git, &["for-each-ref", "--count=1", "--contains", id, "refs/remotes"]).is_some()
}

fn next(git: Option<&Git>, ops: &[Operation], index: Option<&usize>, way: Way) -> Option<OpNext> {
    let index = *index?;
    let op = &ops[index];
    let moves_history = matches!(plan(op), Ok(Plan::Commit | Plan::Move));
    let warning = match (way, git, &op.head_after) {
        (Way::Undo, Some(git), Some(id)) if moves_history && pushed(git, id) => "pushed",
        _ => "",
    };
    Some(OpNext { id: index as u64, kind: op.kind.clone(), summary: op.summary.clone(), warning: warning.to_owned() })
}

fn build(session: &Session) -> OpHistory {
    let ops = session.oplog.read();
    let stacks = replay(&ops);
    let git = session.git.as_ref();
    let entries = ops
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, op)| op.kind != "undo" && op.kind != "redo" && op.kind != ctxcairn_write::oplog::UNREADABLE)
        .take(MAX_ENTRIES)
        .map(|(i, op)| OpEntry {
            id: i as u64,
            time: op.time,
            kind: op.kind.clone(),
            summary: op.summary.clone(),
            undone: stacks.undone.contains(&i),
            reason: plan(op).err().unwrap_or_default().to_owned(),
        })
        .collect();
    OpHistory {
        entries,
        undo: next(git, &ops, stacks.undo.last(), Way::Undo),
        redo: next(git, &ops, stacks.redo.last(), Way::Redo),
    }
}

pub fn history(session: &Session) -> Api<Value> {
    json(build(session))
}

/// The repository differs from the record. Nothing was changed.
fn changed(what: &str) -> ApiError {
    ApiError::new("changed", format!("differs from the record: {what}"))
}

fn expect(ok: bool, what: &str) -> Api<()> {
    if ok { Ok(()) } else { Err(changed(what)) }
}

fn short(full: &str) -> &str {
    full.strip_prefix("refs/heads/").unwrap_or(full)
}

/// Goes to branch `to_ref`, or if absent to commit `to_head` (detached HEAD).
fn switch_to(git: &Git, to_ref: &Option<String>, to_head: &Option<String>) -> Api<()> {
    match (to_ref, to_head) {
        (Some(name), _) => git.run(&["switch", short(name)], None),
        (None, Some(id)) => git.run(&["switch", "--detach", id], None),
        (None, None) => return Err(ApiError::new("changed", "the place to return to is unknown")),
    }
    .map(|_| ())
    .map_err(classify)
}

fn apply(session: &Session, git: &Git, op: &Operation, way: Way) -> Api<()> {
    let now = Before::take(git);
    // (state that must hold now, state to go to)
    let (from_head, to_head) = if way == Way::Undo { (&op.head_after, &op.head_before) } else { (&op.head_before, &op.head_after) };
    let (from_ref, to_ref) = if way == Way::Undo { (&op.ref_after, &op.ref_before) } else { (&op.ref_before, &op.ref_after) };
    let (from_index, to_index) = if way == Way::Undo { (&op.index_after, &op.index_before) } else { (&op.index_before, &op.index_after) };
    let note = if way == Way::Undo { "ctxcairn: undo" } else { "ctxcairn: redo" };

    match plan(op).map_err(|reason| ApiError::new("bad-request", format!("this operation cannot be undone: {reason}")))? {
        Plan::Index => {
            expect(&now.head == from_head, "HEAD differs")?;
            expect(&now.index == from_index, "the staged content differs")?;
            let tree = to_index.as_deref().unwrap_or_default();
            // Single-tree `-m -i` keeps stat cache and skip-worktree bits for unchanged entries without checking or touching the working tree.
            git.run(&["read-tree", "-m", "-i", tree], None).map_err(classify)?;
        }
        Plan::Commit => {
            expect(&now.head == from_head, "HEAD differs")?;
            expect(&now.head_ref == from_ref, "the branch differs")?;
            if way == Way::Redo {
                // To recommit, staging must be exactly that commit's content. Otherwise other things get mixed in.
                let tree = op.head_after.as_deref().and_then(|id| text(git, &["rev-parse", "--verify", "-q", &format!("{id}^{{tree}}")]));
                expect(tree.is_some() && now.index == tree, "the staged content differs")?;
            }
            // Pass the old value too. If someone moved it in the meantime, git refuses.
            match (from_head, to_head) {
                (Some(from), Some(to)) => git.run(&["update-ref", "-m", note, "HEAD", to, from], None),
                // Undoing the first commit — back to when the branch didn't exist yet.
                (Some(from), None) => git.run(&["update-ref", "-m", note, "-d", "HEAD", from], None),
                (None, Some(to)) => git.run(&["update-ref", "-m", note, "HEAD", to, ZERO], None),
                (None, None) => return Err(changed("the commit is unknown")),
            }
            .map_err(classify)?;
        }
        Plan::Move => {
            idle(session)?;
            expect(&now.head == from_head, "HEAD differs")?;
            expect(&now.head_ref == from_ref, "the branch differs")?;
            let to = to_head.as_deref().ok_or_else(|| changed("the commit is unknown"))?;
            // `--keep` resets the staging area. A file staged and then changed again keeps its working copy, but the
            // staged version in between would be gone for good, so that case is refused.
            let names = |args: &[&str]| -> Api<std::collections::HashSet<String>> {
                let out = git.run(args, None).map_err(classify)?;
                Ok(String::from_utf8_lossy(&out.stdout).split('\0').filter(|s| !s.is_empty()).map(str::to_owned).collect())
            };
            let staged = names(&["diff", "--cached", "--name-only", "-z", "--no-renames"])?;
            if !staged.is_empty() {
                let unstaged = names(&["diff", "--name-only", "-z", "--no-renames"])?;
                if !staged.is_disjoint(&unstaged) {
                    return Err(ApiError::new("local-changes", "a file was changed again after staging; undoing would lose the staged version"));
                }
            }
            // --keep backs off without doing anything if working changes would be overwritten.
            git.run(&["reset", "--keep", "-q", to], None).map_err(classify)?;
        }
        Plan::BranchCreate => {
            let name = op.branch.as_deref().unwrap_or_default();
            let full = format!("refs/heads/{name}");
            if way == Way::Undo {
                expect(tip_of(git, name) == op.tip, "the branch has new commits or no longer exists")?;
                if op.switched {
                    expect(now.head_ref.as_deref() == Some(full.as_str()), "on a different branch")?;
                    switch_to(git, &op.ref_before, &op.head_before)?;
                } else {
                    expect(now.head_ref.as_deref() != Some(full.as_str()), "currently on that branch")?;
                }
                git.run(&["branch", "-D", name], None).map_err(classify)?;
            } else {
                expect(tip_of(git, name).is_none(), "a branch with that name exists")?;
                let tip = op.tip.as_deref().unwrap_or_default();
                // One command when it also switches: if switching fails (changes in the way), no branch is left behind
                // to block the next try.
                let args = if op.switched { ["switch", "-c", name, tip] } else { ["branch", name, tip, ""] };
                let args: Vec<&str> = args.into_iter().filter(|a| !a.is_empty()).collect();
                git.run(&args, None).map_err(classify)?;
            }
        }
        Plan::BranchDelete => {
            let name = op.branch.as_deref().unwrap_or_default();
            if way == Way::Undo {
                expect(tip_of(git, name).is_none(), "a branch with that name exists")?;
                git.run(&["branch", name, op.tip.as_deref().unwrap_or_default()], None).map_err(classify)?;
            } else {
                expect(tip_of(git, name) == op.tip, "the branch has new commits or no longer exists")?;
                expect(now.head_ref.as_deref() != Some(format!("refs/heads/{name}").as_str()), "currently on that branch")?;
                git.run(&["branch", "-D", name], None).map_err(classify)?;
            }
        }
        Plan::BranchRename => {
            let (old, new) = (op.branch.as_deref().unwrap_or_default(), op.branch_to.as_deref().unwrap_or_default());
            let (from, to) = if way == Way::Undo { (new, old) } else { (old, new) };
            expect(tip_of(git, from).is_some(), "no branch with that name")?;
            expect(tip_of(git, to).is_none(), "the branch name to restore already exists")?;
            git.run(&["branch", "-m", from, to], None).map_err(classify)?;
        }
        Plan::Switch => {
            idle(session)?;
            expect(&now.head_ref == from_ref, "on a different branch")?;
            if from_ref.is_none() {
                expect(&now.head == from_head, "HEAD differs")?;
            }
            switch_to(git, to_ref, to_head)?;
        }
    }
    Ok(())
}

fn run(session: &Session, way: Way) -> Api<Value> {
    let git = runner(session)?;
    let _writing = session.writing.lock().unwrap_or_else(|e| e.into_inner());
    let ops = session.oplog.read();
    let stacks = replay(&ops);
    let index = *if way == Way::Undo { stacks.undo.last() } else { stacks.redo.last() }
        .ok_or_else(|| ApiError::new("bad-request", if way == Way::Undo { "nothing to undo" } else { "nothing to redo" }))?;
    let op = &ops[index];
    let before = Before::take(git);
    apply(session, git, op, way)?;
    let kind = if way == Way::Undo { "undo" } else { "redo" };
    let extra = Extra { target: Some(index as u64), ..Default::default() };
    record_with(session, kind, &op.paths, before, false, format!("{}: {}", op.kind, op.summary), extra);
    let _ = session.refresh_if_changed();
    json(UndoResult {
        status: read_status(session)?.1,
        branches: branch_list(session)?,
        generation: session.snapshot().generation,
        kind: op.kind.clone(),
        summary: op.summary.clone(),
        history: build(session),
    })
}

pub fn undo(session: &Session) -> Api<Value> {
    run(session, Way::Undo)
}

pub fn redo(session: &Session) -> Api<Value> {
    run(session, Way::Redo)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn op(kind: &str) -> Operation {
        Operation {
            kind: kind.to_owned(),
            head_before: Some("a".into()),
            head_after: Some("b".into()),
            index_before: Some("t1".into()),
            index_after: Some("t2".into()),
            ..Default::default()
        }
    }

    fn mark(kind: &str, target: u64) -> Operation {
        Operation { kind: kind.to_owned(), target: Some(target), ..Default::default() }
    }

    #[test]
    fn stacks_follow_undo_and_redo() {
        // commit (0) · staging (1) → undo staging → redo → undo both
        let mut ops = vec![op("commit"), op("stage")];
        assert_eq!(replay(&ops).undo, [0, 1]);
        ops.push(mark("undo", 1));
        let s = replay(&ops);
        assert_eq!((s.undo.clone(), s.redo.clone()), (vec![0], vec![1]));
        assert!(s.undone.contains(&1));
        ops.push(mark("redo", 1));
        let s = replay(&ops);
        assert_eq!((s.undo.clone(), s.redo.clone()), (vec![0, 1], vec![]));
        assert!(s.undone.is_empty());
        ops.push(mark("undo", 1));
        ops.push(mark("undo", 0));
        assert_eq!(replay(&ops).redo, [1, 0]);
    }

    #[test]
    fn a_new_operation_drops_what_could_be_redone() {
        let ops = vec![op("commit"), mark("undo", 0), op("stage")];
        let s = replay(&ops);
        assert_eq!((s.undo, s.redo), (vec![2], vec![]));
        // Stays undone. It can't be redone.
        assert!(s.undone.contains(&0));
    }

    #[test]
    fn operations_that_cannot_be_undone_do_not_block_older_ones() {
        // Even with fetch or discard after the commit, the commit can be undone. The undo can also be redone as is.
        let mut ops = vec![op("commit"), op("fetch"), op("discard")];
        assert_eq!(replay(&ops).undo, [0]);
        ops.push(mark("undo", 0));
        ops.push(op("fetch"));
        assert_eq!(replay(&ops).redo, [0]);
    }

    #[test]
    fn reasons_for_what_cannot_be_undone() {
        assert_eq!(plan(&op("discard")).err(), Some("discard"));
        assert_eq!(plan(&op("push")).err(), Some("pushed-out"));
        assert_eq!(plan(&op("conflict-resolve")).err(), Some("conflict"));
        assert_eq!(plan(&Operation { partial: true, ..op("merge") }).err(), Some("in-progress"));
        // A record without before/after states.
        let old = Operation { kind: "commit".into(), head_before: Some("a".into()), head_after: Some("b".into()), ..Default::default() };
        assert_eq!(plan(&old).err(), Some("old-record"));
        // Staged, but nothing changed.
        assert_eq!(plan(&Operation { index_after: Some("t1".into()), ..op("stage") }).err(), Some("nothing"));
        // Ignored if the line it points to comes after itself (corrupt record).
        assert!(replay(&[mark("undo", 5), op("commit")]).redo.is_empty());
    }
}
