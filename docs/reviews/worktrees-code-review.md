# CtxCairn Worktrees Code and Design Review

- **Reviewed commit**: `5733dfc` (`main`, Phases 0–4 complete)
- **Scope**: `4b523d1..5733dfc` (42 files, `+2570 / -126`) and [docs/design/worktrees.md](../design/worktrees.md)
- **Verification**:
  - `pnpm exec tsc --noEmit`: passed
  - `cargo test --workspace`: all tests passed
  - `cargo clippy --workspace --all-targets`: no new warnings (one pre-existing `collapsible_if` warning in [window_state.rs](../../src-tauri/src/window_state.rs#L122))
  - [README.md](../../README.md) and [README.ko.md](../../README.ko.md): in sync

Overall, the crate boundaries, immutable snapshot/generation sync, split between `gix` reads and `git` CLI writes, Linux inotify-aware `work_watch_plan`, `.worktrees/` ignore handling, and the decision to avoid `--relative-paths` for compatibility with older Git versions are well structured. Below are the remaining bugs, edge cases, and design discrepancies found at `5733dfc`.

---

## Summary

| Severity | Count | Focus Areas |
|---|---:|---|
| High | 8 | Path normalization/symlinks, stale state after `worktree_repair`, missing `lock-held` in `work.rs`, UI/watcher refresh gaps, `WorktreeRemove` warning text, bare-repo UI gating, `work_watcher` rename handling |
| Medium | 7 | `<common>/worktrees` re-watch after empty removal, rebase/bisect reserved branches, premature session close in `remove`, `counts` on prunable nested dirs, edit-mode nested worktree delete/rename & `blob.rs` checks, `Repos.tsx`/`repos.rs` family handling, modal lifecycle |
| Low | 8 | `moved_folders` relative `gitdir`, 2000-entry cap on `currentChanges`, async session guards, sidebar `showOnly`, graph badge tooltips/duplicate folder names, bare main label, Settings `onChange`, design doc drift |

> **Review comments (2026-12-03, checked against `296ea7b`)**: each finding below has a *Review comment* entry.
> Most findings hold. Exceptions:
> - The mechanism given in 1.2 doesn't hold with notify 9: events keep the spelling the watch was registered with.
> - 2.6 (3) is handled by `fold`.
> - 2.5 (2) and 2.6 (4) predate the worktree work.
>
> Suggested re-rating:
> - High: 1.5 (1) and 1.7.
> - Medium: 1.1, 1.3, 1.4, 1.6, 1.8 (1).
> - Low: 1.2.

> **Resolution**: every finding is fixed, with a regression test where the behavior can be tested, except:
> - 2.5 (2) is deferred. Reading a working-folder file only shows it in the local viewer, and every write already goes
>   through `edit::inside`. Aligning `blob.rs` with `inside` means moving the check across crates, which costs more than
>   it buys.
> - 2.6 (3) needs no change (see its review comment).
> - 2.6 (4) is fixed too, though it predates the worktree work: a bare repository is a repository, not a missing folder.
>   The same goes for the pre-existing `collapsible_if` warning in `window_state.rs`.
>
> Where a fix differs from the suggestion above:
> - 1.1: watching `gitdir` and `locked` at depth 2 is enough. The watcher's refresh then updates the summary, so `repair`
>   doesn't refresh by itself.
> - 1.4: `work.rs` reports only `lock-held`, not everything `classify` knows. A commit's output includes what its hooks
>   printed.
> - 1.5 (2): another worktree's `head` is taken from its graph ref, which follows every repository change, with no
>   `counts: false` option.
> - 2.3: the target session's `writing` lock is only tried (`busy` when held), never waited for, so two sessions
>   removing each other's worktrees can't deadlock.
> - 2.5 (1): a folder holding a worktree is refused too (`holds-worktree`), not only the worktree folder itself.

---

## 1. High (Functional Bugs)

### 1.1 `summary` and `branches` keep the old path after `worktree_repair`
- **Locations**: [worktrees.rs](../../crates/ctxcairn-session/src/worktrees.rs#L415-L428), [session.rs](../../crates/ctxcairn-session/src/session.rs#L425-L433), [App.tsx](../../src/App.tsx#L412-L420)
- **Cause**:
  1. `git worktree repair` updates `<common>/worktrees/<id>/gitdir` without touching `HEAD`.
  2. `Session::watch` only forwards depth-2 events named `HEAD` under `<common>/worktrees/<id>/` and ignores `gitdir`, so neither `RepoChanged` nor `WorktreesChanged` fires.
  3. `worktrees::repair()` does not call `session.refresh_if_changed()`, and `App.tsx` only updates `worktrees`.
- **Impact**:
  - Immediately after clicking **Repair**, `worktrees()` has the new path (`/new/repo/.worktrees/inner`), while `summary.refs` and `branches()` still hold the old path (`/old/repo/.worktrees/inner`).
  - `worktreeRef(wt)` in [Sidebar.tsx](../../src/ui/Sidebar.tsx#L73) (`r.worktree === wt.path`) stops matching, so the graph visibility checkbox disappears.
  - Clicking "Open worktree" on the branch tries to open the old missing path and fails.
- **Suggested fix**:
  - Watch `"HEAD" | "locked" | "gitdir"` at depth 2 in `Session::watch`.
  - Call `session.refresh_if_changed()` after `repair()` (and after `add`, `remove`, `prune`) and sync `summary`/`branches` in the UI.
- **Review comment** — **Valid** (suggested severity: Medium)
  - Confirmed: `git worktree repair` rewrites `<common>/worktrees/<id>/gitdir` (dropped by the depth-2 `HEAD` filter) and the worktree's `.git` file (skipped by the working-folder watcher because its path contains `.git`), so no event reaches the UI.
  - The loader fingerprint already hashes `RefInfo::worktree` (`loader.rs`), so a `refresh_if_changed()` call would catch the new path; nothing makes that call.
  - Prefer doing it in the core: after `repair` (and `add`, `remove`, `prune`, `lock`) call `session.refresh_if_changed()` and emit `RepoChanged` / `WorktreesChanged` through `session.notify`, so the UI stays event-driven. Watching `gitdir` and `locked` at depth 2 then covers changes made outside the app.
  - Severity: repair is a rare, explicit action and the stale refs clear on the next ref change, so Medium rather than High.

### 1.2 Unnormalized `..` segments and symlink mismatch in `Session::watch`
- **Location**: [session.rs](../../crates/ctxcairn-session/src/session.rs#L403-L445)
- **Cause**:
  1. [ctxcairn-graph/src/worktrees.rs](../../crates/ctxcairn-graph/src/worktrees.rs#L107-L121) defines a custom `absolute()` helper to collapse `..` segments that `std::path::absolute()` leaves behind on Unix. `Session::watch` calls `std::path::absolute(...)` directly instead.
     - In a **linked worktree session**, `repo.common_dir()` can contain `<common>/worktrees/<id>/../..`, leaving `../..` inside `others`. Incoming `notify` paths are normalized, so `p.starts_with(&others)` evaluates to `false`, causing another worktree's `index` writes to fall through into `Change::Repo` and defeating the watcher filter.
  2. On macOS (FSEvents, e.g. `/tmp` -> `/private/tmp`, `/var` -> `/private/var`) or under symlinked directories, `notify` emits canonicalized paths while `others` and `own` are not canonicalized, breaking `p == &others`, `p.starts_with(&others)`, and `p.starts_with(own)`.
- **Suggested fix**:
  - Canonicalize `common_dir`, `own_dir`, and `others` for watcher comparisons (falling back to lexical normalization when a path does not exist yet).
  - Add a regression test verifying watcher filtering from an open linked worktree session.
- **Review comment** — **Partly valid — the stated mechanism does not hold** (suggested severity: Low)
  - gix 0.91 does leave `../..` in `common_dir` for a linked worktree (`open/repository.rs`: `git_dir.join(commondir)`, made absolute but not normalized).
  - But notify 9 reports every event in the spelling the watch was registered with (`paths::reported_path`, used by the inotify, FSEvents, kqueue, and Windows backends). `others` and the recursive watch on it use the same spelling, so `p.starts_with(&others)` matches, and FSEvents events come back under `/tmp/...`, not `/private/tmp/...`. The macOS canonicalization scenario does not occur with notify 9.
  - What is real: `own` is the normalized `git_dir`, while the same folder is also reached through the `others` watch spelled with `../..`. Its `HEAD` seen through `others` counts as `WorktreesChanged` (one extra worktree refresh, harmless), and which spelling its index events carry depends on how notify resolves the shared inotify descriptor.
  - Fix anyway, more cheaply than suggested: build `common_dir`, `own_dir`, and `others` with the same `absolute()` helper as `ctxcairn_graph::worktrees` (make it `pub`), so one folder has one spelling. Canonicalizing is not needed. The regression test is worth adding.

### 1.3 `canonicalize` mismatch between `dir_list` and `nested_worktrees`
- **Locations**: [edit.rs](../../crates/ctxcairn-session/src/edit.rs#L59-L85), [edit.rs](../../crates/ctxcairn-session/src/edit.rs#L135), [edit.rs](../../crates/ctxcairn-session/src/edit.rs#L148-L155)
- **Cause**:
  - `inside()` returns a canonicalized path (`root.canonicalize()`), so `dir_list()` yields canonical `entry.path()` values.
  - `nested_worktrees()` uses `std::path::absolute(r)` (non-canonical), filters with `w.path.starts_with(&root)`, and `dir_list()` compares `w.as_path() == entry.path()`.
  - The same mismatch affects `current: git_dir == own` in [ctxcairn-graph/src/worktrees.rs](../../crates/ctxcairn-graph/src/worktrees.rs#L80) and `nested` in [ctxcairn-session/src/worktrees.rs](../../crates/ctxcairn-session/src/worktrees.rs#L54) when Git stores realpaths in `gitdir`.
- **Impact**: On macOS or under symlinked workspace paths, nested worktrees may not be tagged in the edit-mode tree or skipped by `work_watch_plan`.
- **Suggested fix**: Normalize both sides of path comparisons consistently (canonicalize existing paths, or fall back to canonical parent + lexical cleaning).
- **Review comment** — **Valid** (suggested severity: Medium)
  - `inside()` joins onto `root.canonicalize()`, so `entry.path()` is a real path, while `nested_worktrees()` uses `std::path::absolute` on the workdir and the paths git wrote.
  - `git worktree add` stores the real path in `gitdir`. When the repository is opened through a symlinked path (a symlinked home or workspace folder, `/tmp` on macOS), `w.path.starts_with(&root)` fails: nested worktrees are neither tagged in the tree nor left out of the working-folder watch. The second brings back the inotify cost `work_watch_plan` exists to avoid.
  - The `current` comparison in `ctxcairn-graph` is less exposed: `own` and each proxy `git_dir` derive from the same common-folder spelling.
  - Environment-dependent, so Medium.

### 1.4 `work.rs` does not route errors through `classify()`, so `lock-held` never fires there
- **Location**: [work.rs](../../crates/ctxcairn-session/src/work.rs#L251-L379)
- **Cause**: [docs/design/worktrees.md](../design/worktrees.md#L94-L99) specifies returning `lock-held` when a fetch in one worktree collides with a commit in another, and `remote::classify` handles `.lock` errors. However, `stage`, `unstage`, `discard`, `apply_lines`, and `commit` in `work.rs` all map errors with `git_error` (always code `"git"`).
- **Suggested fix**: Map `git.run(...)` errors in `work.rs` via `crate::remote::classify`.
- **Review comment** — **Valid** (suggested severity: Medium)
  - All five call sites map through `git_error`, so a collision with another worktree's fetch shows git's raw message instead of the `lock-held` text the design promises.
  - Scope: `stage`, `unstage`, `discard`, and `apply_lines` take only the worktree's own `index.lock`, which another worktree never holds. `commit` (ref and `packed-refs` locks) is the realistic collision.
  - One-line change per site. The operation already fails safely; only the message is worse, so Medium.

### 1.5 Sidebar worktree list goes stale after local or external ref/lock changes
- **Locations**: [App.tsx](../../src/App.tsx#L257-L267), [App.tsx](../../src/App.tsx#L480-L505), [session.rs](../../crates/ctxcairn-session/src/session.rs#L425-L470)
- **Cause**:
  1. **Branch switch or commit in the current worktree**: updates only `Change::Repo` (no `WorktreesChanged`), and `runOp()` / `commit()` do not call `refreshWorktrees()`. The current worktree entry in the sidebar keeps displaying the previous branch and `head`.
  2. **Commit or reset on a branch in another worktree**: updates `<common>/refs/heads/<branch>` rather than the symbolic `<common>/worktrees/<id>/HEAD`, producing `Change::Repo` without `WorktreesChanged`. The other worktree's `head` (jump target) and `changes` badge stay stale.
  3. **External lock/unlock, or unlocking inside `WorktreeRemove` then cancelling**: `<common>/worktrees/<id>/locked` changes are ignored by `Session::watch`, leaving the sidebar lock icon stale.
- **Suggested fix**:
  - Watch `"HEAD" | "locked" | "gitdir"` at depth 2 in `Session::watch`.
  - Refresh worktrees on `RepoChanged` / `runOp` / `commit` when `worktrees().length > 1`.
  - Propagate the updated `WorktreeInfo[]` returned by `worktreeLock` in `WorktreeRemove.tsx` back to `App.tsx`.
- **Review comment** — **Valid** (suggested severity: High)
  - (1) is the most visible: after any branch switch in a repository with more than one worktree, the current row's branch label is wrong until the worktree list is reread. `runOp`, `commit`, and the `repoChanged` handler never call `refreshWorktrees()`.
  - (2) The stale `changes` badge is by design: `refreshWorktrees()` runs only on opening and on worktree changes, because each other worktree costs a `git status`. The stale `head` is not by design, and it is cheap: `branch` and `head` come from files. Refresh them on every `RepoChanged` without the counts, e.g. with a `counts: false` option on `worktrees`.
  - (3) Confirmed. In the dialog case, `WorktreeRemove` calls `worktreeLock` and discards the list it returns.
  - High for (1); Medium for (2) and (3).

### 1.6 `WorktreeRemove` shows the unreachable-commits warning even when a branch is kept
- **Locations**: [WorktreeRemove.tsx](../../src/ui/WorktreeRemove.tsx#L53-L55), [en.ts](../../src/i18n/en.ts#L63-L65), [ko.ts](../../src/i18n/ko.ts#L63-L65)
- **Cause**: When a branch has unmerged commits (`unique > 0`), `canDeleteBranch()` is `false`, so the branch is **not** deleted. Yet `WorktreeRemove` renders both `worktree.removeBody` ("Branches and commits stay in the repository") and `worktree.removeUnique` ("N commits exist only in this worktree. They will be hard to find after removing it") at the same time.
- **Suggested fix**: Show `worktree.removeUnique` only for detached worktrees (`!p().branch`); for a branch worktree with `unique > 0`, show a separate note explaining that the branch will be kept because it has unique commits.
- **Review comment** — **Valid** (suggested severity: Medium)
  - The commits counted by `unique` are on the branch. When the branch is kept they stay reachable by its name, so the warning is true only for a detached worktree. The branch-deleting case is already refused when `unique > 0`.
  - The proposed split is right. Misleading text, no data loss, so Medium.

### 1.7 Worktree create/remove UI is disabled in bare repositories
- **Locations**: [App.tsx](../../src/App.tsx#L401), [App.tsx](../../src/App.tsx#L1630), [App.tsx](../../src/App.tsx#L1669), [Sidebar.tsx](../../src/ui/Sidebar.tsx#L357-L361), [Sidebar.tsx](../../src/ui/Sidebar.tsx#L408)
- **Cause**: The backend ([worktrees.rs](../../crates/ctxcairn-session/src/worktrees.rs#L101-L103)) explicitly supports worktree commands on bare repositories, but `refreshWork()` in `App.tsx` sets `branches` to `undefined` when `api.status()` fails with `no-worktree`. All create/remove entry points in the UI are gated on `branches()` being truthy.
- **Suggested fix**: Allow `branch_list` to run on bare repositories (using `session.common`) or feed `WorktreeCreate` from `summary.refs`, and remove the `branches()` gate from worktree create/remove actions.
- **Review comment** — **Valid** (suggested severity: High)
  - `refreshWork()` calls `api.status` first and, on `no-worktree`, sets `branches` to `undefined` without trying `api.branches`.
  - `branch_list` also starts with `runner(session)?`, which fails for a bare repository, unlike `worktrees::runner`.
  - So a bare repository, the usual base of a worktree-only layout, can list its worktrees but cannot create or remove any from the UI.
  - There is a second gap. The sidebar's worktree section renders only when `worktrees.length > 1`, so a bare repository with no linked worktree has no "+" button at all. The graph menu's "New worktree here" is gated on `branches()` too.
  - High agreed.

### 1.8 `set_work_watch` misses directory renames and re-watches the entire tree on every replan
- **Locations**: [session.rs](../../crates/ctxcairn-session/src/session.rs#L584), [session.rs](../../crates/ctxcairn-session/src/session.rs#L641-L669)
- **Cause**:
  1. `comes_or_goes` matches only `Create(_)` and `Remove(_)`. On Linux (`inotify`) and macOS (`FSEvents`), renaming or moving a directory emits `EventKind::Modify(ModifyKind::Name(_))`, so renamed directories are not re-planned or watched.
  2. `replan_work_watch()` unwatches every path in `old` and re-watches every path in `next` rather than diffing them. In a repository with nested worktrees and large directories (`node_modules`, `target`), any top-level folder change tears down and rebuilds every watch in the repo.
- **Suggested fix**:
  - Include `notify::EventKind::Modify(notify::event::ModifyKind::Name(_))` in `comes_or_goes`.
  - Diff `old` vs `next` in `replan_work_watch()` to unwatch only removed/mode-changed entries and watch only added/mode-changed entries.
- **Review comment** — **Valid (1); valid but minor (2)** (suggested severity: Medium)
  - (1) A rename arrives as `Modify(Name(_))`, which `comes_or_goes` doesn't match. A folder renamed or moved into a non-recursively watched folder isn't watched under its new name until the next replan. Such folders are the working-folder root, or `.worktrees/`, when nested worktrees exist. Repositories without nested worktrees are unaffected, since their root is watched recursively. Medium.
  - (2) `replan_work_watch()` returns early when the new plan equals the old one, so a full teardown happens only when the plan actually changes, not on every top-level change. Diffing is still a good improvement. Low.

---

## 2. Medium (Edge Cases, Stability, and Safety)

### 2.1 `<common>/worktrees` watch is not re-attached after removing and re-adding the last worktree
- **Location**: [session.rs](../../crates/ctxcairn-session/src/session.rs#L485-L495)
- **Cause**: Removing the last linked worktree causes Git to delete `<common>/worktrees` (dropping its Linux inotify watch). Because `self.worktrees_watched` remains `true`, re-creating the folder later never re-attaches the watch. Reset `worktrees_watched` to `false` when `!dir.is_dir()`.
- **Review comment** — **Valid** (suggested severity: Medium)
  - git removes `<common>/worktrees` when its last entry goes, and `worktrees_watched` is never reset.
  - When the folder is created again, the non-recursive watch on `common_dir` still reports it (`p == &others`), so that first add is noticed. Later changes inside the folder are missed, such as another worktree's `HEAD`.
  - Fix: reset the flag, and unwatch, when the folder is missing. Medium agreed.

### 2.2 Branches reserved by `rebase` or `bisect` in another worktree are not marked
- **Location**: [ctxcairn-graph/src/worktrees.rs](../../crates/ctxcairn-graph/src/worktrees.rs#L94-L104)
- **Cause**: `read_head()` only inspects `<git_dir>/HEAD`. While another worktree is mid-rebase or mid-bisect, `HEAD` is detached, but Git still reserves the branch via `rebase-merge/head-name`, `rebase-apply/head-name` (when `applying` is absent), or `BISECT_START`.
- **Review comment** — **Valid** (suggested severity: Low)
  - git refuses to switch to such a branch: its checked-out test covers rebase and bisect state. So the switch fails with git's message instead of offering to open that worktree, and the branch isn't shown as taken.
  - Reading `rebase-merge/head-name`, `rebase-apply/head-name`, and `BISECT_START` next to `HEAD` is enough.
  - Short-lived state, so Low.

### 2.3 Premature session close and missing write-lock check in `worktree_remove`
- **Location**: [worktrees.rs](../../crates/ctxcairn-session/src/worktrees.rs#L293-L313)
- **Cause**: `manager.close(open.id)` runs before checking `unique(&git, &wt) > 0`, lock state, or `git worktree remove` failure (`local-changes`), discarding the target session's in-memory view even when removal is refused. It also checks `open.job` but not `open.writing`.
- **Review comment** — **Valid** (suggested severity: Medium)
  - Because the session is closed first, a refused removal still closes the other tab's or window's session. Refusals include unique commits with `deleteBranch`, a locked worktree, and `local-changes` without force.
  - Move `manager.close` after the `unique` and lock checks, or reopen the session on failure.
  - `remove` takes the current session's `writing` lock, not the target's, so a commit running in the target session isn't waited for. Take `open.writing` as well, in a fixed order to avoid a deadlock with the current session's lock.
  - Medium agreed.

### 2.4 `worktrees::counts()` can read the parent repository's status for a prunable nested folder
- **Location**: [worktrees.rs](../../crates/ctxcairn-session/src/worktrees.rs#L81-L83)
- **Cause**: `counts()` checks `(!w.current && !w.bare && w.path.is_dir())`. If a nested worktree folder exists without its `.git` file, `git status` inside it walks up to the main repository and reports the main repository's change count. Check `!w.prunable && w.path.join(".git").exists()`.
- **Review comment** — **Valid but narrow** (suggested severity: Low)
  - A folder whose `.git` file was deleted is prunable, since `gitdir` points at a missing file, yet still passes `is_dir()`. `git status` there walks up to the main repository.
  - The usual prunable cases (folder deleted, repository moved) already fail `is_dir()`.
  - Adding `!w.prunable` is enough. Low.

### 2.5 Unprotected nested worktree delete/rename in edit mode and `blob.rs` check gap
- **Locations**: [edit.rs](../../crates/ctxcairn-session/src/edit.rs#L758-L795), [blob.rs](../../crates/ctxcairn-read/src/blob.rs#L52-L73)
- **Cause**:
  1. `edit::file_delete` and `edit::file_rename` allow trashing or renaming a nested worktree folder (or `.worktrees`), bypassing worktree confirmation, session closure, and Git metadata cleanup.
  2. `file_open(commit: None)` uses `blob::safe_relative` instead of `edit::inside`, which neither blocks `.git` components nor checks symlink escape via `canonicalize()`.
- **Review comment** — **Valid (1); valid but out of scope (2)** (suggested severity: Medium)
  - (1) Delete moves the folder to the trash, so it's recoverable, but it leaves a prunable worktree. A rename leaves a broken link. Neither goes through the worktree confirmation or closes that worktree's session.
  - Refuse both, or route them to the worktree dialogs, when the path is a nested worktree or `.worktrees` itself. Medium.
  - (2) `blob.rs` predates the worktree work, so it doesn't belong to this review's scope.
  - `.git` paths can't come from the UI, which hides them, and the symlink case only reads a file into the local viewer. Aligning it with `inside` is good hygiene. Low.

### 2.6 `Repos.tsx` `fold()` issues and `repos.rs` `scan()` / bare badge handling
- **Locations**: [Repos.tsx](../../src/ui/Repos.tsx#L54-L68), [repos.rs](../../crates/ctxcairn-session/src/repos.rs#L23-L44), [repos.rs](../../crates/ctxcairn-session/src/repos.rs#L72-L102)
- **Cause**:
  1. When `fold()` creates a new main entry (`!main`), `badges()` has no entry for `b.main`, so its badge stays `…` until the dialog is reopened.
  2. When `main` already exists, `!main.group && !main.favorite` drops `favorite` if `main.group` is set (and vice versa); merge each field independently and clean up old linked paths in `recentRepos`.
  3. `repos.rs::scan()` still returns `sibling`/`custom` linked worktrees as separate repositories because their `.git` file exists.
  4. `repos.rs::badge()` marks bare repositories as `ok: false` ("Missing") because `git status` fails on bare repositories.
- **Review comment** — **Partly valid** (suggested severity: Low)
  - (1) Valid. Badges are keyed by path and `fold` runs after `setBadges`, so a newly created main entry shows `…` until the next `loadBadges`. Calling `loadBadges()` again when `fold` added an entry fixes it.
  - (2) Partly. The doc comment on `fold` says the main entry keeps its own group and favorite, so not merging is intended. OR-ing `favorite` on its own would still be reasonable. Stale linked paths left in `recentRepos`: valid.
  - (3) Not a bug. Scanned linked worktrees are added and then folded into their main entry by the `loadBadges()` call that ends `scan`. `.worktrees/` is never scanned: it's a hidden folder, and the scan doesn't descend into repositories.
  - (4) Valid but pre-existing. The diff to `repos.rs` only added `main_of_linked`.
  - Low overall.

### 2.7 Modal lifecycle and error handling in `WorktreeCreate` / `WorktreeRemove`
- **Locations**: [WorktreeCreate.tsx](../../src/ui/WorktreeCreate.tsx#L49-L66), [WorktreeRemove.tsx](../../src/ui/WorktreeRemove.tsx#L16-L41)
- **Cause**:
  - `WorktreeCreate`: `setTimeout` is not cleared via `onCleanup`, there is no request sequence guard against out-of-order `worktreeSuggest` responses, and `free().length === 0` renders an empty `<select>`.
  - `WorktreeRemove`: a failed `worktreeRemovePreview` leaves `preview()` as `undefined`, stuck on the loading fallback indefinitely; there is also no `Escape` key handler.
- **Review comment** — **Valid, minor** (suggested severity: Low)
  - `WorktreeCreate` already closes on Escape (the form's `onKeyDown`). `WorktreeRemove` doesn't, and the global Escape handler in `App.tsx` doesn't clear `removingWorktree`.
  - A failed preview is reported through `onError`, and Cancel still works, so the dialog isn't stuck, only uninformative.
  - An empty `<select>` keeps Create disabled, because `ready()` needs `existing()`. A "no free branches" note would be clearer.
  - The uncleared timer only sets a signal of a disposed component.
  - Low.

---

## 3. Low (Polish and Documentation Alignment)

1. **Relative `gitdir` check in `moved_folders()`** ([worktrees.rs](../../crates/ctxcairn-session/src/worktrees.rs#L70-L74)): resolve `target` relative to `e.path()` (`e.path().join(target).exists()`) instead of checking `target.exists()` against process CWD.
   - **Review comment** — Valid. Relative paths come from Git 2.48+ (`worktree.useRelativePaths`, `--relative-paths`), which users may use even though the app doesn't. The id from `file_name()` still works; only `exists()` is resolved against the wrong folder.
2. **`currentChanges` 2000-entry cap** ([App.tsx](../../src/App.tsx#L1305)): use `stagedTotal + unstagedTotal + untrackedTotal + conflicted.length` to match the work-strip rather than `.length` on capped arrays.
   - **Review comment** — Valid. `work.rs` caps each list at `MAX_ENTRIES` (2000) and the work strip already sums the totals; the sidebar should use the same sum.
3. **Async session-switch guards** ([App.tsx](../../src/App.tsx#L262-L266), [App.tsx](../../src/App.tsx#L892-L896)): check `summary()?.session === s.session` in `refreshWorktrees()`'s `catch` block and in `worktreesChanged`'s `api.branches(...).then(setBranches)`.
   - **Review comment** — Valid, minor.
4. **Sidebar `showOnly` vs worktree search** ([Sidebar.tsx](../../src/ui/Sidebar.tsx#L66-L76), [Sidebar.tsx](../../src/ui/Sidebar.tsx#L152)): worktree rows filter on both `wt.name` and `wt.branch`, while `refs.showOnly` filters `summary.refs` only by `r.name`, hiding worktree refs when searching by branch name.
   - **Review comment** — Valid, minor.
5. **Graph/detail worktree badge tooltips and duplicate folder names** ([api.rs](../../crates/ctxcairn-session/src/api.rs#L323-L337), [DetailPanel.tsx](../../src/ui/DetailPanel.tsx#L92), [App.tsx](../../src/App.tsx#L1420)): `RowRef` lacks a `worktree` path field, so tooltips are missing and two worktrees sharing a folder name collide in the graph context menu lookup.
   - **Review comment** — Valid. `RowRef` carries only `name` and `kind`, and `App.tsx` resolves the path with `refs.find((x) => x.kind === r.kind && x.name === r.name)`, so `a/app` and `b/app` both resolve to the first. Adding `fullName` (or the `worktree` path) to `RowRef` fixes the tooltip and the lookup.
6. **Bare main indicator** ([Sidebar.tsx](../../src/ui/Sidebar.tsx#L424)): `wt.bare` is not shown in the sidebar row label.
   - **Review comment** — Valid, cosmetic. The bare main row reads `<branch> · main` and is disabled with nothing saying why.
7. **Settings `worktreeBase` save timing** ([App.tsx](../../src/App.tsx#L1866)): uses `onChange` only, so edits are lost if the user closes Settings with `Escape` before blurring the input (`onInput` avoids this).
   - **Review comment** — Valid. `change` fires on blur or Enter; when Escape closes Settings, the focused input is removed without firing it.
8. **Design document drift in [docs/design/worktrees.md](../design/worktrees.md)**:
   - Core API table lists `worktree_suggest` twice ([L227](../design/worktrees.md#L227), [L231](../design/worktrees.md#L231)) and omits `location`.
   - `WorktreeInfo` snippet ([L199-L222](../design/worktrees.md#L199-L222)) omits `pub moved_to: Option<String>`.
   - Unimplemented UI items still described as part of the spec (`WorktreeCreate` folder picker at [L297](../design/worktrees.md#L297), expandable per-repo worktree lists and count badges in `Repos.tsx` at [L308-L309](../design/worktrees.md#L308-L309), and "switch to main first" prompt on removing the current worktree at [L317-L318](../design/worktrees.md#L317-L318)) should either be implemented or updated in the doc to match the shipped behavior.
   - **Review comment** — Valid. Merge the two `worktree_suggest` rows into one (`branch, location?, base?`) and add `moved_to` to the snippet. The three UI items indeed did not ship: `WorktreeCreate` has no folder picker; `Repos.tsx` lists worktrees only for the open repository; removing the current worktree is simply not offered instead of offering to switch first. Updating the doc to the shipped behavior is the smaller step.
