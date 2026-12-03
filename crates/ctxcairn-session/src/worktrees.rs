//! Worktrees of the open repository — listed for the sidebar.
//!
//! The list itself comes from `ctxcairn_graph::worktrees`, the same reader the graph uses, so paths and ref names
//! agree. Only the change counts need git, one `git status` per other worktree.

use std::path::Path;

use ctxcairn_graph::Worktree;
use ctxcairn_write::{Git, status};

use crate::dto::WorktreeInfo;
use crate::session::Session;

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
