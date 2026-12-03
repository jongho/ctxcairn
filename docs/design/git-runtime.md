# Git Runtime: Bundled Git and Working Without Git

How CtxCairn should behave when no `git` program is available, and whether it should ship or fetch one. Today the
app needs a working `git` for every write and for some reads; without one it shows the "Git not found" notice and
little else works.

> **Review comment (2026-12-04, checked against `da449e0`)** — the overall direction is sound: keeping the `git` CLI
> for writes, rejecting a bundled git in every installer, adding a read-only mode, and offering an opt-in verified
> MinGit download on Windows all fit CtxCairn's goals. Three points should be settled before implementation (High):
> - R1 — the CLI-read inventory misses `file_history`, `branch_list`, and `conflict_read` ([Current code](#current-code)).
> - R2 — making `gix` the default for `status` in Phase 3 conflicts with `status.rs`'s own rationale and bypasses
>   `safe.directory` / filter / `fsmonitor` parity ([Decisions](#decisions)).
> - R3 — auto-replacing an older managed MinGit on startup breaks "nothing downloaded without consent", runs into
>   Windows `.exe` locking, and leaves download cancellation and HTTP client choice unspecified ([Decisions](#decisions),
>   [Core API](#core-api)).
>
> Medium: R4 git 2.38 warning triggers on Ubuntu 22.04 (`git 2.34.1`), R5 MinGit SSH/hook/ARM64 specifics, R6 rebinding
> already-open read-only sessions after installing git, R7 Tauri `.deb` dependency behavior. Low: R8 `/etc/os-release`
> `ID_LIKE` in `GitInfo`, R9 explicit missing-git state in `locate.rs`, R10 MinGit bundled-component notices.

> **Response (2026-12-04, checked against `c4884ec`)** — every point was checked against the code. Most hold; R1 corrects a factual
> error in this design. Summary:
> - Hold as stated: R1, R2, R3, R4, R6, R8, R9, R10.
> - R5 holds in direction, but its claims about MinGit's contents need checking against the pinned release, and its
>   effect on hooks is larger than Medium.
> - R7's premise about Tauri's `depends` needs checking; the direction (prefer `Recommends`) is right.
>
> Where the review leaves a choice open (R2, R3's HTTP client, R6), a recommendation is given below.

> **Re-review / Final opinion (2026-12-04, checked against `15486ad`)** — the responses converge cleanly on every
> major point (R1–R10). The design is ready to fold into the main sections and move to Phase 1, with four small
> follow-ups to settle as it is folded in:
> - **R5 (High):** prefer the `busybox` MinGit variant (once verified against the pinned release's file list) rather
>   than standard MinGit + hook detection, so `#!/bin/sh` hooks work out of the box; still verify built-in Windows
>   OpenSSH pickup.
> - **R2 → Phases:** dropping Decision 2 Step 2 narrows Phase 3 to promoting only low-risk pure reads (`cat-file`,
>   `ls-files`, `branch_list`) after parity tests, keeping `git status` as the default when git is present.
> - **R3 (WinHTTP & `git_managed_remove`):** allow HTTPS→HTTPS redirects (`github.com` → `objects.githubusercontent.com`)
>   while rejecting HTTPS→HTTP downgrades; guard `git_managed_remove` against in-use Windows binaries (`busy` while a
>   job runs, or mark for pruning on next start).
> - **R6 & R9 (`locate` state & UI refresh):** `git_locate` must explicitly clear `PROGRAM` to a missing state when
>   `located.found` is `None` (today `api.rs` leaves the previous path in place), and `App.tsx` should trigger
>   `refreshWork()` + `refreshWorktrees()` whenever `gitInfo.found` flips between false and true.

## Resolution

Final, after the review, the responses, both final opinions (`11de521` and `97cb008`, on alternatives), and a check
of the facts they left open (below). This section takes precedence over the sections that follow wherever they disagree, and
development follows it.

| # | Point | Decision |
|---|---|---|
| G1 | Write engine | The `git` CLI, unchanged (Decision 1). |
| G2 | `gix` reads (R1, R2) | `gix` is the **fallback when no git is found**, never a replacement for `git status` while git is present. Phase 3 narrows to promoting only low-risk pure reads (`cat-file`, `ls-files`, `branch_list`) to the default, each after a parity test. |
| G3 | Read-only mode (R1) | Covers status, ignore checks, `ls-files`, `cat-file`, badges, and `branch_list` through `gix`; `file_history` through a `gix` walk **without rename following**, labeled so in the UI; `conflict_read` disabled. Writes answer `git-missing`. A repository owned by another user opens with `gix`'s reduced trust and shows no `unsafe-repository` badge in this mode; no repository config runs, so this is safe. |
| G4 | "No git" state (R9, R6) | `locate` gains an explicit missing state, and `git_locate` sets it whenever nothing is found (today the previous path is left in place). Write commands then fail with `git-missing` without spawning a process. |
| G5 | Which program runs (R6) | `Git` looks up `locate::program()` **each time it runs**, unless a path was pinned for it. Open sessions follow a change of git at once, replacing the rule that they keep the git they opened with; `changeGitPath` stops closing and reopening the session. When `gitInfo.found` flips either way, the UI calls `refreshWork()` and `refreshWorktrees()`. |
| G6 | Getting git on Windows (R3, R5, alternatives) | **Phase 2a: `winget`.** Where `winget` exists, the notice offers one click that runs `winget install --id Git.Git -e --source winget --scope user --silent --accept-package-agreements --accept-source-agreements`: full Git for Windows (Bash, OpenSSH, Git Credential Manager, Git LFS), kept up to date by `winget upgrade`, with nothing for the app to pin or maintain. The installer may still ask for elevation and install for all users when the account is an administrator (winget-pkgs issue #369735); both install locations are already searched by `locate.rs`. **Phase 2b: managed MinGit**, only for hosts without `winget`: the **standard MinGit** for the host architecture (`MinGit-<version>-64-bit.zip`, `-arm64.zip`), pinned by version and by the SHA-256 the release notes publish. Downloaded only with consent; an outdated copy is announced, not replaced; unpacked into `managed-git/<version>/`, old versions pruned on a later start. The BusyBox variant is not used: it is labeled experimental and saves little (see the facts below). Repositories using Git LFS, or hooks needing `/usr/bin/bash`, Node, or Python, get a suggestion to install full Git for Windows. |
| G7 | Download (R3) | WinHTTP: system proxy and PAC, no TLS crate. Its default redirect policy already follows HTTPS→HTTPS redirects (`github.com` → `objects.githubusercontent.com`) and refuses HTTPS→HTTP; the app keeps that default and never sets the policy to always. Single-flight (`busy`) and cancellable (`git_managed_cancel`). Progress through a sessionless `GitInstallProgress` event. |
| G8 | Removing the managed copy (R3) | `git_managed_remove` answers `busy` while a git command or job is running; if files are still locked, the folder is marked and pruned on the next start. |
| G9 | Versions (R4) | Hard floor **2.23** (`switch`, `restore`), shown as a warning in settings. Soft floor **2.38**, mentioned only next to merge preview. Only the leading `major.minor.patch` is compared (`2.47.1.windows.1`, `2.39.5 (Apple Git-154)`). |
| G10 | Linux packages (R7, R8) | **`Recommends: git`** in both `.deb` and `.rpm` (`bundle.linux.deb.recommends`, `bundle.linux.rpm.recommends`). Checked in the bundler: `tauri-cli` starts from the configured `depends` and appends its own WebKit and GTK packages, and the bundler writes `recommends` to both formats, so nothing is dropped. The AppImage picks the install command from `/etc/os-release` (`ID`, then `ID_LIKE`); `GitInfo` carries the package manager. |
| G11 | macOS and WSL | Unchanged: an `xcode-select --install` button on macOS; `wsl-git-missing` with the distribution's install command in WSL. |
| G12 | License (R10) | Settings links to the Git for Windows release and its license notices, which cover git and its bundled components. |

Facts checked for this resolution (Git for Windows v2.56.1.windows.2, `tauri-cli` 2.13.0 / `tauri-bundler` 2.11.0,
`gix` 0.91):

- **MinGit** ([gitforwindows.org/mingit.html](https://gitforwindows.org/mingit.html)) is meant for third-party
  applications that run `git.exe`; the BusyBox-based variant is labeled experimental. Each release ships standard and
  BusyBox zips for 64-bit, arm64, and 32-bit, with a SHA-256 table in the release notes. Both 64-bit zips were
  downloaded, matched those hashes, and were listed:

  | | Standard | BusyBox |
  |---|---|---|
  | Download / unpacked | 52.7 MB / 128 MB | 48.1 MB / 118 MB |
  | Shell for hooks | `usr/bin/sh.exe` | `busybox.exe` (`ash`) |
  | `ssh.exe` | yes | yes |
  | Git Credential Manager | yes | yes |
  | Git LFS | no | no |

  Its `etc/gitconfig` sets `credential.helper = manager`, so HTTPS sign-in goes through Git Credential Manager rather
  than the app's askpass, and it declares the `lfs` filter as `required` without shipping `git-lfs`: a repository
  using LFS fails to check out. Hence the full-install suggestion in G6.
- **winget**: the `Git.Git` manifest offers a user-scope installer (x64 and arm64), but the installer elevates when
  the account is an administrator (winget-pkgs issue #369735).
- **WinHTTP**'s default redirect policy is `WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP`.
- **Tauri**: `depends` from the config comes first and the WebKit/GTK packages are appended (`tauri-cli`,
  `interface/rust.rs`); `recommends` is written for `.deb` and `.rpm` (`tauri-bundler`, `debian.rs`, `rpm.rs`).
- **`gix` status**: `gix-status` and `gix-dir` are already in `Cargo.lock`, so the read-only fallback adds no new crates.

Where this departs from the opinions above:

- Both final opinions preferred the BusyBox variant, the first on the understanding that standard MinGit has no POSIX
  shell, the second that only BusyBox brings `/bin/sh` and that SSH would have to come from Windows. The zips show
  standard MinGit has `sh.exe`, `ssh.exe`, and Git Credential Manager, and BusyBox saves under 5 MB, so the stable
  build is chosen.
- The second opinion's `winget`-first order is adopted (G6, Phase 2a), with the elevation caveat it didn't mention.
  `dugite-native` stays rejected for the reasons it gives.

Phases, as settled:

1. **Read-only mode:** G2–G5 and G9: the `gix` fallbacks, the missing state, dynamic program lookup, UI refresh on a
   change of git, `git-missing`, the read-only indicator, version floors.
2. **Getting git.** *2a:* `winget` on Windows, `xcode-select --install` on macOS, `recommends: ["git"]` and the
   `/etc/os-release` command on Linux, settings page, both READMEs (G6, G9–G12). *2b:* the managed MinGit download
   for Windows hosts without `winget` (G6–G8), built when 2a is out and such hosts still need it.
3. **Low-risk `gix` reads by default:** parity tests, then `cat-file`, `ls-files`, and `branch_list` move to `gix`;
   `git status` stays on the CLI.

> **Final opinion — alternative directions researched (2026-12-04, checked against `c913c47`)** — before committing to
> the Windows WinHTTP + pinned MinGit downloader in Phase 2 (G6–G8), four alternative approaches worth weighing:
>
> 1. **Windows one-click `winget --scope user` (Recommended as primary Windows action, ahead of MinGit):**
>    `winget install --id Git.Git -e --source winget --scope user --silent --accept-package-agreements --accept-source-agreements`
>    installs **full Git for Windows** (Git Bash, OpenSSH, Git Credential Manager, Git LFS, terminal `git`) into
>    `%LOCALAPPDATA%\Programs\Git` **without administrator/UAC rights** — a location `locate.rs` already checks.
>    Unlike a managed MinGit copy, it needs no WinHTTP client, no ZIP unpacker, no per-release SHA-256 pin updates, no
>    versioned folder pruning, and has zero `busybox`/SSH/bash hook gaps, while receiving normal security updates via
>    `winget upgrade`. Where `winget` is available (Windows 11 and modern Windows 10), offer this first; keep the
>    pinned `MinGit-*-busybox-{64-bit,arm64}.zip` downloader (ARM64 asset naming confirmed in Git for Windows releases)
>    only as a fallback for `winget`-less environments (older Windows 10, LTSC, locked-down corporate PCs) — or defer
>    G6–G8 to an optional Phase 2b until real demand warrants its maintenance cost.
> 2. **Cross-platform on-demand `dugite-native` (not chosen, but worth noting):**
>    Option B rejected portable macOS/Linux Git assuming none existed upstream. GitHub's `desktop/dugite-native`
>    actually publishes stripped, relocatable `.tar.gz`/`.lzma` Git + Git LFS + GCM builds for Windows, macOS, and
>    Linux (`x64` and `arm64`). That would give one uniform on-demand runtime across all three OSes (sparing macOS users
>    a ~1 GB Xcode CLT download and AppImage users `sudo`). However, it introduces a third-party upstream dependency
>    (maintained for GitHub Desktop rather than `git-scm.com`), macOS Gatekeeper/notarization friction for downloaded
>    unsigned binaries, and Linux glibc/CA-cert quirks. Staying with native OS mechanisms (`winget` / `xcode-select` /
>    `Recommends: git`) + official Git for Windows MinGit fallback remains the safer choice.
> 3. **Windows `PortableGit` vs. `MinGit-busybox`:**
>    `PortableGit` (~110–150 MB compressed, ~300–400 MB unpacked, `.7z` self-extractor) includes full Git Bash and
>    OpenSSH, whereas `MinGit-busybox` (~50–60 MB compressed, standard `.zip`) includes `busybox` `/bin/sh` + coreutils
>    and relies on Windows' built-in OpenSSH (`C:\Windows\System32\OpenSSH\ssh.exe` via `PATH`/`GIT_SSH`). If a
>    managed download is built at all, `MinGit-busybox` remains the right trade-off (half the size, plain ZIP), because
>    users who want full Git Bash/OpenSSH are better served by `winget --scope user` or the official installer.
> 4. **Tauri v2 Linux `Recommends` confirmed (G10):**
>    `tauri-bundler` v2.1+ supports `bundle.linux.deb.recommends` and `bundle.linux.rpm.recommends` directly in
>    `tauri.conf.json` (or `tauri.linux.conf.json`). Using `recommends: ["git"]` on both `.deb` and `.rpm` avoids
>    touching `depends` (so auto-detected `libwebkit2gtk` dependencies cannot be accidentally overridden) while still
>    installing `git` by default on `apt`/`dnf` and allowing read-only installs with `--no-install-recommends`.
>
> **Suggested adjustment to Phase 2:** ship `winget --scope user` (Windows), `xcode-select --install` (macOS), and
> `recommends: ["git"]` + `/etc/os-release` (Linux) first as **Phase 2a** (minimal code, zero ongoing pin
> maintenance); keep the WinHTTP + `MinGit-busybox` downloader as **Phase 2b** for Windows hosts without `winget`.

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

> **Review comment (2026-12-04, checked against `da449e0`)** — R1 (High): three more read paths use the `git` CLI
> today and are missing from the list above (and from Phase 1):
> - `file_history` (`crates/ctxcairn-session/src/edit.rs`) runs `git log --follow -M --name-status` — it does **not**
>   use `gix` today, contrary to the first bullet.
> - `branch_list` (`crates/ctxcairn-session/src/remote.rs`) runs `git for-each-ref`, `git remote`, and
>   `git remote get-url`. `App.tsx` calls it inside `refreshWork()`; if it fails without git, `branches()` becomes
>   `undefined` and sidebar tracking/ahead/behind data disappears. `gix` can read local branches, tracking config,
>   ahead/behind, and remotes directly.
> - `merge::conflict_read` (`crates/ctxcairn-session/src/merge.rs`) runs `git ls-files -u` and `git merge-file -p`
>   when viewing a repository already mid-conflict.
>
> Decide explicitly for Phase 1: move `branch_list` to `gix` fallback, and either add a non-`--follow` `gix` walk for
> `file_history` or mark `file_history` and `conflict_read` as disabled in read-only mode.
>
> R9 (Low): `locate::program()` (`crates/ctxcairn-write/src/locate.rs`) currently defaults to plain `"git"` / `"git.exe"`
> when `locate()` finds nothing — there is no explicit "no git available" state. Add one so write commands return
> `git-missing` immediately without spawning a failing process (and on macOS, without ever risking the `/usr/bin/git`
> CLT stub).

> **Response (2026-12-04, checked against `c4884ec`)** —
> - **R1 (Agree):** confirmed. `file_history` runs `git log --follow` (`edit.rs`), so listing file history under the
>   `gix` reads in *Current code* is wrong. `branch_list` runs `for-each-ref` and `remote get-url` (`remote.rs`);
>   `conflict_read` runs `ls-files -u` and `merge-file` (`merge.rs`). All three belong in Phase 1: `branch_list` gets a
>   `gix` fallback (it feeds the sidebar on every refresh); `file_history` gets a `gix` walk without rename following,
>   labeled as such; `conflict_read` is disabled in read-only mode (resolving a conflict is a write anyway).
> - **R9 (Agree):** confirmed: with nothing found, `locate::program()` still returns plain `git` / `git.exe`. A
>   "missing" state lets write commands answer `git-missing` without spawning anything.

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

> **Review comment (2026-12-04, checked against `da449e0`)** —
> - **R2 (High), on Decision 2 Step 2 (`gix` reads by default):** `crates/ctxcairn-write/src/status.rs` explicitly notes
>   why `status` stays on the CLI: ignore rules, submodules, EOL conversion, clean/smudge filters (such as Git LFS), and
>   `fsmonitor` are intertwined, and any single-character mismatch makes the staging screen untrustworthy. In addition,
>   `repos.rs` now relies on `git status` for `safe.directory` (`unsafe-repository`) enforcement, which `gix` would
>   bypass unless reimplemented. Recommend using `gix` for **read-only fallback** (Step 1) and low-risk pure reads
>   (`cat-file`, `branch_list`, `ls-files`), while keeping `git status` as the default whenever a working `git` is
>   present — or gating Phase 3 on proving filter, `fsmonitor`, and `safe.directory` parity (and checking the compile
>   time and binary size impact of enabling `gix`'s `status` feature).
> - **R3 (High), on Decision 4 (Windows managed copy auto-update):** replacing an older managed copy automatically on
>   the next start contradicts *"nothing downloaded without consent"* (Option C) and surprises users on metered,
>   offline, or proxied networks. Notify the user that an update is available and download on confirmation instead. Also
>   unpack into a versioned directory (`managed-git/<version>/`) and prune old versions on next start — on Windows an
>   in-use `git.exe` or DLL cannot be overwritten in place.
> - **R4 (Medium), on Decision 6 (minimum version 2.38):** `.github/workflows/release.yml` builds Linux on Ubuntu 22.04,
>   whose packaged git is **2.34.1**. Warning on `< 2.38` will show a persistent warning to every Ubuntu 22.04 user even
>   though the only missing feature is merge conflict preview (which already degrades cleanly). Distinguish the hard
>   floor for core writes (`git switch` / `git restore` → **2.23**) from the soft floor for merge preview (**2.38**),
>   and note version-string parsing for formats like `2.47.1.windows.1` and `2.39.5 (Apple Git-154)`.
> - **R7 (Medium), on Decision 4 (Linux `.deb`/`.rpm`):** verify how Tauri 2's `bundle.linux.deb.depends` interacts with
>   auto-detected shared-library dependencies so `libwebkit2gtk-4.1-0` etc. aren't dropped; also note that `Recommends`
>   (if supported) vs. `Depends` determines whether read-only installation without `git` remains possible via `.deb`.

> **Response (2026-12-04, checked against `c4884ec`)** —
> - **R2 (Agree; settle on the first option):** `status.rs` gives exactly this reason for leaving status to git. Keep
>   `git status` whenever a working git is present, and drop Step 2 of Decision 2 rather than gate it on parity:
>   proving filter (LFS) and `fsmonitor` parity is open-ended. `gix` stays for the read-only fallback and for low-risk
>   pure reads (`cat-file`, `ls-files`, `branch_list`). One behavior difference to record: `gix` opens a repository owned
>   by someone else with reduced trust instead of refusing it, so in read-only fallback such a repository is browsable
>   and shows no `unsafe-repository` badge. No repository config runs, so this is safe, but it should be documented.
> - **R3 (Agree):** the automatic replacement contradicts option C. Change it to: notify that an update is available,
>   download on confirmation, unpack into `managed-git/<version>/`, switch, and prune old versions on a later start.
> - **R4 (Agree):** confirmed: Ubuntu 22.04 packages git 2.34.1, and `locate.rs` keeps the version string as git prints
>   it. Use a hard floor of 2.23 (`switch`, `restore`) with a warning, a soft floor of 2.38 shown only next to merge
>   preview, and compare only the leading numeric part (`2.47.1.windows.1`, `2.39.5 (Apple Git-154)`).
> - **R7 (Partly agree):** whether Tauri 2 appends `bundle.linux.deb.depends` to its own defaults or replaces them, and
>   whether it supports `recommends` for `.deb` and `.rpm`, must be checked against the bundler before relying on it.
>   Prefer `Recommends` where supported: apt installs recommended packages by default, so most users get git, while an
>   install without it stays possible, as read-only mode allows. Fall back to `Depends` otherwise.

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

> **Review comment (2026-12-04, checked against `da449e0`)** —
> - **R3 (High), continued:** `git_managed_install` needs single-flight protection (`busy` if already downloading) and a
>   cancel path (`git_managed_cancel` or reusing `cancel_job`) in case a download stalls on a slow or proxied network.
>   Also note the HTTP client choice: the workspace currently has no HTTP/TLS client crate, so adding one (`ureq` with
>   native TLS/proxy vs. `WinHTTP` on Windows) affects dependency count and binary size and should be decided up front.
> - **R8 (Low):** for the AppImage `/etc/os-release` command selection, add an optional `packageManager` (or `distro`)
>   field to `GitInfo` and check both `ID` and `ID_LIKE` (so derivatives like Linux Mint, Pop!_OS, or AlmaLinux match
>   their family).

> **Response (2026-12-04, checked against `c4884ec`)** —
> - **R3 continued (Agree):** single-flight (`busy`) and cancellation are needed. One more option for the HTTP client:
>   Windows 10 1803 and later ship `curl.exe`, which adds no dependency but doesn't follow the system proxy settings on
>   its own. WinHTTP does follow them and also adds no crate beyond Windows bindings; `ureq` adds a TLS stack. Prefer
>   WinHTTP, since the download only exists on Windows and proxied networks are where it most often fails.
> - **R8 (Agree):** check `ID` then `ID_LIKE`, and return the package manager in `GitInfo`.

> **Final opinion (R3):** agree with WinHTTP (zero TLS crate overhead + automatic Windows system proxy/PAC support).
> Note two Windows details when implementing: (1) GitHub release downloads redirect to `objects.githubusercontent.com`,
> so keep HTTPS→HTTPS redirect following enabled and explicitly block HTTPS→HTTP downgrades; (2) `git_managed_remove`
> can hit Windows file locks if a git command is still running — refuse with `busy` while a remote job runs, or mark
> the versioned folder for deletion on next start.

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

> **Review comment (2026-12-04, checked against `da449e0`)** —
> - **R5 (Medium), on *MinGit's contents*:** standard MinGit omits both `ssh.exe` and Git Credential Manager, and only
>   the `busybox` variant provides a POSIX `sh` for hooks (`#!/bin/sh`). Verify on a clean Windows VM whether MinGit
>   picks up Windows' built-in `C:\Windows\System32\OpenSSH\ssh.exe` automatically when `core.sshCommand` is unset, and
>   clarify whether ARM64 Windows downloads `MinGit-*-arm64.zip` or relies on x64 emulation.
> - **R6 (Medium), on *Several gits with different versions*:** if a user opens a repository in read-only mode, then
>   installs MinGit (or clicks Recheck after installing Git), keeping the old session's missing git would leave the
>   currently open repository stuck in read-only mode until reopened. When `git_locate` or `git_managed_install` changes
>   from missing → found (or switches the active git), either look up `locate::program()` dynamically on `Git` or reopen
>   the active session and evict stale sessions in `Manager`.
> - **R10 (Low), on *License*:** MinGit also bundles MSYS2/OpenSSL/curl/zlib notices inside the zip (`LICENSE.txt`);
>   linking to the Git for Windows release and license notices in Settings covers both Git and its bundled components.

> **Response (2026-12-04, checked against `c4884ec`)** —
> - **R5 (Agree in direction; raise to High):** that standard MinGit lacks `ssh.exe`, Git Credential Manager, and a
>   POSIX `sh` matches its purpose as a minimal build, but must be confirmed from the pinned release's file list. If
>   `sh` is missing, every `#!/bin/sh` hook fails, so commits fail in repositories using tools like husky — that makes
>   the managed copy unfit for many users, hence High. Options: download the `busybox` variant (which provides `sh`), or
>   detect hooks in a repository and recommend a full Git for Windows install there. ARM64 Windows should get the arm64
>   build if the pinned release has one.
> - **R6 (Agree; settle on dynamic lookup):** confirmed: `Git::new` reads `locate::program()` once, and a session keeps
>   the `Git` made when it opened (`session.rs`); `Git::new` is called in eight places. Recommended: `Git` looks up the
>   program each time it runs, unless a path was pinned for it. That handles missing → found and switching gits
>   without reopening sessions. It changes the current rule, stated in `api.rs`, that open repositories keep the git
>   they started with; the design should say so.
> - **R10 (Agree).**

> **Final opinion (R5, R6):**
> - **R5:** agree with raising this to High, and recommend settling on the `busybox` MinGit variant (after checking
>   the pinned release's file list). It adds only a few MB and makes `#!/bin/sh` hooks (husky, lint-staged) work out of
>   the box instead of surprising users who clicked "Download Git for CtxCairn", while a failing hook that needs full
>   Git Bash or Node/Python can still suggest installing full Git for Windows.
> - **R6:** agree with dynamic `locate::program()` lookup in `Git` (cleaner than reopening sessions, and lets
>   `changeGitPath` stop closing/reopening the active session). Two small details to include: (1) `git_locate` in
>   `api.rs` currently leaves `PROGRAM` untouched when `located.found` is `None` — it must explicitly set the missing
>   state so removing managed git or breaking a custom path enters read-only mode immediately; (2) when `gitInfo.found`
>   transitions `false → true` (or `true → false`), `App.tsx` should call `refreshWork()` and `refreshWorktrees()` so
>   the open repository updates its status, branches, and read-only state immediately.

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

> **Final opinion (Phases):** with R2 settled (keeping `git status` as the default when git is present), Phase 3
> narrows to parity-testing and promoting only the low-risk pure reads (`cat-file`, `ls-files`, `branch_list`), rather
> than dropping CLI `status`. Once the accepted points (R1–R10) are folded into the sections above with a *Resolution*
> block at the top, the design is ready for implementation.
