// Everything exchanged with the core lives only in this file. The screen doesn't know whether it's the app (Tauri) or a browser.
//
// The app calls the command dispatch via the `rpc` command, the browser via the dev bridge (`just bridge`) —
// the same entry point. Types are the ones generated from Rust (`bindings/`), used as is.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type { CommitDto } from "./bindings/CommitDto";
import type { CommitFiles } from "./bindings/CommitFiles";
import type { DiffTokens } from "./bindings/DiffTokens";
import type { EventDto } from "./bindings/EventDto";
import type { FileDiffDto } from "./bindings/FileDiffDto";
import type { FileInfo } from "./bindings/FileInfo";
import type { FileKey } from "./bindings/FileKey";
import type { FileLines } from "./bindings/FileLines";
import type { FileSearch } from "./bindings/FileSearch";
import type { Filter } from "./bindings/Filter";
import type { Rows } from "./bindings/Rows";
import type { SearchResult } from "./bindings/SearchResult";
import type { Summary } from "./bindings/Summary";
import type { BrowseCopy } from "./bindings/BrowseCopy";
import type { TreeEntry } from "./bindings/TreeEntry";
import type { BranchList } from "./bindings/BranchList";
import type { RemoteDetails } from "./bindings/RemoteDetails";
import type { RepoRemotes } from "./bindings/RepoRemotes";
import type { ConnectionCheck } from "./bindings/ConnectionCheck";
import type { CommitResult } from "./bindings/CommitResult";
import type { ConflictFile } from "./bindings/ConflictFile";
import type { MergePreview } from "./bindings/MergePreview";
import type { OpHistory } from "./bindings/OpHistory";
import type { DirEntryDto } from "./bindings/DirEntryDto";
import type { NestedRepo } from "./bindings/NestedRepo";
import type { LinkInfo } from "./bindings/LinkInfo";
import type { FileCommit } from "./bindings/FileCommit";
import type { FileHistory } from "./bindings/FileHistory";
import type { GrepResult } from "./bindings/GrepResult";
import type { MdRendered } from "./bindings/MdRendered";
import type { TextFile } from "./bindings/TextFile";
import type { TextFormat } from "./bindings/TextFormat";
import type { TextView } from "./bindings/TextView";
import type { Draft } from "./bindings/Draft";
import type { DraftSaved } from "./bindings/DraftSaved";
import type { DraftUsage } from "./bindings/DraftUsage";
import type { OpResult } from "./bindings/OpResult";
import type { AutoPullResult } from "./bindings/AutoPullResult";
import type { RepoBadge } from "./bindings/RepoBadge";
import type { InitIdentity } from "./bindings/InitIdentity";
import type { InitPreview } from "./bindings/InitPreview";
import type { InitResult } from "./bindings/InitResult";
import type { ReplaceResult } from "./bindings/ReplaceResult";
import type { LineMark } from "./bindings/LineMark";
import type { LineMarks } from "./bindings/LineMarks";
import type { UndoResult } from "./bindings/UndoResult";
import type { RememberedAuth } from "./bindings/RememberedAuth";
import type { WorkStatus } from "./bindings/WorkStatus";
import type { GitInfo } from "./bindings/GitInfo";
import type { WorktreeInfo } from "./bindings/WorktreeInfo";
import type { WorktreeRemovePreview } from "./bindings/WorktreeRemovePreview";
import type { PatchInfo } from "./bindings/PatchInfo";
import type { PatchText } from "./bindings/PatchText";

export type { BinaryDetail } from "./bindings/BinaryDetail";
export type { RemoteDetail } from "./bindings/RemoteDetail";
export type { RemoteDetails, RepoRemotes, ConnectionCheck };
export type { PatchInfo, PatchText };
/** What a patch is made of: a commit (or one of its files), or changes not committed yet (all, or some files). */
export type PatchOf = { kind: "commit"; id: string; path?: string } | { kind: "work"; staged: boolean; paths?: string[] };
/** Where a patch to apply comes from. */
export type PatchSource = { text: string } | { file: string };
/** `work`: the working folder. `index`: the working folder and staged. `commit`: as commits (`git am`). */
export type PatchTarget = "work" | "index" | "commit";
export type { BinaryInfo } from "./bindings/BinaryInfo";
export type { FontInfo } from "./bindings/FontInfo";
export type { InitPreview } from "./bindings/InitPreview";
export type { InitResult } from "./bindings/InitResult";
export type { BrowseCopy, TreeEntry };
export type { CommitDto, CommitFiles, DiffTokens, EventDto, FileDiffDto, FileInfo, FileKey, FileLines, FileSearch, Filter, Rows, SearchResult, Summary };
export type { DiffHunk } from "./bindings/DiffHunk";
export type { DiffLine } from "./bindings/DiffLine";
export type { FileChangeDto } from "./bindings/FileChangeDto";
export type { RefDto } from "./bindings/RefDto";
export type { Row } from "./bindings/Row";
export type { WorkEntry } from "./bindings/WorkEntry";
export type { BranchInfo } from "./bindings/BranchInfo";
export type { ConflictSegment } from "./bindings/ConflictSegment";
export type { RepoState } from "./bindings/RepoState";
export type { GitInfo, WorktreeInfo, WorktreeRemovePreview };
export type { NestedRepo };
export type { BranchList, CommitResult, ConflictFile, MergePreview, DirEntryDto, FileCommit, FileHistory, GrepResult, LinkInfo, MdRendered, OpHistory, OpResult, RememberedAuth, LineMark, LineMarks, RepoBadge, ReplaceResult, Draft, DraftUsage, TextFile, TextFormat, TextView, UndoResult, WorkStatus };

export type ConflictPick = "ours" | "theirs" | "both" | "both-theirs-first" | "base" | "text";

/** Identifies whose diff a working-change diff is. Matches the core's name (`work.rs`). */
export const workOwner = (staged: boolean) => (staged ? "work:staged" : "work:unstaged");

export const isTauri = "__TAURI_INTERNALS__" in window;

export class ApiError extends Error {
  constructor(
    /** `bad-request` · `not-found` · `stale` · `git` · `bridge` */
    public code: string,
    message: string,
  ) {
    super(message);
  }
}

/** Whether a response can be dropped because the graph changed in the meantime. */
export const isStale = (e: unknown) => e instanceof ApiError && e.code === "stale";

/// Calls an app command of its own (not through `rpc`), turning its `{ code, message }` failure into an `ApiError` too.
async function command<T>(name: string, args: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(name, args);
  } catch (e) {
    const err = e as { code?: string; message?: string };
    throw new ApiError(err.code ?? "io", err.message ?? String(e));
  }
}

async function rpc<T>(command: string, args: Record<string, unknown>): Promise<T> {
  if (isTauri) {
    try {
      return await invoke<T>("rpc", { command, args });
    } catch (e) {
      const err = e as { code?: string; message?: string };
      throw new ApiError(err.code ?? "git", err.message ?? String(e));
    }
  }
  let response: Response;
  try {
    response = await fetch(`/rpc/${command}`, {
      method: "POST",
      headers: { "content-type": "application/json", "x-ctxcairn-dev": "1" },
      body: JSON.stringify(args),
    });
  } catch {
    throw new ApiError("bridge", "Cannot reach the dev bridge. Is `just bridge` running?");
  }
  const body = await response.json().catch(() => null);
  if (!body) throw new ApiError("bridge", `The dev bridge answered ${response.status}. Is \`just bridge\` running?`);
  if (body.error) throw new ApiError(body.error.code, body.error.message);
  return body.ok as T;
}

export const api = {
  gitLocate: (path: string) => rpc<GitInfo>("git_locate", { path }),
  /** Shows the file in the system's file manager. Only in the app; a browser can't. */
  reveal: (session: number, path: string) => command<void>("reveal", { session, path }),
  /** Opens the file with the system's default program for its type. Only in the app. Fails with `risky` for a file that
   *  could run as a program unless `confirmed`, so the caller can ask first. */
  openDefault: (session: number, path: string, confirmed = false) => command<void>("open_default", { session, path, confirmed }),
  /// Fails with `not-found` when the file isn't in the working folder (any more).
  localPath: (session: number, path: string) => rpc<string>("local_path", { session, path }),
  /** The working-folder path of a file given by its path on this computer, or null if it isn't in the working folder. */
  pathInside: (session: number, path: string) => rpc<string | null>("path_inside", { session, path }),
  initialRepo: () => (isTauri ? invoke<string | null>("initial_repo") : Promise.resolve(null)),
  /** Preview app only: the name of the file this window shows, or null for a window without one. Fails if it couldn't be opened. */
  previewFile: () => command<{ name: string; mainApp: boolean } | null>("preview_file", {}),
  /** Preview app only: when this window's file was last written and its size, as one opaque text. Null once it is gone. */
  previewStamp: () => command<string | null>("preview_stamp", {}),
  /** Preview app only: asks for files with the system's dialog and opens each in its own window. */
  previewPick: () => command<void>("preview_pick", {}),
  /** Preview app only: opens this window's file in the main app. Fails with `no-app` when that isn't found. */
  previewOpenMain: () => command<void>("preview_open_main", {}),
  /** Leaves the look settings for the preview app. */
  shareLook: (look: Record<string, unknown>) => (isTauri ? command<void>("share_look", { look }) : Promise.resolve()),
  /** A file the system asked the app to open, once. */
  fileToOpen: () => (isTauri ? invoke<string | null>("file_to_open") : Promise.resolve(null)),
  /** Opens a repository, or a folder git doesn't manage (folder mode). `asFolder` opens the folder alone even inside a repository. */
  openRepo: (path: string, asFolder = false) => rpc<Summary>("open_repo", { path, asFolder }),
  /** For a folder session: whether `git init` has run in it since. */
  checkRepo: (session: number) => rpc<boolean>("check_repo", { session }),
  /** What making the folder a Git repository would involve. Needs no session. */
  initPreview: (path: string) => rpc<InitPreview>("init_preview", { path }),
  repoInit: (input: {
    path: string;
    branch: string;
    templates: string[];
    ignore: string[];
    identity: InitIdentity | null;
    firstCommit: { message: string } | null;
    remote: string | null;
  }) => rpc<InitResult>("repo_init", input),
  folderCreate: (parent: string, name: string) => rpc<{ path: string }>("folder_create", { parent, name }),
  /// `inside`: repositories found inside the open folder, not ones the user added — their config runs no programs.
  repoBadges: (paths: string[], inside = false) => rpc<RepoBadge[]>("repo_badges", { paths, inside }),
  /// Badges read from files only: branch, commit, and its time, without counting changes (`light`).
  repoHeads: (paths: string[]) => rpc<RepoBadge[]>("repo_heads", { paths }),
  repoScan: (dir: string) => rpc<string[]>("repo_scan", { dir }),
  /// Repositories inside a folder that isn't open, relative to it (`/`-separated). Each isn't looked into.
  nestedScan: (dir: string) => rpc<string[]>("nested_scan", { dir }),
  repoClone: (url: string, dir: string) => rpc<string>("repo_clone", { url, dir }),
  repoCloneCancel: () => rpc<boolean>("repo_clone_cancel", {}),
  /** Makes (or finds) the cache copy of a remote repository to browse; returns its path for `openRepo`. */
  browseOpen: (url: string) => rpc<string>("browse_open", { url }),
  browseList: () => rpc<BrowseCopy[]>("browse_list", {}),
  browseRemove: (dir: string) => rpc<boolean>("browse_remove", { dir }),
  browseFetch: (session: number, deepen: boolean) => rpc<Summary>("browse_fetch", { session, deepen }),
  treeList: (session: number, commit: string, dir: string) => rpc<TreeEntry[]>("tree_list", { session, commit, dir }),
  closeRepo: (session: number) => rpc<null>("close_repo", { session }),
  summary: (session: number) => rpc<Summary>("summary", { session }),
  setView: (session: number, hidden: string[], filter: Filter) => rpc<Summary>("set_view", { session, hidden, filter }),
  graphRows: (session: number, generation: number, offset: number, limit: number) =>
    rpc<Rows>("graph_rows", { session, generation, offset, limit }),
  search: (session: number, generation: number, query: string) =>
    rpc<SearchResult>("search", { session, generation, query, offset: -new Date().getTimezoneOffset() }),
  locate: (session: number, ids: string[]) => rpc<{ generation: number; rows: (number | null)[] }>("locate", { session, ids }),
  commitDetail: (session: number, id: string) => rpc<CommitDto>("commit_detail", { session, id }),
  commitFiles: (session: number, id: string) => rpc<CommitFiles>("commit_files", { session, id }),
  fileDiff: (session: number, id: string, path: string, context: number, force: boolean) =>
    rpc<FileDiffDto>("file_diff", { session, id, path, context, force }),
  diffTokens: (session: number, id: string, path: string, context: number) =>
    rpc<DiffTokens>("diff_tokens", { session, id, path, context }),
  fileOpen: (session: number, file: FileKey) => rpc<FileInfo>("file_open", { session, file }),
  fileLines: (session: number, file: FileKey, start: number, count: number) =>
    rpc<FileLines>("file_lines", { session, file, start, count }),
  fileTokens: (session: number, file: FileKey, start: number, count: number) =>
    rpc<{ start: number; tokens: number[][] }>("file_tokens", { session, file, start, count }),
  fileSearch: (session: number, file: FileKey, query: string) => rpc<FileSearch>("file_search", { session, file, query }),
  status: (session: number) => rpc<WorkStatus>("status", { session }),
  setLanguages: (tags: string[]) => rpc<null>("set_languages", { tags }),
  setWorkWatch: (session: number, enabled: boolean) => rpc<boolean>("set_work_watch", { session, enabled }),
  workDiff: (session: number, path: string, staged: boolean, context: number, force: boolean) =>
    rpc<FileDiffDto>("work_diff", { session, path, staged, context, force }),
  textDiff: (session: number, input: { path: string; text: string; encoding: string; context: number; force: boolean }) =>
    rpc<FileDiffDto>("text_diff", { session, ...input }),
  stage: (session: number, paths: string[]) => rpc<WorkStatus>("stage", { session, paths }),
  unstage: (session: number, paths: string[]) => rpc<WorkStatus>("unstage", { session, paths }),
  /// Every change, including those past the list's limit (conflicts excepted).
  stageAll: (session: number) => rpc<WorkStatus>("stage", { session, all: true }),
  unstageAll: (session: number) => rpc<WorkStatus>("unstage", { session, all: true }),
  discardPreview: (session: number, paths: string[]) => rpc<string>("discard_preview", { session, paths }),
  discard: (session: number, paths: string[], token: string) => rpc<WorkStatus>("discard", { session, paths, token }),
  /// Adds a repository of its own inside this one (an untracked `path/`) to the top `.gitignore`.
  ignoreNested: (session: number, path: string) => rpc<WorkStatus>("ignore_nested", { session, path }),
  applyLines: (
    session: number,
    path: string,
    action: "stage" | "unstage" | "discard",
    context: number,
    token: string,
    lines: [number, number][],
  ) => rpc<WorkStatus>("apply_lines", { session, path, action, context, token, lines }),
  commit: (session: number, message: string, amend: boolean) => rpc<CommitResult>("commit", { session, message, amend }),
  branches: (session: number) => rpc<BranchList>("branches", { session }),
  worktrees: (session: number) => rpc<WorktreeInfo[]>("worktrees", { session }),
  worktreeSuggest: (session: number, branch: string, location: "inside" | "sibling", base?: string) =>
    rpc<string>("worktree_suggest", { session, branch, location, base }),
  worktreeAdd: (session: number, add: { path: string; branch?: string; newBranch?: string; start?: string; detach?: boolean; track?: boolean }) =>
    rpc<string>("worktree_add", { session, ...add }),
  worktreeRemovePreview: (session: number, path: string) => rpc<WorktreeRemovePreview>("worktree_remove_preview", { session, path }),
  worktreeRemove: (session: number, path: string, force: boolean, deleteBranch: boolean, token: string) =>
    rpc<WorktreeInfo[]>("worktree_remove", { session, path, force, deleteBranch, token }),
  /** What `git worktree prune` would forget (dry run) or forgot, one line per worktree. */
  worktreePrune: (session: number, dryRun: boolean) => rpc<string[]>("worktree_prune", { session, dryRun }),
  worktreeLock: (session: number, path: string, lock: boolean, reason?: string) =>
    rpc<WorktreeInfo[]>("worktree_lock", { session, path, lock, reason }),
  /** Links up a worktree found in `.worktrees/` after the repository was moved. */
  worktreeRepair: (session: number, path: string) => rpc<WorktreeInfo[]>("worktree_repair", { session, path }),
  branchCreate: (session: number, name: string, at: string | null, doSwitch: boolean) =>
    rpc<OpResult>("branch_create", { session, name, at, switch: doSwitch }),
  branchSwitch: (session: number, name: string) => rpc<OpResult>("branch_switch", { session, name }),
  branchDelete: (session: number, name: string, force: boolean) => rpc<OpResult>("branch_delete", { session, name, force }),
  branchRename: (session: number, name: string, to: string) => rpc<OpResult>("branch_rename", { session, name, to }),
  fetch: (session: number) => rpc<OpResult>("fetch", { session, remote: null, prune: true }),
  /** Fetch from one remote only. */
  fetchRemote: (session: number, remote: string) => rpc<OpResult>("fetch", { session, remote, prune: true }),
  /** The remotes of each repository (no session), to gather the servers they reach. */
  repoRemotes: (paths: string[]) => rpc<RepoRemotes[]>("repo_remotes", { paths }),
  /** Asks the server behind a repository's remote for its default branch, with remembered sign-ins only. */
  connectionCheck: (path: string, remote: string) => rpc<ConnectionCheck>("connection_check", { path, remote }),
  remoteList: (session: number) => rpc<RemoteDetails>("remote_list", { session }),
  remoteAdd: (session: number, name: string, url: string) => rpc<OpResult>("remote_add", { session, name, url }),
  remoteRename: (session: number, name: string, to: string) => rpc<OpResult>("remote_rename", { session, name, to }),
  /** `push` with an empty `url`: the separate push address goes. A `***@` left in `url` keeps the hidden user info. */
  remoteSetUrl: (session: number, name: string, url: string, push: boolean) => rpc<OpResult>("remote_set_url", { session, name, url, push }),
  remoteRemove: (session: number, name: string) => rpc<OpResult>("remote_remove", { session, name }),
  /** Points `<remote>/HEAD` at the default branch the server names now. */
  remoteSetHead: (session: number, name: string) => rpc<OpResult>("remote_set_head", { session, name }),
  /** `upstream` as `origin/main`, or null to stop tracking. */
  branchSetUpstream: (session: number, branch: string, upstream: string | null) => rpc<OpResult>("branch_set_upstream", { session, branch, upstream }),
  remoteRefDelete: (session: number, remote: string, name: string, tag: boolean) => rpc<OpResult>("remote_ref_delete", { session, remote, name, tag }),
  pushTo: (session: number, remote: string, name: string, tag: boolean, upstream: boolean) => rpc<OpResult>("push_to", { session, remote, name, tag, upstream }),
  pull: (session: number, mode: "merge" | "rebase" | null) => rpc<OpResult>("pull", { session, mode }),
  /** One Auto Pull round: quiet fetch, then fast-forward if nothing here is in the way. `unsaved` lists files with unsaved edits. */
  autoFetch: (session: number) => rpc<AutoPullResult | [string, string]>("auto_pull", { session, prepare: true }),
  autoPull: (session: number, fetched: [string, string], unsaved: string[]) => rpc<AutoPullResult>("auto_pull", { session, fetched, unsaved }),
  push: (session: number, remote: string | null) => rpc<OpResult>("push", { session, remote }),
  cancelJob: (session: number) => rpc<boolean>("cancel_job", { session }),
  authAnswer: (id: number, value: string, password: string | null, remember: boolean) =>
    rpc<boolean>("auth_answer", { id, value, password, remember }),
  authCancel: (id: number) => rpc<boolean>("auth_cancel", { id }),
  authList: () => rpc<RememberedAuth[]>("auth_list", {}),
  authForget: (target: string | null) => rpc<null>("auth_forget", { target }),
  authResetRemote: (session: number, remote: string) => rpc<boolean>("auth_reset_remote", { session, remote }),
  mergePreview: (session: number, name: string) => rpc<MergePreview>("merge_preview", { session, name }),
  merge: (session: number, name: string) => rpc<OpResult>("merge", { session, name }),
  rebase: (session: number, name: string) => rpc<OpResult>("rebase", { session, name }),
  dirList: (session: number, path: string) => rpc<{ entries: DirEntryDto[]; truncated: boolean }>("dir_list", { session, path }),
  /// Repositories inside the open folder: submodules, other worktrees, and repositories of their own.
  nestedList: (session: number) => rpc<NestedRepo[]>("nested_list", { session }),
  /** Checks out a submodule recorded but not checked out (`git submodule update --init`, that one alone). */
  submoduleUpdate: (session: number, path: string) => rpc<OpResult>("submodule_update", { session, path }),
  /** Reports `nestedReposChanged` when `HEAD` or the index of these repositories inside changes. `[]` stops. */
  watchNestedHeads: (session: number, paths: string[]) => rpc<null>("watch_nested_heads", { session, paths }),
  /** File names of the repository inside at `repo`, each starting with `repo/`. */
  nestedFileNames: (session: number, repo: string) => rpc<{ names: string[]; truncated: boolean }>("nested_file_names", { session, repo }),
  /// Watches these open files where they are inside repositories within the folder (outside its own watch).
  watchOpenFiles: (session: number, paths: string[]) => rpc<null>("watch_open_files", { session, paths }),
  linkInfo: (session: number, path: string) => rpc<LinkInfo | null>("link_info", { session, path }),
  mdRender: (session: number, path: string) => rpc<MdRendered>("md_render", { session, path }),
  mdPreview: (session: number, text: string, html = false) => rpc<MdRendered>("md_preview", { session, text, html }),
  /** Renders a Markdown or HTML file as kept in a commit (a remote repository being browsed has no working folder). */
  mdRenderAt: (session: number, commit: string, path: string) => rpc<MdRendered>("md_render_at", { session, file: { commit, path, encoding: null } }),
  textView: (session: number, path: string, pretty: boolean, text?: string) => rpc<TextView>("text_view", { session, path, pretty, ...(text !== undefined ? { text } : {}) }),
  textRead: (session: number, path: string) => rpc<TextFile>("text_read", { session, path }),
  textWrite: (session: number, input: { path: string; text: string; encoding: string; eol: string; bom: boolean; token: string; force?: boolean }) =>
    rpc<{ token: string; size: number }>("text_write", { session, ...input }),
  documentPath: (session: number, path: string) => rpc<string | null>("document_path", { session, path }),
  fileNames: (session: number) => rpc<{ names: string[]; truncated: boolean }>("file_names", { session }),
  /** `nested`: the repositories inside are searched too, each by its own rules. */
  findInFiles: (session: number, query: string, caseSensitive: boolean, nested = false) => rpc<GrepResult>("find_in_files", { session, query, caseSensitive, nested }),
  fileHistory: (session: number, path: string, skip: number) => rpc<FileHistory>("file_history", { session, path, skip }),
  lineMarks: (session: number, input: { path: string; text: string | null; encoding: string }) => rpc<LineMarks>("line_marks", { session, ...input }),
  replaceInFiles: (session: number, input: { query: string; replacement: string; caseSensitive: boolean; paths: string[]; dryRun: boolean }) =>
    rpc<ReplaceResult>("replace_in_files", { session, ...input }),
  backlinks: (session: number, path: string) => rpc<GrepResult>("backlinks", { session, path }),
  fileCreate: (session: number, path: string, dir: boolean) => rpc<null>("file_create", { session, path, dir }),
  fileRename: (session: number, from: string, to: string) => rpc<null>("file_rename", { session, from, to }),
  fileDelete: (session: number, path: string) => rpc<null>("file_delete", { session, path }),
  draftSave: (
    session: number,
    input: { path: string; text: string; base: string; encoding: string; eol: string; bom: boolean; convert?: string; keep: string[] },
  ) => rpc<DraftSaved>("draft_save", { session, ...input }),
  draftRead: (session: number, path: string) => rpc<Draft | null>("draft_read", { session, path }),
  draftDrop: (session: number, path: string) => rpc<null>("draft_drop", { session, path }),
  draftPaths: (session: number) => rpc<string[]>("draft_paths", { session }),
  draftUsage: () => rpc<DraftUsage>("draft_usage", {}),
  draftClear: () => rpc<null>("draft_clear", {}),
  openExternal: (session: number, url: string) => rpc<null>("open_external", { session, url }),
  /** Opens a web address in the browser. Needs no repository. */
  openUrl: (url: string) => rpc<null>("open_external", { url }),
  opHistory: (session: number) => rpc<OpHistory>("op_history", { session }),
  opUndo: (session: number) => rpc<UndoResult>("op_undo", { session }),
  opRedo: (session: number) => rpc<UndoResult>("op_redo", { session }),
  opContinue: (session: number) => rpc<OpResult>("op_continue", { session }),
  opSkip: (session: number) => rpc<OpResult>("op_skip", { session }),
  opAbort: (session: number) => rpc<OpResult>("op_abort", { session }),
  conflictFile: (session: number, path: string) => rpc<ConflictFile>("conflict_file", { session, path }),
  conflictResolve: (session: number, path: string, token: string, choices: { pick: ConflictPick; text: string }[]) =>
    rpc<OpResult>("conflict_resolve", { session, path, token, choices }),
  conflictSide: (session: number, path: string, side: "ours" | "theirs") => rpc<OpResult>("conflict_side", { session, path, side }),
  /** The newest commit both HEAD and `id` come from, or null if none has been read. */
  mergeBase: (session: number, id: string) => rpc<string | null>("merge_base", { session, id }),
  /** The nearest commit along `id`'s line where history parts, older or newer. Null when there is none. */
  fork: (session: number, id: string, older: boolean) => rpc<string | null>("fork", { session, id, older }),
  mergeNav: (session: number, id: string, older: boolean) => rpc<string | null>("merge_nav", { session, id, older }),
  patchText: (session: number, of: PatchOf) => rpc<PatchText>("patch_text", { session, of }),
  patchSave: (session: number, of: PatchOf, to: string) => rpc<null>("patch_save", { session, of, to }),
  patchInspect: (session: number, source: PatchSource) => rpc<PatchInfo>("patch_inspect", { session, source }),
  patchApply: (session: number, source: PatchSource, to: PatchTarget, token: string) => rpc<WorkStatus>("patch_apply", { session, source, to, token }),
};

/** Folder picker dialog. Browsers don't have one, so the path is typed in. */
export async function pickFolder(): Promise<string | null> {
  if (!isTauri) return null;
  const { open } = await import("@tauri-apps/plugin-dialog");
  const picked = await open({ directory: true, multiple: false });
  return typeof picked === "string" ? picked : null;
}

/** File picker dialog. Browsers don't have one, so the path is typed in. */
export async function pickFile(): Promise<string | null> {
  if (!isTauri) return null;
  const { open } = await import("@tauri-apps/plugin-dialog");
  const picked = await open({ directory: false, multiple: false });
  return typeof picked === "string" ? picked : null;
}

/** A patch file to open. Browsers don't have a picker, so the path is typed in. */
export async function pickPatch(): Promise<string | null> {
  if (!isTauri) return window.prompt("Patch file path")?.trim() || null;
  const { open } = await import("@tauri-apps/plugin-dialog");
  const picked = await open({ directory: false, multiple: false, filters: PATCH_FILTERS });
  return typeof picked === "string" ? picked : null;
}

/** Where to save a patch, suggesting `name`. Browsers don't have a picker, so the path is typed in. */
export async function pickPatchSave(name: string): Promise<string | null> {
  if (!isTauri) return window.prompt("Save patch as (full path)", name)?.trim() || null;
  const { save } = await import("@tauri-apps/plugin-dialog");
  const picked = await save({ defaultPath: name, filters: PATCH_FILTERS });
  return picked ?? null;
}

const PATCH_FILTERS = [{ name: "Patch", extensions: ["patch", "diff"] }];

/** Files dropped on the window, by path. Browsers give no paths, so there it is never called. */
export function onFileDrop(handler: (paths: string[]) => void): () => void {
  if (!isTauri) return () => {};
  const stop = import("@tauri-apps/api/webview").then(({ getCurrentWebview }) =>
    getCurrentWebview().onDragDropEvent((e) => {
      if (e.payload.type === "drop") handler(e.payload.paths);
    }),
  );
  return () => void stop.then((unlisten) => unlisten());
}

/** "Close Tab" in the Mac app menu was clicked, or its shortcut (⌘W) pressed. */
export function onCloseTab(handler: () => void): () => void {
  if (!isTauri) return () => {};
  const unlisten = listen("close-tab", () => handler());
  return () => void unlisten.then((stop) => stop());
}

/** Desktop close requests can wait for storage and be cancelled. Browser pagehide is best effort. */
export function beforeClose(handler: () => Promise<boolean>, onHide: () => void): () => void {
  if (!isTauri) {
    window.addEventListener("pagehide", onHide);
    return () => window.removeEventListener("pagehide", onHide);
  }
  let closing = false;
  const unlisten = getCurrentWindow().onCloseRequested(async (event) => {
    if (closing) return event.preventDefault();
    closing = true;
    if (!(await handler().catch(() => false))) {
      event.preventDefault();
      closing = false;
    }
  });
  return () => void unlisten.then((stop) => stop());
}

/** "Settings…" in the Mac app menu was clicked, or its shortcut (⌘,) pressed. Browsers have no menu. */
export function onOpenSettings(handler: () => void): () => void {
  if (!isTauri) return () => {};
  const unlisten = listen("open-settings", () => handler());
  return () => void unlisten.then((stop) => stop());
}

/** The system asked the running app to open a file: take it with `api.fileToOpen`. */
export function onOpenFile(handler: () => void): () => void {
  if (!isTauri) return () => {};
  const unlisten = listen("open-file", () => handler());
  return () => void unlisten.then((stop) => stop());
}

/** Requests the desktop window to close (runs through `beforeClose` so unsaved edits are flushed). */
export function closeWindow() {
  if (!isTauri) return;
  void getCurrentWindow()
    .close()
    .catch(() => {});
}

/** Localizes the text of items we added to the app menu to the UI language. Keys are menu item ids. */
export function setMenuText(texts: Record<string, string>) {
  if (isTauri) void invoke("set_menu_text", { texts }).catch(() => {});
}

/** Listens for events from the core. Calling the returned function stops listening. */
export function onEvent(handler: (event: EventDto) => void): () => void {
  if (isTauri) {
    const unlisten = listen<EventDto>("ctxcairn-event", (e) => handler(e.payload));
    return () => void unlisten.then((stop) => stop());
  }
  // The bridge has no push channel, so it polls every second, waiting for each request before scheduling the next.
  let next = -1;
  let stopped = false;
  let timer: number | undefined;
  const poll = async () => {
    try {
      const response = await fetch(`/events?after=${Math.max(next, 0)}`, { headers: { "x-ctxcairn-dev": "1" } });
      const body = await response.json();
      if (stopped) return;
      // The first time only syncs the number — events from before this screen appeared belong to someone else.
      if (next >= 0) for (const event of body.events as EventDto[]) handler(event);
      next = body.next;
    } catch {
      // If the bridge is down, quietly retry.
    } finally {
      if (!stopped) timer = window.setTimeout(poll, 1000);
    }
  };
  timer = window.setTimeout(poll, 1000);
  return () => {
    stopped = true;
    window.clearTimeout(timer);
  };
}
