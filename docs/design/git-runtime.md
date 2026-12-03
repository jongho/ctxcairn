# Git Runtime: Bundled Git and Working Without Git

How CtxCairn should behave when no `git` program is available, and whether it should ship or fetch one. Today the
app needs a working `git` for every write and for some reads; without one it shows the "Git not found" notice and
little else works.

## Goal and scope

In scope:

- What works with no `git` at all, and how far the read side can go on `gix` alone.
- Getting a working `git` onto a machine that has none, per platform, with the user's consent.
- Which `git` wins when several are available (settings, `PATH`, a managed copy), and the minimum version.
- The same question inside a WSL distribution (see [wsl.md](wsl.md)).

Out of scope:

- Replacing the `git` CLI for writes with a library. Weighed below and rejected for now.
- Git LFS, signing tools, and credential managers beyond what the chosen `git` brings with it.

## Current code

- **Reads mostly use `gix`** (`ctxcairn-graph`, `ctxcairn-read`): the graph, refs, commit details, diffs between
  commits, file history, worktree lists.
- **Writes use the `git` CLI** through `ctxcairn_write::Git` (`git.rs`): commit, stage (`add`, `reset`, `apply`),
  branch and tag operations, `switch`/`checkout`, merge, rebase, cherry-pick, revert, stash, fetch, pull, push, clone,
  worktree commands, undo (`update-ref`, `read-tree`). The CLI brings the user's config, hooks, credential helpers,
  SSH setup, filters, and signing for free.
- **Some reads use the CLI too**: working-folder status (`status --porcelain=v2`, `ctxcairn-write/src/status.rs`),
  ignore checks (`check-ignore`, edit mode and `.worktrees/`), `ls-files`, `cat-file`, `grep` (edit-mode search),
  `merge-tree --write-tree` (merge preview; git 2.38+, treated as undetermined when missing), and repository badges
  (`repos.rs`, via status).
- **Finding git** (`ctxcairn-write/src/locate.rs`): the path in settings, then `PATH`, then usual install locations
  (Homebrew, MacPorts, Command Line Tools, Git for Windows). On macOS `/usr/bin/git` is skipped unless the Command
  Line Tools are installed, because running the stub opens the system install prompt. The UI shows a notice with
  install instructions when nothing is found (`git.missingTitle` / `git.missingBody`).
- **No minimum version** is enforced.

## Options weighed

| Option | What it means | Verdict |
|---|---|---|
| A. Guidance only (today) | Find the user's git; explain how to install one. | Keep as the base. Not enough alone: without git, even browsing a repository is partly broken. |
| B. Bundle git in every installer | Ship a `git` inside the app on all platforms. | **Rejected.** Windows has an official embeddable build (MinGit), but macOS and Linux have none: we would build, sign, and patch git ourselves. Installers grow by tens of megabytes, and a bundled git falls behind git's frequent security releases between app updates. |
| C. Managed git on request (Windows) | When no git is found, offer to download the official MinGit release, pinned by version and SHA-256, into the app's data folder. | **Chosen for Windows.** No admin rights, nothing downloaded without consent, installer size unchanged, and the pin is updated with each app release. |
| D. Pure-Rust engine (`gix`) for everything | Drop the CLI. | **Rejected for writes, chosen for reads.** `gix` covers status, ignore rules, the index, object reads, and fetch/clone, but not push, rebase, cherry-pick, revert, stash, worktree add/remove, or hooks. Reimplementing those would diverge from what users' own git does. |
| E. `libgit2` (`git2`) as the engine | A C library covering more writes. | **Rejected.** No hooks, its own SSH and credential handling that differs from the user's setup, a C toolchain and vendored OpenSSL/libssh2, and a second engine to keep consistent with `gix`. |
| F. Read-only mode without git | Move the reads that still use the CLI to `gix`; with no git, open and browse, and turn writes off. | **Chosen.** Works on every platform, needs nothing installed, and also spares a process per status read. |

## Decisions

1. **The `git` CLI stays the write engine.** Behavior then matches the user's own git: config, hooks, credential
   helpers, SSH, filters, signing, LFS.
2. **Reads move to `gix` (option F), in two steps.**
   - Step 1, fallback only: when no git is found, status, ignore checks, `ls-files`, `cat-file`, and badges use `gix`
     implementations; with git present the CLI is still used.
   - Step 2, default: once a parity test suite shows the `gix` results match `git` on the fixtures (including
     submodules, sparse checkout, `core.autocrlf`, untracked folders, CRLF `.gitignore`), the `gix` path becomes the
     default and the CLI path is removed. Edit-mode search (`git grep`) keeps the CLI when available and falls back to
     a plain file walk that honors ignore rules.
3. **Read-only mode.** With no git, the app opens repositories, shows the graph, diffs, status, and edit mode for
   viewing; every write action is disabled with one explanation (`git-missing`) instead of failing one by one. Edit
   mode can still save files: that needs no git.
4. **Getting git, per platform** (offered from the existing "Git not found" notice):
   - **Windows:** "Download Git for CtxCairn" fetches the pinned MinGit 64-bit release from the official Git for
     Windows releases, checks the SHA-256 compiled into the app, unpacks it under the app's local data folder, and
     selects it. A system git, when found, is always preferred. The pin moves with app releases; a managed copy older
     than the app's pin is replaced on the next start, with the user told.
   - **macOS:** a button runs `xcode-select --install` (the system's own installer dialog); the notice also names
     Homebrew. No bundling.
   - **Linux:** `.deb` and `.rpm` packages declare a dependency on `git`, so the package manager installs it. The
     AppImage shows the distribution's install command (`/etc/os-release` decides between `apt`, `dnf`, `zypper`,
     `pacman`).
   - **WSL** (when [wsl.md](wsl.md) ships): `wsl-git-missing` shows the install command for that distribution; no
     managed git inside WSL.
5. **Which git wins:** the path in settings, then the system git (`PATH`, then usual locations), then the managed
   copy. A managed copy is never chosen over a working system git, so hooks and helpers set up for the user's git keep
   working.
6. **Minimum version: git 2.38.** The oldest version all features work with (`merge-tree --write-tree`). An older git
   is used with a warning in settings; features that need more are reported as unavailable, as merge preview is today.

## Core API

- `GitInfo` (`git_locate`) gains `source: "managed"` and `tooOld: bool`.
- New commands:
  - `git_managed_status {}` → `{ available, installed: Option<String> (version), pinned: String }` —
    `available` is false off Windows.
  - `git_managed_install {}` → `GitInfo`; downloads, verifies, unpacks, selects. Reports progress through a new
    `GitInstallProgress { percent }` event: `JobProgress` belongs to a session, and this has none.
  - `git_managed_remove {}`.
- New error codes: `git-missing` (write attempted in read-only mode), `download` (managed git download or checksum
  failure; never falls back to an unverified file).

## UI

- **Notice when git is missing:** today's instructions, plus a platform action (Windows download, macOS
  `xcode-select`, Linux command to copy) and "Continue read-only".
- **Read-only mode:** a persistent, small indicator in the top bar; write buttons disabled with a tooltip pointing
  to the notice.
- **Settings:** the git in use, its source (custom, system, managed), version, a warning when older than 2.38, and
  managed-copy actions on Windows.
- Strings in `src/i18n/en.ts` and `ko.ts`; both READMEs describe the git requirement and the managed option.

## Edge cases

- **Download interrupted or tampered with:** written to a temporary file, checked against the pinned SHA-256, unpacked
  into a temporary folder, and renamed into place only when complete. A failed check deletes the file and reports
  `download`.
- **Proxy or offline machine:** the download uses the system proxy settings; when it fails, the notice keeps the
  manual instructions and read-only mode.
- **MinGit's contents:** MinGit is the minimal distribution meant for embedding. Which helpers it carries (SSH, a
  credential manager) must be checked against the pinned release; HTTPS prompts already go through the app's
  askpass, and SSH falls back to Windows' OpenSSH when MinGit has none (`core.sshCommand` is left to the user).
- **License:** git is GPL-2.0-only; the managed copy is downloaded, not distributed by the app, and kept as a separate
  program. The settings page links to its license and source.
- **macOS `/usr/bin/git` stub:** never run without the Command Line Tools (already handled by `locate::usable`).
- **Several gits with different versions:** sessions keep the git they were opened with (current behavior); switching
  applies to repositories opened afterwards.
- **Read-only mode and undo:** the operation log stays readable; undo and redo are writes and are disabled.

## Tests

- Parity suite for step 2: for each fixture, `gix` status, ignore checks, and `ls-files` against `git`'s output,
  including CRLF `.gitignore`, submodules, sparse checkout, and nested worktrees.
- Read-only mode: open, graph, diff, status, and edit-mode save with git hidden (`locate::use_program` pointing at a
  missing file); every write command returns `git-missing`.
- Managed git (Windows CI): checksum mismatch rejected, interrupted download leaves nothing behind, system git
  preferred when present.
- Version check: a fake `git` printing an old version is reported as too old.

## Phases

1. **Read-only mode:** `gix` fallbacks for status, ignore checks, `ls-files`, `cat-file`, badges; `git-missing` for
   writes; the read-only indicator; minimum-version warning.
2. **Getting git:** Windows managed MinGit, macOS `xcode-select` action, Linux package dependencies and AppImage
   commands, settings page changes, README updates.
3. **`gix` reads by default:** the parity suite, then switch the read path over and drop the CLI reads.
