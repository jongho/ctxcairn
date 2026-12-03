//! Worktrees of a repository — the main working folder and every linked one made by `git worktree add`.
//!
//! Read from files rather than with `git worktree list`: the graph reads this on every refresh, and the graph and the
//! session must produce the same paths so a worktree's ref name (`worktree:<path>`) means the same thing in both.

use std::path::{Path, PathBuf};

use gix::ObjectId;

/// One worktree. A bare repository is listed as the main one, with no working folder, like `git worktree list` does.
#[derive(Debug, Clone)]
pub struct Worktree {
    /// The working folder. For a bare main repository, the repository folder itself.
    pub path: PathBuf,
    /// Its own git folder: the common git folder for the main worktree, `<common>/worktrees/<id>` for a linked one.
    pub git_dir: PathBuf,
    pub main: bool,
    pub bare: bool,
    /// The worktree the repository handle was opened from.
    pub current: bool,
    /// Full name of the branch `HEAD` points to. None when detached.
    pub head_ref: Option<String>,
    /// Full name of the branch a rebase or bisect in progress here will return to. `HEAD` is detached meanwhile, but git
    /// still counts the branch as checked out here and won't check it out anywhere else.
    pub reserved: Option<String>,
    /// None for a branch with no commits yet, or a `HEAD` that can't be read.
    pub head: Option<ObjectId>,
    /// Lock reason; empty when locked without one. None when not locked.
    pub locked: Option<String>,
    /// git may prune it: its folder is gone or its link can't be read.
    pub prunable: bool,
}

impl Worktree {
    /// The ref name the graph and the hidden set use for this worktree's `HEAD`.
    pub fn ref_name(&self) -> String {
        ref_name(&self.path)
    }

    /// The branch this worktree holds: the one `HEAD` points to, or the one a rebase or bisect will return to.
    pub fn holds(&self) -> Option<&str> {
        self.head_ref.as_deref().or(self.reserved.as_deref())
    }

    /// Folder name, as shown on badges and in lists.
    pub fn name(&self) -> String {
        self.path.file_name().map_or_else(|| self.path.display().to_string(), |n| n.to_string_lossy().into_owned())
    }
}

/// The ref name for the worktree at `path`.
pub fn ref_name(path: &Path) -> String {
    format!("worktree:{}", path.display())
}

/// Every worktree of the repository, main first, then linked ones by their git folder name. Never fails: a worktree
/// that can't be read is left out, so one broken entry doesn't hide the others.
pub fn list(repo: &gix::Repository) -> Vec<Worktree> {
    let common = absolute(&repo.current_dir().join(repo.common_dir()));
    let own = absolute(&repo.current_dir().join(repo.git_dir()));
    let mut out = Vec::new();

    // The main working folder holds the common git folder as `.git`. Otherwise the main repository is bare.
    let main_dir = if own == common {
        repo.workdir().map(|w| absolute(&repo.current_dir().join(w)))
    } else {
        common.file_name().filter(|n| *n == ".git").and_then(|_| common.parent().map(Path::to_path_buf))
    };
    let (head_ref, head) = read_head(repo, &common);
    let reserved = if head_ref.is_none() { read_reserved(repo, &common) } else { None };
    out.push(Worktree {
        bare: main_dir.is_none(),
        path: main_dir.unwrap_or_else(|| common.clone()),
        git_dir: common.clone(),
        main: true,
        current: own == common,
        head_ref,
        reserved,
        head,
        locked: None,
        prunable: false,
    });

    for proxy in repo.worktrees().unwrap_or_default() {
        let git_dir = absolute(proxy.git_dir());
        let Ok(path) = proxy.base() else { continue };
        let (head_ref, head) = read_head(repo, &git_dir);
        let reserved = if head_ref.is_none() { read_reserved(repo, &git_dir) } else { None };
        out.push(Worktree {
            path: absolute(&path),
            current: git_dir == own,
            git_dir,
            main: false,
            bare: false,
            head_ref,
            reserved,
            head,
            locked: proxy.lock_reason().map(|r| r.to_string()),
            prunable: proxy.is_prunable(),
        });
    }
    out
}

/// The branch an operation in progress in a worktree's git folder will return to, the way git finds it when it refuses
/// to check that branch out elsewhere: `rebase-merge/head-name`, `rebase-apply/head-name` (unless it is `git am`, which
/// leaves `rebase-apply/applying`), or the branch `BISECT_START` names.
fn read_reserved(repo: &gix::Repository, git_dir: &Path) -> Option<String> {
    let read = |name: &str| std::fs::read_to_string(git_dir.join(name)).ok().map(|t| t.trim().to_owned());
    let rebasing = read("rebase-merge/head-name")
        .or_else(|| if git_dir.join("rebase-apply/applying").exists() { None } else { read("rebase-apply/head-name") });
    if let Some(name) = rebasing.filter(|n| n.starts_with("refs/heads/")) {
        return Some(name);
    }
    // Holds the short branch name bisect started from, or a commit id when it started detached.
    let start = read("BISECT_START").filter(|s| !s.is_empty())?;
    let name = format!("refs/heads/{start}");
    repo.find_reference(name.as_str()).is_ok().then_some(name)
}

/// Reads `HEAD` in a worktree's git folder: the branch it points to, and the commit.
fn read_head(repo: &gix::Repository, git_dir: &Path) -> (Option<String>, Option<ObjectId>) {
    let Ok(text) = std::fs::read_to_string(git_dir.join("HEAD")) else { return (None, None) };
    let text = text.trim();
    if let Some(name) = text.strip_prefix("ref:") {
        let name = name.trim().to_owned();
        let id = repo.find_reference(name.as_str()).ok().and_then(|mut r| r.peel_to_id().ok()).map(|id| id.detach());
        (Some(name), id)
    } else {
        (None, ObjectId::from_hex(text.as_bytes()).ok())
    }
}

/// Makes a path absolute without resolving links, so the same folder gives the same string from every worktree.
/// The session's repository watcher uses it too, so its paths and the list's agree.
pub fn absolute(path: &Path) -> PathBuf {
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    // `a/.git/worktrees/x/../..` style leftovers would make two spellings of one folder.
    let mut clean = PathBuf::new();
    for part in path.components() {
        match part {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                clean.pop();
            }
            other => clean.push(other),
        }
    }
    clean
}
