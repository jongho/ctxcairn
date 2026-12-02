//! Files changed by a commit — a tree diff against the first parent.

use gix::ObjectId;
use gix::object::tree::diff::ChangeDetached as Change;

use crate::Result;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Added,
    Modified,
    Deleted,
    Renamed,
    Copied,
}

#[derive(Debug, Clone)]
pub struct FileChange {
    pub path: String,
    /// Old path when renamed or copied.
    pub old_path: Option<String>,
    pub status: Status,
    /// `None` when absent (the other side of an add or delete).
    pub old_id: Option<ObjectId>,
    pub new_id: Option<ObjectId>,
    /// Submodule. Shows only the commit it points to instead of a content diff.
    pub submodule: bool,
}

/// Compares with the first parent; a root commit is compared with an empty tree. Rename detection follows git config.
pub fn changed_files(repo: &gix::Repository, commit: ObjectId) -> Result<Vec<FileChange>> {
    let commit = repo.find_object(commit)?.try_into_commit()?;
    let new_tree = commit.tree()?;
    let old_tree = match commit.parent_ids().next() {
        Some(parent) => Some(repo.find_object(parent.detach())?.try_into_commit()?.tree()?),
        None => None,
    };
    let mut out = Vec::new();
    for change in repo.diff_tree_to_tree(old_tree.as_ref(), Some(&new_tree), None)? {
        let item = match change {
            Change::Addition { location, entry_mode, id, .. } if !entry_mode.is_tree() => FileChange {
                path: location.to_string(),
                old_path: None,
                status: Status::Added,
                old_id: None,
                new_id: Some(id),
                submodule: entry_mode.is_commit(),
            },
            Change::Deletion { location, entry_mode, id, .. } if !entry_mode.is_tree() => FileChange {
                path: location.to_string(),
                old_path: None,
                status: Status::Deleted,
                old_id: Some(id),
                new_id: None,
                submodule: entry_mode.is_commit(),
            },
            Change::Modification { location, entry_mode, previous_id, id, .. } if !entry_mode.is_tree() => {
                FileChange {
                    path: location.to_string(),
                    old_path: None,
                    status: Status::Modified,
                    old_id: Some(previous_id),
                    new_id: Some(id),
                    submodule: entry_mode.is_commit(),
                }
            }
            Change::Rewrite { source_location, location, source_id, id, entry_mode, copy, .. }
                if !entry_mode.is_tree() =>
            {
                FileChange {
                    path: location.to_string(),
                    old_path: Some(source_location.to_string()),
                    status: if copy { Status::Copied } else { Status::Renamed },
                    old_id: Some(source_id),
                    new_id: Some(id),
                    submodule: entry_mode.is_commit(),
                }
            }
            _ => continue, // changes to a directory itself already show up as the files inside it
        };
        out.push(item);
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}
