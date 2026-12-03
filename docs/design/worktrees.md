# Worktrees

Lets CtxCairn list, create, open, and remove git worktrees, so several branches of one repository can be
checked out side by side in separate folders. Covers both Git mode and edit mode.

## Goal and scope

In scope:

- List the worktrees of a repository with their branch, change count, and state (locked, folder missing).
- Create a worktree for a new branch, an existing branch, or a commit (detached).
- Open a worktree from either mode, in the same window.
- Remove a worktree. A clean one is removed directly; one with changes only after confirmation (`--force`).
- Show, in the graph and branch lists, which branches and commits other worktrees have checked out.
- Prune entries whose folder is gone, and lock or unlock a worktree.

Out of scope:

- A window per worktree. The app has one window; several windows is a feature of its own.
- `git worktree move`. (`git worktree repair` is in scope only for links broken by moving the repository, see
  [Worktrees inside the repository](#worktrees-inside-the-repository-worktrees).)
- Sharing the loaded history between sessions of the same repository (see [Sessions and memory](#sessions-and-memory)).

## Decisions

| Topic | Decision | Why |
|---|---|---|
| Opening | Same window, like switching repositories. | The app is built around one window. |
| Default location | `.worktrees/<branch>` inside the repository, from phase 4. Until then, a sibling folder of the repository. | Keeps a repository and its worktrees in one folder. It is made the default only once phase 3 has made worktrees inside the working folder safe in both modes. |
| Repository list | A repository and its worktrees form one entry; worktrees are listed when it is expanded. No separate favorites or groups for worktrees. | Keeps the list from filling up with worktrees. |
| Worktrees made by other tools | Listed and drawn like any other, and can be hidden from the graph the same way branches are. | Tools may create many worktrees; showing them all by default must not crowd the graph. |
| Name | English "Worktree", Korean "워크트리". | Korean UI already uses "작업 폴더" for the working folder, and "작업 트리" would read the same. |
| Git version | No new minimum. Reading worktrees needs no git command at all, and write commands use only options git has had for years. | Older git keeps working. |
| Relative worktree paths | Not used. A moved repository's worktrees are repaired instead (see [Worktrees inside the repository](#worktrees-inside-the-repository-worktrees)). | `git worktree add --relative-paths` turns on the `relativeWorktrees` repository extension (`repositoryformatversion = 1`), and git older than 2.48, such as one bundled with another tool, then refuses to open the repository. |
| Undoing worktree creation | Not supported. Add and remove are recorded in the history only. | Removing a worktree can lose files, which undo must never do silently. |
| Deleting the branch on removal | Optional, off by default, offered only when the branch has no commits found nowhere else. | Removal shouldn't lose work by default. |

## Terms

- **Main worktree:** the repository's own working folder (or the bare repository).
- **Linked worktree:** one made by `git worktree add`. Its `.git` is a file pointing to `<common>/worktrees/<id>/`,
  which holds its own `HEAD`, index, and merge or rebase state.
- **Common git folder (`<common>`):** shared by all worktrees. Holds objects, refs, and config.
- **Repository family:** the main worktree and its linked worktrees, identified by the common git folder.

In English UI text, "working tree" today means the working folder (for example "This repository has no working tree").
Those strings are reworded to "working folder" so they can't be confused with the new feature. Code identifiers that
mean the working folder (`watchWorktree`, `no-worktree`, `Source::Worktree`) keep their names.

## Current code and required changes

### Already correct

- `Manager::open` keys sessions by working folder, so each worktree gets its own session.
- `repo_state` (`merge.rs`) reads `repo.path()`, which is the worktree's own git folder, so merge and rebase state is
  per worktree.
- `OpLog::new(repo.path())` keeps undo history per worktree.
- The commit cache file is keyed by the common git folder, so a second worktree of a large repository opens quickly.
- Edit mode resolves paths against the session's working folder, so a linked worktree edits its own files.
- Edit-mode tabs, the active tab, and expanded folders are saved per repository path in `settings.editState`, so each
  worktree already keeps its own tabs across switching and restarts.
- The repository button and the branch button in the top bar are shared by both modes.

### Watcher

- **Done (phase 0):** `Session::watch` also watches a linked worktree's own git folder, so `HEAD` and index changes
  there raise `RepoChanged` and `WorkChanged`.
- **Done (phase 1):** each session also watches `<common>/worktrees/` for the other worktrees, adding the watch when
  the folder first appears. Events are filtered:
  - Another worktree's `HEAD`, `locked`, or `gitdir` changed, or a worktree folder was added or removed: the graph is checked with
    `refresh_if_changed` (its roots include the other worktrees' `HEAD`s, see [Graph](#graph)), and
    `WorktreesChanged` is sent so branch markers and the worktree list update.
  - Anything else, such as another worktree's index: ignored. No graph check or `git status` runs.
  - git deletes `<common>/worktrees/` with the last linked worktree. The watch is then forgotten, so the folder is
    watched again when the next `git worktree add` makes it.
  - The common and own git folders are cleaned of `..` the same way the worktree list cleans paths
    (`ctxcairn_graph::worktrees::absolute`), so each folder has one spelling.

### Graph

`read_refs` (`crates/ctxcairn-graph/src/history.rs`) starts the walk from branches, remote branches, tags, and this
worktree's `HEAD`. Commits reachable only from another worktree's detached `HEAD` are missing from the graph.

- The other worktrees' `HEAD`s become walk roots, the same set `git log --all` uses.
- They count toward the graph fingerprint.
- Rows they point at get a worktree badge (folder name, path as a tooltip). The badge for this worktree is the existing
  `HEAD` marker.
- They can be hidden like refs: the sidebar's worktree rows have the same checkbox as branches, stored in the session's
  hidden set under a `worktree:<path>` key. A hidden worktree's `HEAD` is neither a root nor a badge.

### Branches

- `BranchInfo`, `RefDto`, and `RowRef` (`dto.rs`) gain `worktree: Option<String>`: the path of the other worktree that
  has the branch checked out. A branch that a rebase or bisect in another worktree will return to counts as checked
  out there too (`rebase-merge/head-name`, `rebase-apply/head-name`, `BISECT_START`), as it does for git.
- git refuses to switch to or delete such a branch (`already used by worktree at …`). `classify` (`remote.rs`) returns
  a new code, `branch-in-worktree`, with that path, instead of a generic `git` error.

### Concurrent git commands

Each session has its own `writing` lock, and before this feature two sessions never shared a git folder. Sessions of
one family now do: a fetch running in one worktree's session can overlap a commit in another, and git fails when it
can't take a shared lock file. `classify` maps `Unable to create '….lock'` to `lock-held`, whose message asks to try
again. (`busy` already means a remote operation is running.) Staging, discarding, and committing (`work.rs`) report a
held lock the same way, but tell nothing else apart: a commit's output includes what its hooks printed.

### Undo

`undo.rs` answers `unsupported` for operation kinds it doesn't know.

- `worktree-add` and `worktree-remove` are recorded for the history list but are not undoable.
- A forced removal is recorded as irreversible, and its confirmation says so.
- Undoing a branch operation on a branch another worktree has checked out fails with `branch-in-worktree`.

### Repository list and recent repositories

`open()` in `App.tsx` saves every opened path with `registerRepo`, `touchRepo`, and `lastRepo`, and `scan()`
(`repos.rs`) finds sibling linked worktrees as repositories, since their `.git` file exists. Without changes, each
linked worktree becomes a separate registered repository, and removing one leaves a broken entry; if `lastRepo` points
at it, the next launch fails to open it.

- `Summary` gains `common` (the common git folder), `main` (the main worktree's path), `linked`, and `repoName`.
  `RepoBadge` gains `main`, set only for a linked worktree, which is all the list needs to fold an entry.
- A linked worktree is never registered on its own. Opening one registers the main worktree and remembers the linked
  worktree as that entry's last opened worktree.
- Entries registered before this feature that are linked worktrees are folded into their main worktree's entry when
  their badges are read. Their group and favorite settings move to the main entry if it has none.
- Removing a worktree drops its path from `recentRepos`, `editState`, the in-memory `views`, and any entry's last
  opened worktree. `lastRepo` never points at it: the worktree being viewed can't be removed.
- Opening an entry, or `lastRepo` at launch, that names a worktree which no longer opens falls back to the entry's main
  worktree and forgets the stale path.

### Cache file

The commit cache is written to a temporary file named after the process ID, then renamed. Two sessions of the same
family in one process can finish loading together and write the same temporary file. The checksum keeps a broken file
from being read, but the temporary name gains a number per write (from a process-wide counter) so the writes don't
collide. That covers any two writers in one process, not only sessions.

### Sessions and memory

At most `MAX_SESSIONS` (6) sessions stay open, and each worktree's session holds its own copy of the history.
Switching between several worktrees can push other repositories' sessions out, so returning to those rereads their
history.

- When a session must be evicted, linked worktree sessions of a family that has another session open go first.
- Sharing the history between a family's sessions isn't done: a different `HEAD` changes the layout and filter results.

## Edit mode

- **Tabs.** Already kept per worktree (see [Already correct](#already-correct)). Removing a worktree drops its saved
  tabs.
- **Worktrees inside the working folder.** Tools may create linked worktrees inside the repository (for example under
  a hidden folder). In the main worktree's session:
  - The file tree tags such a folder (`DirEntryDto.worktree`, its absolute path). Expanding it with a click asks
    whether to open that worktree instead, with "Expand here" as the other choice; the arrow keys expand it directly.
  - `.git` is rejected at any depth, not only as the first path component, and isn't listed in any folder. That
    covers the `.git` file of a nested worktree or a submodule.
  - The working-folder watcher doesn't watch it. Filtering events isn't enough: a recursive watch on Linux still adds
    an inotify watch for every folder below it, so each nested worktree (with its own build output and dependencies)
    would count against the system's watch limit. The watcher instead watches the working folder's top level without
    recursion and each top-level folder recursively, skipping nested worktree folders, and adds a folder when one
    appears at the top level. A nested worktree deeper than the top level is skipped the same way when the folder
    holding it is watched.
  - Deleting or renaming such a folder, or a folder holding one, is refused with `holds-worktree`; it is removed
    through the worktree list instead.
  - Paths are compared with links resolved (`edit::real`): git writes a worktree's real path, while the repository
    may be opened through a link.
  - Find in files and quick open already skip it: `git ls-files --others` lists a nested repository as one folder
    without descending, and `git grep --untracked` doesn't descend either.
- **Which copy is being edited.** The top bar shows the worktree name (see [Top bar](#top-bar-both-modes)), so it is
  clear which copy a file belongs to.

## Worktrees inside the repository (`.worktrees/`)

From phase 4, new worktrees go to `<repository>/.worktrees/<branch>` by default. Everything in [Edit mode](#edit-mode)
about nested worktrees applies; in addition:

- **Ignore rule.** Without one, the main worktree's `git status` lists `.worktrees/` as untracked. The first time a
  worktree is created there, `/.worktrees/` is added to `<common>/info/exclude` if no rule ignores it yet. That file is
  local to the repository, so nothing tracked changes and no commit is needed, and every worktree of the family shares
  it. With the rule in place:
  - The main worktree's status, change count, and repository badge don't count `.worktrees/`.
  - The edit-mode tree shows `.worktrees` as ignored (dimmed, or hidden when "hide ignored files" is on).
  - Quick open and find in files skip it, since both honor git's ignore rules.
  - The ignore rule is not removed again, since the user may have other uses for it.
- **Folder cleanup.** Removing the last worktree in `.worktrees/` removes the empty folder. A folder holding anything
  else is left alone.
- **Repository list.** `scan()` skips folders starting with `.`, so worktrees in `.worktrees/` are never found as
  separate repositories.
- **Moving the repository.** A linked worktree and its entry in `<common>/worktrees/<id>/` point at each other by
  absolute path, so moving a repository with worktrees inside breaks those links, even though the folders moved
  together.
  - A broken link shows up as prunable. The worktree list looks in `.worktrees/` for a folder whose `.git` file names
    that worktree's id but no longer leads back (`WorktreeInfo.movedTo`), and the sidebar offers "Repair"
    (`git worktree repair <folder>`) instead of "Prune" for it.
  - Pruning while such a worktree exists would make it unrepairable, so the prune confirmation says so.
  - `--relative-paths` would avoid the breakage, but isn't used (see [Decisions](#decisions)).
- **Other tools.** Build tools, file watchers, and test runners that don't honor git's ignore rules may walk into
  `.worktrees/`. The READMEs say so where they describe the setting, and the create dialog's location hint links to
  the setting for switching to `sibling`.

## Core API

Writes go through the git CLI (`Git::run`), take the session's `writing` lock, and are recorded in the operation
log, like every other write.

```rust
pub struct WorktreeInfo {
    pub path: String,
    /// Folder name.
    pub name: String,
    /// Short branch name. None for a detached HEAD.
    pub branch: Option<String>,
    pub head: Option<String>,
    /// The main worktree (or the bare repository itself).
    pub main: bool,
    /// The worktree this session has open.
    pub current: bool,
    pub bare: bool,
    /// Lock reason; an empty string when locked without one. None when not locked.
    pub locked: Option<String>,
    /// git may prune it: its folder is gone or its link can't be read.
    pub prunable: bool,
    /// The folder is inside the main worktree's working folder.
    pub nested: bool,
    /// Hidden from the graph.
    pub hidden: bool,
    /// Changed files. None for the current worktree (the UI has its live status), a bare one, a prunable one, or a
    /// missing folder.
    pub changes: Option<u32>,
    /// For a prunable worktree: its folder found in `.worktrees/` after the repository moved. Repair links it again.
    pub moved_to: Option<String>,
}
```

| Command | Behavior |
|---|---|
| `worktrees` | Reads the worktrees from files with `ctxcairn_graph::worktrees`, the same reader the graph uses, so paths and `worktree:<path>` names agree; then one `git status` per other worktree for its change count. |
| `worktree_suggest { branch, location?, base? }` | The folder the create dialog suggests for a branch, numbered when it exists: `.worktrees/<branch>` (`location: inside`, the default), next to the repository (`sibling`), or in `base`, the folder chosen in settings, which must be absolute. |
| `worktree_add { path, branch?, newBranch?, start?, detach }` | `git worktree add [-b <new>] [--detach] <path> [<commit-ish>]`. Adds the ignore rule first when `path` is under `.worktrees/`. Returns the new path. |
| `worktree_remove_preview { path }` | Changed files, and the commits on its branch found on no other branch or remote branch, for the confirmation. |
| `worktree_remove { path, force, deleteBranch }` | Fails with `local-changes` when the worktree has changes and `force` is false. Refused for the main worktree, the session's own worktree, a locked one, and with `busy` while that worktree's session runs a fetch, pull, push, or a change. `deleteBranch` is refused when the preview found commits. That worktree's session is closed just before removing, once nothing else can refuse. |
| `worktree_prune { dryRun }` | `git worktree prune --verbose`, with `--dry-run` for the preview. Returns git's report, one line per worktree (git prints it on stderr). |
| `worktree_repair { path }` | For a worktree with `movedTo`: `git worktree repair <movedTo>`, which rewrites the links both ways. Returns the worktree list. |
| `worktree_lock { path, lock, reason? }` | `git worktree lock [--reason]` or `unlock`, one command. Refused for the main worktree. Returns the worktree list. |

New error codes: `branch-in-worktree` and `lock-held`. The UI already knows which worktree has a branch from
`BranchInfo.worktree`, so the error carries only git's message.
New event: `WorktreesChanged { session }`.

**Default location.** A setting, `worktreeLocation`, picks where the create dialog suggests a new worktree:

| Value | Suggested path |
|---|---|
| `inside` | `<repository>/.worktrees/<branch>` |
| `sibling` | `<parent of repository>/<repository>-<branch>` |
| `custom` | `<worktreeBase>/<repository>-<branch>`, with `worktreeBase` chosen in settings |

- The default is `sibling` until phase 4 and `inside` from then on. A value the user picked is kept when the default
  changes. For that, the setting is stored as an empty string until the user picks a value, and the empty string
  means "the current default"; storing `sibling` itself would pin users who never chose it.
- `/` and other characters not allowed in folder names are replaced with `-` (`feature/x` → `feature-x`), so
  `.worktrees/` stays one level deep.
- If the folder exists, a number is appended (`-2`, `-3`, …).
- A bare repository has no working folder, so `inside` falls back to `sibling`.
- The setting only affects new worktrees; existing ones stay where they are.

**Bare repositories.** `Session.git` is `None` for a bare repository, so it has no write features. Worktree commands
run with `Git::new(repo.path())` instead, so a bare repository can still add and remove worktrees.

## UI

### Top bar (both modes)

The existing repository button is extended; no new control is added.

- It shows `repository › worktree` when a linked worktree is open, using `Summary.repoName` and `Summary.linked`.
- Its window (`Repos.tsx`, also Ctrl/⌘ O) lists the current family's worktrees first, with branch and change count,
  and "New worktree…". Typing matches worktree names and branches as well as repositories. The worktree rows are
  opened with the mouse; arrow keys move through the entries below them.
- The branch button's switch dialog marks branches checked out elsewhere (see below).

### Git mode

- **Sidebar:** a "Worktrees" group below branches.
  - Each row shows the folder name, the branch, and a change-count badge; the current worktree is highlighted.
  - A checkbox hides it from the graph, like the checkboxes on branches.
  - Clicking a row opens that worktree.
  - Menu: open, go to its commit, show or hide in the graph, copy path, lock or unlock, remove (prune for a missing
    folder). Locking from the menu gives no reason; a reason set elsewhere is shown. There is no "open folder":
    `open_external` only opens web addresses.
  - A row whose folder is gone is dimmed and offers "Prune".
- **Branches checked out elsewhere,** in the sidebar and in the branch switch dialog (`BranchSwitch.tsx`):
  - An icon, with that worktree's path as a tooltip.
  - "Switch" opens that worktree instead of failing.
  - Delete is disabled, with the reason as a tooltip.
- **Graph:** worktree badges on the rows other worktrees' `HEAD`s point at.
- **Menus:** "Open in new worktree" on a branch, "Create worktree here" on a commit.

### Edit mode

- The top bar above.
- Worktree folders inside the tree are marked, as described in [Edit mode](#edit-mode).

### Create dialog

- New branch or existing branch; start point (defaults to the selected commit, or `HEAD`).
- Path: suggested and editable. The suggestion follows the branch name until the path is edited. There is no folder
  picker; where new worktrees go is chosen in settings (inside the repository, next to it, or a chosen folder).
- When every branch is checked out somewhere already, the existing-branch choice says so.
- "Open after creating", on by default.

### Remove confirmation

- Shows the worktree's changed files from `worktree_remove_preview`.
- For a detached worktree, warns about the commits found nowhere else. For a branch, says the branch stays (and why,
  when it has such commits), unless "Also delete branch" is checked.
- "Also delete branch", off by default, offered only when no such commits exist.
- With changes, the remove button reads "Remove and discard changes", and the irreversibility is stated.

### Repository list (`Repos.tsx`)

- A family shows as one entry. Entries saved earlier for a linked worktree are folded into it; the recent list names
  the main entry instead.
- The open repository's worktrees are listed above the entries, each with its own branch and change badge. Other
  entries don't list theirs.
- Opening the entry opens its last opened worktree.

Strings are added to both `src/i18n/ko.ts` and `src/i18n/en.ts`. When the feature ships, both READMEs gain the same
description.

## Edge cases

- **Removing the worktree being viewed:** not offered from inside it. Open another worktree to remove it.
- **Removing a worktree with an open session:** its session is closed just before removing, after every check has
  passed, so a refused removal leaves it open; its saved edit tabs are dropped.
- **Bare repositories:** branches are listed (none counts as current), so worktrees can be created and removed; branch
  commands that need a working folder stay disabled.
- **Locked worktrees:** remove and prune fail; the remove confirmation has an "Unlock" button.
- **Folder deleted outside the app:** shown as prunable; opening it fails with `not-found` and offers "Prune".
- **Two worktrees writing at once:** a failed lock is reported as `lock-held` (see [Concurrent git commands](#concurrent-git-commands)).
- **Paths:** Windows paths, Hangul paths, and paths with spaces are covered by tests.
- **Submodules:** left to git.

## Tests

- Fixture repositories with linked worktrees made by `git worktree add`, both sibling and nested.
- Worktree list: main and current flags, branch, change count, nested, and hidden; locked and prunable entries.
- `branch-in-worktree` classification for switch, delete, and undo; `lock-held` for a held lock file.
- Watcher: `HEAD` and index changes in a linked worktree raise `RepoChanged` and `WorkChanged`
  (`linked_worktree_head_change_raises_repo_changed` in `crates/ctxcairn-session/tests/api.rs`); another worktree's
  index write raises nothing in the main session; another worktree's `HEAD` change raises `WorktreesChanged` and, when
  the graph changed, `RepoChanged`.
- Graph: a commit reachable only from another worktree's detached `HEAD` is drawn, and disappears when that worktree is
  hidden.
- Edit mode: a nested worktree's `.git` file is rejected; the main worktree's watcher adds no watch inside the nested
  folder, and still notices a top-level folder created after it started.
- `.worktrees/`: creating the first worktree there adds the ignore rule once; the main worktree's status, quick open,
  and find in files don't list it; removing the last worktree removes the empty folder; after the repository folder
  is moved, the worktree is found again (`movedTo`) and repaired, and opens on its own afterwards.
- Default location: each `worktreeLocation` value suggests the expected path; `inside` falls back to `sibling` for a
  bare repository.
- Operation log entries after add and remove; undo reports them as not undoable.

## Phases

Each phase leaves the app working as before for repositories without linked worktrees.

0. **Watcher (done):** watch a linked worktree's own git folder.
1. **Read (done):**
   - `worktrees` command and `WorktreesChanged` event.
   - `worktree` field on `BranchInfo` and `RefDto`; `branch-in-worktree` and `lock-held` classification.
   - Other worktrees' `HEAD`s in the graph, with badges and hiding.
   - Read-only sidebar group; markers in the sidebar and the branch switch dialog.
   - English "working tree" strings reworded to "working folder".
2. **Create, open, remove (done):**
   - Create dialog, remove confirmation, branch and commit menu items.
   - Top bar name and worktree entries in the repository window.
   - `common` and `main` on `RepoBadge` and `Summary`; repository list, recent repositories, and `lastRepo` handling
     for families, including folding existing entries.
   - Session eviction order.
3. **Housekeeping and nested worktrees (done):**
   - Prune, lock, and unlock.
   - Nested worktrees in edit mode: tree marking, `.git` rejection, and the working-folder watcher that skips them.
   - `worktreeLocation` setting with `sibling` (default) and `custom`.
   - Cache temporary file named per session.
4. **`.worktrees/` as the default location (done):**
   - `inside` value for `worktreeLocation`, made the default.
   - Ignore rule in `<common>/info/exclude`, empty-folder cleanup.
   - `worktree_repair` and the "Repair" offer for moved repositories.
   - README text on the setting and on tools that don't honor git's ignore rules.
