//! What edit-mode commands need from an open folder, whether or not git manages it.
//!
//! A repository session and a plain-folder session both hand out a [`Workdir`]. Edit-mode code takes one instead of a
//! whole session, so the same code reads, writes, lists, and searches files in either. Where git is missing (`git` is
//! `None`), the git-backed parts fall back to walking the folder themselves.

use std::path::PathBuf;
use std::sync::Mutex;

use ctxcairn_write::{Git, OpLog};

use crate::api::{Api, ApiError};

pub(crate) struct Workdir<'a> {
    /// The working folder as opened (not resolved to its real path).
    pub root: PathBuf,
    /// `None` in a plain folder.
    pub git: Option<&'a Git>,
    /// For nested worktrees and other git-only lookups. `None` in a plain folder.
    pub repo: Option<&'a gix::ThreadSafeRepository>,
    /// Only one write at a time.
    pub writing: &'a Mutex<()>,
    /// `None` in a plain folder: nothing is recorded there.
    pub oplog: Option<&'a OpLog>,
    /// Repositories inside the folder, found once and kept.
    pub nested: &'a crate::nested::Cache,
}

impl<'a> Workdir<'a> {
    /// Git, or the error a repository without a working tree has always given.
    pub fn runner(&self) -> Api<&'a Git> {
        match (self.git, self.repo) {
            (Some(git), _) => Ok(git),
            (None, Some(_)) => Err(ApiError::new("no-worktree", "the repository has no working tree, so it cannot be changed")),
            (None, None) => Err(ApiError::new("no-repository", "this folder is not managed by git")),
        }
    }
}
