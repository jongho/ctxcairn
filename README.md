<p align="center">
  <img src="src/assets/brand/ctxcairn-lockup.png" width="420" alt="CtxCairn">
</p>

<p align="center">English | <a href="README.ko.md">한국어</a></p>

**Follow your AI's trail.**

*CtxCairn* is read "context cairn" (/ˈkɒntekst keən/), or "C-T-X cairn". A cairn is a pile of stones that marks a trail.

A lightweight desktop app to browse, edit, and version any folder — with or without Git.
Built to sit alongside AI coding and writing agents: watch changes land in real time, review generated code and documents without a heavy IDE, and commit only what you want.
It looks and works the same on Windows, macOS, and Linux, stays responsive on very large repositories, and needs no sign-in.

- Two modes — **Git mode** for history, staging, branches, worktrees, and remotes; **Edit mode** for files, with
  previews for Markdown, HTML, JSON, XML, YAML, images, PDFs, Word and Hangul documents, and fonts.
- CtxCairn Preview — a small app installed alongside, which opens single files read-only from your file manager's "Open with".
- Any folder — folders Git doesn't manage open too, and can be made into a Git repository in a few clicks.
- Goals — open even very large repositories quickly, scroll smoothly, and stay light on memory.
- Architecture — Tauri 2 app shell + Rust core + Solid UI.
- Performance-critical reads (commit graph, commit details, diffs, file contents) go directly through gitoxide.
  Every write (commit, branch, merge, push, etc.) and status-style queries (working-folder status, ignore rules,
  file history, search) use the git CLI, so hooks, config, and credential helpers behave as they do in the
  terminal — password prompts appear in an app dialog instead.

> **Note:** Builds are not code-signed yet.

## Screenshots

Shown in light or dark to match your GitHub theme.

**Git mode** — branch graph, commit details, and diff

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/git-mode-dark.png">
  <img src="docs/screenshots/git-mode-light.png" alt="Git mode">
</picture>

**Edit mode** — file tree, editor, and previews

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/edit-mode-dark.png">
  <img src="docs/screenshots/edit-mode-light.png" alt="Edit mode">
</picture>

## Features

**Git mode**

- All branches and tags in a single graph, with `main` pinned to the left, plus filtering and search. Search supports
  operators: `author:`, `title:`, `id:`, `is:merge`, `after:` / `before:` (synced with the date-range fields), `OR`,
  `-word`, and `"phrases"`.
- Very large histories open right away: the newest commits are drawn first and older ones are added while you work.
  Commit data of large repositories is cached in the app's cache folder (never inside the repository), so reopening is faster.
- Commit details, diff viewer (inline and side-by-side, syntax highlighting), and file viewer.
- Staging by file, hunk, or line; commit and amend.
- Patches: copy or save what any diff shows as a patch (a commit in `format-patch` form, a file, or working changes),
  and apply one — picked, pasted, or dropped on the window — to the working folder, to it and staged, or as the
  commits it was made from (`git am`).
- Double-click a commit (or press Enter) to switch to its branch; with several branches on it, a menu asks which.
- Create, switch, rename, and delete branches; fetch, pull, and push. The branch, remote, tag, and worktree lists fold
  to their title.
- Worktrees: create, open, lock/unlock, prune, repair, and remove them, and see in the graph and branch lists what
  each has checked out. New worktrees go in the repository's `.worktrees` folder, which Git is told to ignore through
  `.git/info/exclude` (nothing is committed). Build tools and file watchers that don't follow Git's ignore rules may
  still look inside it, so settings offer a sibling folder next to the repository or a custom folder instead.
- Merge and rebase, with conflict resolution.
- Undo and redo, with an operation history.
- Switch quickly in the Open window (`Ctrl/⌘ O`, type to filter). The Manage window (`Ctrl/⌘ Shift O`) registers
  repositories and folders, parent folders whose repositories it finds for you, and clones.
- Repositories inside the open one (submodules, and repositories of their own such as clones kept in a subfolder) are
  kept apart: they show as one row each in the changes list and can't be staged by mistake, submodule changes show
  the commits they point to, and the Manage window's Current section shows the way in and the
  repositories inside, to go into one or back out with the mouse or keys (`Ctrl/⌘ Shift Backspace` goes back out). A folder holding several repositories lists
  them with branch, last commit, and changes, and making it a repository offers to add them to `.gitignore`.

**Edit mode**

- Working-folder file tree with real-time change tracking, quick open (`Ctrl/⌘ P`), and per-file change markers in the gutter.
- Markdown and HTML preview (split view with synced scrolling, outline, backlinks and wiki links, Mermaid diagrams, code-block copy
  buttons, and a clean reading view for HTML), plus formatted and foldable views for JSON, JSONL/NDJSON, XML, and YAML.
- Images and PDFs shown in the file viewer, with zoom. PDF text can be selected, copied, and searched, and a side
  panel shows page thumbnails and the document's outline. HEIC and HEIF photos are decoded in the app, so they show
  on every platform.
- Word (DOCX) and Hangul (HWP, HWPX) documents shown page by page, read-only, with zoom and find. Fonts a document
  names but the system lacks fall back to bundled serif and sans-serif fonts with Hangul (MaruBuri, Pretendard,
  Literata, Inter); a setting uses the bundled fonts first instead, so a document looks the same on every machine.
  Documents and PDFs open fitted to the width, up to 125%.
- Font files (TTF, OTF, WOFF, WOFF2, TTC) shown as type samples at any size, with variable-font axes, font names,
  version, and license, and writing-system coverage (Latin, Cyrillic, kana, Hangul including KS X 1001, and the Han
  character sets of JIS X 0208, GB 2312, Big5, and KS X 1001). Fonts with Han characters show them in each language's
  forms side by side, and in vertical text.
- Built-in editor (CodeMirror 6) with find and replace across files, line-ending (LF/CRLF/CR) detection and conversion,
  and customizable viewing backgrounds. Searches ignore case, accents, and full- and half-width forms unless set to match case.
- Repositories inside the folder are marked in the tree, with a dot for their uncommitted changes. Their files open
  and save as usual, but history and change markers are left to them. Find across files can include them (without
  replacing there), and quick open looks inside one when typed as `name/`. Submodules not yet checked out can be
  checked out from the tree.
- Text in legacy encodings (Shift_JIS, EUC-JP, GBK, Big5, EUC-KR, windows-1251, KOI8-R, windows-1252, …) is
  recognized, leaning toward the encodings of your languages, and saved back in the same encoding.
- Unsaved edits are kept as drafts across restarts — files on disk change only when you save.
- Per-file change history.
- Folders Git doesn't manage open too, for editing and searching (`.gitignore` rules still apply). A folder inside
  a repository opens that repository, with a choice to open just the folder.
- Make such a folder into a Git repository in a few clicks: a suggested `.gitignore`, sensitive or oversized files
  (keys, `.env`, very large files) flagged first, and an optional first commit. New folders can start as repositories too.

**CtxCairn Preview**

- A view-only app that shows files opened from the file manager's "Open with", dropped on it, or picked in its file
  dialog, one per window. It never changes a file.
- Markdown and HTML are rendered, JSON and XML are indented, and YAML is shown as written with colors and folding. Code
  and text are highlighted; images, PDFs, Word and Hangul documents, and fonts look as they do in the file viewer.
- Images in a document show only if they are in the document's folder or below it.
- It follows CtxCairn's theme, language, and fonts, and **Open in CtxCairn** opens the file for editing.
- Default apps you already have stay as they are. macOS takes `.ts` for video, so "Open with" doesn't list the app there; before macOS 26 the same goes for `.toml`, `.sql`, `.ini`, and `.cfg`.

**Common**

- Pull from the top bar in either mode, or turn on Auto Pull per folder: by default, it checks the remote every
  5 minutes and fast-forwards when new commits arrive — handy for following work pushed or merged elsewhere soon after
  it lands. It never merges, rebases, or asks for a password; when your commits or unsaved edits are in the way, it
  pauses and explains why.
- Korean and English (dates and numbers formatted for the language), light and dark themes, command palette, zoom,
  and hold-modifier shortcut hints; shortcuts work on any keyboard layout.

## Install

Download the file for your OS from [Releases](../../releases).

| OS | File |
|---|---|
| macOS (Apple Silicon and Intel) | `.dmg` (drag both apps to `Applications`) |
| Windows | `-setup.exe` or `.msi` |
| Linux | `.deb`, `.rpm`, or `.AppImage` (the `.AppImage` comes without CtxCairn Preview) |

Builds are not code-signed yet, so the first launch shows a warning:

- macOS: right-click the app in Finder and choose **Open**. If it is still blocked, click **Open Anyway** in
  **System Settings → Privacy & Security**.
- Windows: in the SmartScreen dialog, click **More info → Run anyway**.

The app checks GitHub for a newer release at start and once a day, and shows a "New version" button in the toolbar
that opens the release page. Nothing is downloaded. Turn it off in **Settings → General → New version notice**.

## Requirements

**To use**

- [Git](https://git-scm.com/) — required for Git features (every write and status-style query runs the git CLI;
  browsing and editing plain folders works without Git). The app uses the path set in Settings, otherwise git on
  `PATH` or in standard install locations. If it finds none, it shows how to install Git on your OS.
- Windows: WebView2 (included in Windows 10 and 11) · Linux: WebKitGTK.

**To build**

- Rust 1.85 or later (edition 2024)
- Node.js and [pnpm](https://pnpm.io/)
- Tauri CLI (`cargo install tauri-cli --locked`) and the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) for your OS
- [`just`](https://github.com/casey/just)
- Git and bash — the tests build their fixture repository with them

## Building

### 1. Install the tools (once per machine)

| Tool | How to get it |
|---|---|
| Rust (stable, 1.85+) | [rustup](https://rustup.rs/) — then `rustup update stable` periodically |
| Node.js 22 | [nodejs.org](https://nodejs.org/) or your package manager |
| pnpm | `corepack enable` (ships with Node.js), or see [pnpm.io](https://pnpm.io/installation) |
| Tauri CLI | `cargo install tauri-cli --locked` |
| just | `cargo install just`, `brew install just`, or `winget install Casey.Just` |
| Git and bash | the tests build their fixture repository with them (on Windows, Git for Windows includes bash) |

OS libraries Tauri needs (full list: [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/)):

- **macOS**: Xcode Command Line Tools — `xcode-select --install`
- **Windows**: Microsoft C++ Build Tools ("Desktop development with C++") and WebView2 (already in Windows 10 and 11)
- **Linux (Debian/Ubuntu)**:
  ```bash
  sudo apt install libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev patchelf build-essential
  ```

### 2. Get the code and its UI packages

```bash
git clone <repository URL> ctxcairn
cd ctxcairn
just setup                # pnpm install — run again after package.json changes
```

### 3. Develop

```bash
just dev /path/to/repo    # the app in dev mode; UI changes reload live, Rust changes rebuild and restart
just bridge               # browser-only UI work: the core over HTTP on 127.0.0.1:1430 …
just ui                   # … and the UI at http://localhost:1420 (run both, in two terminals)
```

### 4. Check

```bash
just test                 # all Rust tests; also regenerates the TypeScript types in src/bindings
just check                # TypeScript type check and clippy
just types                # only regenerate src/bindings after changing a Rust type sent to the UI
just bench /path/to/repo  # time each stage of opening a repository (release build)
```

Commit regenerated files in `src/bindings` together with the Rust change that caused them.

### 5. Build the app

```bash
just build                # release executable only, no installer — target/release/ctxcairn-app
just run /path/to/repo    # build, then open a repository and print per-command timings
just bundle               # installers for this OS, in target/release/bundle/
just app                  # macOS: CtxCairn.app only
just install              # macOS: build CtxCairn.app and move it to ~/Applications
```

`just bundle` builds installers for the current OS: `.dmg` and `.app` on macOS, `.msi` and `-setup.exe`
on Windows, and `.deb`, `.rpm`, and `.AppImage` on Linux. It can't build for another OS — for that, use the release
workflow below. Builds aren't code-signed.

### 6. Release builds on GitHub Actions

Pushing a version tag (`v*`) builds macOS, Windows, and Linux on GitHub Actions and uploads the installers
to a draft release (`.github/workflows/release.yml`). It can also be triggered manually from the Actions tab, for all platforms or just one.

### Disk space

Build output adds up quickly. `target/` holds separate debug, release, and test builds and can grow to many
gigabytes; `node_modules/` adds a few hundred megabytes.

- `just size` shows how much `target/`, `node_modules/`, and `dist/` use.
- `just clean` removes `target/` and `dist/` (the next build starts from scratch); `just clean-all` also removes `node_modules/`.
- To keep build output on another disk, set `CARGO_TARGET_DIR` to a folder there. Avoid small or memory-backed
  folders such as a `tmpfs` `/tmp`: a full disk shows up as odd link or test failures, not as a clear message.
- `just run`, `just bench`, and `just bundle` add a release build next to the debug one, roughly doubling the size.

## Layout

```
crates/
  ctxcairn-graph/      history walk · topological sort · lane assignment
  ctxcairn-read/       commit details · diff · file reading · syntax highlighting
  ctxcairn-write/      git CLI runner · status reading · operation log
  ctxcairn-session/    repository session · command dispatch · UI types
  ctxcairn-devserver/  dev bridge (for building the UI in a browser)
src-tauri/             app shell
src/                   UI (Solid + TypeScript)
fixtures/              fixed test repositories
```

## License

[GPL-3.0-or-later](LICENSE) © Jongho Lim
