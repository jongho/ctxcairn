//! Shapes exchanged with the UI. `src/bindings/*.ts` is generated from these types (`just types`).
//!
//! 64-bit integers go to JSON as `number` — times (seconds) and file sizes never exceed 2^53.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct Filter {
    /// Search text, operators included (see `query.rs`). Case-insensitive.
    pub text: String,
    /// The UI's time zone in minutes east of UTC, for reading dates in the text (`after:2026-12-01`).
    pub offset: i32,
    /// Unix seconds. At or after this time.
    #[ts(type = "number | null")]
    pub since: Option<i64>,
    /// Unix seconds. At or before this time.
    #[ts(type = "number | null")]
    pub until: Option<i64>,
}

impl Filter {
    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty() && self.since.is_none() && self.until.is_none()
    }
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RefDto {
    pub full_name: String,
    pub name: String,
    /// `branch` · `remote` · `tag` · `worktree` (another worktree's `HEAD`, named `worktree:<path>`)
    pub kind: String,
    pub target: String,
    pub hidden: bool,
    pub head: bool,
    /// For a branch, the path of another worktree that has it checked out. For a worktree, its own path.
    pub worktree: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Summary {
    pub session: u32,
    /// `repo`, or `folder`: a folder git doesn't manage, for edit mode only. A folder has no history, so its
    /// commit, row, and lane counts are None and its refs empty.
    pub kind: String,
    /// The folder that was asked for, relative to `path` and `/`-separated, when it lies inside the repository that
    /// opened instead.
    pub opened_from: Option<String>,
    /// Incremented whenever the graph changes. Row numbers are only meaningful within the same generation.
    #[ts(type = "number")]
    pub generation: u64,
    pub path: String,
    /// Repository folder name.
    pub name: String,
    /// The common git folder. Worktrees of one repository share it.
    pub common: String,
    /// The main worktree's folder. Differs from `path` when a linked worktree is open. None for a bare repository.
    pub main: Option<String>,
    /// A linked worktree is open, made by `git worktree add`.
    pub linked: bool,
    /// The repository's name: the main worktree's folder name, or the bare repository's.
    pub repo_name: String,
    /// Commit count before filtering. While `loading`, the commits read so far. None for a folder.
    pub commits: Option<u32>,
    /// Older history is still being read. More rows are added below, and `RepoChanged` reports each step.
    pub loading: bool,
    /// Number of rows on screen (after filtering). None for a folder.
    pub rows: Option<u32>,
    pub max_lanes: Option<u32>,
    pub refs: Vec<RefDto>,
    pub filter: Filter,
    /// A remote repository browsed without cloning (view only): its address, masked. Its copy lacks file contents
    /// until they are shown, and nothing in it is changed.
    pub browse: Option<String>,
    pub refs_ms: f64,
    pub walk_ms: f64,
    pub topo_ms: f64,
    pub layout_ms: f64,
    pub filter_ms: f64,
    pub total_ms: f64,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RowRef {
    pub name: String,
    pub kind: String,
    pub head: bool,
    /// For a branch, the path of another worktree that has it checked out. For a worktree, its own path. Two worktrees
    /// can share a folder name, so the path, not the name, says which one.
    pub worktree: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Row {
    pub idx: u32,
    pub id: String,
    pub lane: u32,
    /// Lane value. With the `0x8000` bit set it is dashed (an edge skipping commits removed by a filter).
    pub through: Vec<u16>,
    pub ins: Vec<u16>,
    pub outs: Vec<u16>,
    pub parents: u32,
    pub refs: Vec<RowRef>,
    pub head: bool,
    pub subject: String,
    pub author: String,
    #[ts(type = "number")]
    pub time: i64,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Rows {
    #[ts(type = "number")]
    pub generation: u64,
    pub rows: Vec<Row>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SearchResult {
    /// Matching row numbers (ascending).
    pub rows: Vec<u32>,
    /// Truncated because there were too many.
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PersonDto {
    pub name: String,
    pub email: String,
    #[ts(type = "number")]
    pub time: i64,
    pub offset: i32,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CommitDto {
    pub id: String,
    pub message: String,
    pub author: PersonDto,
    pub committer: PersonDto,
    pub parents: Vec<String>,
    pub refs: Vec<RowRef>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct FileChangeDto {
    pub path: String,
    pub old_path: Option<String>,
    /// `A` added · `M` modified · `D` deleted · `R` renamed · `C` copied
    pub status: String,
    /// None if not counted yet (commits with very many files).
    pub added: Option<u32>,
    pub removed: Option<u32>,
    pub binary: bool,
    pub submodule: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CommitFiles {
    pub files: Vec<FileChangeDto>,
    /// Total file count. `files` only comes up to the limit.
    pub total: u32,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DiffLine {
    /// `" "` context · `"+"` added · `"-"` deleted
    pub k: String,
    /// Old line number. 0 if none.
    pub o: u32,
    /// New line number. 0 if none.
    pub n: u32,
    /// Content without the line ending.
    pub t: String,
    /// This line has no trailing newline (last line of the file).
    pub no_eol: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DiffHunk {
    pub old_start: u32,
    pub old_len: u32,
    pub new_start: u32,
    pub new_len: u32,
    pub lines: Vec<DiffLine>,
}

#[derive(Debug, Clone, Default, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct FileDiffDto {
    pub path: String,
    pub old_path: Option<String>,
    pub status: String,
    pub binary: bool,
    pub submodule: bool,
    /// For a submodule: the commit it pointed to before, and after. `None` where there was none (added, removed), or
    /// for the working folder when the submodule isn't checked out.
    pub submodule_old: Option<String>,
    pub submodule_new: Option<String>,
    /// For a submodule's working changes: `S` then `C` (checked out at another commit), `M` (tracked files inside
    /// changed), `U` (untracked files inside), each `.` when not.
    pub submodule_state: Option<String>,
    /// Collapsed for exceeding the limit. Calling again with `force` expands it.
    pub too_large: bool,
    #[ts(type = "number")]
    pub old_size: u64,
    #[ts(type = "number")]
    pub new_size: u64,
    pub old_lines: u32,
    pub new_lines: u32,
    pub added: u32,
    pub removed: u32,
    pub hunks: Vec<DiffHunk>,
    pub encoding: String,
    /// Syntax highlighting is available (comes from calling `diff_tokens`).
    pub language: Option<String>,
    /// Only on working-change diffs. Sent back when staging selected lines —
    /// if the file changed in the meantime the value differs and the request is rejected (so the wrong lines aren't staged).
    pub token: String,
    /// Only on working-change diffs: the file isn't in the index yet. Its lines can be staged one by one but not
    /// discarded, since a "new file" patch can't be applied in reverse in part.
    pub untracked: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DiffTokens {
    /// Per hunk, per line, `[length, kind, …]`. Lengths in UTF-16 units.
    pub hunks: Vec<Vec<Vec<u32>>>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct BinaryDetail {
    pub key: String,
    pub value: String,
}

/// Format detection and header summary for a binary (or oversized) file.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct BinaryInfo {
    pub name: String,
    pub short_name: Option<String>,
    pub media_type: String,
    pub extension: String,
    pub category: String,
    pub summary: String,
    pub details: Vec<BinaryDetail>,
    pub hex_preview: String,
}

#[derive(Debug, Clone, Default, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct FileInfo {
    pub path: String,
    /// `text` · `binary` · `image` · `pdf` · `docx` · `hwp` · `hwpx` · `font` · `lfs` · `too-large`
    pub kind: String,
    #[ts(type = "number")]
    pub size: u64,
    pub lines: u32,
    pub encoding: String,
    /// The encoding was guessed — it may be wrong, so it can be changed.
    pub guessed: bool,
    pub had_errors: bool,
    pub language: Option<String>,
    /// A `data:` URL for images, PDFs, word-processor documents, and fonts.
    pub image: Option<String>,
    /// Real size the LFS pointer refers to.
    #[ts(type = "number | null")]
    pub lfs_size: Option<u64>,
    /// Format details for binary (and oversized) files.
    pub binary: Option<BinaryInfo>,
    /// Names and coverage of a font file. Present even when the font is too large to preview.
    pub font: Option<FontInfo>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct FontInfo {
    pub format: String,
    pub family: String,
    /// The family name in other languages, when it differs from `family`.
    pub family_local: Vec<FontName>,
    pub style: String,
    pub full_name: String,
    pub version: String,
    pub designer: String,
    pub manufacturer: String,
    pub copyright: String,
    pub license: String,
    pub license_url: String,
    pub glyphs: u32,
    /// Fonts in a collection; the preview shows the first.
    pub fonts: u32,
    /// `installable` · `restricted` · `preview` · `editable`, or empty.
    pub embedding: String,
    pub axes: Vec<FontAxis>,
    pub coverage: Vec<FontCoverage>,
    pub characters: u32,
    /// The code points the font maps, as inclusive ranges flattened to `[first, last, first, last, …]`.
    pub ranges: Vec<u32>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct FontName {
    /// `ko` · `ja` · `zh-Hans` · `zh-Hant` · `fr` · `de` · `es` · `ru`
    pub lang: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct FontAxis {
    pub tag: String,
    pub name: String,
    pub min: f32,
    pub default: f32,
    pub max: f32,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct FontCoverage {
    /// `latin` · `latin1` · `latinExtA` · `punctuation` · `cyrillic` · `kana` · `jis1` · `jis2` · `gb2312` · `big5` ·
    /// `big5Less` · `jamo` · `ksx1001` · `hangul` · `hanja`
    pub set: String,
    /// The languages that need the set; empty for one every language needs.
    pub langs: Vec<String>,
    pub have: u32,
    pub total: u32,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct FileLine {
    pub t: String,
    /// Characters (bytes) cut because the line was too long. 0 means all of it came.
    pub cut: u32,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct FileLines {
    pub start: u32,
    pub lines: Vec<FileLine>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct FileSearch {
    /// Matching line numbers (0-based).
    pub lines: Vec<u32>,
    pub truncated: bool,
}

/// Key identifying a file. Without `commit` it is a working-folder file.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct FileKey {
    pub commit: Option<String>,
    pub path: String,
    /// If given, read with this encoding instead of guessing.
    pub encoding: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct WorkEntry {
    pub path: String,
    pub old_path: Option<String>,
    /// `A` added · `M` modified · `D` deleted · `R` renamed · `C` copied · `T` type changed · `?` untracked · `U` conflicted
    pub code: String,
    /// For a submodule: `S` then `C` (points to another commit), `M` (tracked files inside changed), `U` (untracked
    /// files inside), each `.` when not.
    pub submodule: Option<String>,
    /// An untracked folder that is a repository of its own (path ends in `/`). It can't be staged or discarded.
    pub nested_repo: bool,
}

/// Whether the repository is in the middle of a merge or rebase.
#[derive(Debug, Clone, Default, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RepoState {
    /// `none` · `merge` · `rebase` · `cherry-pick` · `revert`
    pub kind: String,
    /// One line about what was in progress (the branch being merged, the branch and position being rebased).
    pub label: String,
    /// Which commit of the rebase. 0 if unknown.
    pub step: u32,
    pub total: u32,
}

/// Preview before a merge or rebase.
#[derive(Debug, Clone, Default, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct MergePreview {
    pub name: String,
    /// Number of commits to bring in (only on the other side).
    pub incoming: u32,
    /// Number of commits only on my side.
    pub mine: u32,
    /// Nothing to bring in.
    pub up_to_date: bool,
    /// No commits only on my side, so the branch just needs to move forward.
    pub fast_forward: bool,
    /// Files that look likely to conflict on merge. If `checked` is false, this could not be determined.
    pub conflicts: Vec<String>,
    pub checked: bool,
}

/// One segment of a conflicted file. Non-conflicting segments have only `text`.
#[derive(Debug, Clone, Default, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ConflictSegment {
    pub conflict: bool,
    pub text: String,
    pub ours: String,
    pub base: String,
    pub theirs: String,
}

#[derive(Debug, Clone, Default, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ConflictFile {
    pub path: String,
    /// Sent back when resolving. Rejected if the file changed in the meantime.
    pub token: String,
    /// Can be resolved segment by segment. If false, only picking one side whole works (binary, too large, deleted on one side).
    pub editable: bool,
    pub binary: bool,
    /// One side deleted the file — `ours` or `theirs`. None otherwise.
    pub deleted_by: Option<String>,
    pub segments: Vec<ConflictSegment>,
    pub conflicts: u32,
    pub encoding: String,
}

/// Working-folder status.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct WorkStatus {
    pub branch: Option<String>,
    pub head: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub staged: Vec<WorkEntry>,
    /// Unstaged changes to tracked files.
    pub unstaged: Vec<WorkEntry>,
    pub untracked: Vec<WorkEntry>,
    pub conflicted: Vec<WorkEntry>,
    /// Each list only comes up to the limit. Totals are here.
    pub staged_total: u32,
    pub unstaged_total: u32,
    pub untracked_total: u32,
    pub read_ms: f64,
    /// The state, if a merge or rebase is in progress.
    pub state: RepoState,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CommitResult {
    /// Id of the new commit.
    pub id: String,
    pub status: WorkStatus,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct BranchInfo {
    pub full_name: String,
    pub name: String,
    /// The upstream remote branch (`origin/main`). None if it has never been pushed.
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    /// The upstream remote branch is gone.
    pub gone: bool,
    pub current: bool,
    /// The path of another worktree that has this branch checked out. git won't switch to or delete it here.
    pub worktree: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RemoteInfo {
    pub name: String,
    /// URL with user info (password, token) masked.
    pub url: String,
}

/// One remote of a repository, for gathering connections.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RepoRemote {
    pub name: String,
    /// As git uses it (`insteadOf` applied), with user info masked.
    pub url: String,
    /// The server it reaches: `https://host[:port]` or `ssh:host`. None for a local path.
    pub site: Option<String>,
    /// The push address's server, when it is another one.
    pub push_site: Option<String>,
    pub protocol: String,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RepoRemotes {
    pub path: String,
    pub remotes: Vec<RepoRemote>,
}

/// What checking a connection found.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ConnectionCheck {
    /// `ok`, `auth` (no remembered sign-in works), `unreachable`, or `error`.
    pub status: String,
    /// The repository's default branch, when it answered.
    pub head: Option<String>,
    /// What git said, masked, when it failed.
    pub message: Option<String>,
}

/// One remote as the Manage window shows it.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RemoteDetail {
    pub name: String,
    /// The fetch address as set, with user info masked (`***@`).
    pub url: String,
    /// `https`, `http`, `ssh`, `git`, `local`, or `other`.
    pub protocol: String,
    /// The address holds user info (a name, password, or token) that the mask hides.
    pub user_info: bool,
    /// A separate push address, masked. None when pushing goes to the fetch address.
    pub push_url: Option<String>,
    pub push_protocol: Option<String>,
    /// How many push addresses are set (git pushes to each).
    pub push_urls: u32,
    /// The remote's default branch as last fetched (`origin/HEAD` → `main`).
    pub head: Option<String>,
    /// Its branches here (`refs/remotes/<name>/…`), without `HEAD`.
    pub branches: u32,
    /// Local branches that track it.
    pub tracking: Vec<String>,
    /// Its other settings (`fetch` refspecs, `tagOpt`, `prune`, `proxy`, …), masked, to read only.
    pub settings: Vec<RemoteSetting>,
    /// Every push address, masked, when there are several.
    pub all_push_urls: Vec<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RemoteSetting {
    pub key: String,
    pub value: String,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RemoteDetails {
    pub remotes: Vec<RemoteDetail>,
    /// When something was last fetched here (seconds), if ever.
    #[ts(type = "number | null")]
    pub fetched_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct BranchList {
    pub branches: Vec<BranchInfo>,
    pub remotes: Vec<RemoteInfo>,
}

/// Result of a command that changed the repository.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct OpResult {
    pub status: WorkStatus,
    pub branches: BranchList,
    /// Graph generation. If it differs from what the UI knows, fetch the summary again.
    #[ts(type = "number")]
    pub generation: u64,
    /// What git said (summary of what was fetched or pushed). May be absent.
    pub output: String,
}

/// Result of one Auto Pull round.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AutoPullResult {
    /// Commits brought in by fast-forwarding. 0 when already up to date or held back.
    pub received: u32,
    /// Why nothing was brought in although the remote has new commits, or why nothing was checked. Absent otherwise.
    /// `detached` · `no-upstream` · `in-progress` · `diverged` · `overlap`
    pub held: Option<String>,
    /// With `overlap`: incoming files that are also changed here (in the working folder or unsaved in the app).
    pub files: Vec<String>,
    /// The repository after the round — the fetch alone can move remote branches and change the graph.
    pub result: OpResult,
}

/// One entry in a folder.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DirEntryDto {
    pub name: String,
    /// Path in the working folder, joined with `/`.
    pub path: String,
    pub dir: bool,
    pub symlink: bool,
    /// Ignored by git.
    pub ignored: bool,
    /// The folder is another worktree of the repository: its absolute path, so the UI can offer to open it.
    pub worktree: Option<String>,
    /// The folder holds a repository of its own (and isn't a worktree of this one).
    pub repo: bool,
    /// What kind of repository inside the open folder this folder is, if any: a submodule (checked out or not), a
    /// worktree, or a repository of its own.
    pub nested: Option<crate::nested::NestedKind>,
}

/// Target information for a symbolic link in the working folder.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct LinkInfo {
    /// Raw target stored in the link. `None` when the link cannot be read (such as an untracked WSL link on Windows).
    pub target: Option<String>,
    /// Working-folder path (`/`-separated) the link resolves to, if it stays inside the working folder.
    pub resolved: Option<String>,
    /// Whether the resolved target exists inside the working folder.
    pub exists: bool,
    /// Whether the resolved target is a folder.
    pub dir: bool,
    /// Target file size in bytes when the target is an existing file.
    #[ts(type = "number | null")]
    pub size: Option<u64>,
    /// Why the target cannot be opened here. Empty when it can.
    /// `missing` · `outside` · `loop` · `unreadable-link`
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct MdHeading {
    pub level: u8,
    pub text: String,
    pub id: String,
}

/// Markdown to render. `html` has been sanitized by the core, so it can be inserted as is.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct MdRendered {
    pub html: String,
    pub headings: Vec<MdHeading>,
    pub links: Vec<String>,
    pub token: String,
    /// The file's encoding and line endings, for the bottom bar. `None` for unsaved text.
    pub format: Option<TextFormat>,
}

/// A text file read for editing.
#[derive(Debug, Clone, Default, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TextFile {
    /// Text with line endings normalized to `\n`.
    pub text: String,
    pub encoding: String,
    /// Line ending used when saving: `lf` · `crlf` · `cr` · `mixed`. With `mixed` every unchanged line keeps its own
    /// line ending and new lines take the most common one.
    pub eol: String,
    /// Where `eol` came from: `file` (the file's own line endings) · `editorconfig` · `gitattributes` · `git-config` ·
    /// `default`. Anything but `file` means the file has no line break yet.
    pub eol_source: String,
    /// How many line breaks of each kind the file has.
    pub eol_counts: EolCounts,
    pub bom: bool,
    /// Stamp returned when saving, to check whether the file changed in the meantime.
    pub token: String,
    #[ts(type = "number")]
    pub size: u64,
    /// Why it can't be edited. Empty if it can.
    /// `too-large` · `binary` · `decode` · `encoding`
    pub reason: String,
}

/// Line breaks in a file, by kind. A `\r` or `\n` on its own counts once; `\r\n` counts as `crlf` only.
#[derive(Debug, Clone, Copy, Default, Serialize, TS)]
#[ts(export)]
pub struct EolCounts {
    pub crlf: u32,
    pub lf: u32,
    pub cr: u32,
}

/// One uncommitted line. `line` is the line number in the current text (1-based).
/// `kind` — `add` added line · `mod` modified line · `del` something was deleted after this line (0 means at the top).
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct LineMark {
    pub line: u32,
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct LineMarks {
    /// `tracked` compared · `new` never-committed new file · `binary` · `too-large` · `no-repository` (a plain folder) ·
    /// `nested-repository` (a file of another repository inside this one)
    pub state: String,
    pub marks: Vec<LineMark>,
}

/// Result of replace in files — number of places replaced (to be replaced) per file.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ReplaceCount {
    pub path: String,
    pub count: u32,
}

/// A file skipped without replacing, and why (`binary` · `too-large` · `mixed-eol` · `decode` · `encoding` · `symlink` …).
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ReplaceSkip {
    pub path: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ReplaceResult {
    pub files: Vec<ReplaceCount>,
    pub skipped: Vec<ReplaceSkip>,
    pub total: u32,
}

/// A commit that changed one file.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct FileCommit {
    pub id: String,
    pub author: String,
    /// Unix seconds (author time).
    #[ts(type = "number")]
    pub time: i64,
    pub subject: String,
    /// `A` added · `M` modified · `R` renamed · `D` deleted
    pub status: String,
    /// Path in that commit. For a renamed file it may differ from the current path.
    pub path: String,
    /// For a renaming commit, the path before the rename.
    pub old_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct FileHistory {
    /// Newest first.
    pub commits: Vec<FileCommit>,
    /// There is more.
    pub more: bool,
}

/// Whole text read for wrapped or pretty viewing.
#[derive(Debug, Clone, Default, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TextView {
    pub text: String,
    /// Kind that can be shown pretty — `json` · `yaml` · `xml`. Empty otherwise.
    pub kind: String,
    /// `text` is the indented version. Its lines differ from the original.
    pub formatted: bool,
    /// Why indenting failed (invalid syntax). `text` is then the original.
    pub note: String,
    /// Why the whole text can't be given — `too-large` · `binary`. `text` is then empty.
    pub reason: String,
    /// The file's encoding and line endings, for the bottom bar. `None` for binary files.
    /// For a file too large to view whole, only its beginning is looked at (`partial`).
    pub format: Option<TextFormat>,
}

/// A file's encoding and line endings as found in the file, without reading it for editing.
/// Unlike `TextFile`, nothing decides line endings for a file that has none yet (`eol` is empty), so no git runs.
#[derive(Debug, Clone, Default, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TextFormat {
    pub encoding: String,
    pub bom: bool,
    /// `lf` · `crlf` · `cr` · `mixed`, or empty when there is no line break.
    pub eol: String,
    /// `file` when `eol` is set, empty otherwise. Same meaning as in `TextFile`.
    pub eol_source: String,
    pub eol_counts: EolCounts,
    /// Only the beginning of the file was looked at — it is too large to read whole.
    pub partial: bool,
    /// The file can be opened for editing and saved back without loss.
    pub editable: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct GrepHit {
    pub path: String,
    pub line: u32,
    pub text: String,
}

#[derive(Debug, Clone, Default, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct GrepResult {
    pub hits: Vec<GrepHit>,
    /// Too many, so only the first ones were returned.
    pub truncated: bool,
}

/// One worktree of the open repository.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct WorktreeInfo {
    pub path: String,
    /// Folder name.
    pub name: String,
    /// Short branch name. None when detached.
    pub branch: Option<String>,
    pub head: Option<String>,
    /// The main working folder, or the bare repository itself.
    pub main: bool,
    /// The worktree this session has open.
    pub current: bool,
    pub bare: bool,
    /// Lock reason; empty when locked without one. None when not locked.
    pub locked: Option<String>,
    /// git may prune it: its folder is gone or its link can't be read.
    pub prunable: bool,
    /// For a prunable worktree: its folder, found in `.worktrees/` after the repository was moved. `worktree_repair`
    /// links it up again.
    pub moved_to: Option<String>,
    /// Inside the main worktree's working folder.
    pub nested: bool,
    /// Its `HEAD` is hidden from the graph.
    pub hidden: bool,
    /// Changed files. None for the current worktree (the UI has its status already), a bare one, or a missing folder.
    pub changes: Option<u32>,
}

/// What removing a worktree would lose. Shown in the remove confirmation.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct WorktreeRemovePreview {
    pub path: String,
    pub name: String,
    pub main: bool,
    pub current: bool,
    pub locked: Option<String>,
    /// Short branch name. None when detached.
    pub branch: Option<String>,
    /// Commits only this worktree reaches (on its branch alone, or on its detached `HEAD`).
    pub unique: u32,
    /// Changed files, the first ones only.
    pub changes: Vec<String>,
    pub changes_total: u32,
    /// Ignored files and folders in the worktree, the first ones only.
    pub ignored: Vec<String>,
    pub ignored_total: u32,
    pub token: String,
}

/// What to show in the repository list. Read without opening a session.
#[derive(Debug, Clone, Default, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RepoBadge {
    pub path: String,
    pub name: String,
    /// False if the folder is missing or git can't read it as a repository; `problem` says which.
    pub ok: bool,
    /// Why `ok` is false: `missing` (no such folder), `unsafe-repository` (git won't trust a folder someone else owns),
    /// or `git` (anything else git said, such as not being a repository).
    pub problem: Option<String>,
    /// What git said, for `unsafe-repository` and `git`.
    pub detail: Option<String>,
    /// For `unsafe-repository`: the `git config … safe.directory` command git suggests, for the user to run.
    pub fix: Option<String>,
    /// A bare repository: no working folder, so no changes or ahead/behind, only the branch `HEAD` names.
    pub bare: bool,
    /// Empty for a detached HEAD; `head` then holds the first 8 characters of the commit.
    pub branch: String,
    pub head: String,
    /// Number of changed files (staged, unstaged, untracked, conflicted).
    pub changes: u32,
    pub ahead: u32,
    pub behind: u32,
    /// The main worktree's folder when `path` is a linked worktree, so the list can fold it into that entry.
    pub main: Option<String>,
    /// A folder that is no repository (nor inside one): it opens in folder mode. `ok` is true.
    pub folder: bool,
    /// When the `HEAD` commit was made, in seconds since 1970. `None` with no commits.
    #[ts(type = "number | null")]
    pub last_commit: Option<i64>,
    /// Only what can be read from files was read (branch, `HEAD`, its time): `changes`, `ahead`, and `behind` are 0
    /// because they weren't looked at, which takes a `git status`.
    pub light: bool,
}

/// One line of the operation history.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct OpEntry {
    #[ts(type = "number")]
    pub id: u64,
    /// Unix seconds.
    #[ts(type = "number")]
    pub time: u64,
    pub kind: String,
    pub summary: String,
    /// This operation has been undone.
    pub undone: bool,
    /// Why it can't be undone. Empty if it can.
    /// `discard` · `pushed-out` · `nothing` · `in-progress` · `conflict` · `old-record` · `unsupported`
    pub reason: String,
}

/// The next operation to undo (redo).
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct OpNext {
    #[ts(type = "number")]
    pub id: u64,
    pub kind: String,
    pub summary: String,
    /// Warning to show first. `pushed` — the commit has already been pushed. Empty if none.
    pub warning: String,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct OpHistory {
    /// Newest first.
    pub entries: Vec<OpEntry>,
    pub undo: Option<OpNext>,
    pub redo: Option<OpNext>,
}

/// Result of undo or redo.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct UndoResult {
    pub status: WorkStatus,
    pub branches: BranchList,
    #[ts(type = "number")]
    pub generation: u64,
    /// The operation that was undone (redone).
    pub kind: String,
    pub summary: String,
    pub history: OpHistory,
}

/// Credentials remembered until the app quits. No passwords are included.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RememberedAuth {
    /// `username` · `password` · `passphrase`
    pub kind: String,
    /// URL, `user@host`, or key file path.
    pub target: String,
    pub user: Option<String>,
}

/// The git program the app runs, or why there is none.
#[derive(Debug, Clone, Default, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct GitInfo {
    /// False if git was found nowhere. The UI then shows how to install it.
    pub found: bool,
    pub path: String,
    /// The numeric part of `git version 2.47.1`.
    pub version: String,
    /// `custom` (the path set in settings) · `path` (found on `PATH`) · `common` (a usual install location). Empty if not found.
    pub source: String,
    /// Why the path set in settings couldn't be used. Empty if none was set or it works.
    pub custom_error: String,
    /// `macos` · `windows` · `linux` · … — which install instructions to show.
    pub os: String,
}

/// Events the core sends to the UI.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase", tag = "type")]
#[ts(export)]
pub enum EventDto {
    /// The repository changed externally and the graph was rebuilt.
    #[serde(rename_all = "camelCase")]
    RepoChanged {
        session: u32,
        #[ts(type = "number")]
        generation: u64,
    },
    /// The index or HEAD changed. Time to reread the working-folder status.
    #[serde(rename_all = "camelCase")]
    WorkChanged { session: u32 },
    /// Files or folders came, went, or were renamed in these folders of the working tree — relative to the working
    /// folder, `/`-separated, `""` for the top. Sent quickly and without `git status`, for the explorer to reread them.
    #[serde(rename_all = "camelCase")]
    FilesChanged { session: u32, dirs: Vec<String> },
    /// Another worktree of the repository switched branches, or a worktree was added or removed.
    #[serde(rename_all = "camelCase")]
    WorktreesChanged { session: u32 },
    /// Open files inside repositories within the open folder changed on disk (paths relative to the folder). Those
    /// folders are outside the folder's own watch, so this is the only word of it.
    #[serde(rename_all = "camelCase")]
    OpenFilesChanged { session: u32, paths: Vec<String> },
    /// The `HEAD` or index of these repositories inside the open folder changed (paths relative to the folder): what
    /// they show (branch, number of changes) may have.
    #[serde(rename_all = "camelCase")]
    NestedReposChanged { session: u32, paths: Vec<String> },
    /// Repositories inside the open folder (submodules, other worktrees, repositories of their own) came or went.
    #[serde(rename_all = "camelCase")]
    NestedChanged { session: u32 },
    /// A folder open in folder mode became a repository (`git init` ran in it). Time to open it as one.
    #[serde(rename_all = "camelCase")]
    FolderBecameRepo { session: u32 },
    /// git is asking for a password. Show a dialog, then reply with `auth_answer` or `auth_cancel`.
    #[serde(rename_all = "camelCase")]
    AuthPrompt {
        id: u32,
        /// `username` (password is collected too) · `password` · `passphrase` · `confirm` · `other`
        kind: String,
        /// Exactly what git or ssh said.
        text: String,
        target: String,
        user: Option<String>,
    },
    /// Progress of fetch, pull, or push.
    #[serde(rename_all = "camelCase")]
    JobProgress {
        session: u32,
        /// Stage name such as `Receiving objects`. Verbatim from git.
        phase: String,
        /// 0–100. None if unknown.
        percent: Option<u8>,
    },
    /// A remote repository being browsed started (`active`) or ended fetching file contents a read needs. One event of
    /// each per fetch, so several at once are counted.
    #[serde(rename_all = "camelCase")]
    BrowseFetching { session: u32, active: bool },
}

/// Unsaved edits of a file kept between runs (see `drafts`).
#[derive(Debug, Clone, Default, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Draft {
    pub path: String,
    /// The edited text, line endings as `\n` (as the editor holds it).
    pub text: String,
    /// Stamp of the file when editing started. If the file's stamp differs now, it changed outside meanwhile.
    pub base: String,
    pub encoding: String,
    pub eol: String,
    pub bom: bool,
    /// Line-ending conversion waiting for the save. Empty if none.
    pub convert: String,
    /// When it was kept, in milliseconds since 1970.
    #[ts(type = "number")]
    pub saved_at: u64,
}

/// Result of keeping a draft.
#[derive(Debug, Clone, Default, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DraftSaved {
    /// Older drafts removed to stay under the size limit.
    pub evicted: u32,
}

/// Space the drafts of every repository take.
#[derive(Debug, Clone, Default, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DraftUsage {
    #[ts(type = "number")]
    pub bytes: u64,
    pub count: u32,
    #[ts(type = "number")]
    pub limit: u64,
}

/// What making a folder a git repository would involve (`init_preview`).
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct InitPreview {
    pub path: String,
    /// git can be run.
    pub git: bool,
    /// git takes `init -b` (2.28 and later).
    pub git_supports_b: bool,
    /// `init.defaultBranch`, or `main`.
    pub default_branch: String,
    /// Who commits will be by, as git is set up now.
    pub identity: InitIdentity,
    /// The working folder of a repository above this folder, if any.
    pub inside_repo: Option<String>,
    /// The folder is a repository already: there is nothing to make, only to open.
    pub already_repo: bool,
    /// Files a first commit would take (those `.gitignore` doesn't exclude already).
    pub files: InitFiles,
    pub gitignore_exists: bool,
    /// `.gitignore` templates suggested for what the folder holds (`os` always).
    pub templates: Vec<String>,
    /// Files that are better kept out, not ignored yet.
    pub risky: Vec<InitRisky>,
    /// `home` · `root` · `system` · `inside-repo` · `many-files` · `sync-folder` · `nested-repos`
    pub warnings: Vec<String>,
    /// Whether the first commit is suggested: no risky files, not too many, and something to commit.
    pub first_commit: bool,
    /// Folders inside holding repositories of their own (relative paths). The new repository won't take their files;
    /// the dialog offers to add them to `.gitignore`.
    pub nested: Vec<String>,
}

/// Who commits are by. `global`: when given to `repo_init`, kept in the user's git settings for every repository.
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct InitIdentity {
    pub name: Option<String>,
    pub email: Option<String>,
    #[serde(default)]
    pub global: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct InitFiles {
    pub count: u32,
    #[ts(type = "number")]
    pub bytes: u64,
    /// There were too many to count them all.
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct InitRisky {
    pub path: String,
    /// `secret` (keys, passwords, `.env`) · `large`
    pub reason: String,
    #[ts(type = "number")]
    pub size: u64,
}

/// Result of `repo_init`. The repository exists even when a later step failed.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct InitResult {
    pub path: String,
    /// The first commit was made.
    pub committed: bool,
    /// `gitignore` · `identity` · `remote` · `commit`
    pub failed_step: Option<String>,
    pub message: Option<String>,
}
