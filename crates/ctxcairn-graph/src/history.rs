//! Repository history — commits reachable from every branch and tag, in topological order.
//!
//! Only commit **id, parents, and time** are read here. Subjects and authors are read by
//! `ctxcairn-read` for visible rows only. Showing 100k commits in 500 ms leaves no room to decode bodies up front.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gix::ObjectId;

use crate::{Csr, Known, Layout, Loader, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RefKind {
    Branch,
    Remote,
    Tag,
    /// Another worktree's `HEAD`. Not a git ref: named `worktree:<path>` so it can be hidden like one.
    Worktree,
}

#[derive(Debug, Clone)]
pub struct RefInfo {
    /// Full name such as `refs/heads/main`. Used as the key in the hidden list and settings.
    pub full_name: String,
    /// Display name such as `main`, `origin/main`, `v1.0`.
    pub name: String,
    pub kind: RefKind,
    pub target: ObjectId,
    pub hidden: bool,
    /// For a branch, the path of another worktree that has it checked out. For a worktree, its own path.
    pub worktree: Option<String>,
}

/// Time per stage (ms). Kept in the struct because these numbers measure the performance budget.
/// While history is read in steps, each is the total over all steps so far.
#[derive(Debug, Default, Clone, Copy)]
pub struct Timings {
    pub refs_ms: f64,
    pub walk_ms: f64,
    pub topo_ms: f64,
    pub layout_ms: f64,
}

pub struct History {
    /// Topological order (children first). All vectors below follow this order.
    pub ids: Vec<ObjectId>,
    pub time: Vec<i64>,
    /// Parents that are in this history. While it is still being read, parents not read yet are left out.
    pub parents: Csr<u32>,
    /// All refs, including hidden ones. The sidebar shows these.
    pub refs: Vec<RefInfo>,
    /// Commit → indices into `refs`. Hidden refs are not included.
    pub labels: HashMap<u32, Vec<u32>>,
    pub head: Option<u32>,
    /// Full name of the branch HEAD points to. None for a detached HEAD.
    pub head_ref: Option<String>,
    /// First-parent chain of main (or master, or HEAD if neither exists).
    pub mainline: Vec<bool>,
    pub timings: Timings,
    /// False while older commits are still being read. Rows only ever get added below, except after clock skew.
    pub complete: bool,
    /// The repository is a shallow clone.
    pub shallow: bool,
    /// Parent count of each commit, including parents not read yet (capped at 255).
    degree: Vec<u8>,
    index: Index,
}

/// Finds a commit's row by id. Shares the loader's tables rather than building a hash table per history.
pub(crate) struct Index {
    pub known: Arc<Known>,
    pub keys: gix::hashtable::HashMap<ObjectId, u32>,
    /// Key → row, `u32::MAX` if none.
    pub pos: Vec<u32>,
}

impl History {
    /// Reads the whole history at once. Refs whose full name is in `hidden` are left out of the walk's starting points.
    pub fn load(repo: &gix::Repository, hidden: &HashSet<String>) -> Result<Self> {
        Ok(Self::load_with_layout(repo, hidden)?.0)
    }

    /// `load`, plus the layout of every row, which is built along the way.
    pub fn load_with_layout(repo: &gix::Repository, hidden: &HashSet<String>) -> Result<(Self, Layout)> {
        Loader::new(repo.clone(), hidden, Arc::default())?.finish()
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn assemble(
        ids: Vec<ObjectId>,
        time: Vec<i64>,
        parents: Csr<u32>,
        degree: Vec<u8>,
        refs: Vec<RefInfo>,
        head_id: Option<ObjectId>,
        head_ref: Option<String>,
        mainline: Vec<bool>,
        timings: Timings,
        complete: bool,
        shallow: bool,
        index: Index,
    ) -> Self {
        let mut this = Self {
            ids,
            time,
            parents,
            refs,
            labels: HashMap::new(),
            head: None,
            head_ref,
            mainline,
            timings,
            complete,
            shallow,
            degree,
            index,
        };
        for (k, r) in this.refs.iter().enumerate() {
            if !r.hidden && let Some(i) = this.position(&r.target) {
                this.labels.entry(i).or_default().push(k as u32);
            }
        }
        this.head = head_id.and_then(|id| this.position(&id));
        this
    }

    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    pub fn position(&self, id: &ObjectId) -> Option<u32> {
        let key = self.index.known.find(id).or_else(|| self.index.keys.get(id).copied())?;
        self.index.pos.get(key as usize).copied().filter(|&p| p != u32::MAX)
    }

    /// Number of parents, counting those not read yet. Merges are drawn differently.
    pub fn parent_count(&self, i: usize) -> usize {
        self.degree[i] as usize
    }
}

type Refs = (Vec<RefInfo>, Option<ObjectId>, Option<String>, Vec<ObjectId>);

/// Reads refs, HEAD, and the commits to walk from. Refs whose full name is in `hidden` are not walked.
pub(crate) fn read_refs(repo: &gix::Repository, hidden: &HashSet<String>) -> Result<Refs> {
    let mut refs: Vec<RefInfo> = Vec::new();
    for reference in repo.references()?.all()? {
        let Ok(mut reference) = reference else { continue };
        let full = reference.name().as_bstr().to_string();
        let (kind, name) = if let Some(n) = full.strip_prefix("refs/heads/") {
            (RefKind::Branch, n)
        } else if let Some(n) = full.strip_prefix("refs/remotes/") {
            (RefKind::Remote, n)
        } else if let Some(n) = full.strip_prefix("refs/tags/") {
            (RefKind::Tag, n)
        } else {
            continue; // stash, notes, etc. are not drawn yet
        };
        // `origin/HEAD` is an alias for another remote branch, so its badge would just overlap.
        if kind == RefKind::Remote && name.ends_with("/HEAD") {
            continue;
        }
        let name = name.to_owned();
        // One broken ref must never stop the whole repository from opening.
        let Ok(id) = reference.peel_to_id() else { continue };
        let id = id.detach();
        // Some repositories have tags pointing at trees or blobs (e.g. the Linux kernel).
        if !matches!(repo.find_header(id), Ok(h) if h.kind() == gix::object::Kind::Commit) {
            continue;
        }
        let hidden = hidden.contains(&full);
        refs.push(RefInfo { full_name: full, name, kind, target: id, hidden, worktree: None });
    }
    // Other worktrees' `HEAD`s are walked too, as `git log --all` does, so a commit made on a detached `HEAD` there
    // shows up here. Their branches are marked with where they are checked out, or held by a rebase or bisect.
    for wt in crate::worktrees::list(repo) {
        if wt.current || wt.bare {
            continue;
        }
        let path = wt.path.display().to_string();
        if let Some(branch) = wt.holds().and_then(|name| refs.iter_mut().find(|r| r.full_name == name)) {
            branch.worktree = Some(path.clone());
        }
        let Some(id) = wt.head else { continue };
        if !matches!(repo.find_header(id), Ok(h) if h.kind() == gix::object::Kind::Commit) {
            continue;
        }
        let full = wt.ref_name();
        refs.push(RefInfo { hidden: hidden.contains(&full), full_name: full, name: wt.name(), kind: RefKind::Worktree, target: id, worktree: Some(path) });
    }
    refs.sort_by(|a, b| a.full_name.cmp(&b.full_name));

    let head_id = repo.head_id().ok().map(|id| id.detach());
    let head_ref = repo.head_name().ok().flatten().map(|n| n.as_bstr().to_string());
    let mut tips: Vec<ObjectId> = refs.iter().filter(|r| !r.hidden).map(|r| r.target).collect();
    // HEAD must show even without a ref (detached HEAD), so it is added as a start point separately. But if
    // the user hid the current branch, skip it — otherwise "show only this branch" would still keep the current one.
    let head_hidden = head_ref.as_ref().is_some_and(|name| hidden.contains(name));
    if !head_hidden {
        tips.extend(head_id);
    }
    tips.sort();
    tips.dedup();
    Ok((refs, head_id, head_ref, tips))
}
