# WSL Support on Windows

Lets the Windows build of CtxCairn open, inspect, edit, and write to Git repositories stored inside Windows
Subsystem for Linux (WSL) distributions — paths such as `\\wsl.localhost\Ubuntu\home\hana\project` — with native
Linux speed, native Linux `git`, working file watchers, and full worktree support.

> **Review comment (2026-12-04, checked against `a88583b`)** — the comments in this form are a design review, kept apart from the
> proposal itself. The direction holds: a headless core inside WSL behind a stdio router removes every failure listed
> under [Why opening WSL folders directly over 9P fails today](#why-opening-wsl-folders-directly-over-9p-fails-today),
> and the rejected hybrid was rightly rejected. Three points need settling before implementation (all High):
> - R1 — `wsl.exe --exec` starts the worker without the user's login environment ([Decisions](#decisions)).
> - R2 — the path rewrite table misses fields, and a hand-kept table drifts
>   ([Request and response path rewriting](#request-and-response-path-rewriting)).
> - R3 — each worker's own session limit closes sessions the router still maps ([Router](#router-and-id-mapping-src-tauri)).
>
> Medium: R4 `musl` allocator speed, R5 the Phase 1 interim for WSL entries in the repository list, R6 cold-start cost
> (stopped distros, bootstrap), R7 Windows CI tests. Low: R8 trash wording, R9 old worker binaries, R10 one-time settings migration.

> **Response** — all ten review points hold. Every point is accepted below, with concrete refinements on:
> - R1: capture the login environment in a bounded, non-blocking probe (`</dev/null`, timeout, fallback) rather than
>   running the long-lived worker inside an interactive shell, while still keeping the `stdout` handshake line.
> - R2: also caught `CommitDto.refs[].worktree` (`commit_detail`); perform `AbsPath` rewriting automatically inside
>   `ctxcairn-wsl` during serde serialization/deserialization so `src-tauri` needs no hand-maintained field table.
> - R3: combine router-owned global `MAX_SESSIONS` eviction with a worker-to-router `SessionClosed` notice, because
>   `worktree_remove` inside a worker also closes target sessions directly.
> - R6: fold bootstrap + launch into a single `wsl.exe` invocation by leveraging the host architecture match and
>   `wslpath -u` (with stdin streaming as fallback when automount is disabled).

> **Re-review (2026-12-04, checked against `6c3e6a7`)** — the responses hold and mostly improve on the review; claims checked
> against the code (`commit_detail` refs, `worktrees::remove` closing sessions directly, the `ubuntu-22.04` Linux
> build). Four points still need adjusting:
> - R3: `Manager::touch` evicts without calling `close`, so the notice belongs wherever a session leaves the map; and the
>   router needn't track remote operations if the worker refuses `close_repo` with `busy`.
> - R2: inputs aren't covered by the proposed output test.
> - R1 and R6 conflict: a separate environment probe makes two `wsl.exe` runs, not one.
> - R4: an `ubuntu-22.04` glibc build doesn't run on older distributions.
>
> Once settled, fold the accepted points into the proposal (Decisions, Core API, Phases) and close the review with
> one *Resolution* block at the top, as in the worktree code review.

## Resolution

Final, after the review, the responses, the re-review, and the final opinion (checked against `8ccd1d9`). Settles
every open point; each was weighed against at least one other approach, and the choice and the reason are below. This
section takes precedence over the sections that follow wherever they disagree, and development on WSL support follows
it.

| # | Point | Decision | Alternatives weighed, and why not |
|---|---|---|---|
| T1 | Login environment and launch (R1, R6) | **One `wsl.exe` run.** A bootstrap `sh` script installs the worker if missing, captures the login environment into a private file, and `exec`s the worker with `--env-file <file>`. | *A separate probe run*: two `wsl.exe` starts on every cold start. *Running the worker inside `$SHELL -lic`*: the worker's `stdin` is the RPC pipe, so an rc file that reads input would swallow requests, and the shell stays in the way of EOF handling. |
| T2 | Session bookkeeping (R3) | **Keep each `Manager`'s own limit and eviction rules; mirror them in the router.** Every removal from `Manager.sessions` goes through one private function that emits an internal `SessionClosed { session }`; the router drops the mapping when it sees it. | *A router-owned global limit*: duplicates the linked-worktree-first and busy rules of `Manager::touch`, needs the router to track jobs, and two places would decide eviction. The cost of the chosen way is a limit per backend (6 local, 6 per distro), acceptable since each distro is its own process and VM. |
| T3 | Absolute paths in inputs (R2) | **`AbsPath` on both sides, converted explicitly on the way in.** Serialization rewrites `/…` to `\\wsl.localhost\<distro>\…` automatically; deserialization only stores the string, and code gets a local path through `AbsPath::local() -> Api<PathBuf>`, which returns `wsl-path-mismatch` for a drive path or another distribution. | *Converting inside `Deserialize`*: a serde error can only surface as `bad-request`, losing the error code. The explicit call is enforced by the type: an `AbsPath` can't be used as a `String`. |
| T4 | Worker binary (R4) | **`musl` + `mimalloc`**, kept only if `just bench` (open and graph of a large repository) is within 10% of a glibc build. Otherwise a glibc build against an old baseline (2.28, via `cargo-zigbuild`). | *Plain `musl`*: allocator contention under `gix`. *The `ubuntu-22.04` build*: glibc 2.35 doesn't run on Ubuntu 20.04 or Debian 11. |
| T5 | `wslDistro` (R8) | **A DTO field set by the worker** (`Summary.wsl_distro`, `None` locally), from its canonical distribution name. | *Derived in the router or the UI from the path*: a second parser of the same spelling, and distro-name casing would come from whatever path was typed. |
| T6 | Windows tests (R7) | **A Windows CI job from Phase 1, in two tiers**: the new code (`WslPath`, router, `AbsPath`) is required from the first run; the existing suite runs non-blocking until it passes on Windows, then becomes required. | *Requiring the full suite at once*: blocks Phase 1 on unrelated cleanup. *Deferring Windows CI*: the new code would ship untested where it runs. |
| T7 | A distribution without `git` | **The worker runs in read-only mode** ([git-runtime.md](git-runtime.md), G3), browsing through the `gix` fallback. Writes answer `wsl-git-missing` rather than `git-missing`: the worker knows its distribution (T5) and the message carries that distribution's install command. | *Refusing to open the repository*: loses browsing for no reason. *Plain `git-missing`*: its install advice is for Windows, not the distribution. |

Details:

- **T1, bootstrap script.** Paths go in as positional arguments, never interpolated. Steps:
  1. If `$BIN` is missing: copy the bundled binary through `wslpath -u` to a temporary file, `chmod 700`, `mv` into
     place (falling back to streaming over `stdin` when `/mnt/c` isn't mounted). The architecture is the Windows
     host's, so no `uname -m` run.
  2. Capture the environment: `timeout 5 "$SHELL" -lic 'printf "\0CTXCAIRN-ENV\0"; env -0' </dev/null` (falling
     back to `sh -lc`, then to the environment as it is) into a file created with `umask 077` under
     `~/.cache/ctxcairn/run/`.
  3. `exec "$BIN" --env-file "$file"`.

  The fallback is taken on a non-zero exit, on the timeout, and also when the output has no `CTXCAIRN-ENV` marker: a
  shell that isn't POSIX-like (`csh`, `nushell`) may exit 0 without running the command as meant.

  The worker reads the file after the askpass-helper check and before anything starts a thread (`warm_up()`
  included), applies the variables after the marker, deletes the file, and reports in its handshake line whether the
  login environment was used or the fallback, so the UI can warn that hooks may not find their tools. It skips `PWD`,
  `OLDPWD`, `SHLVL`, and `_`, and never replaces a `CTXCAIRN_*` variable it was started with, so flags such as
  `CTXCAIRN_TRACE` survive. The capture
  costs one login-shell start per worker start; idle shutdown (60 s in the proposal) is raised to 10 minutes so
  switching between repositories doesn't pay it repeatedly.
- **T2, removal points.** Today a session leaves the map in two places: `Manager::close` and eviction in
  `Manager::touch`. Both call the one function. Closing on the UI's request still goes through `close_repo`; a
  worker answering `busy` keeps the busy rule in `Manager`. On `SessionClosed`, and for every session of a worker that
  disconnects, the router removes both directions of the mapping (global → remote and remote → global), so long-lived
  workers with ever-growing session IDs leave nothing behind.
- **T3, the inputs to convert.** `open_repo.path`, `repo_badges.paths`, `repo_scan.dir`, `repo_clone.dir`,
  `worktree_suggest.base`, and `path` of `worktree_add`, `worktree_remove`, `worktree_remove_preview`,
  `worktree_lock`, and `worktree_repair`. Other `path` arguments (edit, merge, diff) are relative to the working
  folder and stay `String`. `git_locate` stays local only. A Linux path under `/mnt/<drive>` is rewritten like any
  other (`\\wsl.localhost\<distro>\mnt\c\…`), never to `C:\…`, so a worktree WSL git made there stays with the
  worker that can read it. A worker-mode test sends each command above a UNC path, and another walks serialized
  DTOs for a leaked `/…` path. `AbsPath` is never written to disk.
- **Phases.** Phase 1 gains `repo_badges` routing with the `wsl-stopped` check (R5, R6) and the T6 CI job; T4's
  benchmark is due before Phase 3 packaging. T7 depends on Phase 1 of [git-runtime.md](git-runtime.md) (read-only
  mode, the missing-git state), which therefore comes first.
- **T7, what follows from [git-runtime.md](git-runtime.md)'s resolution.** It changes none of T1–T7; it settles
  three details:
  - *Finding git.* The worker uses the same `locate` as the app, so it looks git up on each run (G4, G5) instead of
    once at startup: installing git in the distribution takes effect without waiting for the worker to stop. When
    git appears or disappears, the worker sends an event and the UI refreshes that repository's work and worktrees.
  - *Versions.* The floors of G9 apply per distribution, read from the `git --version` the handshake already
    carries. They matter more here than on Windows: Ubuntu 18.04 ships git 2.17 and Debian 10 ships 2.20, both below
    the 2.23 hard floor, while the worker itself (T4) still runs there.
  - *`wsl-git-missing`.* With T7 it no longer stops a repository from opening; it is the answer to a write in a
    distribution without git. Its install command comes from the same `/etc/os-release` lookup (`ID`, then
    `ID_LIKE`) that G10 uses for the AppImage. The managed git of G6–G8 is Windows-only and never used by a worker;
    G8's `busy` check looks at local sessions only.

> **Final opinion (2026-12-04, checked against `705dcec`)** — T1–T6 cleanly resolve every open point from the review
> and re-review, and the design is ready for Phase 1 implementation. Three small implementation notes to keep in mind
> as T1–T6 are folded into the main sections:
> - **T1 (`--env-file` capture & apply):** trigger the `sh -lc` / default-env fallback not only on non-zero exit or
>   timeout, but also when the `CTXCAIRN-ENV` marker is absent (covers non-POSIX shells such as `csh` or `nushell` that
>   might exit 0 without running the command as expected). When applying captured variables on the main thread, skip
>   `PWD`, `OLDPWD`, `SHLVL`, `_`, and any `CTXCAIRN_*` variable already set by the host so host-injected flags (such as
>   `CTXCAIRN_TRACE`) are never clobbered.
> - **T2 (reverse ID map cleanup):** on `SessionClosed { session }` (and on worker disconnect), remove both the
>   `global → remote` and `remote → global` entries so monotonic session IDs do not accumulate stale map entries over
>   long-running sessions.
> - **Cross-design note ([git-runtime.md](git-runtime.md)):** once read-only mode lands, a WSL distro without `git`
>   can use the same `gix` read-only fallback while still surfacing `wsl-git-missing` with the distro's install command.

## Goal and scope

In scope:

- Open any repository inside a WSL distribution from the Windows app via `\\wsl.localhost\<distro>\…` or
  `\\wsl$\<distro>\…` (folder picker, pasted path, command-line argument, or `CTXCAIRN_REPO`).
- Run all repository reads (`gix`), Git writes (`git` CLI), file watching (`inotify`), edit-mode file operations,
  and worktree operations inside the target WSL distribution at native Linux filesystem speed.
- Keep the user's WSL Git environment intact: Linux `~/.gitconfig`, `.git/hooks/*`, `~/.ssh`, `ssh-agent`,
  credential helpers, `core.filemode`, symlinks, and line endings.
- Show Windows repositories and WSL repositories side by side in the repository list (`Repos`), with live badges,
  folder scanning, cloning, and family folding.
- Support password and SSH passphrase prompts from WSL Git through the existing Windows UI dialog (`AuthDialog`),
  regardless of whether WSL uses NAT or mirrored networking.
- Support multiple WSL distributions at once (one headless core process per active distribution).

Out of scope:

- Remote SSH hosts or Docker dev containers. The transport is designed cleanly enough not to preclude them, but
  authentication, discovery, and deployment for non-WSL remotes are separate features.
- Running a separate Linux GUI window under WSLg. Users can already install the Linux package inside WSLg on
  their own; this feature makes the native Windows WebView2 app handle WSL folders directly.
- Windows repositories accessed from inside WSL via `/mnt/c/…`. Those are Windows filesystems and should be opened
  directly by their Windows path (`C:\…`).

## Decisions

| Topic | Decision | Why |
|---|---|---|
| Architecture | Run a headless Linux core binary (`ctxcairn-wsl`) inside each active WSL distribution and route RPCs from `src-tauri` over `stdio` (NDJSON). | Eliminates all six cross-OS failure modes at once: 9P I/O slowdown, Windows `git.exe` ownership/index/hook mismatches, worktree Linux `gitdir` paths, broken `ReadDirectoryChangesW` on 9P, UNC `trash`/`canonicalize` issues, and NAT loopback askpass failures. |
| Rejected alternative: hybrid (`git` via `wsl.exe`, reads over 9P) | Not chosen. | Leaves `gix` graph/diff/file reads on slow 9P I/O, requires polling instead of watchers, and forces every feature (worktrees, edit mode, `repos.rs`) to carry cross-OS path translation and UNC edge cases. |
| Transport | `wsl.exe -d <distro> --exec <bin>` `stdin`/`stdout` with newline-delimited JSON (NDJSON). | Zero port conflicts, zero Windows Firewall prompts, independent of WSL NAT vs. mirrored networking, no local-port exposure to other processes, and automatic worker exit on parent EOF. |
| External path spelling | Keep `\\wsl.localhost\<distro>\<path>` in the UI and saved settings; translate at the router boundary only. | Matches what the Windows folder picker (`@tauri-apps/plugin-dialog`) and File Explorer produce, keeps frontend components almost unchanged, and normalizes legacy `\\wsl$\…` and `\\?\UNC\…` inputs into one key. |
| Binary packaging | Bundle `ctxcairn-wsl` compiled against `musl` (`x86_64-unknown-linux-musl`, plus `aarch64-unknown-linux-musl` where supported) in Windows Tauri resources; copy once into the distro cache on first use. | Static `musl` avoids glibc version mismatches across old and new distributions. Copying into `~/.cache/ctxcairn/bin/` avoids loading a binary over 9P and avoids locking the Windows install folder during app updates. |
| Askpass | Run `Broker` and the askpass helper inside `ctxcairn-wsl` (Linux `127.0.0.1`), and forward `Event::AuthPrompt` / `auth_answer` over the existing stdio stream. | Works identically in NAT and mirrored WSL networking modes without touching `WSLENV` or cross-OS TCP. |
| Git executable in WSL | Use the distribution's own `git` on `PATH` (independent of Windows `settings.gitPath`). | Windows `C:\Program Files\Git\…` cannot run inside Linux; a separate per-WSL or default-`PATH` lookup avoids breaking either side. |
| Trash in edit mode | Use XDG Trash inside WSL (`~/.local/share/Trash`) via the existing `trash` crate; if unavailable or failing, return a clear error rather than deleting permanently. | Preserves CtxCairn's "never delete outright" rule in edit mode without inventing a silent permanent-delete fallback. |

> **Review comment (2026-12-04, checked against `a88583b`)** — R1 (High), on *Transport*: `--exec` runs the binary without a login
> shell, so nothing from `~/.profile` or `~/.bashrc` is set: no `PATH` additions (nvm, `~/.local/bin`), no
> `SSH_AUTH_SOCK`. Hooks that need such tools (husky, lint-staged) fail, and keys loaded into `ssh-agent` aren't used,
> which contradicts the goal of keeping the user's WSL Git environment intact. Read the login environment once per
> distro (for example `$SHELL -lic 'env -0'`, with a timeout and a marker before the output so shell noise is skipped)
> and start the worker with it. See R1 under [Headless WSL core](#headless-wsl-core-cratesctxcairn-wsl) for keeping
> `stdout` clean.
>
> R4 (Medium), on *Binary packaging*: `musl`'s default allocator is slow under heavy multi-threaded allocation, which is
> what `gix` graph and diff work does. Measure with `just bench` against a glibc build; use mimalloc with `musl`, or
> build against an old glibc baseline (for example with `cargo-zigbuild`) instead.

> **Response** —
> - **R1 (Agree, with refinement):** `--exec` losing `PATH` additions and `SSH_AUTH_SOCK` would break hooks and
>   `ssh-agent`. Two practical cautions with `$SHELL -lic 'env -0'`: (a) interactive rc files can hang if they prompt
>   or auto-attach a multiplexer, and (b) non-POSIX shells (`fish`, `nushell`) differ in `printf`/quoting syntax.
>   Prefer probing the login environment with `stdin` closed (`</dev/null`), a short timeout (e.g. 3–5 s), a unique
>   marker before `env -0`, and a fallback chain (`$SHELL -lic` for `bash`/`zsh`/`fish` → `sh -lc` → default env).
>   Keep the worker itself spawned directly via `--exec` (no lingering parent shell) and apply the captured env in an
>   initial `init` step on the main thread before spawning worker threads.
> - **R4 (Agree):** `musl`'s default allocator is a known bottleneck under multi-threaded `gix` workloads. Benchmark
>   `musl` + `mimalloc` against an `ubuntu-22.04` glibc build (already used in `.github/workflows/release.yml`) using
>   `just bench` before Phase 3; `musl` + `mimalloc` is preferred if throughput matches glibc, since it also works on
>   non-glibc distros such as Alpine.

> **Re-review (2026-12-04, checked against `6c3e6a7`)** — R1 and R6 conflict: R6 launches in one `wsl.exe` run, while R1 probes
> the environment in a run of its own and hands the result over in an `init` step. Let the bootstrap script do both:
> capture the login environment into a temporary file (with the same `</dev/null`, timeout, and fallback chain), then
> `exec "$BIN" --env-file <file>`; the worker applies it first thing, before any thread starts — `warm_up()` included —
> and no `init` exchange with the router is needed.
>
> R4: `ubuntu-22.04` ships glibc 2.35, so that build doesn't run on distributions with an older glibc (Ubuntu 20.04,
> Debian 11: 2.31). It's fine for the speed comparison; if glibc wins, the shipped build needs an older baseline.

## Terms

- **WSL path:** a Windows UNC path referring to a WSL distribution's Linux filesystem:
  `\\wsl.localhost\<distro>\<rest>`, `\\wsl$\<distro>\<rest>`, or their verbatim forms
  `\\?\UNC\wsl.localhost\<distro>\<rest>` and `\\?\UNC\wsl$\<distro>\<rest>`.
- **Canonical external path:** the normalized Windows spelling `\\wsl.localhost\<distro>\<rest>` stored in
  `settings` (`repos`, `recentRepos`, `lastRepo`, `editState`) and shown in the UI.
- **Linux path:** the POSIX path inside the distribution (for example `/home/hana/project`), used everywhere
  inside `ctxcairn-wsl`.
- **WSL worker:** one `ctxcairn-wsl` process started for a specific `<distro>` via `wsl.exe`.
- **Router:** the dispatch layer in `src-tauri` (Windows only) that routes each RPC and event between the local
  Windows `Manager` and active WSL workers.

## Why opening WSL folders directly over 9P fails today

When the Windows build opens `\\wsl.localhost\Ubuntu\home\hana\project` directly with the current code:

1. **9P I/O overhead:** every `gix` pack/ref/object read, `git.exe status` stat walk, and `edit::dir_list` call
   crosses the Windows-to-WSL2 9P boundary, degrading open and status times by an order of magnitude on large
   repositories.
2. **Windows `git.exe` vs. Linux repository:** `git.exe` ([git.rs](../../crates/ctxcairn-write/src/git.rs)) triggers
   `dubious ownership` (`unsafe-repository`), disagrees with Linux `git` on `core.filemode`, `core.autocrlf`,
   symlinks, and index format, and cannot run Linux `.git/hooks/*` or read WSL `~/.ssh` / `~/.gitconfig`.
3. **Broken worktrees:** WSL `git worktree add` writes Linux paths (`/home/hana/project/.git/worktrees/…`) into
   `.git` and `gitdir`. Windows `gix` ([ctxcairn-graph/src/worktrees.rs](../../crates/ctxcairn-graph/src/worktrees.rs))
   misinterprets those paths under Windows drive rules; conversely, Windows `git.exe worktree add` writes UNC paths
   that Linux `git` cannot use.
4. **Unreliable watchers:** Windows `notify` (`ReadDirectoryChangesW`) drops or fails to deliver events on 9P UNC
   shares, breaking both `Session::watch` and `set_work_watch` ([session.rs](../../crates/ctxcairn-session/src/session.rs)).
5. **UNC `trash` and `canonicalize`:** Windows `trash::delete` ([edit.rs](../../crates/ctxcairn-session/src/edit.rs))
   fails on UNC paths because there is no Recycle Bin; `std::fs::canonicalize` produces `\\?\UNC\…` forms that
   `dunce` does not simplify to drive letters.
6. **Askpass boundary:** `Broker` ([askpass.rs](../../crates/ctxcairn-write/src/askpass.rs)) listens on Windows
   `127.0.0.1`, which a Linux process inside WSL2 cannot reach under default NAT networking.

## Current code and required changes

### Already well suited

- The UI talks to the core exclusively through a single `rpc(command, args)` command and a single `ctxcairn-event`
  stream ([src-tauri/src/lib.rs](../../src-tauri/src/lib.rs)). The dev bridge
  ([ctxcairn-devserver/src/main.rs](../../crates/ctxcairn-devserver/src/main.rs)) already proves the core is
  completely transport-agnostic.
- `ctxcairn-session`, `ctxcairn-graph`, `ctxcairn-read`, and `ctxcairn-write` have no GUI or Tauri dependencies,
  and already build and pass their full test suite natively on Linux.
- All in-repository file paths (`FileChange.path`, `DirEntryDto.path`, diff paths, edit tabs) are already relative
  POSIX paths (`src/main.rs`), requiring no cross-OS conversion.
- `Session::watch` and `work_watch_plan` are already tuned for Linux `inotify` limits, including skipping nested
  worktrees.
- `Repos.tsx` and `Sidebar.tsx` already extract folder names with `split(/[\\/]/)`, handling both Windows and
  POSIX separators.

### Path parsing and rewriting (`WslPath`)

A dedicated helper module (compiled on Windows, with unit tests runnable on all platforms) parses and converts
between external Windows UNC paths and `(distro, linux_path)`:

- **Accepted inputs:**
  - `\\wsl.localhost\<distro>` or `\\wsl.localhost\<distro>\<rest>`
  - `\\wsl$\<distro>` or `\\wsl$\<distro>\<rest>`
  - `\\?\UNC\wsl.localhost\<distro>[\<rest>]` and `\\?\UNC\wsl$\<distro>[\<rest>]`
  - Case-insensitive prefix matching (`\\WSL.LOCALHOST\…`), preserving `<distro>` casing as given (canonicalized
    against `wsl.exe -l -q` when available so `ubuntu` and `Ubuntu` share one worker).
- **Conversion:**
  - `\\wsl.localhost\Ubuntu\home\hana\project` ↔ `("Ubuntu", "/home/hana/project")`
  - Trailing separators are stripped except for the filesystem root (`/`).
  - Distribution root `\\wsl.localhost\Ubuntu` maps to `("Ubuntu", "/")`.
- **Non-WSL UNC paths** (`\\fileserver\share\…`) do not match and stay on the local Windows `Manager`.

### Headless WSL core (`crates/ctxcairn-wsl`)

A new binary crate `crates/ctxcairn-wsl` wraps `ctxcairn_session::Manager` and `ctxcairn_session::dispatch` over
`stdin`/`stdout`:

- Calls `ctxcairn_session::run_askpass_helper()` on startup, before opening stdio RPC, so the binary acts as its
  own `GIT_ASKPASS`/`SSH_ASKPASS` helper when spawned by Linux `git`.
- Sets the commit cache directory to `$XDG_CACHE_HOME/ctxcairn/commits` (falling back to
  `$HOME/.cache/ctxcairn/commits`), keeping cache I/O inside Linux ext4.
- Calls `ctxcairn_session::warm_up()` on startup.
- Reads one NDJSON request per line from `stdin`:
  ```json
  {"id": 1, "command": "open_repo", "args": {"path": "/home/hana/project"}}
  ```
- Dispatches each request on a worker thread (so slow commands like `fetch`, `open_repo`, or `repo_badges` never
  block fast commands like `rows` or `cancel_job`) and writes one NDJSON response line to `stdout` under a write
  mutex:
  ```json
  {"id": 1, "ok": { ... }}
  {"id": 1, "error": {"code": "not-found", "message": "..."}}
  ```
- Emits `Manager` events onto the same mutex-guarded `stdout`:
  ```json
  {"event": {"type": "repoChanged", "session": 1, "generation": 2}}
  ```
- Exits cleanly when `stdin` reaches EOF (parent closed or crashed), dropping `Manager` and all watchers.
- Logs diagnostics only to `stderr` so `stdout` remains strictly valid NDJSON.

> **Review comment (2026-12-04, checked against `a88583b`)** — R1 (High), continued: if the worker is started through a shell, rc
> files that print anything break the NDJSON stream. Have the worker write one handshake line (protocol version, `git
> --version`) first, and let the router ignore everything on `stdout` before it.

> **Response** — **R1 continued (Agree):** even when the worker launches via `--exec` (or a thin bootstrap wrapper
> that `exec`s it), having the worker emit a single handshake line (`{"hello":{"protocol":1,"git":…}}`) and skipping
> any preceding `stdout` noise makes startup resilient against MOTD/shell output and doubles as the per-distro `git`
> availability check.

### Router and ID mapping (`src-tauri`)

On non-Windows platforms, `src-tauri` continues to call `ctxcairn_session::dispatch` directly with zero overhead.
On Windows, `src-tauri` manages a `Router` holding:

- `local: Arc<Manager>` — the existing Windows session manager.
- `workers: Mutex<HashMap<String, Arc<WslWorker>>>` — keyed by canonical distribution name (lazy-started on first
  use).
- `sessions: RwLock<HashMap<u32, Target>>` — maps global UI session IDs to `Local(u32)` or
  `Wsl { distro, remote_id: u32 }`.
- `prompts: RwLock<HashMap<u32, PromptTarget>>` — maps global `AuthPrompt.id` values to `Local(u32)` or
  `Wsl { distro, remote_id: u32 }`, so `auth_answer` and `auth_cancel` reach the exact `Broker` waiting for them.

Event forwarding from a `WslWorker`:

1. Read each `{"event": …}` frame on a dedicated reader thread.
2. Rewrite `event.session` from `remote_id` to the global session ID (dropping events for already-closed sessions).
3. For `Event::AuthPrompt`, allocate a global prompt ID and record its mapping in `prompts`.
4. Emit the rewritten event through `app.emit("ctxcairn-event", event)` — identical to local events.

> **Review comment (2026-12-04, checked against `a88583b`)** — R3 (High): `Manager` keeps at most `MAX_SESSIONS` (6) sessions and
> quietly closes the least recently used one (`session.rs`). A worker doing so leaves the router's `sessions` map with
> an entry for a session that no longer exists, and the overall limit becomes 6 per backend instead of 6. Either let
> the worker report a closed session (a new event the router maps and drops), or keep the limit in the router alone
> and have it call `close` on the right backend.

> **Response** — **R3 (Agree; both mechanisms are needed):**
> 1. Make `MAX_SESSIONS` configurable on `Manager` (disabled inside a worker and on `local` when behind `Router`) and
>    enforce the single global cap of 6 in the `Router`, preserving the linked-worktree-first and busy-session rules
>    from `Manager::touch` (using `Summary.linked` / `Summary.common` and tracking in-flight remote ops).
> 2. Also emit an internal worker-to-router `SessionClosed { session }` message whenever `Manager::close` runs inside
>    a worker, because `worktrees::remove` closes the target worktree's session directly without going through
>    `close_repo`. That guarantees the router's `sessions` map can never drift out of sync.

> **Re-review (2026-12-04, checked against `6c3e6a7`)** — R3: hooking the notice into `Manager::close` misses one path:
> `Manager::touch` evicts by removing the session from the map directly, without `close`. With the limit disabled in a
> worker that path doesn't run today, but the notice should be sent wherever a session leaves the map, so a later change
> can't bring the drift back. Tracking in-flight remote operations in the router duplicates what `Manager` already
> knows: have the router send `close_repo` and the worker refuse with `busy` while a job runs, so the busy rule stays in
> one place.

### Request and response path rewriting

The router translates only the path fields that cross the Windows/WSL boundary:

| Command | Request fields (Windows → Linux) | Response fields (Linux → Windows) |
|---|---|---|
| `open_repo` | `path` | `Summary.path`, `Summary.main`, `Summary.refs[].worktree` |
| `summary` / `set_view` / `rows` | — | `Summary.path`, `Summary.main`, `Summary.refs[].worktree`, `RowRef.worktree` |
| `branches` / branch & remote ops (`OpResult`) | — | `BranchInfo.worktree` |
| `worktrees` / `worktree_lock` / `worktree_repair` / `worktree_remove` | `path` (where present) | `WorktreeInfo.path`, `WorktreeInfo.movedTo` |
| `worktree_suggest` | `base` (must be in same distro; see [Edge cases](#edge-cases)) | returned path string |
| `worktree_add` | `path` | returned path string |
| `worktree_remove_preview` | `path` | `WorktreeRemovePreview.path` |
| `dir_list` | — (`path` is repo-relative) | `DirEntryDto.worktree` |
| `repo_badges` | `paths[]` (partitioned by local vs. distro) | `RepoBadge.path`, `RepoBadge.main` |
| `repo_scan` | `dir` | returned path strings `[]` |
| `repo_clone` | `dir` | returned path string |
| `open_sessions` | — | merged local + active distro paths `[]` |

All other session-scoped commands (`diff`, `file_diff`, `status`, `stage`, `commit`, `text_read`, `text_write`,
`search`, `locate`, `undo`, `redo`, etc.) operate on repo-relative paths or commit IDs and pass straight through
after substituting `session`.

> **Review comment (2026-12-04, checked against `a88583b`)** — R2 (High): the table misses absolute paths that cross the boundary:
> - `Summary.common` (the repository's common git folder).
> - `RefDto.worktree`, on the `kind: "worktree"` refs that show other worktrees' `HEAD`.
> - `RefDto.fullName` of those refs is `worktree:<absolute path>` (`ctxcairn-graph/src/worktrees.rs`), and the UI sends
>   it back in `set_view.hidden` (`App.tsx`, `hiddenRefs`). Rewriting it on the way out only would make hidden worktrees
>   reappear; treat `fullName` as an opaque key and leave it as the worker wrote it.
>
> A table kept by hand breaks silently when a DTO gains a path field. Mark absolute paths in the DTOs with a newtype
> (for example `AbsPath`) so the router rewrites by type, and add a test that walks every DTO and fails on an
> unconverted `/…` path.

> **Response** — **R2 (Agree, with an additional catch and implementation detail):**
> - Confirmed: `Summary.common` was omitted, and `CommitDto.refs[].worktree` (`commit_detail`) was also missing from
>   the table (`Summary.refs[].worktree` was already listed as `RefDto.worktree` on `Summary`). And `RefDto.fullName`
>   (`worktree:<path>`) must stay an opaque `String` so `set_view.hidden` round-trips cleanly.
> - **How `AbsPath` works across the JSON boundary:** because `dispatch` exchanges untyped `serde_json::Value` over
>   stdio, `src-tauri` cannot see Rust newtypes on the wire. Instead, give `AbsPath(pub String)` (`#[ts(type = "string")]`)
>   a scoped path-mapper in `ctxcairn-session` (no-op locally; active inside `ctxcairn-wsl` with its distro name).
>   Then `AbsPath::deserialize` converts incoming `\\wsl.localhost\<distro>\…` → `/…` and `AbsPath::serialize` converts
>   outgoing `/…` → `\\wsl.localhost\<distro>\…` automatically for every DTO field and bare-path return value —
>   eliminating the hand-maintained rewrite table completely, while keeping `RefDto.fullName` untouched as a plain
>   `String`. Pair this with the suggested test walking serialized DTOs for leaked `/…` paths.

> **Re-review (2026-12-04, checked against `6c3e6a7`)** — R2: the output test doesn't cover inputs. Command arguments are
> mostly per-module `struct In { path: String }`: `open_repo` and `worktree_add` / `worktree_remove` (`path`),
> `worktree_suggest` (`base`), `repo_scan` / `repo_clone` (`dir`). Each must become `AbsPath`, and a worker-mode test
> should send every such command a UNC path. A `C:\…` path reaching the worker must come back as `wsl-path-mismatch`,
> not as the serde `bad-request`. Keep `AbsPath` out of anything written to disk, so the mapping never leaks into a
> stored format.

### Multi-backend commands

- **`repo_badges { paths }`:** partitions `paths` into local Windows paths and one bucket per referenced WSL
  distro, dispatches each bucket in parallel, rewrites Linux paths back to `\\wsl.localhost\<distro>\…`, and
  reassembles results in the original request order. If a distro is stopped or missing, only its entries return
  `ok: false` with a clear problem code (`wsl-unavailable`) instead of failing the whole list.
- **`auth_remembered` / `auth_forget` / `auth_reset_remote`:**
  - `auth_remembered` merges remembered credentials from `local` and all active WSL workers.
  - `auth_forget` forwards to `local` and all active WSL workers.
  - `auth_reset_remote` routes by `session`.
- **`git_locate`:** keeps locating Windows `git.exe` for local repositories. Each WSL worker finds its own
  Linux `git` on the distro's `PATH`, looked up on each run as the resolution (T7) settles; Windows
  `settings.gitPath` is never sent to WSL.

### Worker bootstrap, packaging, and lifecycle

1. **Packaging (Windows release build):**
   - CI builds `ctxcairn-wsl` for `x86_64-unknown-linux-musl` (and `aarch64-unknown-linux-musl` when ARM64 Windows
     bundles are built) and places the binaries in `src-tauri/resources/wsl/`.
   - Local development on Windows can point `CTXCAIRN_WSL_BIN` at a locally built Linux binary.
2. **Bootstrap on first connection to `<distro>`:**
   - Run `wsl.exe -d <distro> -- uname -m` (with `CREATE_NO_WINDOW`) to pick the matching architecture binary.
   - Target path inside the distro: `~/.cache/ctxcairn/bin/<version>-<short-hash>/ctxcairn-wsl`.
   - If missing, stream the bundled binary into the distro via `wsl.exe -d <distro> -- sh -c 'mkdir -p … && cat > … && chmod 700 …'`
     using an atomic temp file + `mv` so two concurrent opens cannot corrupt it.
   - Spawn `wsl.exe -d <distro> --exec <target>` with `CREATE_NO_WINDOW` and piped `stdin`/`stdout`/`stderr`.
3. **Lifecycle and recovery:**
   - **Idle shutdown:** if a worker has zero open sessions and no pending RPCs for 60 seconds, close its `stdin` so
     it exits cleanly and does not keep an otherwise unused WSL distro alive.
   - **Unexpected exit (`wsl --shutdown` / distro terminated):** the reader thread fails all in-flight RPCs with
     `wsl-disconnected`, removes the dead worker and its session mappings, and emits a session-closed / disconnect
     notice so the UI can prompt to reopen rather than hanging.
   - **App exit:** dropping `Router` closes every worker's `stdin`, terminating all `ctxcairn-wsl` processes cleanly.

> **Review comment (2026-12-04, checked against `a88583b`)** — R6 (Medium), on bootstrap: it runs `wsl.exe` once for `uname -m` and again to
> copy; fold both into one `sh` script to cut the first-connection cost.
>
> R9 (Low): `~/.cache/ctxcairn/bin/<version>-<short-hash>/` gathers one folder per release. Remove other versions'
> folders when a worker starts.

> **Response** —
> - **R6 (Agree, with refinement):** WSL2 matches the Windows host CPU architecture (`x86_64` on x64 Windows, `aarch64`
>   on ARM64 Windows), so the Windows build already knows the target architecture without a `uname -m` round trip.
>   Bootstrap and launch can be folded into **one** `wsl.exe` invocation: a small `sh` script checks
>   `[ -x "$BIN" ]`, otherwise copies the bundled binary via `wslpath -u "$WIN_BIN"` into a temp file + `chmod 700` +
>   atomic `mv`, and finishes with `exec "$BIN"`. Only when `/mnt/c` automount is disabled in `/etc/wsl.conf` does it
>   fall back to streaming the binary over `stdin`.
> - **R9 (Agree):** have `ctxcairn-wsl` remove sibling version folders under `~/.cache/ctxcairn/bin/` on startup
>   (ignoring busy/in-use errors).

## Core API

Existing commands keep their names and shapes; no breaking change to the UI protocol.

### New / extended DTO fields and error codes

- **`Summary` (`dto.rs`):** optional `pub wsl_distro: Option<String>` (or derived in the router from the external
  path) so the UI can show a compact distro indicator without reparsing paths in multiple places.
- **`RepoBadge` (`dto.rs`):** `problem` may additionally carry `"wsl-unavailable"` when the target distribution
  does not exist or fails to start.
- **New `ApiError` codes:**
  - `wsl-unavailable` — WSL is not installed, the named distribution does not exist, or `ctxcairn-wsl` could not
    be started.
  - `wsl-git-missing` — the distribution started, but `git` is not installed inside it (message suggests installing
    `git` inside that distribution). Per the resolution (T7), the repository still opens read-only and only writes
    answer this code.
  - `wsl-disconnected` — the WSL distribution stopped while a session was open (for example after `wsl --shutdown`).
  - `wsl-path-mismatch` — a cross-OS path was supplied for an operation inside a WSL repository (for example a
    `C:\…` folder in `worktreeBase` or `worktree_add` for a WSL repository, or a path in a different distribution).
- **Optional discovery command (Phase 3):**
  - `wsl_distros {}` → `Vec<WslDistroDto>` (`{ name, default, running }`) parsed from `wsl.exe -l -v`, enabling a
    quick-browse entry in `Repos.tsx` without forcing users to remember `\\wsl.localhost\…`.

## UI

The UI stays almost identical between Windows and WSL repositories, with minimal targeted additions:

- **Top bar:** when a WSL repository is open, show a subtle pill next to the repository name (for example
  `WSL · Ubuntu`) so a repository opened from WSL is never confused with a Windows checkout of the same project.
- **Repository list (`Repos.tsx`):**
  - WSL entries display the same `WSL · <distro>` pill alongside branch/change badges.
  - Entries saved under legacy `\\wsl$\<distro>\…` are normalized to `\\wsl.localhost\<distro>\…` when loaded so
    duplicates do not appear.
  - If a distro is unavailable, show a concise error badge (`wsl-unavailable`) instead of "Missing".
  - (Phase 3) Show detected WSL distributions as quick shortcuts in the "Scan folder" / "Add repository" flow.
- **Worktrees (`WorktreeCreate.tsx`):**
  - When `settings.worktreeLocation === "custom"` holds a Windows drive path (`C:\…`), opening `WorktreeCreate` on
    a WSL repository ignores the Windows `worktreeBase` (falling back to `inside` or `sibling`) and notes why,
    rather than failing on every keystroke of `worktree_suggest`.
- **Error messages (`src/i18n/en.ts`, `src/i18n/ko.ts`):** add localized messages for `wsl-unavailable`,
  `wsl-git-missing`, `wsl-disconnected`, and `wsl-path-mismatch`.
- **Documentation:** when the feature ships, update both `README.md` and `README.ko.md` in the same commit with
  matching sections describing WSL support.

> **Review comment (2026-12-04, checked against `a88583b`)** — R10 (Low): normalize saved `\\wsl$\…` entries to `\\wsl.localhost\…`
> once, as a settings migration, rather than on every load.

> **Response** — **R10 (Agree):** add a one-time migration in `src/settings.ts` (covering `repos[].path`,
> `repos[].lastWorktree`, `recentRepos`, `lastRepo`, `editState` keys, and `worktreeBase`, deduplicating if both
> spellings existed). Keep `WslPath::parse` normalizing newly entered `\\wsl$\…` paths at the input boundary.

## Edge cases

- **Mixed case in UNC prefix and distro name:** `\\WSL.LOCALHOST\ubuntu\…` and `\\wsl.localhost\Ubuntu\…` must map
  to the same worker and the same saved repository entry. Resolve the canonical distro name via `wsl.exe -l -q`
  (UTF-16LE output on Windows — decode explicitly rather than assuming UTF-8).
- **Windows path passed to a WSL repository (`worktree_add`, `worktree_suggest`):** reject with `wsl-path-mismatch`
  (or ignore Windows `worktreeBase` in `worktree_suggest`) so `git worktree add` never creates a worktree across
  the `/mnt/c` boundary by accident.
- **Different distribution path passed to a WSL repository:** e.g. creating a worktree in `Debian` from a repository
  in `Ubuntu` — reject with `wsl-path-mismatch`.
- **Distribution root (`\\wsl.localhost\Ubuntu`):** `open_repo` returns `not-found` / `git` error cleanly; folder
  name extraction must not panic or return an empty string.
- **`wsl.exe` output encoding:** `wsl.exe -l` writes UTF-16LE by default unless `WSL_UTF8=1` is set in the
  environment. Always set `WSL_UTF8=1` when invoking `wsl.exe` for listing/probing, and strip any NUL bytes as a
  fallback.
- **Slow first boot of a stopped WSL distro:** cold-starting a stopped WSL2 VM can take 1–5 seconds. `open_repo`
  already runs asynchronously on Tauri's thread pool; `repo_badges` should not cold-boot stopped distros
  unexpectedly unless desired, or should apply a bounded startup timeout so opening the repository list stays
  responsive.
- **Stopped distro during `repo_badges`:** polling badges for registered repositories inside a stopped WSL distro
  would boot that distro every time the user opens `Repos`. Decision to confirm during Phase 2: either query
  `wsl.exe -l --running` first and show a "WSL stopped (open to start)" badge for stopped distros, or start on
  demand with an opt-in. Skipping cold boot for stopped distros in `repo_badges` keeps `Repos` instant and avoids
  waking idle VMs.
- **Trash in WSL edit mode:** `trash::delete` on Linux moves files to `$XDG_DATA_HOME/Trash`
  (`~/.local/share/Trash`). If that fails (for instance on a read-only or unusual mount), return the existing `io`
  error and never silently unlink.
- **Symlinks inside WSL:** resolved entirely by Linux `dunce::canonicalize` / `edit::real` inside `ctxcairn-wsl`,
  so `dir_list`, `work_watch_plan`, `Manager::open`, and `worktrees::remove` behave identically to native Linux.
- **Spaces and non-ASCII (Hangul) paths inside WSL:** UTF-8 end to end over NDJSON; never pass paths through shell
  word splitting (`wsl.exe --exec` avoids shell interpolation for arguments, and bootstrap scripts quote paths or
  pass them via positional args `"$1"`).

> **Review comment (2026-12-04, checked against `a88583b`)** — R6 (Medium), on *Stopped distro during `repo_badges`*: settle this now
> rather than in Phase 2. Checking `wsl.exe -l --running` and showing stopped distros' entries as "WSL stopped (open
> to start)" keeps the list instant and never wakes an idle VM; starting a distro only on open matches what users
> expect.
>
> R8 (Low), on *Trash in WSL edit mode*: the WSL trash isn't the Windows Recycle Bin. Say where a deleted file goes in
> the confirmation for WSL repositories.

> **Response** —
> - **R6 (Agree):** settled now — `repo_badges` checks `wsl.exe -l --running` first and returns a dedicated
>   `wsl-stopped` badge ("WSL stopped — open to start") for stopped distributions without booting them.
> - **R8 (Agree):** show a WSL-specific delete note in `EditMode.tsx` (`~/.local/share/Trash` inside `<distro>`) when
>   `summary.wslDistro` is set.

> **Re-review (2026-12-04, checked against `6c3e6a7`)** — R8 relies on `summary.wslDistro`, while Core API still leaves it open
> ("a DTO field, or derived in the router"). With `AbsPath` rewriting in the worker, the worker knows its distribution:
> make it the DTO field and drop the alternative.

## Tests

- **Path conversion unit tests (run on all OSes):**
  - `\\wsl.localhost\Ubuntu\home\hana\repo`, `\\wsl$\Ubuntu\home\hana\repo`,
    `\\?\UNC\wsl.localhost\Ubuntu\home\hana\repo`, mixed case, trailing slashes, spaces, Hangul segments, distro
    root, and non-WSL UNC paths (`\\server\share\repo`) left untouched.
  - Round-trip rewrite tests for every DTO containing paths (`Summary`, `RowRef`, `BranchInfo`, `WorktreeInfo`,
    `WorktreeRemovePreview`, `DirEntryDto`, `RepoBadge`).
- **NDJSON protocol & router tests (run on Linux and Windows without needing WSL):**
  - Spawn the native `ctxcairn-wsl` binary directly as a child process over stdio in integration tests (using a
    pluggable transport trait behind `WslWorker`), testing concurrent RPCs, event streaming (`RepoChanged`,
    `WorkChanged`, `WorktreesChanged`), session ID remapping, `AuthPrompt` / `auth_answer` round trip, `repo_badges`
    fan-out/fan-in across two mock workers + local manager, and clean failure with `wsl-disconnected` when the
    child process is killed mid-flight.
- **Windows + WSL manual / CI smoke test:**
  - Open a repository inside an active WSL distro, verify graph speed, staging/commit with a POSIX hook,
    worktree create/open/lock/remove/repair, edit-mode file save/rename/delete, external terminal changes raising
    live watcher events, HTTPS/SSH askpass dialog in NAT mode, and recovery after `wsl --shutdown`.

> **Review comment (2026-12-04, checked against `a88583b`)** — R7 (Medium): CI builds the Windows app but runs no tests on Windows
> (`.github/workflows/release.yml`). Add a Windows test job in Phase 1 so `WslPath`, the router, and the path rewriting
> run where they ship; it also covers the `dunce` path spelling in `edit::real`.

> **Response** — **R7 (Agree):** add a Windows `cargo test --workspace` CI job in Phase 1 (alongside Linux) so
> `WslPath`, `Router`, `AbsPath` rewriting, and `dunce` behavior in `edit::real` are verified on Windows from the start.

> **Re-review (2026-12-04, checked against `6c3e6a7`)** — R7: nothing shows the existing suite passes on Windows today
> (Unix-only tests, path spellings, line endings). Plan for that cleanup in Phase 1 too, so the new job can be required
> from its first run.

## Phases

Each phase leaves local Windows, macOS, and Linux behavior unchanged.

1. **Core protocol, worker, and single-repository support:**
   - `WslPath` parser/normalizer and DTO path rewriter.
   - `crates/ctxcairn-wsl` headless binary with NDJSON stdio server and embedded askpass helper.
   - Windows `Router` in `src-tauri` with session ID mapping, event forwarding, and `AuthPrompt` routing.
   - `open_repo`, graph, diff, staging/commit, branch/remote ops, undo, edit mode, and live `inotify` watchers
     working inside WSL.
   - Protocol and router integration tests using direct stdio spawning (no WSL required in CI).
2. **Worktrees, repository list, and UI polish:**
   - `repo_badges` fan-out/fan-in (respecting stopped distros without unintended cold boots), `repo_scan`,
     `repo_clone`, and `open_sessions` merging.
   - Worktree create/open/remove/lock/prune/repair path rewriting and cross-OS `worktreeBase` handling.
   - `WSL · <distro>` pill in top bar and `Repos.tsx`; localized strings (`en.ts`, `ko.ts`) for WSL errors.
3. **Packaging, lifecycle hardening, and discovery:**
   - CI `musl` cross-build of `ctxcairn-wsl` bundled in Windows Tauri resources and automatic cached bootstrap into
     each distro.
   - Idle worker shutdown and `wsl --shutdown` disconnect recovery.
   - `wsl_distros` quick entry in `Repos.tsx` and synced `README.md` / `README.ko.md` documentation.

> **Review comment (2026-12-04, checked against `a88583b`)** — R5 (Medium): until Phase 2 routes `repo_badges`, registered WSL
> repositories are read by the Windows core, which reports them as `unsafe-repository` and suggests `safe.directory` —
> the hybrid route this design rejects. Move WSL path detection for badges into Phase 1 (route them, or at least show a
> "WSL repository — open to read" badge instead), and add R7's Windows test job to Phase 1 as well.

> **Response** — **R5 (Agree):** valid gap — opening a WSL repo in Phase 1 registers it in `settings.repos`, so leaving
> `repo_badges` unrouted would immediately trigger Windows `git.exe` `unsafe-repository` errors. Move WSL partitioning
> in `repo_badges` (including the R6 `wsl-stopped` check for stopped distros) and the R7 Windows test job into Phase 1.
