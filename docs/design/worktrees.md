# Worktrees

Lets CtxCairn list, create, open, and remove git worktrees, so several branches of one repository can be
checked out side by side in separate folders.

## Goal and scope

In scope:

- List the worktrees of a repository with their branch, change count, and state (locked, folder missing).
- Create a worktree for a new branch, an existing branch, or a commit (detached).
- Open a worktree, the same way switching repositories works today.
- Remove a worktree. A clean one is removed directly; one with changes only after confirmation (`--force`).
- Prune entries whose folder is gone, and lock or unlock a worktree.

Out of scope:

- `git worktree move` and `git worktree repair`.
- Sharing the loaded history between sessions of the same repository (see [Memory](#memory)).

## Current code

| Where | Today | Change |
|---|---|---|
| `Session::watch` (`crates/ctxcairn-session/src/session.rs`) | Watched only the common git folder and `refs/`. A linked worktree's `HEAD` and index live in `<common>/worktrees/<id>/`, so switching branches or staging there went unnoticed. | **Done (phase 0).** The worktree's own git folder is watched as well. Phase 1 also watches `<common>/worktrees/` so other worktrees' branch changes update the markers below. |
| `branch_switch`, `branch_delete` (`remote.rs`) | git refuses a branch checked out in another worktree (`already used by worktree at …`); the UI shows a generic `git` error. | `classify` returns a new code `branch-in-worktree` with the other worktree's path, and the UI offers to open that worktree. |
| `BranchInfo`, `RefDto` (`dto.rs`) | `current` / `head` mark only this session's `HEAD`. | Add `worktree: Option<String>`: the path of the other worktree that has the branch checked out. |
| `Manager::open` | Sessions are keyed by working folder. | Unchanged: each worktree gets its own session. The commit cache file is keyed by the common git folder, so a second worktree of a large repository already opens quickly. |
| `OpLog::new(repo.path())` | In a linked worktree this is `<common>/worktrees/<id>/ctxcairn/`. | Unchanged: undo history per worktree is the right behavior. |
| `scan()` (`repos.rs`) | A linked worktree has a `.git` file, so it is found and registered as a separate repository. | Phase 3 groups worktrees of the same common git folder under one entry. |

## Core API

Writes go through the git CLI (`Git::run`), take the session's `writing` lock, and are recorded in the operation
log, like every other write.

```rust
pub struct WorktreeInfo {
    pub path: String,
    /// None for a detached HEAD.
    pub branch: Option<String>,
    pub head: Option<String>,
    /// The main working folder (or the bare repository itself).
    pub main: bool,
    /// The worktree this session has open.
    pub current: bool,
    pub bare: bool,
    /// Lock reason; an empty string when locked without one.
    pub locked: Option<String>,
    /// Why git considers it prunable (for example, its folder is gone).
    pub prunable: Option<String>,
}
```

| Command | Behavior |
|---|---|
| `worktrees` | Parses `git worktree list --porcelain`. It reports lock reasons and prunable entries in one call. `-z` needs git 2.36 or later; without it, parse line by line. |
| `worktree_add { path, branch?, newBranch?, start?, detach }` | `git worktree add [-b <new>] [--detach] <path> [<commit-ish>]`. Returns the new path. Recorded as `worktree-add`. |
| `worktree_remove { path, force }` | Fails with the existing `local-changes` code when the worktree has changes. `force` is sent only after the UI confirms, and is recorded as irreversible. |
| `worktree_prune` | Previews with `--dry-run` before pruning. |
| `worktree_lock { path, reason? }` / `worktree_unlock { path }` | Lock and unlock. |

New error code: `branch-in-worktree`, carrying the path of the worktree that has the branch.

**Default location.** New worktrees default to a sibling folder, `<parent of repository>/<repository>-<branch>`. A
setting changes the base folder. Folders inside the repository are avoided, since they show up as untracked files and
are rescanned by other tools.

**Bare repositories.** `Session.git` is `None` for a bare repository, so it has no write features. Worktree commands
run with `Git::new(repo.path())` instead, so a bare repository can still add and remove worktrees.

## UI

- **Sidebar:** a "Worktrees" group below branches.
  - Each row shows the folder name, the branch, and a change-count badge; the current worktree is highlighted.
  - Clicking a row opens that worktree.
  - Menu: open, open folder (`open_external`), copy path, lock or unlock, remove.
  - A row whose folder is gone is dimmed and offers "Prune".
- **Branch list and graph:**
  - A branch checked out in another worktree gets an icon, with that worktree's path as a tooltip.
  - "Switch" on such a branch opens that worktree instead.
  - The branch menu gains "Open in new worktree".
- **Graph commit menu:** "Create worktree here".
- **Create dialog:** new or existing branch, start point, path (suggested, editable, folder picker), and an
  "Open after creating" checkbox.
- **Repository list (`Repos.tsx`):** worktrees of one repository are grouped under it, and the badge shows how many
  there are.
- **Status bar:** shows the worktree name when a linked worktree is open.

Strings are added to both `src/i18n/ko.ts` and `src/i18n/en.ts`. When the feature ships, both READMEs gain the same
description.

## Edge cases

- **Removing a worktree that is open:** its session is closed first. The worktree the current window shows can't be
  removed from inside itself; the UI moves to the main worktree first. Removal is refused while that session runs a
  fetch, pull, or push.
- **Locked worktrees:** remove and prune fail; the UI offers to unlock.
- **Paths:** Windows paths, Hangul paths, and paths with spaces are covered by tests.
- **Undo:** undoing a branch operation on a branch another worktree has checked out fails with
  `branch-in-worktree`.
- **Submodules:** left to git.

## Memory

At most `MAX_SESSIONS` (6) sessions stay open, and each worktree's session holds its own copy of the history. Sharing
it between worktrees looks possible but isn't done: a different `HEAD` changes the layout and filter results. Opening
speed is already covered by the shared commit cache.

## Tests

- Fixture repositories with linked worktrees made by `git worktree add`.
- Porcelain parsing: locked, prunable, detached, and bare entries.
- `branch-in-worktree` classification.
- Watcher: `HEAD` and index changes in a linked worktree raise `RepoChanged` and `WorkChanged`
  (`linked_worktree_head_change_raises_repo_changed` in `crates/ctxcairn-session/tests/api.rs`).
- Operation log entries after add and remove.

## Phases

0. **Watcher (done):** watch a linked worktree's own git folder.
1. **Read:** `worktrees` command; watch `<common>/worktrees/`; `worktree` field on `BranchInfo` and `RefDto`;
   `branch-in-worktree` error; read-only sidebar group.
2. **Write:** create dialog, open, remove; branch and commit menu items.
3. **Housekeeping:** prune and lock, grouping in the repository list, default-location setting.
