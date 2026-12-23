<p align="center">
  <img src="src/assets/brand/ctxcairn-lockup.png" width="420" alt="CtxCairn">
</p>

<p align="center">English | <a href="README.ko.md">한국어</a></p>

CtxCairn is a desktop app for looking through, editing, and versioning a folder, with or without Git. It runs on
Windows, macOS, and Linux. The name is read "context cairn"; a cairn is a pile of stones that marks a trail.

It comes as two apps, installed together:

| App | What it does |
|---|---|
| **CtxCairn** | Opens a Git repository or a plain folder. Git mode shows history and working changes; Edit mode shows the files. |
| **CtxCairn Preview** | Opens single files, view only, from the file manager's "Open with". |

Builds are not code-signed, and there is no automatic update: the app only tells you when a newer release exists.

## Contents

- [Screenshots](#screenshots)
- [What you can open](#what-you-can-open)
- [Git mode](#git-mode)
- [Edit mode](#edit-mode)
- [File types](#file-types)
- [CtxCairn Preview](#ctxcairn-preview)
- [Both modes](#both-modes)
- [Not included](#not-included)
- [Install](#install)
- [Requirements](#requirements)
- [Building](#building)
- [Layout](#layout)
- [License](#license)

## Screenshots

Shown in light or dark to match your GitHub theme.

**Git mode**: the commit graph, a commit's details, and its changes

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/git-mode-dark.png">
  <img src="docs/screenshots/git-mode-light.png" alt="Git mode">
</picture>

**Edit mode**: the file tree, a Markdown file and its rendered view side by side

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/edit-mode-dark.png">
  <img src="docs/screenshots/edit-mode-light.png" alt="Edit mode">
</picture>

**CtxCairn Preview**: one file in one window

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/preview-dark.png">
  <img src="docs/screenshots/preview-light.png" alt="CtxCairn Preview">
</picture>

## What you can open

| What | How it opens |
|---|---|
| A Git repository, or one of its worktrees | Both modes. |
| A folder Git doesn't manage | Edit mode only. `.gitignore` rules still apply. It can be made into a repository: a `.gitignore` is suggested, keys, `.env` files, and very large files are pointed out first, and a first commit is optional. |
| A folder inside a repository | The repository opens, with a choice to open just the folder. |
| A remote repository, by its address | Git mode, view only, without cloning it. Commits are fetched first and a file's content only when it is opened. Clone it to make changes. |
| A single file | In CtxCairn, its folder (or the repository it is in) opens with the file shown in Edit mode. In CtxCairn Preview, only the file opens. |

- The Open window (`Ctrl/⌘ O`) lists what was opened recently, filtered as you type.
- The Manage window (`Ctrl/⌘ Shift O`) keeps repositories and folders, parent folders whose repositories are found for
  you, this repository's Git remotes, remotes opened recently, and clones.
- Up to six repositories stay open in memory, so going back to one doesn't read it again.

## Git mode

**History**

- One graph of all branches and tags, with the current branch's line on the left. Branches, remote branches, and tags
  can each be hidden from the graph.
- The newest commits of a large history are drawn first and older ones are added while you work. Commit data of large
  repositories is cached in the app's cache folder, never in the repository.
- Search, or filter the graph, by subject, author, and commit ID, and by date range. Operators: `author:`, `title:`,
  `id:`, `is:merge`, `after:`, `before:`, `OR`, `-word`, `"a phrase"`.
- A commit's details, its changed files as a list or tree, and their diffs: inline or side by side, with syntax
  colors. A changed picture is shown before and after.
- Any file as it was at a commit, and a file's own history.
- Keys to move along the graph: to the next or previous merge, and to where a branch forked.

**Working changes**

- Stage, unstage, and discard by file, by block, or by line. Several files can be selected at once.
- Commit, and amend the last commit.
- Patches: copy or save what a diff shows (a commit in `format-patch` form, a file, or working changes), and apply a
  patch that is picked, pasted, or dropped on the window, to the working folder, to it and staged, or as commits
  (`git am`).

**Branches and remotes**

- Create, switch, rename, and delete branches. Double-clicking a commit switches to its branch.
- Fetch, pull, and push, with progress and cancel. Push a branch or tag to a chosen remote; delete one on a remote.
- Add, rename, and remove remotes, change their addresses, and set a branch's upstream.
- Merge and rebase. Conflicts are resolved in the app: pick a side, both, or the common ancestor per conflict, or
  edit the result.
- Passwords and passphrases are asked for in an app dialog. They can be kept in memory until the app quits; nothing
  is written to disk by the app.

**Worktrees**

- Create, open, lock, unlock, prune, repair, and remove worktrees. The graph and the branch list show what each has
  checked out.
- New worktrees go in the repository's `.worktrees` folder by default, which is added to `.git/info/exclude`.
  A setting puts them next to the repository or in a folder you choose instead.

**Repositories inside the open one**

- Submodules, and other repositories kept in a subfolder, show as one row each in the changes list and are not
  staged with the rest. A submodule's change shows the commits it moved between.
- Go into one and back out from the Manage window or with keys. Submodules not checked out yet can be checked out.

**Undo**

- Undo and redo for the app's own operations (staging, commits, branch changes, merges), with a list of what was done.
  Discarded changes can't be brought back, and the app says so before discarding.

## Edit mode

- A file tree of the working folder that follows changes on disk, with Git status on each name. Ignored files can be
  hidden.
- Tabs. A single click opens a file in a preview tab that the next file replaces; a double click or an edit keeps it.
- An editor (CodeMirror 6) with syntax colors, folding, find and replace, and marks in the gutter for lines not
  committed yet.
- Quick open by file name (`Ctrl/⌘ P`). Find across files, and replace across files (`Ctrl/⌘ Shift F`). Search ignores
  case, accents, and full- and half-width forms unless set to match case.
- Unsaved edits are kept as drafts between runs. A file on disk changes only when you save; a file changed on disk
  since it was opened is not overwritten without asking. Auto save is a setting.
- Text in older encodings (Shift_JIS, EUC-JP, GBK, Big5, EUC-KR, windows-1251, KOI8-R, windows-1252, and others) is
  recognized and saved back in the same encoding. Line endings (LF, CRLF, CR) are detected and can be converted.
- A file's changes against the last commit, and its history.
- Create, rename, and delete files and folders. Deleted ones go to the system's trash.
- Open a file with the system's default program, or show it in the file manager.

## File types

How a file is shown in Edit mode's view and in CtxCairn Preview. In Edit mode, text files can also be edited as text.

| Type | Extensions | Shown as |
|---|---|---|
| Markdown | `md`, `markdown`, `mdx` | Rendered: tables, task lists, front matter, code blocks with a copy button, Mermaid diagrams, wiki links. Edit mode adds an outline, the documents linking here, and a side-by-side view with scrolling kept together. |
| HTML | `html`, `htm`, `xhtml` | A reading view. Scripts and styles are dropped; images on the internet are not loaded. |
| JSON | `json`, `jsonc`, `json5`, `jsonl`, `ndjson`, `geojson`, and others | Indented, with folding. |
| XML | `xml`, `plist`, `xsd`, `csproj`, `rss`, and others | Indented, with folding. |
| YAML | `yaml`, `yml` | As written, with colors and folding. |
| Images | `png`, `jpg`, `gif`, `webp`, `bmp`, `ico`, `avif`, `heic`, `heif`, `svg`, `icns` | With zoom. HEIC and HEIF are decoded in the app. |
| PDF | `pdf` | Pages with zoom, text selection and search, page thumbnails, and the outline. |
| Documents | `docx`, `hwp`, `hwpx` | Page by page, view only, with zoom and find. Fonts a document names but the system lacks are replaced by bundled ones (MaruBuri, Pretendard, Literata, Inter). |
| Fonts | `ttf`, `otf`, `ttc`, `woff`, `woff2` | Sample text at any size, names, version, license, variable axes, and which writing systems are covered. |
| Other text | | Lines with syntax colors, find, go to line, and a choice of encoding. |
| Other binary files | | The detected format, some of its header fields, and the first bytes in hex. |

Limits: rendered Markdown and HTML up to 8 MB, editing and tidied views up to 5 MB, images up to 16 MB, PDFs and
documents up to 32 MB, fonts up to 64 MB. Larger text files still open, read a part at a time.

## CtxCairn Preview

- Opens files given by the file manager's "Open with", dropped on a window, or picked in its file dialog. Each file
  has its own window; a file already open comes to the front.
- View only. It has no editor and never writes to a file.
- Shows the types in the table above. Markdown and HTML have no source view.
- Images in a Markdown or HTML document show only if they are in the document's folder or below it.
- A file changed on disk is read again when the window gets the focus, or with `F5`.
- **Open in CtxCairn** opens the file in CtxCairn for editing.
- Theme, language, and fonts follow CtxCairn's settings.
- Installing it does not change which app opens a file by default. It is only added to "Open with".
- On macOS, "Open with" does not offer it for `.ts` files, which the system takes for video. Before macOS 26 the
  same holds for `.toml`, `.sql`, `.ini`, and `.cfg`. Open those from inside the app.

## Both modes

- Pull from the top bar. Auto Pull, per folder, checks the remote every 5 minutes by default and fast-forwards when it
  can. It never merges or rebases, and stops with a reason when local commits or unsaved edits are in the way.
- A command palette (`Ctrl/⌘ K`), a list of keyboard shortcuts, and hints shown while `Ctrl`/`⌘` is held. Shortcuts
  follow the keyboard layout.
- Korean and English. Light and dark themes, or the system's. Zoom from 70% to 200%. Fonts for the interface, for
  reading text, and for code can be chosen.
- A notice when a newer release exists. It checks GitHub at start and once a day, downloads nothing, and can be
  turned off.

## Not included

- Stash, cherry-pick, revert, reset, and creating or deleting tags.
- Editing a remote repository opened without cloning.
- Automatic updates and code signing.
- Git LFS content: a pointer file is shown as a pointer.

How it works: the app shell is Tauri 2, the core is Rust, and the interface is Solid. History, commit details,
diffs, and file contents are read directly with gitoxide. Everything that changes a repository, and status-style
queries, run the `git` program, so hooks, configuration, and credential helpers behave as they do in a terminal.

## Install

Download the file for your OS from [Releases](../../releases).

| OS | File | Notes |
|---|---|---|
| macOS (Apple Silicon and Intel) | `.dmg` | Drag both apps to `Applications`. |
| Windows | `-setup.exe` or `.msi` | Both apps are installed. |
| Linux | `.deb` or `.rpm` | Both apps are installed. |
| Linux | `.AppImage` | CtxCairn only. |

The first launch shows a warning, because the builds are not code-signed:

- macOS: right-click each app in Finder and choose **Open**. If it is still blocked, click **Open Anyway** in
  **System Settings → Privacy & Security**.
- Windows: in the SmartScreen dialog, click **More info → Run anyway**.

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
  ctxcairn-read/       commit details · diff · file reading · syntax highlighting · Markdown and HTML rendering
  ctxcairn-write/      git CLI runner · status reading · operation log · password prompts
  ctxcairn-session/    repository session · command dispatch · UI types
  ctxcairn-devserver/  dev bridge (for building the UI in a browser)
src-tauri/             CtxCairn app shell
src-preview/           CtxCairn Preview app shell
src/                   UI (Solid + TypeScript), shared by both apps
packaging/             installers with both apps
fixtures/              fixed test repositories
```

## License

[GPL-3.0-or-later](LICENSE) © Jongho Lim
