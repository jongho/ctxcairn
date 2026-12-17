// Edit mode — pick files from the working-folder tree to view and edit.
//
// Left is the file tree (or find in folder), center is open files (tabs), right is the outline and the list of documents
// pointing to this one. Markdown opens rendered first; the editor appears only after pressing "Edit".
// The core does the computing — reading folders, Markdown → HTML (sanitized), reading and saving, search. This only displays it.

import { composing } from "../ime";
import { defaultKeymap, history, historyKeymap, indentWithTab } from "@codemirror/commands";
import { markdown } from "@codemirror/lang-markdown";
import { foldGutter, foldKeymap, HighlightStyle, LanguageDescription, syntaxHighlighting } from "@codemirror/language";
import { languages } from "@codemirror/language-data";
import { openSearchPanel, search, searchKeymap } from "@codemirror/search";
import { EditorSelection, EditorState, type Extension, type Text as Doc } from "@codemirror/state";
import { drawSelection, EditorView, highlightActiveLine, keymap, lineNumbers } from "@codemirror/view";
import { tags } from "@lezer/highlight";
import { batch, createEffect, createMemo, createResource, createSignal, For, on, onCleanup, onMount, Show } from "solid-js";
import { createStore, reconcile } from "solid-js/store";
import { ApiError, api, isTauri, type DirEntryDto, type Draft, type GrepResult, type LineMark, type LinkInfo, type MdRendered, type NestedRepo, type ReplaceResult, type TextFile, type TextFormat, type TextView, type WorkStatus } from "../api";
import { contentLang, formatBytes, type MessageKey, t } from "../i18n";
import { setSettings, settings } from "../settings";
import type { ConfirmRequest } from "./Confirm";
import { copyText, type MenuItem } from "./ContextMenu";
import { marksField, rulerBands, setMarks } from "./ChangeMarks";
import DiffView from "./DiffView";
import FileHistory from "./FileHistory";
import FileIcon from "./FileIcon";
import FileView from "./FileView";
import Icon, { iconElement } from "./Icon";
import NestedRepos from "./NestedRepos";
import { findFolded } from "../fold";
import { keyOf, shortcutAttrs, shortcutKey, withKey } from "../shortcuts";
import { createScrollSync, lineToY, readAnchors, scrollToLine, topLine, yToLine } from "./ScrollSync";
import { fuzzy } from "./repoStore";
import { followCursor } from "./followCursor";
import { modal } from "./dialogFocus";
import { drawDiagrams, hiddenFromFind, keepDiagrams, toggleDiagramCode } from "./mermaid";

const ROW_H = 22;
const AUTOSAVE_MS = 1500;
/** Unsaved edits are kept as a draft this long after typing pauses. Short, so little is lost if the app is killed. */
const DRAFT_MS = 500;
const PREVIEW_MS = 300;

export interface EditHandle {
  /** Opens a file in a tab. Given `line`, goes to that line (1-based). */
  open: (path: string, line?: number) => void;
  /** Saves all unsaved text (or keeps it as drafts). Called before leaving the repository. False when a save
   * failed: the caller stops, or the edits would be lost under what it does next. */
  flush: () => Promise<boolean>;
  /** Writes drafts still waiting for their timer right away — before the window closes or loses focus. */
  flushDrafts: () => Promise<void>;
  /** Paths (from the top of the working folder) of open files with unsaved edits. */
  unsaved: () => string[];
  /** Saves every file with unsaved edits. False if one is still unsaved (its save failed and its prompt is showing). */
  saveAll: () => Promise<boolean>;
  /** "Show Changes" for the current tab, as its button does. False when there is no tab with changes to show. */
  showChanges: () => boolean;
  quickOpen: () => void;
  /** Find in the current file — opens the editor's find box when editing, the view's when viewing. Does nothing for files that can't be searched. */
  findInFile: () => void;
  /** Opens find in files. With `replace`, opens the replace box too. */
  find: (replace?: boolean) => void;
  save: () => void;
  /** Goes to the next (previous) tab. */
  cycle: (delta: number) => void;
  /** Moves the current tab one place right (left). */
  moveTab: (delta: number) => void;
  /** Shows the explorer and focuses it. */
  focusTree: () => void;
  /** Files or folders came, went, or were renamed in these folders (`""` is the top). Rereads the ones on screen. */
  filesChanged: (dirs: string[]) => void;
  /** Open files inside repositories within the folder changed on disk. */
  openFilesChanged: (paths: string[]) => void;
  /** The `HEAD` or index of these repositories inside changed: their numbers of changes are counted again. */
  nestedReposChanged: (paths: string[]) => void;
  /** Rereads the whole explorer and the git status. */
  refreshTree: () => void;
  /** Closes the current tab (asks if there are edits). False if there's no tab to close. */
  closeActive: () => boolean;
  /** Converts the current file's line endings on the next save. Choosing the file's own cancels a conversion. While viewing, starts editing first. */
  convertEol: (eol: string) => void;
}

/** What the bottom bar shows for the file open in edit mode. */
export interface FileInfo {
  /** The file as read for editing, or, while viewing, as the view found it (no read for editing needed). */
  format: Pick<TextFile, "encoding" | "bom" | "eol" | "eolSource" | "eolCounts"> & Partial<Pick<TextFormat, "partial">>;
  /** Pending conversion of the line endings (see `EditHandle.convertEol`). */
  convert?: string;
  /** The line endings can be converted: the file can be saved and has line endings to convert. */
  editable: boolean;
}

interface Props {
  session: number;
  repo: string;
  /** Absolute path of the working folder. Used for "Copy Absolute Path". */
  root: string;
  work?: WorkStatus;
  /** A number bumped whenever the working folder changes. Resyncs the tree and open files. */
  rev: number;
  /** Whether this mode is visible. While hidden, rereads are deferred. */
  active: boolean;
  onShowChanges: (path: string) => void;
  /** Rereads the working-folder status (the change marks in the explorer). */
  onRefreshStatus: () => void;
  /** The active tab's file while this mode is visible, for the bottom bar's encoding and line endings. */
  onFile: (info: FileInfo | undefined) => void;
  /** Opens another worktree of the repository, or a repository of its own, found as a folder in the tree. */
  onOpenWorktree: (path: string) => void;
  /** A folder git doesn't manage: no file history or changes to show. */
  folder?: boolean;
  /** Opens a repository inside this folder (a submodule or one of its own), by its path relative to the folder. */
  onOpenNested?: (rel: string) => void;
  /** Shows the repositories inside in the Manage window. */
  onManageNested?: () => void;
  /** Bumped when repositories inside came or went. */
  nestedRev?: number;
  /** Checks out a submodule not checked out yet. Absent while that can't run (a plain folder, another job running). */
  onSubmoduleUpdate?: (rel: string) => void;
  /** Shows a commit in Git mode's graph. */
  onShowCommit: (id: string) => void;
  onError: (e: unknown) => void;
  /** A notice shown briefly, then gone. */
  onNotice: (text: string) => void;
  confirm: (request: ConfirmRequest) => void;
  menu: (event: MouseEvent, items: (MenuItem | null)[]) => void;
  handle: (h: EditHandle) => void;
}

type ViewMode = "view" | "edit" | "split";

// Kinds of git status colored onto names in the tree, in addition to the status letters.
// A folder follows the highest-priority kind among its contents: conflict > modified (incl. deleted, renamed) > new.
type GitKind = "conflict" | "modified" | "added";
const KIND_RANK: Record<GitKind, number> = { added: 1, modified: 2, conflict: 3 };
const gitKind = (code: string): GitKind => (code === "U" ? "conflict" : code === "?" || code === "A" ? "added" : "modified");

// Markdown text width. Narrow is the original width (860px); wide is 100 where narrow counts as 80.
const MD_WIDTHS: { id: "narrow" | "wide" | "full"; label: MessageKey; hint: MessageKey }[] = [
  { id: "narrow", label: "edit.mdNarrow", hint: "edit.mdNarrowHint" },
  { id: "wide", label: "edit.mdWide", hint: "edit.mdWideHint" },
  { id: "full", label: "edit.mdFull", hint: "edit.mdFullHint" },
];

interface Tab {
  path: string;
  /** A pinned tab. Otherwise a preview tab — single-clicking another file replaces it in place (name in italics). */
  pinned: boolean;
  /** Markdown and HTML have a rendered view. */
  md: boolean;
  mode: ViewMode;
  loading: boolean;
  /** What was read for editing. None if not read yet. */
  file?: TextFile;
  /** The last saved (or read) text. If it differs from the current text, there's something to save. */
  saved: string;
  /** Line ending chosen from the bottom bar, applied to the whole file on the next save. None keeps the file's own. */
  convert?: string;
  dirty: boolean;
  saving: boolean;
  /** The file changed externally while being edited. */
  external: boolean;
  /** Rendered view. */
  rendered?: MdRendered;
  backlinks?: GrepResult;
  backlinksLoaded?: boolean;
  /** Line to go to right after opening. */
  line?: number;
  /** Uncommitted lines. None means not known yet. */
  marks?: LineMark[];
  /** Line count of the text the marks were computed for (used for scroll-area proportions). */
  markLines?: number;
  /** Target metadata when the open entry is a symbolic link (always non-editable). */
  link?: LinkInfo;
}

/// Encoding and line endings for the bottom bar, with a tooltip saying how the line endings were chosen.
export function fileFormat({ format: file, convert }: FileInfo): { label: string; hint: string } {
  const encoding = `${file.encoding}${file.bom ? " BOM" : ""}`;
  // Too large to read whole: only the beginning was looked at, so say so instead of claiming the whole file.
  if (file.partial) {
    const eol = !file.eol ? t("eol.none") : file.eol === "mixed" ? t("eol.mixedShort") : file.eol.toUpperCase();
    return { label: `${encoding} · ${eol} (${t("eol.partial")})`, hint: t("eol.hint.partial") };
  }
  // No line break, seen while viewing. Which one new lines get is decided when editing starts.
  if (!file.eol) return { label: `${encoding} · ${t("eol.none")}`, hint: t("eol.hint.none") };
  if (convert) {
    const from = file.eol === "mixed" ? t("eol.mixedShort") : file.eol.toUpperCase();
    return { label: `${encoding} · ${from} → ${convert.toUpperCase()}`, hint: t("eol.hint.convert", { eol: convert.toUpperCase() }) };
  }
  if (file.eol === "mixed") {
    const counts = (["crlf", "lf", "cr"] as const)
      .filter((kind) => file.eolCounts[kind] > 0)
      .map((kind) => `${kind.toUpperCase()} ${file.eolCounts[kind]}`)
      .join(" · ");
    return { label: `${encoding} · ${t("eol.mixed", { counts })}`, hint: t("eol.hint.mixed") };
  }
  const source = file.eolSource || "file";
  const eol = file.eol.toUpperCase();
  const label = source === "file" ? eol : `${eol} (${t(`eol.source.${source}` as MessageKey)})`;
  return { label: `${encoding} · ${label}`, hint: t(`eol.hint.${source}` as MessageKey) };
}

const REASONS: Record<string, MessageKey> = {
  "too-large": "edit.reason.tooLarge",
  binary: "edit.reason.binary",
  decode: "edit.reason.decode",
  encoding: "edit.reason.encoding",
};

const SYMLINK_REASONS: Record<string, MessageKey> = {
  missing: "edit.symlinkReason.missing",
  outside: "edit.symlinkReason.outside",
  loop: "edit.symlinkReason.loop",
  "unreadable-link": "edit.symlinkReason.unreadable-link",
};

/// Text colors for the editor and pretty view. Colors use the app's theme variables as is (same colors as the file viewer and diff).
const HIGHLIGHT = syntaxHighlighting(
  HighlightStyle.define([
    { tag: [tags.comment, tags.meta, tags.processingInstruction, tags.documentMeta], color: "var(--tok-comment)", fontStyle: "italic" },
    { tag: [tags.string, tags.special(tags.string), tags.attributeValue, tags.regexp, tags.escape, tags.character], color: "var(--tok-string)" },
    { tag: [tags.number, tags.bool, tags.null, tags.atom], color: "var(--tok-number)" },
    { tag: [tags.keyword, tags.operatorKeyword, tags.controlKeyword, tags.definitionKeyword, tags.moduleKeyword, tags.modifier, tags.self], color: "var(--tok-keyword)" },
    { tag: [tags.typeName, tags.className, tags.namespace, tags.propertyName, tags.definition(tags.propertyName)], color: "var(--tok-type)" },
    { tag: [tags.function(tags.variableName), tags.function(tags.propertyName), tags.macroName, tags.definition(tags.function(tags.variableName))], color: "var(--tok-function)" },
    { tag: [tags.constant(tags.variableName), tags.standard(tags.variableName), tags.labelName, tags.unit, tags.color], color: "var(--tok-constant)" },
    { tag: [tags.tagName, tags.angleBracket], color: "var(--tok-tag)" },
    { tag: tags.attributeName, color: "var(--tok-attribute)" },
    { tag: tags.heading, color: "var(--tok-keyword)", fontWeight: "var(--mono-w-bold)" },
    { tag: tags.strong, fontWeight: "var(--mono-w-bold)" },
    { tag: tags.emphasis, fontStyle: "italic" },
    { tag: tags.strikethrough, textDecoration: "line-through" },
    { tag: [tags.link, tags.url], color: "var(--accent)" },
    { tag: tags.invalid, color: "var(--minus)" },
  ]),
);

/// Kinds that can be shown pretty. Must match the core's `pretty::Kind::for_path` list —
/// used here only to decide whether to show the button and to pick the editor syntax. The core does the indenting.
export function prettyKind(path: string): "json" | "yaml" | "xml" | undefined {
  const name = baseOf(path).toLowerCase();
  const ext = name.includes(".") ? name.slice(name.lastIndexOf(".") + 1) : "";
  if (/^(json|jsonc|json5|geojson|webmanifest|ipynb|map|har|tfstate|jsonl|ndjson)$/.test(ext)) return "json";
  if ([".babelrc", ".eslintrc", ".prettierrc", "composer.lock"].includes(name)) return "json";
  if (ext === "yaml" || ext === "yml") return "yaml";
  if (/^(xml|svg|plist|xsd|xsl|xslt|csproj|vbproj|props|targets|resx|xaml|nuspec|wsdl|rss|atom|kml|gpx|iml)$/.test(ext)) return "xml";
  return undefined;
}

/// Picks the syntax by file name. Syntaxes from the bundle (`@codemirror/language-data`) are loaded only as needed —
/// loading them all at startup would make the app heavy. Names the bundle doesn't know are looked up again by kind (`.jsonl` → JSON).
function describe(path: string): LanguageDescription | null {
  const name = baseOf(path);
  const lower = name.toLowerCase();
  const byKind = prettyKind(path);
  return (
    LanguageDescription.matchFilename(languages, name) ??
    (byKind ? LanguageDescription.matchLanguageName(languages, byKind) : null) ??
    // Common names the bundle doesn't know.
    (/^(justfile|makefile)$|\.mk$/.test(lower) ? LanguageDescription.matchLanguageName(languages, "shell") : null) ??
    (/^\.env|\.(conf|cfg|ini|properties|editorconfig)$|^\.(gitignore|gitattributes|npmrc)$/.test(lower)
      ? LanguageDescription.matchLanguageName(languages, "properties files")
      : null)
  );
}

/// Loads a syntax. Only after this does `languageOf` return it.
async function loadLanguage(path: string) {
  const found = describe(path);
  if (found && !found.support) await found.load().catch((e) => console.error("language", path, e));
}

/// An already loaded syntax. Empty if not yet (shown without colors).
const languageOf = (path: string): Extension[] => {
  const support = describe(path)?.support;
  return support ? [support] : [];
};

/// Strings for the editor's find, replace, and fold UI. CodeMirror ships English strings, so each one is mapped
/// to an i18n key (`cm.*`) and filled in with the UI language.
const PHRASES: Record<string, MessageKey> = {
  Find: "cm.find",
  Replace: "cm.replace",
  next: "cm.next",
  previous: "cm.previous",
  all: "cm.all",
  "match case": "cm.matchCase",
  regexp: "cm.regexp",
  "by word": "cm.byWord",
  replace: "cm.replaceOne",
  "replace all": "cm.replaceAll",
  close: "cm.close",
  "current match": "cm.currentMatch",
  "replaced $ matches": "cm.replacedMatches",
  "replaced match on line $": "cm.replacedOnLine",
  "on line": "cm.onLine",
  "Go to line": "cm.goToLine",
  go: "cm.go",
  "Folded lines": "cm.foldedLines",
  "Unfolded lines": "cm.unfoldedLines",
  "Fold line": "cm.foldLine",
  "Unfold line": "cm.unfoldLine",
};
const searchPhrases = () =>
  EditorState.phrases.of(Object.fromEntries(Object.entries(PHRASES).map(([phrase, key]) => [phrase, t(key)])));

/// Opens the find box and focuses the replace box. In view-only mode there's no replace box, so focus stays on find.
function openReplace(view: EditorView): boolean {
  openSearchPanel(view);
  queueMicrotask(() => {
    const field = view.dom.querySelector<HTMLInputElement>(".cm-search input[name=replace]");
    if (field) {
      field.focus();
      field.select();
    }
  });
  return true;
}

const isMarkdown = (path: string) => /\.(md|markdown|mdx)$/i.test(path);
const isHtml = (path: string) => /\.(html?|xhtml)$/i.test(path);
/// Markdown, and web pages cleaned up the same way, open in a rendered view first.
const hasRenderedView = (path: string) => isMarkdown(path) || isHtml(path);
const dirOf = (path: string) => (path.includes("/") ? path.slice(0, path.lastIndexOf("/")) : "");
const baseOf = (path: string) => path.slice(path.lastIndexOf("/") + 1);

/// Resolves a relative path seen from document `from` into a working-folder path. `undefined` if it leaves the folder.
export function resolvePath(from: string, target: string): string | undefined {
  const parts = target.startsWith("/") ? [] : dirOf(from).split("/").filter(Boolean);
  for (const part of target.split("/")) {
    if (part === "" || part === ".") continue;
    if (part === "..") {
      if (parts.length === 0) return undefined;
      parts.pop();
    } else parts.push(part);
  }
  return parts.join("/");
}

/// Reduces a heading so it can be compared with a URL `#anchor` (similar to what GitHub does).
const slug = (text: string) =>
  text
    .trim()
    .toLowerCase()
    .replace(/[^\p{L}\p{N}\s-]/gu, "")
    .replace(/\s+/g, "-");

/// Decodes `%xx` in a link, or leaves it as written when it isn't valid escaping (`growth_100%.png`), instead of
/// throwing and stopping the image or link from loading.
function safeDecode(text: string, decode: (s: string) => string): string {
  try {
    return decode(text);
  } catch {
    return text;
  }
}

export default function EditMode(props: Props) {
  // ── Tree ─────────────────────────────────────────
  const [dirs, setDirs] = createStore<Record<string, DirEntryDto[]>>({});
  const [expanded, setExpanded] = createStore<Record<string, boolean>>({});
  const [treeTop, setTreeTop] = createSignal(0);
  const [treeH, setTreeH] = createSignal(400);
  const [picked, setPicked] = createSignal("");
  let treeBox!: HTMLDivElement;
  /// Repositories inside the folder. Their files belong to them: this repository's marks, diff, and history don't apply.
  const [repos, setRepos] = createSignal<NestedRepo[]>([]);
  async function loadRepos() {
    const session = props.session;
    const found = await api.nestedList(session).catch(() => undefined);
    if (found && session === props.session) setRepos(found);
  }
  // Repositories inside came or went (one removed shows nowhere else: its folder may not be listed).
  createEffect(on(() => props.nestedRev, () => void loadRepos(), { defer: true }));
  /// Most folders at the top are repositories: a folder that gathers them, whose list starts open.
  const mostlyRepos = () => {
    const top = (dirs[""] ?? []).filter((e) => e.dir && !e.symlink);
    return top.length > 0 && top.filter((e) => e.nested === "repo").length * 2 >= top.length;
  };
  /// Repositories inside whose files can be searched: submodules checked out and repositories of their own.
  const searchableRepos = () => repos().filter((n) => n.kind === "repo" || n.kind === "submodule");
  /// The repository inside that `path` is, or is in.
  const repoOf = (path: string) => repos().find((n) => path === n.path || path.startsWith(`${n.path}/`));

  async function loadDir(path: string) {
    const session = props.session;
    try {
      const listed = await api.dirList(session, path);
      if (session !== props.session) return;
      // The top is listed when the folder opens and on refresh; a repository the list doesn't know yet is one just
      // made, or deeper than the core looks up front (it adds it on listing).
      if (path === "" || listed.entries.some((e) => e.nested && e.nested !== "worktree" && !repos().some((n) => n.path === e.path))) {
        void loadRepos();
      }
      // Reread every time the window regains focus. Match by path and update only changed rows, so unchanged rows
      // aren't redrawn and the tree doesn't flicker.
      setDirs(path, reconcile(listed.entries, { key: "path" }));
    } catch (e) {
      if (session !== props.session) return;
      // The folder was deleted in the meantime. Remove it from the list.
      if (e instanceof ApiError && e.code === "not-found") {
        setDirs(path, undefined!);
        setExpanded(path, false);
      } else props.onError(e);
    }
  }

  const pendingDirs = new Set<string>();
  /// Files or folders came, went, or were renamed in these folders. The ones on screen are reread; the others are
  /// forgotten, so they are read fresh when opened.
  async function rereadDirs(changed: string[]) {
    if (!props.active) {
      for (const d of changed) pendingDirs.add(d);
      return;
    }
    const shown = changed.filter((d) => d === "" || expanded[d]);
    batch(() => {
      for (const d of changed) if (!shown.includes(d) && dirs[d]) setDirs(d, undefined!);
    });
    await Promise.all(shown.map((d) => loadDir(d)));
  }

  const [refreshing, setRefreshing] = createSignal(false);
  let refreshTimer = 0;
  let refreshSeq = 0;
  /// Rereads a folder and every open folder below it (`""` for the whole explorer), and asks for the git status again.
  /// Closed folders below are forgotten, so they are read fresh when opened.
  async function refreshTree(path = "") {
    const inside = (d: string) => path === "" || d === path || d.startsWith(`${path}/`);
    const below = Object.keys(dirs).filter((d) => d !== path && inside(d));
    batch(() => {
      for (const d of below) if (!expanded[d]) setDirs(d, undefined!);
    });
    props.onRefreshStatus();
    const seq = ++refreshSeq;
    window.clearTimeout(refreshTimer);
    setRefreshing(true);
    const started = Date.now();
    try {
      await Promise.all([path, ...below.filter((d) => expanded[d])].map((d) => loadDir(d)));
    } finally {
      // Keep the button turning long enough to be seen, even when the reread is instant.
      if (seq === refreshSeq) {
        refreshTimer = window.setTimeout(() => {
          if (seq === refreshSeq) setRefreshing(false);
        }, Math.max(0, 450 - (Date.now() - started)));
      }
    }
  }

  /// Git status letter per file, and folders containing changes (with the highest-priority kind inside).
  const marks = createMemo(() => {
    const files = new Map<string, string>();
    const folders = new Map<string, GitKind>();
    const add = (path: string, code: string) => {
      files.set(path, code);
      const kind = gitKind(code);
      let dir = dirOf(path);
      while (dir) {
        const now = folders.get(dir);
        if (!now || KIND_RANK[kind] > KIND_RANK[now]) folders.set(dir, kind);
        dir = dirOf(dir);
      }
    };
    const w = props.work;
    if (w) {
      for (const e of w.staged) add(e.path, e.code[0] === "R" ? "R" : e.code[0]);
      for (const e of w.unstaged) add(e.path, e.code[0]);
      for (const e of w.untracked) add(e.path, "?");
      for (const e of w.conflicted) add(e.path, "U");
    }
    return { files, folders };
  });

  /// Kind of color for a tree row's name. Empty if unchanged.
  const treeKind = (entry: DirEntryDto): GitKind | undefined => {
    if (entry.dir) return marks().folders.get(entry.path);
    const code = marks().files.get(entry.path);
    return code ? gitKind(code) : undefined;
  };

  /// Walks down expanded folders and flattens the visible rows in order.
  // Row objects are kept per entry. `<For>` matches rows by identity, so with fresh objects every time, rereading any
  // one folder (a pull, a file saved elsewhere, the window regaining focus) would redraw every row on screen. Rereads
  // keep each entry's object (`reconcile` by path), so its row is kept too and only rows that changed are redrawn.
  const rowOf = new WeakMap<DirEntryDto, { entry: DirEntryDto; depth: number }>();
  const rows = createMemo(() => {
    const out: { entry: DirEntryDto; depth: number }[] = [];
    const walk = (path: string, depth: number) => {
      for (const entry of dirs[path] ?? []) {
        if (settings.hideIgnored && entry.ignored) continue;
        let row = rowOf.get(entry);
        if (row?.depth !== depth) rowOf.set(entry, (row = { entry, depth }));
        out.push(row);
        if (entry.dir && !entry.symlink && expanded[entry.path]) walk(entry.path, depth + 1);
      }
    };
    walk("", 0);
    return out;
  });
  // ── Changes in repositories inside, on their folder rows ─────────────────────────────────────────
  /// Their numbers of changes (a `git status` each, run in them), for the ones whose rows are in the explorer.
  const [repoChanges, setRepoChanges] = createStore<Record<string, number | undefined>>({});
  /// Up to this many repositories inside get counted: the ones higher in the explorer.
  const COUNTED_REPOS = 50;
  const shownRepos = createMemo(
    () =>
      rows()
        .filter((r) => r.entry.nested === "repo" || r.entry.nested === "submodule")
        .slice(0, COUNTED_REPOS)
        .map((r) => r.entry.path),
    undefined,
    { equals: (a, b) => a.length === b.length && a.every((p, i) => p === b[i]) },
  );
  async function countRepos(rels: string[]) {
    if (rels.length === 0) return;
    const session = props.session;
    const root = props.root.replace(/[\\/]+$/, "");
    const counted = await api.repoBadges(rels.map((r) => `${root}/${r}`), true).catch(() => []);
    if (session !== props.session) return;
    batch(() => counted.forEach((b, i) => setRepoChanges(rels[i], b.ok ? b.changes : undefined)));
  }
  createEffect(
    on([() => props.session, shownRepos] as const, ([session, shown], before) => {
      if (before && before[0] !== session) {
        if (before[1].length > 0) void api.watchNestedHeads(before[0], []).catch(() => {});
        setRepoChanges(reconcile({}));
      }
      // Ones newly on screen are counted; the others keep their numbers until their HEAD or index changes.
      void countRepos(shown.filter((p) => repoChanges[p] === undefined));
      if (shown.length > 0 || (before && before[0] === session && before[1].length > 0)) void api.watchNestedHeads(session, shown).catch(() => {});
    }),
  );
  // The last session shown: when the screen goes, `props.session` may already be empty.
  let lastSession = props.session;
  createEffect(() => {
    if (props.session != null) lastSession = props.session;
  });
  onCleanup(() => {
    if (lastSession == null) return;
    void api.watchNestedHeads(lastSession, []).catch(() => {});
    void api.watchOpenFiles(lastSession, []).catch(() => {});
  });

  /// Draws only visible rows. Even expanding a folder with very many files draws only what fits on screen.
  const slice = createMemo(() => {
    const first = Math.max(0, Math.floor(treeTop() / ROW_H) - 4);
    const count = Math.ceil(treeH() / ROW_H) + 8;
    return { first, items: rows().slice(first, first + count) };
  });

  function toggle(entry: DirEntryDto) {
    if (entry.symlink || !entry.dir) return openTab(entry.path);
    const open = !expanded[entry.path];
    // A folder that is another worktree is usually meant to be opened as that worktree, not browsed from this one.
    if (open && entry.worktree) {
      const worktree = entry.worktree;
      return props.confirm({
        title: t("worktree.inTreeTitle"),
        body: t("worktree.inTreeBody", { name: entry.name }),
        ok: t("worktree.open"),
        safe: true,
        alt: { label: t("worktree.expandHere"), run: () => expand(entry) },
        run: () => props.onOpenWorktree(worktree),
      });
    }
    if (open) expand(entry);
    else setExpanded(entry.path, false);
  }

  function expand(entry: DirEntryDto) {
    setExpanded(entry.path, true);
    if (!dirs[entry.path]) void loadDir(entry.path);
  }

  /// Keyboard control of the explorer. Arrows move the selected row; left/right collapse and expand folders.
  function treeKey(e: KeyboardEvent) {
    // Arrows with Alt aren't this list's.
    if (e.altKey) return;
    const list = rows();
    const index = list.findIndex((r) => r.entry.path === picked());
    const now = list[index]?.entry;
    const go = (to: number) => {
      const next = list[Math.max(0, Math.min(list.length - 1, to))];
      if (!next) return;
      setPicked(next.entry.path);
      // Keep the selected row within view.
      const top = list.indexOf(next) * ROW_H;
      if (top < treeBox.scrollTop) treeBox.scrollTop = top;
      else if (top + ROW_H > treeBox.scrollTop + treeBox.clientHeight) treeBox.scrollTop = top + ROW_H - treeBox.clientHeight;
    };
    if (e.key === "ArrowDown") go(index + 1);
    else if (e.key === "ArrowUp") go(index < 0 ? 0 : index - 1);
    else if (e.key === "Home") go(0);
    else if (e.key === "End") go(list.length - 1);
    else if (e.key === "PageDown") go(index + Math.floor(treeBox.clientHeight / ROW_H));
    else if (e.key === "PageUp") go(index - Math.floor(treeBox.clientHeight / ROW_H));
    else if (e.key === "F5") void refreshTree();
    else if (!now) return;
    else if (e.key === "ArrowRight") {
      if (now.dir && !now.symlink && !expanded[now.path]) toggle(now);
      else if (now.dir && !now.symlink) go(index + 1);
    } else if (e.key === "ArrowLeft") {
      if (now.dir && !now.symlink && expanded[now.path]) toggle(now);
      else {
        // With nothing to collapse, go to the parent folder.
        const parent = list.findIndex((r) => r.entry.path === dirOf(now.path));
        if (parent >= 0) go(parent);
      }
    } else if (e.key === "Enter" || e.key === " ") toggle(now);
    else if (e.key === "F2") rename(now);
    else if (e.key === "Delete" || (e.key === "Backspace" && (e.metaKey || e.ctrlKey))) remove(now);
    else return;
    e.preventDefault();
    e.stopPropagation();
  }

  /// Expands the folders containing the file so it shows in the tree.
  /// Picks the file in the explorer: opens the folders down to it and scrolls its row into view once they are read.
  /// `show` also brings the explorer up and gives it the keyboard ("Reveal in Explorer").
  async function reveal(path: string, show = false) {
    if (show) {
      setSettings("showEditSide", true);
      setSide("tree");
    }
    let dir = dirOf(path);
    const chain: string[] = [];
    while (dir) {
      chain.unshift(dir);
      dir = dirOf(dir);
    }
    for (const d of chain) setExpanded(d, true);
    setPicked(path);
    // Outer folders first: an inner one's listing can't arrive before its parent is known.
    for (const d of chain) if (!dirs[d]) await loadDir(d);
    if (picked() !== path) return;
    requestAnimationFrame(() => {
      const index = rows().findIndex((r) => r.entry.path === path);
      if (index >= 0 && treeBox) {
        const top = index * ROW_H;
        // Only when out of view, and then to the middle, so the row isn't left at an edge.
        if (top < treeBox.scrollTop || top + ROW_H > treeBox.scrollTop + treeBox.clientHeight) {
          treeBox.scrollTop = Math.max(0, top - (treeBox.clientHeight - ROW_H) / 2);
        }
      }
      if (show) treeBox?.focus();
    });
  }

  // ── Tabs ─────────────────────────────────────────
  const [tabs, setTabs] = createStore<Tab[]>([]);
  // Open files inside repositories within the folder are outside its watch; they are watched on their own.
  createEffect(
    on(
      () => [props.session, tabs.map((x) => x.path).filter((p) => !!repoOf(p)).join("\0")] as const,
      ([session, joined], before) => {
        if (before && before[0] !== session && before[1]) void api.watchOpenFiles(before[0], []).catch(() => {});
        if (before && before[1] === joined && before[0] === session) return;
        if (!joined && !(before && before[0] === session && before[1])) return;
        void api.watchOpenFiles(session, joined ? joined.split("\0") : []).catch(() => {});
      },
    ),
  );
  const [at, setAt] = createSignal(-1);
  const tab = () => tabs[at()];
  createEffect(() => {
    const x = props.active ? tab() : undefined;
    if (!x || x.link) return props.onFile(undefined);
    // Editing, dirty buffer, or pending EOL conversion: keep using the editable file's format in the bottom bar.
    if (x.file && (x.mode !== "view" || x.convert || x.dirty)) return props.onFile({ format: x.file, convert: x.convert, editable: !x.file.reason });
    // Viewing: what the view itself read, so no extra read is needed. Binary files have none.
    const seen = viewText();
    const format = x.md ? x.rendered?.format : seen?.path === x.path ? seen.data.format : undefined;
    props.onFile(format ? { format, editable: format.editable && !!format.eol } : undefined);
  });
  const patch = (path: string, change: Partial<Tab>) => setTabs((x) => x.path === path, change);
  /// Files with edits not saved yet — marked in the tree as well as on their tabs.
  const unsaved = createMemo(() => new Set(tabs.filter((x) => x.dirty).map((x) => x.path)));
  // ── Changes against the last commit, unsaved edits included ─────────────────────────────────────────
  // Same base as the marks beside the editor, so the button is on exactly when marks are shown, and shows those lines.
  const [diffing, setDiffing] = createSignal<{ path: string; rev: number }>();
  let diffRev = 0;
  /// Marks beside the editor, or a change only git sees (a binary file, a staged change undone on disk).
  const hasChanges = (x: Tab) => (x.marks?.length ?? 0) > 0 || marks().files.has(x.path);
  const liveText = (path: string) => (path === shownPath && editor ? editor.state.doc.toString() : textOf(path));

  async function showChanges(path: string) {
    const x = tabs.find((y) => y.path === path);
    if (!x) return;
    if ((x.marks?.length ?? 0) > 0) {
      let file = x.file;
      if (!file) {
        file = await api.textRead(props.session, path).catch(() => undefined);
        if (file) patch(path, { file, saved: file.text });
      }
      if (file && !file.reason) return void setDiffing({ path, rev: ++diffRev });
    }
    // Nothing the editor can compare (binary, too large): Git mode's view of the working folder.
    props.onShowChanges(path);
  }
  createEffect(on(() => tab()?.path, (path) => diffing() && diffing()!.path !== path && setDiffing(undefined), { defer: true }));

  /// Takes the keyboard into the diff as it opens, so Escape (and arrows, Page Up/Down) work without clicking it
  /// first — the click that opened it left focus on the button underneath. The line list appears once the diff
  /// arrives, so focus moves on to it then, unless the user went elsewhere meanwhile.
  function focusDiff(box: HTMLDivElement) {
    queueMicrotask(() => box.focus());
    let frames = 0;
    const step = () => {
      const lines = box.querySelector<HTMLElement>(".lines");
      if (lines && document.activeElement === box) return lines.focus();
      if (box.isConnected && frames++ < 60 && document.activeElement === box) requestAnimationFrame(step);
    };
    requestAnimationFrame(step);
  }

  /// Back from the diff to where the edits are.
  function closeDiff() {
    const path = diffing()?.path;
    setDiffing(undefined);
    if (editor && path === shownPath && tab()?.mode !== "view") editor.focus();
  }

  /// Folders holding such files, at any depth.
  const unsavedDirs = createMemo(() => {
    const dirs = new Set<string>();
    for (const path of unsaved()) for (let dir = dirOf(path); dir && !dirs.has(dir); dir = dirOf(dir)) dirs.add(dir);
    return dirs;
  });
  /// Editor state per tab (text, cursor, undo history). Kept when switching tabs.
  const states = new Map<string, EditorState>();
  const timers = new Map<string, number>();
  let editorBox!: HTMLDivElement;
  let previewBox: HTMLDivElement | undefined;
  const [viewBox, setViewBox] = createSignal<HTMLDivElement>();
  let editor: EditorView | undefined;
  // View-only editor — used for wrapped or pretty viewing. No editing.
  let viewerBox!: HTMLDivElement;
  let viewer: EditorView | undefined;
  // File currently shown in the view-only editor. Kept to preserve scroll when the same file is shown again.
  let viewerPath = "";
  // Tab row. When overflowing, the scrollbar is hidden like VS Code and it scrolls sideways via wheel or a thin overlay bar.
  let tabsBox: HTMLDivElement | undefined;
  const [tabScroll, setTabScroll] = createSignal({ left: 0, width: 0, total: 0 });
  const tabsObserver = new ResizeObserver(() => measureTabs());
  function measureTabs() {
    if (!tabsBox) return;
    setTabScroll({ left: tabsBox.scrollLeft, width: tabsBox.clientWidth, total: tabsBox.scrollWidth });
  }
  // Vertical wheel scrolls sideways too. There's nothing to move vertically in the tab row.
  function wheelTabs(e: WheelEvent) {
    if (!tabsBox || Math.abs(e.deltaX) > Math.abs(e.deltaY)) return;
    tabsBox.scrollLeft += e.deltaY;
    e.preventDefault();
  }
  // Dragging the overlay bar or clicking an empty spot scrolls by that much.
  function dragTabsBar(e: PointerEvent) {
    const box = tabsBox;
    const bar = e.currentTarget as HTMLElement;
    if (!box) return;
    const rect = bar.getBoundingClientRect();
    const ratio = box.scrollWidth / rect.width;
    const thumb = (box.clientWidth / box.scrollWidth) * rect.width;
    // Clicking an empty spot centers the bar there, then drags.
    if (!(e.target as HTMLElement).classList.contains("edit-tabs-thumb")) box.scrollLeft = (e.clientX - rect.left - thumb / 2) * ratio;
    const startX = e.clientX;
    const startLeft = box.scrollLeft;
    bar.setPointerCapture(e.pointerId);
    const move = (ev: PointerEvent) => {
      box.scrollLeft = startLeft + (ev.clientX - startX) * ratio;
    };
    const up = () => {
      bar.removeEventListener("pointermove", move);
      bar.removeEventListener("pointerup", up);
    };
    bar.addEventListener("pointermove", move);
    bar.addEventListener("pointerup", up);
    e.preventDefault();
  }
  // ── Reordering tabs by dragging ───────────────────────────────────────────
  // Pointer events instead of HTML5 drag and drop, which is unreliable in WebKitGTK (Linux).
  // `dropAt` is the gap the tab would land in (0 = before the first tab, tabs.length = after the last), or -1.
  const [dragFrom, setDragFrom] = createSignal(-1);
  const [dropAt, setDropAt] = createSignal(-1);

  /// Moves the tab at `from` to the gap `to` (as `dropAt` counts gaps). The selected tab stays selected,
  /// and a preview tab that is moved becomes a pinned tab — it was placed on purpose.
  function moveTab(from: number, to: number) {
    if (from < 0 || from >= tabs.length || to < 0 || to > tabs.length || to === from || to === from + 1) return;
    const current = tabs[at()]?.path;
    const moved = tabs[from].path;
    batch(() => {
      setTabs((list) => {
        const next = [...list];
        const [x] = next.splice(from, 1);
        next.splice(to > from ? to - 1 : to, 0, x);
        return next;
      });
      if (!tabs.find((x) => x.path === moved)?.pinned) patch(moved, { pinned: true });
      setAt(tabs.findIndex((x) => x.path === current));
    });
  }

  /// Starts dragging a tab. It only becomes a drag after the pointer moves a few pixels, so a plain click still selects.
  /// Dropping away from the tab row or pressing Esc cancels. Near either end of an overflowing row it scrolls.
  function dragTab(e: PointerEvent, index: number) {
    const box = tabsBox;
    if (!box || e.button !== 0 || (e.target as HTMLElement).closest(".edit-tab-close")) return;
    const el = e.currentTarget as HTMLElement;
    const startX = e.clientX;
    const startY = e.clientY;
    let x = startX;
    let y = startY;
    let dragging = false;
    let frame = 0;
    // Which gap the pointer is over: the gap before the first tab whose middle is right of it. Off the row: none.
    const gapAt = () => {
      const row = box.getBoundingClientRect();
      if (y < row.top - 24 || y > row.bottom + 24) return -1;
      const items = [...box.querySelectorAll<HTMLElement>(".edit-tab")];
      const gap = items.findIndex((t) => {
        const r = t.getBoundingClientRect();
        return x < r.left + r.width / 2;
      });
      return gap < 0 ? items.length : gap;
    };
    const show = () => {
      const gap = gapAt();
      setDropAt(gap === index || gap === index + 1 ? -1 : gap);
    };
    // While the pointer sits near an edge of an overflowing row, keep scrolling — faster the closer it is.
    const scroll = () => {
      const row = box.getBoundingClientRect();
      const edge = 32;
      const speed = x < row.left + edge ? -(row.left + edge - x) : x > row.right - edge ? x - (row.right - edge) : 0;
      if (speed) {
        box.scrollLeft += Math.max(-20, Math.min(20, speed / 2));
        show();
      }
      frame = requestAnimationFrame(scroll);
    };
    const finish = (drop: boolean) => {
      cancelAnimationFrame(frame);
      el.removeEventListener("pointermove", move);
      el.removeEventListener("pointerup", up);
      el.removeEventListener("pointercancel", cancel);
      window.removeEventListener("keydown", esc, true);
      const gap = dropAt();
      batch(() => {
        setDragFrom(-1);
        setDropAt(-1);
        if (drop && gap >= 0) moveTab(index, gap);
      });
    };
    const move = (ev: PointerEvent) => {
      x = ev.clientX;
      y = ev.clientY;
      if (!dragging) {
        if (Math.abs(x - startX) < 5 && Math.abs(y - startY) < 5) return;
        dragging = true;
        setDragFrom(index);
        frame = requestAnimationFrame(scroll);
      }
      show();
    };
    const up = () => finish(dragging);
    const cancel = () => finish(false);
    // Esc cancels only this drag, so it must not reach the app's own Esc handling.
    const esc = (ev: KeyboardEvent) => {
      if (ev.key !== "Escape" || !dragging) return;
      ev.preventDefault();
      ev.stopPropagation();
      finish(false);
    };
    el.setPointerCapture(e.pointerId);
    el.addEventListener("pointermove", move);
    el.addEventListener("pointerup", up);
    el.addEventListener("pointercancel", cancel);
    window.addEventListener("keydown", esc, true);
  }

  // Sync source and preview scrolling in Markdown side-by-side view.
  const sync = createScrollSync(
    () => (tab()?.mode === "split" ? editor : undefined),
    () => previewBox,
  );
  const [viewText, setViewText] = createSignal<{ path: string; data: TextView }>();
  const [viewRev, setViewRev] = createSignal(0);
  const [fileKind, setFileKind] = createSignal<{ path: string; kind: string }>();
  /// SVG is text: its view shows the picture, and editing works on the source like any other text file.
  const isSvg = (path: string) => /\.svg$/i.test(path);
  const isBinary = (x: Tab) =>
    !isSvg(x.path) &&
    (x.file?.reason === "binary" ||
    (viewText()?.path === x.path &&
      (viewText()!.data.reason === "binary" || (viewText()!.data.reason === "too-large" && !viewText()!.data.format))) ||
      (fileKind()?.path === x.path && ["binary", "image", "pdf", "font"].includes(fileKind()!.kind)));
  /// The view is showing a binary file's info card (not an image, PDF, or font preview). Gets a "Binary file" badge next to the path.
  const isBinaryFile = (x: Tab) => fileKind()?.path === x.path && fileKind()!.kind === "binary";
  const canEdit = (x: Tab) => !x.link && !isBinary(x) && !x.file?.reason && !(viewText()?.path === x.path && viewText()!.data.reason);
  const isEditingMode = (x: Tab) => canEdit(x) && x.mode !== "view";
  /// Switching to View is blocked while unsaved changes exist and draft retention is turned off.
  const cantViewUnsaved = (x: Tab) => x.mode !== "view" && x.dirty && !settings.keepDrafts;
  const svgDataUrl = (text: string | undefined) => (text != null ? `data:image/svg+xml;charset=utf-8,${encodeURIComponent(text)}` : undefined);
  /// Whether the current tab must be read whole for display. Not applicable to Markdown, which has a rendered view.
  const wantsWhole = () => {
    const x = tab();
    // SVG views as a picture, which the file viewer draws.
    if (!x || x.md || x.loading || x.link || x.mode !== "view" || isSvg(x.path)) return undefined;
    const pretty = settings.viewPretty && !!prettyKind(x.path);
    // When a file has unsaved edits in memory, view that live text instead of the stale copy on disk.
    const text = x.dirty ? liveText(x.path) : undefined;
    // Text files in view state are shown with the same editor as when editing (view-only) — find box, folding, and colors match editing.
    // For images, binaries, and files over 5 MB the core returns a reason, and the file viewer shows instead.
    return { path: x.path, pretty, text };
  };
  /// The whole text is ready and can be shown. Otherwise (too large, still reading) the normal file viewer shows.
  const whole = () => {
    const want = wantsWhole();
    const have = viewText();
    return want && have && have.path === want.path && !have.data.reason ? have.data : undefined;
  };
  let shownPath = "";
  let previewTimer = 0;
  const [preview, setPreview] = createSignal<MdRendered>();

  /// Recomputes uncommitted lines. If the editor has text, compare with it (including unsaved); otherwise with the file on disk.
  const markTimers = new Map<string, number>();
  function scheduleMarks(path: string) {
    window.clearTimeout(markTimers.get(path));
    markTimers.set(
      path,
      window.setTimeout(() => void refreshMarks(path), 400),
    );
  }
  async function refreshMarks(path: string) {
    const x = tabs.find((y) => y.path === path);
    if (!x) return;
    const live = path === shownPath && editor ? editor.state.doc.toString() : textOf(path);
    const session = props.session;
    try {
      const got = await api.lineMarks(session, { path, text: live ?? null, encoding: x.file?.encoding ?? "" });
      // Another repository opened meanwhile, maybe with a file at the same path.
      if (session !== props.session) return;
      // A new file is all added lines. Instead of marking each line, show a single strip in the scroll area.
      const lines = live != null ? live.split("\n").length - (live.endsWith("\n") ? 1 : 0) : (x.markLines ?? 0);
      const list = got.state === "new" ? [{ line: 1, kind: "add" }, ...(lines > 1 ? [{ line: lines, kind: "add" }] : [])] : got.marks;
      patch(path, { marks: got.state === "tracked" || got.state === "new" ? list : [], markLines: lines || x.markLines });
      const state = path === shownPath && editor ? editor.state : states.get(path);
      if (state) {
        const apply = state.update({ effects: setMarks.of(got.state === "tracked" ? got.marks : []) });
        if (path === shownPath && editor) editor.dispatch(apply);
        else states.set(path, apply.state);
      }
    } catch {
      // Marks are a bonus. Editing still works if they can't be computed.
    }
  }

  /// Opens a file. Without `pin`, opens as a preview tab — an unpinned tab, if any, is replaced in place.
  /// This keeps tabs from piling up when skimming by single-clicking in the explorer.
  /// Double-click, editing, or double-clicking the tab pins it.
  function openTab(path: string, line?: number, pin = false) {
    const index = tabs.findIndex((x) => x.path === path);
    if (index >= 0) {
      if (pin && !tabs[index].pinned) patch(path, { pinned: true });
      setAt(index);
      // If arriving to find a line, that line must be visible. The rendered view has no lines, so switch to edit.
      if (line && !tabs[index].link) void beginEdit(path, true).then(() => goLine(path, line));
    } else {
      const fresh: Tab = {
        path,
        pinned: pin,
        md: hasRenderedView(path),
        mode: "view",
        loading: true,
        file: undefined,
        saved: "",
        convert: undefined,
        dirty: false,
        saving: false,
        external: false,
        rendered: undefined,
        backlinks: undefined,
        backlinksLoaded: undefined,
        line,
        marks: undefined,
        markLines: undefined,
        link: undefined,
      };
      // If there's an unpinned tab, open in its place. A tab with unsaved text is already pinned.
      const preview = tabs.findIndex((x) => !x.pinned && !x.dirty);
      if (preview >= 0) {
        const old = tabs[preview].path;
        window.clearTimeout(timers.get(old));
        states.delete(old);
        if (shownPath === old) shownPath = "";
        batch(() => {
          setTabs(preview, reconcile(fresh));
          setAt(preview);
        });
      } else {
        setTabs(tabs.length, fresh);
        setAt(tabs.length - 1);
      }
      void loadTab(path);
    }
    void reveal(path);
  }

  async function loadTab(path: string) {
    const now = tabs.find((x) => x.path === path);
    if (!now) return;
    // Answers for a repository left meanwhile are dropped: the next one may have a tab at the same path.
    const session = props.session;
    const left = () => session !== props.session;
    try {
      const linkPromise = api.linkInfo(session, path);
      if (now.md) {
        // Fetch link info and rendered HTML in parallel so normal Markdown opens in one round-trip.
        // If the path turns out to be a symlink, the render result or error is discarded.
        const renderPromise = api.mdRender(session, path).then(
          (rendered) => ({ ok: true as const, rendered }),
          (err) => ({ ok: false as const, err }),
        );
        const link = await linkPromise;
        if (left()) return;
        if (link) {
          patch(path, { link, mode: "view", rendered: undefined, backlinks: undefined, backlinksLoaded: undefined, file: undefined, loading: false });
          return;
        }
        const res = await renderPromise;
        if (left()) return;
        if (!res.ok) throw res.err;
        patch(path, { link: undefined, rendered: res.rendered, loading: false });
      } else {
        const link = await linkPromise;
        if (left()) return;
        if (link) {
          patch(path, { link, mode: "view", rendered: undefined, backlinks: undefined, backlinksLoaded: undefined, file: undefined, loading: false });
          return;
        }
        patch(path, { link: undefined, loading: false });
      }
      // If arriving to find a line, show that line right away — in the editor if the text is editable, otherwise in the view.
      const latest = tabs.find((y) => y.path === path);
      if (now.line) await beginEdit(path, true);
      else if (latest && !latest.dirty && latest.mode === "view") {
        const initialMode = hasRenderedView(path) ? settings.defaultMdView : settings.defaultFileView;
        if (initialMode !== "view") {
          await beginEdit(path, true, initialMode);
          if (initialMode === "split" && tabs.find((y) => y.path === path)?.mode === "split") {
            void refreshPreview(path);
          }
        }
      }
    } catch (e) {
      if (left()) return;
      // A file that isn't there: say so plainly and drop its empty tab, unless it holds edits.
      if (e instanceof ApiError && e.code === "not-found") {
        props.onError(t("error.fileGone", { path }));
        const index = tabs.findIndex((x) => x.path === path);
        if (index >= 0 && !tabs[index].dirty) return closeTab(index);
      } else props.onError(e);
    } finally {
      if (!left()) patch(path, { loading: false });
    }
    if (!left()) void refreshMarks(path);
  }

  /// Enters edit. Reads the text the first time. For files that can't be edited, shows the reason and stays in view.
  async function beginEdit(path: string, quiet = false, mode: ViewMode = "edit") {
    const now = tabs.find((x) => x.path === path);
    if (!now || now.link) return;
    const session = props.session;
    try {
      let file = now.file;
      if (!file) {
        file = await api.textRead(session, path);
        if (session !== props.session) return;
        patch(path, { file, saved: file.text });
      }
      if (file.reason) {
        if (!quiet) props.onError(new Error(t(REASONS[file.reason] ?? "edit.reason.binary")));
        return;
      }
      // Load the syntax before creating the editor. The editor starts with the syntax it was created with.
      await loadLanguage(path);
      if (session !== props.session) return;
      patch(path, { mode });
    } catch (e) {
      if (session === props.session) props.onError(e);
    }
  }

  const textOf = (path: string) => states.get(path)?.doc.toString();

  function stateFor(x: Tab): EditorState {
    const existing = states.get(x.path);
    if (existing) return existing;
    const path = x.path;
    const made = EditorState.create({
      doc: x.file?.text ?? "",
      extensions: [
        lineNumbers(),
        history(),
        drawSelection(),
        highlightActiveLine(),
        search({ top: true }),
        EditorView.lineWrapping,
        HIGHLIGHT,
        foldGutter(),
        searchPhrases(),
        marksField,
        // Markdown also colors inside code blocks in their language (syntaxes load when a block appears).
        ...(isMarkdown(path) ? [markdown({ codeLanguages: languages })] : languageOf(path)),
        keymap.of([
          {
            key: "Mod-s",
            run: () => {
              void save(path);
              return true;
            },
          },
          // Replace — ⌥⌘F on Mac, Ctrl+H elsewhere (the common combination). Opens the find box and focuses the replace box.
          { key: "Ctrl-h", mac: "Mod-Alt-f", run: openReplace },
          indentWithTab,
          ...defaultKeymap,
          ...historyKeymap,
          ...searchKeymap,
          ...foldKeymap,
        ]),
        EditorView.updateListener.of((update) => {
          if (!update.docChanged) return;
          const now = tabs.find((y) => y.path === path);
          if (!now) return;
          scheduleMarks(path);
          // Don't compare the whole text. Different lengths mean changed; compare only when equal.
          const doc = update.state.doc;
          const dirty = !!now.convert || doc.length !== now.saved.length || doc.toString() !== now.saved;
          if (dirty !== now.dirty) patch(path, dirty && !now.pinned ? { dirty, pinned: true } : { dirty });
          if (settings.autoSave) schedule(path);
          scheduleDraft(path);
          if (now.mode === "split") {
            window.clearTimeout(previewTimer);
            previewTimer = window.setTimeout(() => void refreshPreview(path), PREVIEW_MS);
          }
        }),
      ],
    });
    states.set(path, made);
    return made;
  }

  function schedule(path: string) {
    window.clearTimeout(timers.get(path));
    timers.set(
      path,
      window.setTimeout(() => void save(path), AUTOSAVE_MS),
    );
  }

  // ── Drafts: unsaved edits kept between runs, outside the file ─────────────────────────────────────────
  const draftTimers = new Map<string, number>();
  function scheduleDraft(path: string) {
    if (!settings.keepDrafts) return;
    window.clearTimeout(draftTimers.get(path));
    draftTimers.set(
      path,
      window.setTimeout(() => void writeDraft(path), DRAFT_MS),
    );
  }
  // Turned on with edits already unsaved: they become drafts too, not only those typed from now on.
  createEffect(
    on(
      () => settings.keepDrafts,
      (keep) => {
        if (keep) for (const x of tabs) if (x.dirty) scheduleDraft(x.path);
      },
      { defer: true },
    ),
  );
  /// Draft writes under way, so a flush waits for them as well as for those not yet started.
  const draftWrites = new Set<Promise<void>>();

  /// Keeps the tab's unsaved edits as its draft, or forgets the draft when nothing is unsaved anymore.
  async function writeDraft(path: string) {
    window.clearTimeout(draftTimers.get(path));
    draftTimers.delete(path);
    const x = tabs.find((y) => y.path === path);
    if (!x?.file || !settings.keepDrafts) return;
    const session = props.session;
    if (!x.dirty) return dropDraft(path);
    const text = path === shownPath && editor ? editor.state.doc.toString() : textOf(path);
    if (text == null) return;
    const { file } = x;
    let finished = () => {};
    const writing = new Promise<void>((resolve) => (finished = resolve));
    draftWrites.add(writing);
    try {
      const done = await api.draftSave(session, {
        path,
        text,
        base: file.token,
        encoding: file.encoding,
        eol: file.eol,
        bom: file.bom,
        convert: x.convert,
        keep: tabs.map((y) => y.path),
      });
      if (done.evicted > 0) props.onNotice(t("draft.evicted", { count: done.evicted }));
    } catch (e) {
      console.error("draft_save", e);
    } finally {
      draftWrites.delete(writing);
      finished();
    }
  }

  function dropDraft(path: string) {
    window.clearTimeout(draftTimers.get(path));
    draftTimers.delete(path);
    void api.draftDrop(props.session, path).catch(() => {});
  }

  async function flushDrafts() {
    await Promise.all([...[...draftTimers.keys()].map((path) => writeDraft(path)), ...draftWrites]);
  }

  /// Opens a file's draft from an earlier run: the file as it is now underneath, the draft's text on top (one undo
  /// brings the file back). If the file changed since the draft was made, it is flagged so saving asks first.
  async function restoreDraft(path: string, draft: Draft) {
    const session = props.session;
    let file: TextFile;
    try {
      file = await api.textRead(session, path);
    } catch (e) {
      // Deleted meanwhile: the draft is all there is. Saving creates the file again.
      if (!(e instanceof ApiError && e.code === "not-found")) throw e;
      file = { text: "", encoding: draft.encoding, eol: draft.eol, eolSource: "file", eolCounts: { crlf: 0, lf: 0, cr: 0 }, bom: draft.bom, token: "", size: 0, reason: "" };
    }
    if (file.reason || session !== props.session) return;
    await loadLanguage(path);
    if (session !== props.session) return;
    const external = draft.base !== file.token;
    // The stamp the draft was made against, so saving over a file changed since then is caught.
    const base = { ...file, encoding: draft.encoding, eol: draft.eol, bom: draft.bom, token: draft.base };
    patch(path, { file: base, saved: file.text, convert: draft.convert || undefined, dirty: true, pinned: true, external, loading: false, mode: "edit" });
    const x = tabs.find((y) => y.path === path);
    if (!x) return;
    states.delete(path);
    const start = stateFor(x);
    states.set(path, start.update({ changes: { from: 0, to: start.doc.length, insert: draft.text } }).state);
    if (shownPath === path) shownPath = "";
    if (tab()?.path === path) mount(tab());
  }

  async function refreshPreview(path: string) {
    const text = path === shownPath && editor ? editor.state.doc.toString() : textOf(path);
    if (text == null) return;
    const session = props.session;
    try {
      const rendered = await api.mdPreview(session, text, isHtml(path));
      if (session === props.session && tab()?.path === path) setPreview(rendered);
    } catch (e) {
      console.error("md_preview", e);
    }
  }

  /// Attaches the current tab's state to the editor. The departing tab's state is saved.
  function mount(x: Tab | undefined) {
    if (!editor) return;
    if (shownPath && tabs.some((y) => y.path === shownPath)) states.set(shownPath, editor.state);
    if (!x || x.mode === "view" || !x.file || x.file.reason) {
      shownPath = "";
      return;
    }
    if (shownPath !== x.path) {
      editor.setState(stateFor(x));
      shownPath = x.path;
      if (x.marks) editor.dispatch({ effects: setMarks.of(x.marks.filter(() => x.file && !x.file.reason)) });
      void refreshMarks(x.path);
    }
    // When shown after being hidden, the size must be remeasured.
    requestAnimationFrame(() => {
      editor?.requestMeasure();
      if (editor) applyPlace(editor, x.path);
      if (x.line) {
        goLine(x.path, x.line);
        patch(x.path, { line: undefined });
      }
    });
  }

  function goLine(path: string, line: number) {
    if (!editor || shownPath !== path) return patch(path, { line });
    const doc = editor.state.doc;
    const target = doc.line(Math.max(1, Math.min(doc.lines, line)));
    editor.dispatch({ selection: { anchor: target.from }, effects: EditorView.scrollIntoView(target.from, { y: "center" }) });
    editor.focus();
  }

  /// Saves running now, by path. A save asked while one runs waits for it, then saves what is still unsaved — leaving
  /// would report the tab unsaved to someone waiting on it (switching branches, replacing in files).
  const savesRunning = new Map<string, Promise<void>>();
  async function save(path: string, force = false): Promise<void> {
    window.clearTimeout(timers.get(path));
    const running = savesRunning.get(path);
    if (running) {
      await running.catch(() => {});
      const after = tabs.find((x) => x.path === path);
      // Skip the follow-up write if the first save already cleared pending changes or stopped on an external conflict.
      if (!after || (!after.dirty && !after.convert) || (after.external && !force)) return;
      return save(path, force);
    }
    const run = saveNow(path, force);
    savesRunning.set(path, run);
    try {
      await run;
    } finally {
      if (savesRunning.get(path) === run) savesRunning.delete(path);
    }
  }

  async function saveNow(path: string, force: boolean) {
    const now = tabs.find((x) => x.path === path);
    if (!now?.file || now.saving) return;
    if (path === shownPath && editor) states.set(path, editor.state);
    const text = textOf(path);
    if (text == null) return;
    if (text === now.saved && !now.convert && !force) {
      // Nothing to write — a restored draft the same as the file, or typing undone. It isn't unsaved, then.
      if (now.dirty) {
        patch(path, { dirty: false });
        dropDraft(path);
      }
      return;
    }
    patch(path, { saving: true });
    // Tabs are those of the repository shown; once another is, an answer for this one must not touch its tabs.
    const session = props.session;
    try {
      const { file, convert } = now;
      const eol = convert ?? file.eol;
      const done = await api.textWrite(session, { path, text, encoding: file.encoding, eol, bom: file.bom, token: file.token, force });
      if (props.session !== session) return;
      // Typing may have gone on during the write. The editor itself is read (the stored state for the shown tab is
      // the one taken above), so that text stays marked unsaved and its draft is kept.
      const latest = liveText(path) ?? text;
      const after = tabs.find((x) => x.path === path);
      // A line-ending choice made during the write is still to be saved.
      const pending = after && after.convert !== convert ? after.convert : undefined;
      if (latest === text && !pending) dropDraft(path);
      else scheduleDraft(path);
      batch(() => {
        patch(path, { saved: text, dirty: latest !== text || !!pending, external: false, convert: pending });
        setTabs((x) => x.path === path, "file", "token", done.token);
        if (convert) {
          // The whole file now has one kind of line ending: the one chosen.
          const breaks = text.split("\n").length - 1;
          const counts = { crlf: 0, lf: 0, cr: 0, [convert]: breaks };
          setTabs((x) => x.path === path, "file", (f) => (f ? { ...f, eol: convert, eolSource: breaks > 0 ? "file" : f.eolSource, eolCounts: counts } : f));
        }
      });
      if (now.md) {
        const rendered = await api.mdRender(session, path);
        if (props.session === session) patch(path, { rendered });
      }
      if (props.session === session) void refreshMarks(path);
    } catch (e) {
      if (props.session !== session) return props.onError(e);
      if (e instanceof ApiError && e.code === "changed-on-disk") {
        patch(path, { external: true });
        props.confirm({
          title: t("edit.changedTitle"),
          body: t("edit.changedBody", { path }),
          note: t("edit.changedNote"),
          ok: t("edit.overwrite"),
          run: () => void save(path, true),
          alt: { label: t("edit.reload"), run: () => void reload(path) },
        });
      } else props.onError(e);
    } finally {
      if (props.session === session) patch(path, { saving: false });
    }
  }

  /// Rereads from disk and replaces the editor content with it. Text being edited is discarded (undo can bring it back).
  async function reload(path: string) {
    const session = props.session;
    try {
      const file = await api.textRead(session, path);
      // Another repository opened meanwhile: its draft and tab at this path are not this file's.
      if (session !== props.session) return;
      dropDraft(path);
      patch(path, { file, saved: file.text, dirty: false, external: false, convert: undefined });
      const state = path === shownPath && editor ? editor.state : states.get(path);
      if (state && !file.reason) {
        const change = state.update({ changes: { from: 0, to: state.doc.length, insert: file.text } });
        if (path === shownPath && editor) editor.dispatch(change);
        else states.set(path, change.state);
      }
      const now = tabs.find((x) => x.path === path);
      if (now?.md) {
        const rendered = await api.mdRender(session, path);
        if (session === props.session) patch(path, { rendered });
      }
    } catch (e) {
      if (session === props.session) props.onError(e);
    }
  }

  function closeTab(index: number, confirmed = false) {
    const x = tabs[index];
    if (!x) return;
    if (x.dirty && !confirmed) {
      // If saving failed (changed externally, unwritable characters), don't close. Closing would lose the edits.
      if (settings.autoSave) {
        return void save(x.path).then(() => {
          const now = tabs.findIndex((y) => y.path === x.path);
          if (now >= 0 && !tabs[now].dirty) closeTab(now, true);
        });
      }
      return props.confirm({
        title: t("edit.unsavedTitle"),
        body: t("edit.unsavedBody", { path: x.path }),
        ok: t("edit.discard"),
        run: () => closeTab(tabs.findIndex((y) => y.path === x.path), true),
        // Closes only once saved: a failed save (changed on disk, unwritable characters) leaves the tab and its edits.
        alt: {
          label: t("edit.saveAndClose"),
          run: () =>
            void save(x.path).then(() => {
              const now = tabs.findIndex((y) => y.path === x.path);
              if (now >= 0 && !tabs[now].dirty) closeTab(now, true);
            }),
        },
      });
    }
    window.clearTimeout(timers.get(x.path));
    // Closed with edits unsaved: they were thrown away, so their draft goes too.
    if (x.dirty) dropDraft(x.path);
    states.delete(x.path);
    if (shownPath === x.path) shownPath = "";
    batch(() => {
      setTabs((list) => list.filter((_, i) => i !== index));
      setAt((i) => Math.min(tabs.length - 1, i > index ? i - 1 : i));
    });
  }

  /// Path in the working folder and full path on the PC. On Windows, separators are converted to its own.
  const absolute = (path: string) => {
    const root = props.root.replace(/[\\/]+$/, "");
    return root.includes("\\") ? `${root}\\${path.replace(/\//g, "\\")}` : `${root}/${path}`;
  };
  const copyItems = (path: string): MenuItem[] => [
    { label: t("edit.copyRelative"), run: () => copyText(path) },
    { label: t("edit.copyAbsolute"), run: () => copyText(absolute(path)) },
  ];

  /// Closes several tabs. Unsaved text is saved if autosave is on; if off, asks once for all.
  /// `how` — `ask` on the first call, `saved` after saving finished (anything still left isn't closed), `discard` after choosing to discard.
  async function closeMany(paths: string[], how: "ask" | "saved" | "discard" = "ask", focus?: string) {
    const dirty = paths.filter((p) => tabs.find((x) => x.path === p)?.dirty);
    if (dirty.length > 0 && how === "ask") {
      if (!settings.autoSave) {
        return props.confirm({
          title: t("edit.unsavedTitle"),
          body: t("edit.unsavedMany", { count: dirty.length }),
          items: dirty,
          ok: t("edit.discard"),
          run: () => void closeMany(paths, "discard", focus),
          alt: {
            label: t("edit.saveAndClose"),
            run: () => void (async () => {
              for (const p of dirty) await save(p);
              await closeMany(paths, "saved", focus);
            })(),
          },
        });
      }
      for (const p of dirty) await save(p);
      how = "saved";
    }
    const keep = focus ?? tab()?.path;
    for (const p of paths) {
      const index = tabs.findIndex((x) => x.path === p);
      if (index < 0) continue;
      // Tabs whose save failed are kept (changed externally, etc.). That tab's prompt is showing.
      if (tabs[index].dirty && how !== "discard") continue;
      closeTab(index, true);
    }
    const kept = tabs.findIndex((x) => x.path === keep);
    if (kept >= 0) setAt(kept);
  }

  /// "Reveal in File Explorer / Finder / file manager" — the system's own window, so only in the app.
  const osReveal = /Mac/.test(navigator.platform) ? "edit.revealMac" : /Win/.test(navigator.platform) ? "edit.revealWin" : "edit.revealLinux";
  const osRevealItem = (path: string) =>
    isTauri ? [{ label: t(osReveal), run: () => void api.reveal(props.session, path).catch((e) => props.onError(e)) }] : [];
  /// "Open with Default App / Application" — hands a file to the program the system has set for its type, so only in
  /// the app. A file that could run as a program comes back as `risky` and is opened only after asking.
  const osOpen = /Mac/.test(navigator.platform) ? "edit.openDefaultMac" : /Win/.test(navigator.platform) ? "edit.openDefaultWin" : "edit.openDefaultLinux";
  function openDefault(path: string, confirmed = false) {
    api.openDefault(props.session, path, confirmed).catch((e) => {
      if (!(e instanceof ApiError && e.code === "risky")) return props.onError(e);
      props.confirm({
        title: t("edit.openRiskyTitle"),
        body: t("edit.openRiskyBody", { path }),
        note: t("edit.openRiskyNote"),
        ok: t(osOpen),
        run: () => openDefault(path, true),
      });
    });
  }
  const openDefaultItem = (path: string) => (isTauri ? [{ label: t(osOpen), run: () => openDefault(path) }] : []);
  /// Both ways of finding a tab's file: in the system's file manager, and in the tree here.
  const revealItems = (path: string) => [...osRevealItem(path), { label: t("edit.revealInTree"), run: () => void reveal(path, true) }];

  /// Tab context menu. Names and order follow VS Code's.
  function tabMenu(event: MouseEvent, index: number) {
    event.preventDefault();
    const x = tabs[index];
    if (!x) return;
    const paths = tabs.map((y) => y.path);
    const others = paths.filter((p) => p !== x.path);
    const right = paths.slice(index + 1);
    const saved = tabs.filter((y) => !y.dirty).map((y) => y.path);
    props.menu(event, [
      ...(x.pinned ? [] : [{ label: t("edit.keepOpen"), run: () => patch(x.path, { pinned: true }) }]),
      { label: t("edit.closeTab"), run: () => closeTab(tabs.findIndex((y) => y.path === x.path)) },
      { label: t("edit.closeOthers"), disabled: others.length === 0, run: () => void closeMany(others, "ask", x.path) },
      { label: t("edit.closeRight"), disabled: right.length === 0, run: () => void closeMany(right) },
      { label: t("edit.closeSaved"), disabled: saved.length === 0, run: () => void closeMany(saved) },
      { label: t("edit.closeAll"), run: () => void closeMany(paths) },
      null,
      { label: t("fh.title"), disabled: !!props.folder || !!repoOf(x.path), run: () => setHistoryOf(x.path) },
      ...copyItems(x.path),
      null,
      ...revealItems(x.path),
    ]);
  }

  /// Where the screen was when switching between view and edit, carried to the other side: the line at the top and,
  /// when both sides hold the same text, the selection.
  let place: { path: string; line: number; sel?: { anchor: number; head: number }; doc?: Doc } | undefined;

  function capture(x: Tab): typeof place {
    const fromEditor = (view: EditorView) => {
      const { anchor, head } = view.state.selection.main;
      return { path: x.path, line: topLine(view), sel: { anchor, head }, doc: view.state.doc };
    };
    if (x.mode !== "view") return editor && shownPath === x.path ? fromEditor(editor) : undefined;
    if (x.md) {
      // Rendered Markdown: the source line from the markers the core puts in each block.
      const box = viewBox();
      if (!box?.isConnected) return undefined;
      const list = readAnchors(box);
      return { path: x.path, line: yToLine(list, box.scrollTop, list[list.length - 1]?.line ?? 0, box.scrollHeight) };
    }
    // Pretty (indented) text has lines of its own that don't match the file's.
    const data = whole();
    return viewer && data && !data.formatted && viewerPath === x.path ? fromEditor(viewer) : undefined;
  }

  /// Puts a carried place into an editor (the edit one or the view-only one). The selection goes along only onto the same text.
  function applyPlace(view: EditorView, path: string) {
    const now = place;
    if (now?.path !== path) return;
    place = undefined;
    const doc = view.state.doc;
    if (now.sel && now.doc?.eq(doc)) view.dispatch({ selection: EditorSelection.single(now.sel.anchor, now.sel.head) });
    scrollToLine(view, now.line);
  }

  function setMode(mode: ViewMode) {
    const x = tab();
    if (!x || x.link || mode === x.mode) return;
    if (mode === "view") {
      if (cantViewUnsaved(x)) {
        props.onError(new Error(t("edit.cantViewUnsaved")));
        return;
      }
      if (shownPath === x.path && editor) states.set(x.path, editor.state);
      place = capture(x);
      if (x.md && x.file) {
        const live = liveText(x.path) ?? x.file.text;
        const session = props.session;
        void api.mdPreview(session, live, isHtml(x.path)).then(
          (rendered) => {
            const now = tabs.find((y) => y.path === x.path);
            if (!now || session !== props.session) return;
            patch(x.path, {
              rendered: { ...rendered, token: now.rendered?.token ?? "", format: now.rendered?.format ?? null },
              mode: "view",
            });
          },
          (e) => session === props.session && props.onError(e),
        );
        return;
      }
      if (!x.md) {
        if (viewText()?.path === x.path) setViewText(undefined);
        setViewRev((n) => n + 1);
      }
      return patch(x.path, { mode: "view" });
    }
    place = capture(x);
    // A file about to be edited is pinned — clicking another file must not replace the tab being edited.
    if (!x.pinned) patch(x.path, { pinned: true });
    void beginEdit(x.path, false, mode).then(() => {
      if (mode === "split") void refreshPreview(x.path);
    });
  }

  // ── Rendered view: filling images and links ─────────────────────────────────────────
  const [names, setNames] = createSignal<string[]>([]);
  /// Whether this repository's names have been asked for once: until then, an empty list means "not read yet".
  const [namesRead, setNamesRead] = createSignal(false);
  let namesFor = -1;
  async function loadNames(force = false) {
    if (!force && namesFor === props.session && namesRead()) return names();
    const session = props.session;
    try {
      const listed = await api.fileNames(session);
      if (props.session !== session) return names();
      namesFor = session;
      setNames(listed.names);
    } catch (e) {
      if (props.session !== session) return names();
      props.onError(e);
    }
    setNamesRead(true);
    return names();
  }

  // ── Find in rendered Markdown ─────────────────────────────────────────
  // The rendered view is HTML, not the editor, so the editor's find box can't be used. A separate box with the same look and keys is provided.
  // Matches are marked by wrapping text pieces in <mark> — the document HTML is sanitized by the core, so only text pieces are handled.
  const [mdFindOpen, setMdFindOpen] = createSignal(false);
  const [mdQuery, setMdQuery] = createSignal("");
  const [mdCase, setMdCase] = createSignal(false);
  const [mdCount, setMdCount] = createSignal(0);
  const [mdAt, setMdAt] = createSignal(0);
  let mdFindBox: HTMLInputElement | undefined;

  function clearMdMarks() {
    const box = viewBox();
    if (!box) return;
    for (const mark of [...box.querySelectorAll("mark.md-hit")]) {
      const parent = mark.parentNode;
      if (!parent) continue;
      parent.replaceChild(document.createTextNode(mark.textContent ?? ""), mark);
      parent.normalize();
    }
  }

  function runMdFind(reset = true) {
    clearMdMarks();
    const query = mdQuery();
    const box = viewBox();
    if (!box || !query) return void (setMdCount(0), setMdAt(0));
    // Without "match case", the same folding as everywhere else (accents, `ß`, full width). Ranges are found in the
    // text itself, never in a lowercased copy whose length can differ (`İ`).
    const nextHit = (text: string, from: number): [number, number] | undefined => {
      if (mdCase()) {
        const at = text.indexOf(query, from);
        return at >= 0 ? [at, at + query.length] : undefined;
      }
      const hit = findFolded(text.slice(from), query);
      return hit && [hit[0] + from, hit[1] + from];
    };
    // Not inside a drawn diagram, nor the code it stands for (see `hiddenFromFind`).
    const walker = document.createTreeWalker(box, NodeFilter.SHOW_TEXT, {
      acceptNode: (node) => (hiddenFromFind(node) ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_ACCEPT),
    });
    const nodes: Text[] = [];
    while (walker.nextNode()) nodes.push(walker.currentNode as Text);
    let count = 0;
    for (const node of nodes) {
      const text = node.data;
      let from = 0;
      let hit = nextHit(text, from);
      if (!hit) continue;
      const pieces = document.createDocumentFragment();
      while (hit && hit[1] > hit[0]) {
        pieces.append(text.slice(from, hit[0]));
        const mark = document.createElement("mark");
        mark.className = "md-hit";
        mark.textContent = text.slice(hit[0], hit[1]);
        pieces.append(mark);
        count++;
        from = hit[1];
        hit = nextHit(text, from);
      }
      pieces.append(text.slice(from));
      node.replaceWith(pieces);
    }
    setMdCount(count);
    const next = reset ? 0 : Math.min(mdAt(), Math.max(0, count - 1));
    setMdAt(next);
    showMdHit(next);
  }

  function showMdHit(index: number) {
    const box = viewBox();
    if (!box) return;
    const marks = [...box.querySelectorAll<HTMLElement>("mark.md-hit")];
    marks.forEach((m, i) => m.classList.toggle("current", i === index));
    marks[index]?.scrollIntoView({ block: "center" });
  }

  function moveMd(delta: number) {
    const count = mdCount();
    if (count === 0) return;
    const next = (mdAt() + delta + count) % count;
    setMdAt(next);
    showMdHit(next);
  }

  function openMdFind() {
    setMdFindOpen(true);
    queueMicrotask(() => {
      mdFindBox?.focus();
      mdFindBox?.select();
      if (mdQuery()) runMdFind(false);
    });
  }

  function closeMdFind() {
    clearMdMarks();
    setMdFindOpen(false);
  }

  /// Opens the file viewer's find box, set by the viewer while one is shown.
  let fileFind: (() => boolean) | undefined;

  /// Opens the find box that fits the current screen.
  function findInFile() {
    if (diffing() || historyOf()) return;
    const x = tab();
    if (!x || x.link) return;
    if (x.mode !== "view" && editor && shownPath === x.path) return void openSearchPanel(editor);
    if (x.mode === "view" && x.md) return openMdFind();
    if (x.mode === "view" && whole() && viewer) return void openSearchPanel(viewer);
    // Text over 5 MB and PDFs show in the file viewer — open that viewer's find box. Images and binaries have none.
    fileFind?.();
  }

  /// Wraps a code block so a copy button can sit at its top right. The button stays put when the block scrolls sideways,
  /// because it belongs to the wrapper, not to the scrolling `pre`. It holds only an icon, so find-in-page never matches it.
  function addCopyButton(pre: HTMLPreElement) {
    const wrap = document.createElement("div");
    wrap.className = "md-code-box";
    const button = document.createElement("button");
    button.type = "button";
    button.className = "md-code-copy";
    button.title = t("edit.copyCode");
    button.setAttribute("aria-label", t("edit.copyCode"));
    button.append(iconElement("copy"));
    pre.replaceWith(wrap);
    wrap.append(pre, button);
  }

  /// Copies the code of the block whose copy button was pressed — the plain text, without highlight tags.
  /// For 1.5 s the icon turns into a check and the tooltip says it was copied.
  function copyCode(button: HTMLButtonElement) {
    const code = button.parentElement?.querySelector("pre.md-code code");
    if (!code) return;
    copyText(code.textContent ?? "");
    const done = t("edit.copiedCode");
    button.replaceChildren(iconElement("check"));
    button.classList.add("done");
    button.title = done;
    button.setAttribute("aria-label", done);
    window.setTimeout(() => {
      if (!button.isConnected) return;
      button.replaceChildren(iconElement("copy"));
      button.classList.remove("done");
      button.title = t("edit.copyCode");
      button.setAttribute("aria-label", t("edit.copyCode"));
    }, 1500);
  }

  /// Inserts the rendered HTML and fills in images from the repository. The core has already turned internet images into text.
  function fill(box: HTMLDivElement | undefined, html: string | undefined, from: string) {
    if (!box) return;
    // The same file again (the preview while typing): its diagrams stay where they were until redrawn.
    const kept = box.dataset.from === from ? keepDiagrams(box) : [];
    box.dataset.from = from;
    box.innerHTML = html ?? "";
    for (const pre of box.querySelectorAll<HTMLPreElement>("pre.md-code")) addCopyButton(pre);
    if (box.querySelector('pre.md-code[data-lang="mermaid" i]')) {
      // Diagrams change the height of what is below them: remeasure the scroll-sync positions as each is drawn, and
      // mark matches again, as the code a diagram replaces is no longer searched.
      void drawDiagrams(box, kept, () => {
        if (box === previewBox) sync.invalidate();
        if (box === viewBox() && mdFindOpen()) runMdFind(false);
      });
    }
    if (box === previewBox) sync.invalidate();
    // Inserting new text removes match marks. If the find box is open, search again.
    if (box === viewBox() && mdFindOpen()) queueMicrotask(() => runMdFind(false));
    const session = props.session;
    for (const img of box.querySelectorAll<HTMLImageElement>("img.md-image")) {
      const path = resolvePath(from, safeDecode(img.dataset.path ?? "", decodeURI).split("#")[0]);
      if (!path) continue;
      void api
        .fileOpen(session, { commit: null, path, encoding: null })
        .then((info) => {
          // When an image loads, blocks below shift. Remeasure the scroll-sync positions.
          if (box === previewBox) img.addEventListener("load", sync.invalidate, { once: true });
          if (info.image) img.src = info.image;
          else img.replaceWith(document.createTextNode(`[${img.alt || path}]`));
        })
        .catch(() => img.replaceWith(document.createTextNode(`[${img.alt || path}]`)));
    }
  }

  async function follow(from: string, target: string) {
    const [raw, fragment] = target.split("#");
    if (!raw) return jump(fragment ?? "");
    const all = await loadNames();
    const decoded = safeDecode(raw, decodeURI);
    const direct = resolvePath(from, decoded);
    // As written, then with `.md` appended, and failing that, a document with the same name anywhere (wiki link).
    const candidates = [direct, direct && `${direct}.md`].filter((p): p is string => !!p);
    let found = candidates.find((p) => all.includes(p));
    if (!found) {
      const wanted = baseOf(decoded).toLowerCase();
      found = all.find((p) => {
        const base = baseOf(p).toLowerCase();
        return base === wanted || base === `${wanted}.md` || base === `${wanted}.markdown`;
      });
    }
    if (!found) return props.onError(new Error(t("edit.linkMissing", { target: decoded })));
    openTab(found);
    if (fragment) setTimeout(() => jump(fragment), 300);
  }

  /// Goes to a spot in the document. Either a heading number (`h-3`) or a name made from the heading text.
  function jump(fragment: string) {
    const x = tab();
    const box = x?.mode === "split" ? previewBox : viewBox();
    if (!x || !box || !fragment) return;
    const headings = (x.mode === "split" ? preview() : x.rendered)?.headings ?? [];
    const wanted = slug(safeDecode(fragment, decodeURIComponent));
    const id = headings.find((h) => h.id === fragment)?.id ?? headings.find((h) => slug(h.text) === wanted)?.id ?? fragment;
    if (id) box.querySelector(`#${CSS.escape(id)}`)?.scrollIntoView({ block: "start" });
  }

  function onDocClick(e: MouseEvent) {
    const copy = (e.target as HTMLElement).closest<HTMLButtonElement>("button.md-code-copy");
    if (copy) return copyCode(copy);
    const toggle = (e.target as HTMLElement).closest<HTMLButtonElement>("button.md-code-toggle");
    if (toggle) {
      toggleDiagramCode(toggle);
      // The code shown or hidden changes what find can match.
      if (e.currentTarget === viewBox() && mdFindOpen()) runMdFind(false);
      return;
    }
    const anchor = (e.target as HTMLElement).closest<HTMLElement>("a");
    if (!anchor) return;
    e.preventDefault();
    const x = tab();
    if (!x || !anchor.classList.contains("md-link")) return;
    const outside = anchor.dataset.href;
    if (outside) {
      // Don't open right away as the document says. Show where it goes and ask.
      return props.confirm({
        title: t("edit.openOutsideTitle"),
        body: outside,
        safe: true,
        ok: t("edit.openOutside"),
        run: () => void api.openExternal(props.session, outside).catch(props.onError),
      });
    }
    if (anchor.dataset.path) void follow(x.path, anchor.dataset.path);
  }

  // ── Quick open and find in folder ─────────────────────────────────────────
  const [quick, setQuick] = createSignal(false);
  const [quickText, setQuickText] = createSignal("");
  const [quickAt, setQuickAt] = createSignal(0);
  let quickList: HTMLUListElement | undefined;
  followCursor(quickAt, () => quickList);
  /// Typed as `name/…` (or the path of one), quick open looks in that repository inside instead.
  const quickRepo = createMemo(() => {
    if (!quick()) return undefined;
    const q = quickText().trim();
    const usable = searchableRepos().sort((a, b) => b.path.length - a.path.length);
    // Full paths first, then last names: `app/` is the repository `app`, not `examples/app` met by its name.
    for (const n of usable) if (q.startsWith(`${n.path}/`)) return { repo: n.path, rest: q.slice(n.path.length + 1) };
    for (const n of usable) {
      const name = baseOf(n.path);
      if (q.startsWith(`${name}/`)) return { repo: n.path, rest: q.slice(name.length + 1) };
    }
    return undefined;
  });
  // Keyed by a string, so typing past the repository's name doesn't list its files again.
  const [repoNames] = createResource(
    () => {
      const repo = quickRepo()?.repo;
      return repo ? `${props.session}\0${repo}` : undefined;
    },
    (key) => {
      const [session, repo] = key.split("\0");
      return api.nestedFileNames(Number(session), repo).then((r) => r.names).catch(() => [] as string[]);
    },
  );
  const quickHits = createMemo(() => {
    if (!quick()) return [];
    const inRepo = quickRepo();
    const pool = inRepo ? (repoNames.loading ? [] : (repoNames() ?? [])) : names();
    const q = inRepo ? inRepo.rest.trim() : quickText().trim();
    if (!q) return pool.slice(0, 50);
    const scored: { path: string; score: number }[] = [];
    for (const path of pool) {
      // Rank higher for name matches, lower for path-only matches.
      const score = fuzzy(baseOf(path), q) * 2 || fuzzy(path, q);
      if (score > 0) scored.push({ path, score });
    }
    scored.sort((a, b) => b.score - a.score || a.path.length - b.path.length);
    return scored.slice(0, 50).map((s) => s.path);
  });

  const [side, setSide] = createSignal<"tree" | "find">("tree");
  const [findText, setFindText] = createSignal("");
  const [findCase, setFindCase] = createSignal(false);
  /// Search the repositories inside too. Their results can't be replaced in: they belong to those repositories.
  const [findNested, setFindNested] = createSignal(false);
  const [found, setFound] = createSignal<GrepResult>();
  const [finding, setFinding] = createSignal(false);
  let findBox: HTMLInputElement | undefined;
  let replaceBox: HTMLInputElement | undefined;
  const [showReplace, setShowReplace] = createSignal(false);
  const [replaceText, setReplaceText] = createSignal("");
  const [replacing, setReplacing] = createSignal(false);
  let findTimer = 0;
  /// Timers that only update the screen (unlike saves and drafts, which still write when they fire).
  function stopViewTimers() {
    window.clearTimeout(previewTimer);
    window.clearTimeout(findTimer);
    window.clearTimeout(refreshTimer);
    for (const timer of markTimers.values()) window.clearTimeout(timer);
    markTimers.clear();
  }
  onCleanup(stopViewTimers);
  let findSeq = 0;
  /// Replace in files. First counts the places and asks for confirmation, then replaces.
  /// Text being edited is saved first — files on disk are changed, so unsaved text would diverge from them.
  async function replaceIn(paths: string[]) {
    const query = findText();
    if (!query || paths.length === 0 || replacing()) return;
    const replacement = replaceText();
    try {
      // Only the tabs of files being replaced: a failing save of another would ask about it while this asks too.
      for (const x of [...tabs]) if (x.dirty && paths.includes(x.path)) await save(x.path);
      // A file still unsaved (its save failed, or asks whether to overwrite) is not replaced on disk under it.
      if (tabs.some((x) => x.dirty && paths.includes(x.path))) return;
      const counted = await api.replaceInFiles(props.session, { query, replacement, caseSensitive: findCase(), paths, dryRun: true });
      if (counted.total === 0) return props.onNotice(t("edit.replaceNone"));
      props.confirm({
        title: t("edit.replaceTitle"),
        body: t("edit.replaceBody", { count: counted.total, files: counted.files.length, query, replacement }),
        items: counted.files.map((f) => `${f.path} (${f.count})`),
        note: t("edit.replaceNote"),
        ok: t("edit.replaceAll"),
        run: () => void runReplace(paths, query, replacement),
      });
    } catch (e) {
      props.onError(e);
    }
  }

  async function runReplace(paths: string[], query: string, replacement: string) {
    setReplacing(true);
    try {
      const done: ReplaceResult = await api.replaceInFiles(props.session, { query, replacement, caseSensitive: findCase(), paths, dryRun: false });
      const skipped = done.skipped.length ? t("edit.replaceSkipped", { count: done.skipped.length }) : "";
      props.onNotice(`${t("edit.replaceDone", { count: done.total, files: done.files.length })} ${skipped}`.trim());
      // Open tabs are resynced with the new content on disk. The result list is searched again too.
      await resync();
      runFind();
    } catch (e) {
      props.onError(e);
    } finally {
      setReplacing(false);
    }
  }

  function runFind() {
    window.clearTimeout(findTimer);
    const query = findText();
    if (!query) return setFound(undefined);
    findTimer = window.setTimeout(async () => {
      // Keep an earlier result from overwriting when a later query returns first.
      const seq = ++findSeq;
      setFinding(true);
      try {
        const result = await api.findInFiles(props.session, query, findCase(), findNested() && searchableRepos().length > 0);
        if (seq === findSeq) setFound(result);
      } catch (e) {
        if (seq === findSeq) props.onError(e);
      } finally {
        if (seq === findSeq) setFinding(false);
      }
    }, 250);
  }
  const foundGroups = createMemo(() => {
    const groups = new Map<string, { line: number; text: string }[]>();
    for (const hit of found()?.hits ?? []) {
      const list = groups.get(hit.path) ?? [];
      list.push(hit);
      groups.set(hit.path, list);
    }
    return [...groups];
  });

  // ── File operations ─────────────────────────────────────────
  /// The file whose change history window is open.
  const [historyOf, setHistoryOf] = createSignal<string>();
  const [naming, setNaming] = createSignal<{ title: string; value: string; run: (name: string) => Promise<void> }>();

  async function afterFileChange(dir: string) {
    await loadDir(dir);
    void loadNames(true);
    // A repository inside may have moved or gone with it.
    void loadRepos();
  }

  function create(inDir: string, folder: boolean) {
    setNaming({
      title: t(folder ? "edit.newFolder" : "edit.newFile"),
      value: inDir ? `${inDir}/` : "",
      run: async (name) => {
        await api.fileCreate(props.session, name, folder);
        // A name with folders in it ("a/b/c.md") may have made those folders. Open each one down to the new item and
        // read it, so the new item shows wherever it landed.
        const parents: string[] = [];
        for (let d = dirOf(name); d; d = dirOf(d)) parents.unshift(d);
        batch(() => {
          for (const d of parents) setExpanded(d, true);
        });
        await Promise.all([inDir, "", ...parents].filter((d, i, all) => all.indexOf(d) === i).map((d) => loadDir(d)));
        void loadNames(true);
        if (!folder) openTab(name, undefined, true);
      },
    });
  }

  function rename(entry: DirEntryDto) {
    setNaming({
      title: t("edit.rename"),
      value: entry.path,
      run: async (name) => {
        if (name === entry.path) return;
        // Save any text being edited first. Otherwise it would be saved under the old name, leaving two files.
        const inside = (path: string) => path === entry.path || path.startsWith(`${entry.path}/`);
        for (const x of tabs) if (x.dirty && inside(x.path)) await save(x.path);
        // A save that failed has put up its own prompt; renaming now would reopen the tab from disk and lose the edits.
        if (tabs.some((x) => x.dirty && inside(x.path))) return;
        await api.fileRename(props.session, entry.path, name);
        // An open tab follows to the new name.
        for (const x of [...tabs]) {
          if (x.path !== entry.path && !x.path.startsWith(`${entry.path}/`)) continue;
          const moved = name + x.path.slice(entry.path.length);
          const state = states.get(x.path);
          states.delete(x.path);
          const index = tabs.findIndex((y) => y.path === x.path);
          closeTab(index, true);
          if (state) states.delete(moved);
          openTab(moved, undefined, true);
        }
        await afterFileChange(dirOf(entry.path));
        if (dirOf(name) !== dirOf(entry.path)) {
          setExpanded(dirOf(name), true);
          await loadDir(dirOf(name));
        }
      },
    });
  }

  function remove(entry: DirEntryDto) {
    // Repositories inside go with the folder, history and all. Trashing can be undone, but unsaved edits are lost.
    const held = entry.dir && !entry.symlink ? repos().filter((n) => n.kind === "repo" && (n.path === entry.path || n.path.startsWith(`${entry.path}/`))) : [];
    const dirty = tabs.filter((x) => x.dirty && (x.path === entry.path || x.path.startsWith(`${entry.path}/`)));
    const notes: string[] = [];
    if (dirty.length > 0) notes.push(t("edit.deleteUnsaved", { count: dirty.length }));
    if (held.length > 0) notes.push(t("edit.deleteRepos", { count: held.length }));
    notes.push(t("edit.deleteNote"));
    props.confirm({
      title: t("edit.deleteTitle"),
      body: t(entry.dir ? "edit.deleteFolderBody" : "edit.deleteBody", { path: entry.path }),
      items: held.length > 0 ? held.map((n) => n.path) : undefined,
      note: notes.join(" "),
      ok: t("edit.delete"),
      run: () =>
        void (async () => {
          try {
            await api.fileDelete(props.session, entry.path);
            for (const x of [...tabs]) {
              if (x.path === entry.path || x.path.startsWith(`${entry.path}/`)) closeTab(tabs.findIndex((y) => y.path === x.path), true);
            }
            await afterFileChange(dirOf(entry.path));
          } catch (e) {
            props.onError(e);
          }
        })(),
    });
  }

  function treeMenu(event: MouseEvent, entry?: DirEntryDto) {
    event.preventDefault();
    const isRealDir = !!entry && entry.dir && !entry.symlink;
    const inDir = entry ? (isRealDir ? entry.path : dirOf(entry.path)) : "";
    const items: (MenuItem | null)[] = [];
    if (entry && !isRealDir) {
      items.push({ label: t("edit.open"), run: () => openTab(entry.path, undefined, true) });
      items.push({ label: t("edit.showChanges"), disabled: !marks().files.has(entry.path), run: () => props.onShowChanges(entry.path) });
      items.push({ label: t("fh.title"), disabled: !!props.folder || !!repoOf(entry.path), run: () => setHistoryOf(entry.path) });
      items.push(null);
    }
    if (entry?.repo && isRealDir) {
      const path = `${props.root.replace(/[\\/]+$/, "")}/${entry.path}`;
      items.push({ label: t("folder.openNested"), run: () => (props.onOpenNested ? props.onOpenNested(entry.path) : props.onOpenWorktree(path)) });
      items.push(null);
    }
    if (entry?.nested === "submodule-missing") {
      const registered = repos().some((n) => n.path === entry.path && n.registered);
      const update = props.onSubmoduleUpdate;
      items.push({
        label: registered ? t("nested.submoduleUpdate") : `${t("nested.submoduleUpdate")} — ${t("nested.unregistered")}`,
        disabled: !registered || !update,
        run: () => update?.(entry.path),
      });
      items.push(null);
    }
    items.push({ label: t("edit.newFile"), run: () => create(inDir, false) });
    items.push({ label: t("edit.newFolder"), run: () => create(inDir, true) });
    // A folder rereads itself and what's open inside it; the empty area rereads the whole explorer.
    if (!entry || isRealDir) items.push({ label: entry ? t("edit.refresh") : t("edit.refreshTree"), run: () => void refreshTree(entry?.path ?? "") });
    if (entry) {
      items.push(null);
      items.push({ label: t("edit.rename"), run: () => rename(entry) });
      items.push({ label: t("edit.delete"), danger: true, run: () => remove(entry) });
      items.push(null);
      items.push(...copyItems(entry.path));
    }
    // Files and folders, and on the empty area the working folder itself.
    const os = [...(entry && !isRealDir ? openDefaultItem(entry.path) : []), ...osRevealItem(entry?.path ?? "")];
    if (os.length) items.push(null, ...os);
    if (entry) setPicked(entry.path);
    props.menu(event, items);
  }

  /// Selects all readable text inside a DOM view container.
  function selectElementContents(container: HTMLElement | undefined) {
    if (!container) return;
    container.focus?.({ preventScroll: true });
    const selection = window.getSelection();
    if (!selection) return;
    const range = document.createRange();
    range.selectNodeContents(container);
    selection.removeAllRanges();
    selection.addRange(range);
  }

  /// Context menu for read-only views (Select All, Copy when text is selected, and Edit to switch to editing).
  function viewMenu(event: MouseEvent, surface: "viewer" | "md" | "preview" | "file" | "symlink") {
    const target = event.target as HTMLElement | null;
    // Keep the browser/OS edit menu inside in-view find inputs (.cm-panels, .viewer-bar).
    if (target?.closest(".cm-panels, .viewer-bar input, .viewer-bar select")) return;
    const x = tab();
    if (!x) return;

    let selected = "";
    let canSelectAll = true;
    let selectAll = () => {};

    if (surface === "viewer") {
      if (!viewer) return;
      selected = viewer.state.selection.ranges
        .filter((r) => !r.empty)
        .map((r) => viewer!.state.sliceDoc(r.from, r.to))
        .join("\n");
      if (!selected) selected = window.getSelection()?.toString() ?? "";
      canSelectAll = viewer.state.doc.length > 0;
      selectAll = () => {
        if (!viewer) return;
        viewer.dispatch({ selection: { anchor: 0, head: viewer.state.doc.length } });
        viewer.focus();
      };
    } else if (surface === "md" || surface === "preview") {
      const box = surface === "md" ? viewBox() : previewBox;
      selected = window.getSelection()?.toString() ?? "";
      canSelectAll = !!box && (box.textContent?.trim().length ?? 0) > 0;
      selectAll = () => selectElementContents(box);
    } else if (surface === "file") {
      selected = window.getSelection()?.toString() ?? "";
      const stage = (event.currentTarget as HTMLElement | null)?.querySelector<HTMLElement>(".lines-inner, .binary-view, .notice");
      canSelectAll = fileKind()?.kind !== "image" && fileKind()?.kind !== "pdf" && !!stage;
      selectAll = () => selectElementContents(stage ?? undefined);
    } else {
      selected = window.getSelection()?.toString() ?? "";
      const card = event.currentTarget as HTMLElement | null;
      canSelectAll = !!card;
      selectAll = () => selectElementContents(card ?? undefined);
    }

    const items: (MenuItem | null)[] = [
      { label: t("menu.selectAll"), disabled: !canSelectAll, run: selectAll },
      { label: t("menu.copy"), disabled: !selected, run: () => copyText(selected) },
    ];
    if (surface !== "preview" && x.mode === "view" && canEdit(x)) {
      items.push(null, { label: t("menu.edit"), run: () => setMode("edit") });
    }
    props.menu(event, items);
  }

  // ── Following changes ─────────────────────────────────────────
  /// The working folder changed. Rereads expanded folders and checks whether open files changed externally.
  /// With `only`, just those open files are checked (folders aren't reread).
  async function resync(only?: string[]) {
    const session = props.session;
    if (!only) {
      await Promise.all(["", ...Object.keys(dirs).filter((d) => d && expanded[d])].map((d) => loadDir(d)));
      if (session !== props.session) return;
      // Files edited in them touch neither their HEAD nor their index, so they are counted again here too.
      void countRepos(shownRepos());
    }
    for (const x of [...tabs]) {
      if (session !== props.session) return;
      if (only && !only.includes(x.path)) continue;
      // Not read yet (a restored tab never opened, or one still loading): it is read in full when opened.
      // Rendering it here would leave it marked as loading with content set, so opening it would never read it,
      // and a symbolic link would never be recognized as one.
      if (x.loading) continue;
      try {
        if (x.link) {
          const link = await api.linkInfo(session, x.path);
          if (session !== props.session) return;
          if (link) patch(x.path, { link });
          else {
            patch(x.path, { link: undefined, loading: true });
            void loadTab(x.path);
          }
          continue;
        }
        if (x.file) {
          const file = await api.textRead(session, x.path);
          if (session !== props.session) return;
          // The same content can still have new change marks (a commit made in Git mode), so those are reread below.
          if (file.token !== x.file.token) {
            // With no text being edited, quietly follow. Otherwise just flag it and ask when saving.
            if (x.dirty) patch(x.path, { external: true });
            else {
              await reload(x.path);
              if (session !== props.session) return;
              // The reading view shows its own copy of the text.
              if (x.path === tab()?.path) setViewRev((n) => n + 1);
            }
          }
        } else if (x.md) {
          const rendered = await api.mdRender(session, x.path);
          if (session !== props.session) return;
          if (rendered.token !== x.rendered?.token) patch(x.path, { rendered, backlinksLoaded: false });
        } else if (x.path === tab()?.path) setViewRev((n) => n + 1);
        if (x.path === tab()?.path) void refreshMarks(x.path);
      } catch (e) {
        if (session !== props.session) return;
        // The file was deleted. Close the tab if there's no text being edited.
        if (e instanceof ApiError && e.code === "not-found" && !x.dirty) closeTab(tabs.findIndex((y) => y.path === x.path), true);
      }
    }
  }

  // A repository change starts from scratch. Saving before leaving is triggered by the parent via `flush`.
  let stale = false;
  createEffect(
    on(
      () => props.session,
      (session, before) => {
        // `on` runs whenever what it reads is set, even to the same value: only a different repository starts over.
        if (session === before) return;
        // Pending previews, marks, and a find typed a moment ago belong to the repository left.
        stopViewTimers();
        for (const timer of timers.values()) window.clearTimeout(timer);
        timers.clear();
        for (const timer of draftTimers.values()) window.clearTimeout(timer);
        draftTimers.clear();
        states.clear();
        shownPath = "";
        viewerPath = "";
        stale = false;
        pendingDirs.clear();
        batch(() => {
          setTabs([]);
          setAt(-1);
          setDirs({});
          for (const key of Object.keys(expanded)) setExpanded(key, undefined!);
          setFound(undefined);
          setFindText("");
          setNames([]);
          setNamesRead(false);
          setPicked("");
          // What was shown of a file there (the same path may exist here), and a diff or history open on it.
          setViewText(undefined);
          setFileKind(undefined);
          setPreview(undefined);
          setDiffing(undefined);
          setHistoryOf(undefined);
          // A find still running, and boxes asking about the repository left.
          setFinding(false);
          setFindNested(false);
          setQuick(false);
          setNaming(undefined);
          setRepos([]);
        });
        findSeq++;
        namesFor = -1;
        void restore(props.root);
      },
    ),
  );

  /// Remembers the edit-mode screen (open tabs, selected tab, expanded folders) per repository.
  /// It survives visiting other repositories and restarting the app. Stored in settings keyed by repository path.
  let stateRoot = "";
  let restoring = false;
  /// Counts restores: one overtaken by a newer (another repository opened meanwhile) stops and leaves the state alone.
  let restoreSeq = 0;
  async function restore(root: string) {
    const seq = ++restoreSeq;
    const overtaken = () => seq !== restoreSeq;
    restoring = true;
    stateRoot = "";
    const saved = settings.editState[root];
    let started = "";
    try {
      await loadDir("");
      if (overtaken()) return;
      if (saved) {
        // Expand from the outermost folder. Folders deleted in the meantime are collapsed by loadDir.
        for (const dir of [...saved.expanded].sort((a, b) => a.split("/").length - b.split("/").length)) {
          setExpanded(dir, true);
          await loadDir(dir);
          if (overtaken()) return;
        }
        if (saved.tabs.length) {
          setTabs(saved.tabs.map((x) => ({ path: x.path, pinned: x.pinned, md: hasRenderedView(x.path), mode: "view" as ViewMode, loading: true, saved: "", dirty: false, saving: false, external: false })));
          const active = saved.tabs.findIndex((x) => x.path === saved.active);
          setAt(active >= 0 ? active : 0);
          setPicked(saved.active);
          // Read only the selected tab first. The rest are read when opened.
          const first = tabs[active >= 0 ? active : 0];
          if (first) {
            started = first.path;
            void loadTab(first.path);
          }
          // Symbolic links are told apart only by reading, so ask about the others now: their tabs get the link mark
          // right away. A link needs nothing more to show, so it counts as read.
          const session = props.session;
          for (const x of tabs) {
            if (x.path === started) continue;
            void api
              .linkInfo(session, x.path)
              .then((link) => {
                const now = tabs.find((y) => y.path === x.path);
                if (link && session === props.session && now?.loading && !now.rendered && !now.file) patch(x.path, { link, mode: "view", loading: false });
              })
              .catch(() => {});
          }
        }
      }
      await restoreDrafts(overtaken);
    } finally {
      if (!overtaken()) finishRestore(root, started);
    }
  }
  function finishRestore(root: string, started: string) {
    stateRoot = root;
    restoring = false;
    // A tab picked while restoring was skipped by the reading effect below (`restoring` isn't tracked). Read it now.
    const x = tab();
    if (x?.loading && !x.rendered && !x.file && !x.link && x.path !== started) void loadTab(x.path);
  }
  /// Reopens every file of this repository that has a draft, its tab included even if the tab wasn't kept.
  async function restoreDrafts(overtaken: () => boolean) {
    if (!settings.keepDrafts) return;
    const session = props.session;
    const paths = await api.draftPaths(session).catch(() => [] as string[]);
    if (overtaken() || session !== props.session) return;
    for (const path of paths) {
      const draft = await api.draftRead(session, path).catch(() => null);
      if (overtaken() || session !== props.session) return;
      if (!draft) continue;
      if (!tabs.some((x) => x.path === path)) {
        setTabs(tabs.length, { path, pinned: true, md: hasRenderedView(path), mode: "view", loading: true, saved: "", dirty: false, saving: false, external: false });
        if (at() < 0) setAt(0);
      }
      try {
        await restoreDraft(path, draft);
      } catch (e) {
        console.error("draft restore", path, e);
      }
      if (overtaken() || session !== props.session) return;
    }
  }
  // Selecting a tab reads it if not yet read (restored tabs read only the initially selected one).
  createEffect(() => {
    const x = tab();
    if (x?.loading && !x.rendered && !x.file && !x.link && !restoring) void loadTab(x.path);
  });
  createEffect(() => {
    const snapshot = {
      tabs: tabs.map((x) => ({ path: x.path, pinned: x.pinned })),
      active: tab()?.path ?? "",
      expanded: Object.keys(expanded).filter((k) => expanded[k]),
    };
    if (restoring || !stateRoot) return;
    setSettings("editState", stateRoot, snapshot);
  });
  // Deferred while hidden, then synced all at once when shown.
  createEffect(
    on(
      () => [props.rev, props.active] as const,
      ([, active], before) => {
        if (before && before[0] !== props.rev) stale = true;
        if (active && stale) {
          stale = false;
          pendingDirs.clear();
          void resync();
        } else if (active && pendingDirs.size > 0) {
          const changed = [...pendingDirs];
          pendingDirs.clear();
          void rereadDirs(changed);
        }
      },
      { defer: true },
    ),
  );
  createEffect(() => mount(tab()));
  createEffect(on(() => tab()?.path, () => mdFindOpen() && closeMdFind(), { defer: true }));
  createEffect(() => {
    const x = tab();
    const box = viewBox();
    fill(box, x?.mode === "view" ? x.rendered?.html : undefined, x?.path ?? "");
    // Coming from editing: scroll the rendered document to the editor's top line.
    const now = place;
    if (x?.mode === "view" && x.md && x.rendered && now?.path === x.path) {
      place = undefined;
      const last = (now.doc?.lines ?? 1) - 1;
      // The rendered document keeps settling for a few frames after it appears (it shrinks as it is laid out), so
      // the spot is set again each frame until its height holds still. A scroll by the user ends it.
      let frames = 0;
      let still = 0;
      let height = -1;
      const stop = () => (frames = Number.POSITIVE_INFINITY);
      box?.addEventListener("wheel", stop, { once: true, passive: true });
      box?.addEventListener("pointerdown", stop, { once: true });
      box?.addEventListener("keydown", stop, { once: true });
      const step = () => {
        if (!box?.isConnected || frames++ > 60) return;
        still = box.scrollHeight === height ? still + 1 : 0;
        height = box.scrollHeight;
        box.scrollTop = lineToY(readAnchors(box), now.line, last, box.scrollHeight);
        if (still < 3) requestAnimationFrame(step);
      };
      requestAnimationFrame(step);
    }
  });
  createEffect(() => {
    const x = tab();
    fill(previewBox, x?.mode === "split" ? preview()?.html : undefined, x?.path ?? "");
  });
  // Fetch backlinks lazily when the Outline panel is visible so opening a Markdown document never waits for a repo grep.
  createEffect(() => {
    const x = tab();
    if (!settings.showOutline || !x?.md || x.link || x.loading || x.backlinksLoaded) return;
    const session = props.session;
    const path = x.path;
    patch(path, { backlinksLoaded: true });
    void api
      .backlinks(session, path)
      .then((backlinks) => {
        if (session !== props.session) return;
        patch(path, { backlinks });
      })
      .catch(() => {});
  });

  // With wrap or pretty on, fetch the whole text. Refetched whenever the tab, settings, or file changes.
  createEffect(() => {
    const want = wantsWhole();
    viewRev();
    if (!want) return;
    const session = props.session;
    void api
      .textView(session, want.path, want.pretty, want.text)
      .then((data) => {
        const now = wantsWhole();
        if (session !== props.session || now?.path !== want.path || now.pretty !== want.pretty || now.text !== want.text) return;
        // Refetched every time the window regains focus. If the text is unchanged the view isn't rebuilt, so the scroll position
        // is kept and the screen doesn't flicker.
        const old = viewText();
        if (
          old?.path === want.path &&
          old.data.text === data.text &&
          old.data.formatted === data.formatted &&
          old.data.note === data.note &&
          old.data.reason === data.reason &&
          old.data.kind === data.kind
        )
          return;
        setViewText({ path: want.path, data });
      })
      .catch(props.onError);
  });
  createEffect(() => {
    const data = whole();
    const x = tab();
    if (!viewer || !data || !x) return;
    const path = x.path;
    const wrap = settings.viewWrap;
    // Shown after the syntax loads. If another tab was selected in the meantime, stop.
    void loadLanguage(path).then(() => {
      if (!viewer || tab()?.path !== path || whole() !== data) return;
      // If rereading the same file to replace it (edited externally), keep the viewing position.
      const keep = viewerPath === path ? viewer.scrollDOM.scrollTop : 0;
      viewerPath = path;
      viewer.setState(
        EditorState.create({
          doc: data.text,
          extensions: [
            lineNumbers(),
            foldGutter(),
            drawSelection(),
            search({ top: true }),
            HIGHLIGHT,
            searchPhrases(),
            marksField,
            ...languageOf(path),
            ...(wrap ? [EditorView.lineWrapping] : []),
            // Keep the cursor — selecting and finding text must work. Only editing is blocked.
            EditorState.readOnly.of(true),
            keymap.of([...defaultKeymap, ...searchKeymap, ...foldKeymap]),
          ],
        }),
      );
      if (!data.formatted) viewer.dispatch({ effects: setMarks.of(tab()?.marks ?? []) });
      requestAnimationFrame(() => {
        viewer?.requestMeasure();
        if (!viewer) return;
        // Coming from editing: the place carried from the editor wins over the one kept from before.
        if (place?.path === path) applyPlace(viewer, path);
        else if (keep) viewer.scrollDOM.scrollTop = keep;
      });
    });
  });

  // Remeasure when tabs are added or removed or the selection changes, and scroll a hidden selected tab into view.
  createEffect(
    on([() => tabs.length, at], () =>
      requestAnimationFrame(() => {
        if (!tabsBox) return;
        // Window or left panel resizes change the tab row width. The tab row disappears at 0 tabs and reappears, so reattach each time.
        tabsObserver.disconnect();
        tabsObserver.observe(tabsBox);
        tabsBox.querySelector<HTMLElement>(".edit-tab.on")?.scrollIntoView({ block: "nearest", inline: "nearest" });
        measureTabs();
      }),
    ),
  );

  onMount(() => {
    onCleanup(() => tabsObserver.disconnect());
    editor = new EditorView({ parent: editorBox, state: EditorState.create({ doc: "" }) });
    viewer = new EditorView({ parent: viewerBox, state: EditorState.create({ doc: "" }) });
    editor.scrollDOM.addEventListener("scroll", sync.fromEditor, { passive: true });
    const observer = new ResizeObserver(() => setTreeH(treeBox.clientHeight));
    observer.observe(treeBox);
    onCleanup(() => {
      observer.disconnect();
      editor?.destroy();
      viewer?.destroy();
      window.clearTimeout(refreshTimer);
      for (const timer of timers.values()) window.clearTimeout(timer);
    });
    props.handle({
      closeActive: () => {
        if (!tabs[at()]) return false;
        closeTab(at());
        return true;
      },
      open: openTab,
      convertEol: async (eol) => {
        let x: Tab | undefined = tab();
        if (!x || x.link) return;
        // Chosen while viewing: a conversion is an unsaved change, so start editing first (like the Edit button).
        if (x.mode === "view") {
          if (!x.pinned) patch(x.path, { pinned: true });
          await beginEdit(x.path);
          x = tabs.find((y) => y.path === x!.path);
        }
        if (!x?.file || x.file.reason || x.mode === "view") return;
        const convert = eol === x.file.eol ? undefined : eol;
        // What the editor holds now: for the shown tab the stored state is only updated when it is left.
        const text = liveText(x.path);
        const changed = text != null && text !== x.saved;
        patch(x.path, { convert, dirty: !!convert || changed, ...(convert ? { pinned: true } : {}) });
        if (convert && settings.autoSave) schedule(x.path);
        scheduleDraft(x.path);
      },
      // Before leaving the repository or switching branches. With drafts kept and autosave off, the files stay as
      // they are and the edits wait as drafts; otherwise they are saved, as before drafts existed.
      flush: async () => {
        if (settings.keepDrafts && !settings.autoSave) return flushDrafts().then(() => true);
        for (const x of [...tabs]) if (x.dirty) await save(x.path);
        return unsaved().size === 0;
      },
      flushDrafts,
      unsaved: () => [...unsaved()],
      saveAll: async () => {
        for (const x of [...tabs]) if (x.dirty) await save(x.path);
        return unsaved().size === 0;
      },
      showChanges: () => {
        const x = tab();
        if (!x || !hasChanges(x)) return false;
        void showChanges(x.path);
        return true;
      },
      findInFile,
      quickOpen: () => {
        void loadNames(true);
        batch(() => (setQuickText(""), setQuickAt(0), setQuick(true)));
      },
      find: (replace = false) => {
        setSettings("showEditSide", true);
        setSide("find");
        if (replace) setShowReplace(true);
        queueMicrotask(() => (replace && findText() ? replaceBox : findBox)?.select());
      },
      save: () => {
        const x = tab();
        if (x) void save(x.path);
      },
      cycle: (delta) => {
        if (tabs.length > 1) setAt((i) => (i + delta + tabs.length) % tabs.length);
      },
      moveTab: (delta) => {
        const i = at();
        if (i < 0) return;
        moveTab(i, delta < 0 ? i - 1 : i + 2);
        queueMicrotask(() => tabsBox?.querySelector<HTMLElement>(".edit-tab.on")?.scrollIntoView({ block: "nearest", inline: "nearest" }));
      },
      focusTree: () => {
        setSettings("showEditSide", true);
        setSide("tree");
        queueMicrotask(() => treeBox.focus());
      },
      filesChanged: (changed) => void rereadDirs(changed),
      openFilesChanged: (paths) => void resync(paths),
      nestedReposChanged: (paths) => void countRepos(paths.filter((p) => shownRepos().includes(p))),
      refreshTree: () => void refreshTree(),
    });
  });

  function openLinkTarget(info: LinkInfo) {
    if (!info.exists || info.resolved == null) return;
    if (info.dir) {
      if (info.resolved) {
        setExpanded(info.resolved, true);
        void loadDir(info.resolved);
        void reveal(info.resolved, true);
      } else {
        setSettings("showEditSide", true);
        setSide("tree");
      }
      return;
    }
    openTab(info.resolved);
  }

  const status = (x: Tab) =>
    x.saving ? t("edit.saving") : x.external ? t("edit.external") : x.dirty ? t("edit.unsaved") : x.file ? t("edit.saved") : "";
  const outline = () => (tab()?.mode === "split" ? preview() : tab()?.rendered)?.headings ?? [];
  const startDrag = (e: PointerEvent) => {
    const start = e.clientX;
    const size = settings.editTreeWidth;
    const move = (m: PointerEvent) => setSettings("editTreeWidth", Math.max(160, Math.min(640, size + m.clientX - start)));
    const stop = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", stop);
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", stop);
    e.preventDefault();
  };

  return (
    <div class="edit-mode">
      <aside
        class="edit-side"
        classList={{ hidden: !settings.showEditSide }}
        style={{ width: `${settings.editTreeWidth}px` }}
        onKeyDown={(e) => {
          if (e.key === "Escape" && !composing(e) && side() === "find") {
            setSide("tree");
            queueMicrotask(() => treeBox.focus());
            e.preventDefault();
            e.stopPropagation();
          }
        }}
      >
        <div class="edit-side-head">
          <div class="segmented edit-side-tabs" role="group">
            <button type="button" classList={{ on: side() === "tree" }} {...shortcutAttrs("explorer")} onClick={() => setSide("tree")}>
              {t("edit.files")}
            </button>
            <button type="button" classList={{ on: side() === "find" }} title={keyOf("findInFiles")} {...shortcutAttrs("findInFiles")} onClick={() => (setSide("find"), queueMicrotask(() => findBox?.focus()))}>
              {t("edit.find")}
            </button>
            <button type="button" title={withKey(t("edit.quickOpen"), "quickOpen")} {...shortcutAttrs("quickOpen")} onClick={() => (void loadNames(true), setQuickText(""), setQuickAt(0), setQuick(true))}>
              {t("edit.quickOpenShort")}
            </button>
          </div>
          <Show when={side() === "tree"}>
            <button type="button" class="icon tree-refresh" classList={{ turning: refreshing() }} title={withKey(t("edit.refreshTree"), "refreshTree")} {...shortcutAttrs("refreshTree")} aria-label={t("edit.refreshTree")} onClick={() => void refreshTree()}>
              <Icon name="refresh" />
            </button>
          </Show>
        </div>
        <Show when={props.folder && side() === "tree" && props.onOpenNested}>
          <NestedRepos
            session={props.session}
            root={props.root}
            variant="panel"
            rev={props.nestedRev}
            startOpen={mostlyRepos()}
            onOpen={(rel) => props.onOpenNested?.(rel)}
            onManage={props.onManageNested}
          />
        </Show>
        <div class="edit-tree" classList={{ hidden: side() !== "tree" }} ref={treeBox} tabIndex={0} onKeyDown={treeKey} onScroll={(e) => setTreeTop(e.currentTarget.scrollTop)} onContextMenu={(e) => treeMenu(e)}>
          <div style={{ height: `${rows().length * ROW_H}px`, position: "relative" }}>
            <For each={slice().items}>
              {(row, i) => (
                <div
                  class="tree-row"
                  classList={{
                    // Kept in classList: a dynamic class would wipe on/open when the git kind changes.
                    [`g-${treeKind(row.entry)}`]: !!treeKind(row.entry),
                    on: picked() === row.entry.path,
                    ignored: row.entry.ignored,
                    open: tab()?.path === row.entry.path,
                    "unsaved-dir": row.entry.dir && !row.entry.symlink && unsavedDirs().has(row.entry.path),
                  }}
                  style={{ top: `${(slice().first + i()) * ROW_H}px`, "padding-left": `${6 + row.depth * 14}px` }}
                  title={row.entry.path}
                  onClick={() => (setPicked(row.entry.path), toggle(row.entry))}
                  onDblClick={() => (!row.entry.dir || row.entry.symlink) && openTab(row.entry.path, undefined, true)}
                  onContextMenu={(e) => (e.stopPropagation(), treeMenu(e, row.entry))}
                >
                  <span class="tree-twist">{row.entry.dir && !row.entry.symlink ? (expanded[row.entry.path] ? "▾" : "▸") : ""}</span>
                  <FileIcon name={row.entry.name} dir={row.entry.dir} open={!row.entry.symlink && !!expanded[row.entry.path]} />
                  <Show when={(!row.entry.dir || row.entry.symlink) && unsaved().has(row.entry.path)}>
                    <span class="unsaved-dot" title={t("edit.unsaved")} />
                  </Show>
                  <span class="tree-name" classList={{ dir: row.entry.dir }}>
                    {row.entry.name}
                    {row.entry.symlink ? " ↗" : ""}
                  </span>
                  <Show when={row.entry.worktree}>
                    <span class="tree-worktree" title={row.entry.worktree!}>
                      {t("repos.worktreeTag")}
                    </span>
                  </Show>
                  <Show when={row.entry.nested && row.entry.nested !== "worktree" ? row.entry.nested : undefined}>
                    {(kind) => (
                      <span
                        class="tree-worktree"
                        classList={{ dim: kind() === "submodule-missing" }}
                        title={kind() === "submodule-missing" ? t("folder.submoduleMissingTip") : undefined}
                      >
                        {t(kind() === "repo" ? "folder.nestedRepo" : kind() === "submodule" ? "work.submodule" : "folder.submoduleMissing")}
                      </span>
                    )}
                  </Show>
                  <Show when={row.entry.nested && repoChanges[row.entry.path] ? repoChanges[row.entry.path] : undefined}>
                    {(count) => (
                      <span class="tree-mark m-dir" title={t("edit.nestedChanges", { count: count() })} aria-label={t("edit.nestedChanges", { count: count() })}>
                        ●
                      </span>
                    )}
                  </Show>
                  {/* A repository inside shows its own changes (above), not how this repository sees its folder. */}
                  <Show
                    when={
                      row.entry.nested === "repo" || row.entry.nested === "submodule"
                        ? undefined
                        : row.entry.dir && !row.entry.symlink
                          ? marks().folders.has(row.entry.path)
                          : marks().files.get(row.entry.path)
                    }
                  >
                    {(mark) => (
                      <span
                        class={`tree-mark m-${mark() === true ? "dir" : mark() === "?" ? "new" : mark()}`}
                        title={mark() === true ? t("edit.folderChanged") : t(`status.${mark()}` as MessageKey)}
                      >
                        {mark() === true ? "●" : mark()}
                      </span>
                    )}
                  </Show>
                </div>
              )}
            </For>
          </div>
        </div>
        <div class="edit-find" classList={{ hidden: side() !== "find" }} tabIndex={-1}>
          <div class="find-inputs">
            <button
              type="button"
              class="find-toggle"
              classList={{ on: showReplace() }}
              title={t("edit.toggleReplace")}
              aria-label={t("edit.toggleReplace")}
              onClick={() => (setShowReplace((v) => !v), queueMicrotask(() => showReplace() && replaceBox?.focus()))}
            >
              {showReplace() ? "▾" : "▸"}
            </button>
            <div class="find-fields">
              <input
                ref={findBox}
                class="small"
                type="text"
                placeholder={t("edit.findPlaceholder")}
                value={findText()}
                onInput={(e) => (setFindText(e.currentTarget.value), runFind())}
                spellcheck={false}
              />
              <Show when={showReplace()}>
                <div class="row find-replace-row">
                  <input
                    ref={replaceBox}
                    class="small"
                    type="text"
                    placeholder={t("edit.replacePlaceholder")}
                    value={replaceText()}
                    onInput={(e) => setReplaceText(e.currentTarget.value)}
                    onKeyDown={(e) => {
                      if (
                        e.key === "Enter" &&
                        (e.metaKey || e.ctrlKey) &&
                        !composing(e) &&
                        !findNested() &&
                        !foundGroups().some(([p]) => !!repoOf(p))
                      ) {
                        void replaceIn(foundGroups().map(([p]) => p));
                      }
                    }}
                    spellcheck={false}
                  />
                  <button
                    type="button"
                    class="secondary small-button"
                    disabled={replacing() || !findText() || foundGroups().length === 0 || findNested() || foundGroups().some(([p]) => !!repoOf(p))}
                    title={findNested() || foundGroups().some(([p]) => !!repoOf(p)) ? t("edit.replaceNestedOff") : t("edit.replaceAllHint")}
                    onClick={() => void replaceIn(foundGroups().map(([p]) => p))}
                  >
                    {t("edit.replaceAll")}
                  </button>
                </div>
              </Show>
            </div>
          </div>
          <label class="check small-check">
            <input type="checkbox" checked={findCase()} onChange={(e) => (setFindCase(e.currentTarget.checked), runFind())} />
            {t("edit.findCase")}
          </label>
          <label class="check small-check" title={searchableRepos().length > 0 ? t("edit.findNestedTip") : t("edit.findNestedNone")}>
            <input
              type="checkbox"
              checked={findNested()}
              disabled={searchableRepos().length === 0}
              onChange={(e) => (setFindNested(e.currentTarget.checked), runFind())}
            />
            {t("edit.findNested")}
          </label>
          <p class="dim edit-find-count">
            {finding()
              ? t("edit.finding")
              : found()
                ? t(found()!.truncated ? "edit.findCountMore" : "edit.findCount", { count: found()!.hits.length, files: foundGroups().length })
                : ""}
          </p>
          <div class="edit-find-list">
            <For each={foundGroups()}>
              {([path, hits]) => (
                <>
                  <div class="find-file" title={path}>
                    <button type="button" class="row-button find-file-open" onClick={() => openTab(path)}>
                      <FileIcon name={baseOf(path)} /> <span class="find-file-name">{path}</span>
                      <Show when={repoOf(path)}>{(n) => <span class="tree-worktree">{baseOf(n().path)}</span>}</Show>
                    </button>
                    <Show when={showReplace()}>
                      <button
                        type="button"
                        class="find-file-replace"
                        title={repoOf(path) ? t("edit.replaceNestedOff") : t("edit.replaceFile")}
                        aria-label={t("edit.replaceFile")}
                        disabled={replacing() || !!repoOf(path)}
                        onClick={(e) => (e.stopPropagation(), void replaceIn([path]))}
                      >
                        ⇄
                      </button>
                    </Show>
                  </div>
                  <For each={hits}>
                    {(hit) => (
                      <button type="button" class="row-button find-hit" onClick={() => openTab(path, hit.line)}>
                        <span class="find-line">{hit.line}</span>
                        <span class="find-text">{hit.text.trim()}</span>
                      </button>
                    )}
                  </For>
                </>
              )}
            </For>
          </div>
        </div>
      </aside>
      <Show when={settings.showEditSide}>
        <div class="splitter v" onPointerDown={startDrag} />
      </Show>
      <section class="edit-main">
        <Show when={tabs.length > 0}>
          <div class="edit-tabs-wrap" classList={{ "scrolled-left": tabScroll().left > 0, overflow: tabScroll().width < tabScroll().total }}>
          <div class="edit-tabs" role="tablist" ref={tabsBox} onScroll={measureTabs} onWheel={wheelTabs}>
            <For each={tabs}>
              {(x, i) => (
                <div
                  class="edit-tab"
                  classList={{
                    on: at() === i(),
                    preview: !x.pinned,
                    dragging: dragFrom() === i(),
                    "drop-before": dropAt() === i(),
                    "drop-after": dropAt() === tabs.length && i() === tabs.length - 1,
                  }}
                  role="tab"
                  aria-selected={at() === i()}
                  // One stop for the tab row; the arrows move between tabs (the WAI-ARIA tabs pattern).
                  tabIndex={at() === i() ? 0 : -1}
                  onKeyDown={(e) => {
                    const by = e.key === "ArrowRight" ? 1 : e.key === "ArrowLeft" ? -1 : 0;
                    if (!by || e.altKey || e.metaKey || e.ctrlKey) return;
                    const next = Math.max(0, Math.min(tabs.length - 1, i() + by));
                    setAt(next);
                    queueMicrotask(() => tabsBox?.querySelectorAll<HTMLElement>(".edit-tab")[next]?.focus());
                    e.preventDefault();
                  }}
                  title={x.pinned ? x.path : `${x.path}\n${t("edit.previewHint")}`}
                  onPointerDown={(e) => dragTab(e, i())}
                  onClick={() => setAt(i())}
                  onDblClick={() => patch(x.path, { pinned: true })} onAuxClick={(e) => e.button === 1 && closeTab(i())} onContextMenu={(e) => tabMenu(e, i())}>
                  <FileIcon name={baseOf(x.path)} dir={!!x.link?.dir} />
                  <Show when={x.dirty}>
                    <span class="unsaved-dot" title={t("edit.unsaved")} />
                  </Show>
                  <span class="edit-tab-name">{baseOf(x.path)}{x.link ? " ↗" : ""}</span>
                  <button type="button" class="edit-tab-close" tabIndex={-1} title={t("edit.closeTab")} aria-label={t("edit.closeTab")} onClick={(e) => (e.stopPropagation(), closeTab(i()))}>
                    ×
                  </button>
                </div>
              )}
            </For>
          </div>
          {/* Only when tabs overflow, a thin bar overlays the tabs on hover. It takes no space. */}
          <Show when={tabScroll().width < tabScroll().total}>
            <div class="edit-tabs-bar" onPointerDown={dragTabsBar}>
              <span
                class="edit-tabs-thumb"
                style={{
                  left: `${(tabScroll().left / tabScroll().total) * 100}%`,
                  width: `${(tabScroll().width / tabScroll().total) * 100}%`,
                }}
              />
            </div>
          </Show>
          </div>
        </Show>
        <Show
          when={tab()}
          fallback={
            <div class="empty">
              <p>{t("edit.emptyTitle")}</p>
              <p class="dim">{t("edit.emptyHint", { open: keyOf("quickOpen"), find: keyOf("findInFiles") })}</p>
            </div>
          }
        >
          {(x) => (
            <div class="edit-bar" classList={{ "is-editing": isEditingMode(x()), "is-viewing": !isEditingMode(x()) }}>
              <span class="edit-path" title={x().path}>
                {x().path}
              </span>
              <Show when={x().link}>
                <span class="edit-readonly">{t("edit.symlinkBadge")}</span>
              </Show>
              <Show when={!x().link && isBinaryFile(x())}>
                <span class="edit-readonly">{t("file.binaryTitle")}</span>
              </Show>
              <Show when={!x().link && !isBinary(x())}>
                <div class="segmented" role="group">
                  <button type="button" classList={{ on: x().mode === "edit" }} onClick={() => setMode("edit")}>
                    <Icon name="editor" size={12} />
                    <span>{t("edit.edit")}</span>
                  </button>
                  <button
                    type="button"
                    classList={{ on: x().mode === "view" }}
                    disabled={cantViewUnsaved(x())}
                    title={cantViewUnsaved(x()) ? t("edit.cantViewUnsaved") : undefined}
                    onClick={() => setMode("view")}
                  >
                    <Icon name="eye" size={12} />
                    <span>{t("edit.view")}</span>
                  </button>
                  <Show when={x().md}>
                    <button type="button" classList={{ on: x().mode === "split" }} onClick={() => setMode("split")}>
                      <Icon name="columns" size={12} />
                      <span>{t("edit.split")}</span>
                    </button>
                  </Show>
                </div>
                <Show when={!x().file?.reason}>
                  <span
                    class="edit-mode-pill"
                    classList={{ editing: isEditingMode(x()), viewing: !isEditingMode(x()) }}
                    title={isEditingMode(x()) ? t("edit.modeEditingHint") : t("edit.modeReadOnlyHint")}
                  >
                    <Icon name={isEditingMode(x()) ? "editor" : "eye"} size={11} />
                    <span>{isEditingMode(x()) ? t("edit.modeEditing") : t("edit.modeReadOnly")}</span>
                  </span>
                </Show>
              </Show>
              {/* Text width for rendered Markdown. Only on the document reading screen. */}
              <Show when={x().md && !x().link && x().mode !== "edit"}>
                <div class="segmented" role="group" aria-label={t("edit.mdWidth")} title={t("edit.mdWidth")}>
                  <For each={MD_WIDTHS}>
                    {(w) => (
                      <button type="button" classList={{ on: settings.mdWidth === w.id }} title={t(w.hint)} onClick={() => setSettings("mdWidth", w.id)}>
                        {t(w.label)}
                      </button>
                    )}
                  </For>
                </div>
              </Show>
              {/* Images and binary files already show their own preview or badge. */}
              <Show when={!isBinary(x()) && x().file?.reason}>{(reason) => <span class="edit-readonly">{t(REASONS[reason()] ?? "edit.reason.binary")}</span>}</Show>
              {/* Wrap and pretty view are meaningless for images and binaries. The buttons aren't offered. */}
              <Show when={x().mode === "view" && !x().md && !x().link && !isBinary(x()) && !isSvg(x().path)}>
                <button type="button" class="secondary small-button" classList={{ on: settings.viewWrap }} title={t("edit.wrapHint")} onClick={() => setSettings("viewWrap", (v) => !v)}>
                  {t("edit.wrap")}
                </button>
                <Show when={prettyKind(x().path)}>
                  <button type="button" class="secondary small-button" classList={{ on: settings.viewPretty }} title={t("edit.prettyHint")} onClick={() => setSettings("viewPretty", (v) => !v)}>
                    {t("edit.pretty")}
                  </button>
                </Show>
                {/* If turned on but the normal view remains, say why — too large, or invalid syntax prevented indenting. */}
                <Show when={wantsWhole() && viewText()?.path === x().path ? viewText()!.data : undefined}>
                  {(data) => (
                    <Show when={data().reason === "too-large" || data().note}>
                      <span class="edit-readonly" title={data().note}>
                        {data().reason === "too-large" ? t("edit.wholeTooLarge") : t("edit.prettyFailed", { why: data().note })}
                      </span>
                    </Show>
                  )}
                </Show>
              </Show>
              <span class="spacer" />
              <Show when={x().mode !== "view" && x().file}>
                <span class="dim edit-status" classList={{ warn: x().external }}>
                  {status(x())}
                </span>
                <button type="button" class="secondary small-button" disabled={!x().dirty || x().saving} title={keyOf("save")} {...shortcutAttrs("save")} onClick={() => void save(x().path)}>
                  {t("edit.save")}
                </button>
              </Show>
              <Show when={repoOf(x().path)}>
                {(n) => (
                  <span class="tree-worktree" title={t("edit.otherRepoTip", { path: n().path })}>
                    {n().path}
                  </span>
                )}
              </Show>
              <button
                type="button"
                class="secondary small-button"
                disabled={!hasChanges(x())}
                title={repoOf(x().path) ? t("edit.otherRepoTip", { path: repoOf(x().path)!.path }) : hasChanges(x()) ? undefined : t("edit.noChanges")}
                onClick={() => void showChanges(x().path)}
              >
                {t("edit.showChanges")}
              </button>
              <button
                type="button"
                class="secondary small-button"
                disabled={props.folder || !!repoOf(x().path)}
                title={props.folder ? t("folder.disabledTip") : repoOf(x().path) ? t("edit.otherRepoTip", { path: repoOf(x().path)!.path }) : t("fh.hint")}
                onClick={() => setHistoryOf(x().path)}
              >
                {t("fh.button")}
              </button>
              <Show when={x().md && !x().link}>
                <button type="button" class="secondary small-button" classList={{ on: settings.showOutline }} onClick={() => setSettings("showOutline", (v) => !v)}>
                  {t("edit.outline")}
                </button>
              </Show>
            </div>
          )}
        </Show>
        <div class="edit-body">
          <div
            class="edit-stage"
            classList={{
              // Setting-driven classes live here, not in a dynamic class attribute: when both
              // are set, rewriting class drops the classList classes (is-viewing, split).
              [`md-w-${settings.mdWidth}`]: true,
              [`view-bg-${settings.editBackground}`]: true,
              [`view-tint-${settings.editTint}`]: true,
              split: tab()?.mode === "split",
              "is-editing": !!tab() && isEditingMode(tab()!),
              "is-viewing": !!tab() && !isEditingMode(tab()!),
            }}
          >
            {/* Strip for uncommitted lines. Hidden on screens where lines don't map, like rendered Markdown and pretty view. */}
            <Show when={tab() && (tab()!.marks?.length ?? 0) > 0 && !(tab()!.mode === "view" && (tab()!.md || whole()?.formatted || isSvg(tab()!.path))) ? tab() : undefined}>
              {(x) => (
                <div class="change-ruler" aria-hidden="true">
                  <For each={rulerBands(x().marks ?? [], x().markLines ?? 1)}>
                    {(band) => (
                      <span
                        class={`change-band k-${band.kind}`}
                        style={{ top: `${band.top * 100}%`, height: band.kind === "del" ? "2px" : `max(3px, ${band.height * 100}%)` }}
                        onClick={() => x().mode !== "view" && goLine(x().path, Math.round(band.top * (x().markLines ?? 1)) + 1)}
                      />
                    )}
                  </For>
                </div>
              )}
            </Show>
            <Show when={diffing() && tab()?.path === diffing()!.path ? tab() : undefined}>
              {(x) => (
                <div class="edit-diff" tabIndex={-1} ref={focusDiff} onKeyDown={(e) => {
                  if (e.key !== "Escape") return;
                  // Taken here, so the same press doesn't also close a notice at the top.
                  e.preventDefault();
                  e.stopPropagation();
                  closeDiff();
                }}>
                  <div class="edit-diff-bar">
                    <button type="button" class="quiet" onClick={closeDiff}>
                      {t("edit.diffBack")}
                    </button>
                    <small class="dim">{t("edit.diffNote")}</small>
                    <span class="spacer" />
                    <button type="button" class="quiet" onClick={() => props.onShowChanges(x().path)}>
                      {t("edit.diffInGit")}
                    </button>
                  </div>
                  <DiffView
                    session={props.session}
                    source={{ kind: "text", text: () => liveText(x().path) ?? x().file?.text ?? "", encoding: x().file?.encoding ?? "", rev: diffing()!.rev }}
                    path={x().path}
                    status={marks().files.get(x().path) === "?" ? "A" : "M"}
                    onError={props.onError}
                  />
                </div>
              )}
            </Show>
            {/* The editor is created once and reused. Hidden while viewing. */}
            <div
              class="edit-editor"
              lang={contentLang()}
              classList={{
                hidden: !tab() || tab()!.mode === "view",
              }}
              ref={editorBox}
            />
            <div class="edit-editor edit-viewer" lang={contentLang()} classList={{ hidden: !whole() }} ref={viewerBox} onContextMenu={(e) => viewMenu(e, "viewer")} />
            <Show when={tab()?.mode === "split"}>
              <div class="md-body" classList={{ "md-html": isHtml(tab()?.path ?? "") }} lang={contentLang()} ref={previewBox} onClick={onDocClick} onScroll={sync.fromPreview} onContextMenu={(e) => viewMenu(e, "preview")} />
            </Show>
            <Show when={tab()?.mode === "view" && !whole() && !tab()!.loading ? tab() : undefined}>
              {(x) => (
                <Show
                  when={x().link}
                  fallback={
                    <Show
                      when={x().md}
                      fallback={
                        <FileView
                          session={props.session}
                          commit={null}
                          path={x().path}
                          marks={x().marks}
                          hidePath
                          imageOverride={isSvg(x().path) && x().dirty ? svgDataUrl(liveText(x().path)) : undefined}
                          onKind={(kind) => setFileKind({ path: x().path, kind })}
                          onOpenDefault={isTauri ? () => openDefault(x().path) : undefined}
                          openDefaultLabel={t(osOpen)}
                          onContextMenu={(e) => viewMenu(e, "file")}
                          findHandle={(open) => (fileFind = open)}
                        />
                      }
                    >
                      <Show when={mdFindOpen()}>
                        <div
                          class="view-find"
                          role="search"
                          onKeyDown={(e) => {
                            if (e.key === "Escape" && !composing(e) && e.target !== mdFindBox) {
                              e.preventDefault();
                              e.stopPropagation();
                              closeMdFind();
                            }
                          }}
                        >
                          <input
                            ref={mdFindBox}
                            type="text"
                            placeholder={t("viewFind.placeholder")}
                            value={mdQuery()}
                            onInput={(e) => (setMdQuery(e.currentTarget.value), runMdFind())}
                            onKeyDown={(e) => {
                              if (e.key === "Enter" && !composing(e)) moveMd(e.shiftKey ? -1 : 1);
                              else if (e.key === "Escape") closeMdFind();
                              else return;
                              e.preventDefault();
                              e.stopPropagation();
                            }}
                            spellcheck={false}
                          />
                          <span class="dim view-find-count">{mdQuery() ? (mdCount() ? `${mdAt() + 1} / ${mdCount()}` : t("search.none")) : ""}</span>
                          <button type="button" disabled={mdCount() === 0} onClick={() => moveMd(1)}>
                            {t("viewFind.next")}
                          </button>
                          <button type="button" disabled={mdCount() === 0} onClick={() => moveMd(-1)}>
                            {t("viewFind.prev")}
                          </button>
                          <label>
                            <input type="checkbox" checked={mdCase()} onChange={(e) => (setMdCase(e.currentTarget.checked), runMdFind())} />
                            {t("viewFind.case")}
                          </label>
                          <button type="button" class="view-find-close" title={t("settings.close")} aria-label={t("settings.close")} onClick={closeMdFind}>
                            ×
                          </button>
                        </div>
                      </Show>
                      <div
                        class="md-body"
                        classList={{ "md-html": isHtml(x().path) }}
                        lang={contentLang()}
                        ref={(el) => {
                          setViewBox(el);
                          onCleanup(() => {
                            if (viewBox() === el) setViewBox(undefined);
                          });
                        }}
                        onClick={onDocClick}
                        onContextMenu={(e) => viewMenu(e, "md")}
                        onKeyDown={(e) => {
                          if ((e.metaKey || e.ctrlKey) && !e.shiftKey && !e.altKey && shortcutKey(e) === "f") {
                            openMdFind();
                            e.preventDefault();
                            e.stopPropagation();
                          } else if (e.key === "Escape" && mdFindOpen() && !composing(e)) {
                            // The find bar closes from the page too, not only from its box.
                            closeMdFind();
                            e.preventDefault();
                            e.stopPropagation();
                          }
                        }}
                        tabIndex={-1}
                      />
                    </Show>
                  }
                >
                  {(info) => (
                    <div class="symlink-view" onContextMenu={(e) => viewMenu(e, "symlink")}>
                      <div class="symlink-card">
                        <div class="symlink-head">
                          <h2>{t("edit.symlinkTitle")}</h2>
                          <p class="symlink-note">{t("edit.symlinkNote")}</p>
                        </div>
                        <dl class="symlink-meta">
                          <div class="symlink-row">
                            <dt>{t("edit.symlinkPath")}</dt>
                            <dd class="mono">{x().path}</dd>
                          </div>
                          <Show when={info().target}>
                            {(target) => (
                              <div class="symlink-row">
                                <dt>{t("edit.symlinkTarget")}</dt>
                                <dd class="mono">{target()}</dd>
                              </div>
                            )}
                          </Show>
                          <Show when={info().resolved != null}>
                            <div class="symlink-row">
                              <dt>{t(info().dir ? "edit.symlinkResolvedDir" : "edit.symlinkResolved")}</dt>
                              <dd>
                                <Show when={info().exists} fallback={<span class="mono">{info().resolved || "/"}</span>}>
                                  <button type="button" class="symlink-target" onClick={() => openLinkTarget(info())}>
                                    <FileIcon name={baseOf(info().resolved!)} dir={info().dir} />
                                    <span>{info().resolved || "/"}</span>
                                  </button>
                                </Show>
                              </dd>
                            </div>
                          </Show>
                          <Show when={info().size != null}>
                            <div class="symlink-row">
                              <dt>{t("edit.symlinkSize")}</dt>
                              <dd>{formatBytes(info().size!)}</dd>
                            </div>
                          </Show>
                          <Show when={info().exists && info().dir}>
                            <div class="symlink-row">
                              <dt>{t("edit.symlinkKind")}</dt>
                              <dd>{t("edit.symlinkFolder")}</dd>
                            </div>
                          </Show>
                        </dl>
                        <Show when={info().reason}>{(reason) => <p class="symlink-warn">{t(SYMLINK_REASONS[reason()] ?? "edit.symlinkReason.missing")}</p>}</Show>
                        <Show when={info().exists && info().resolved != null}>
                          <div class="symlink-actions">
                            <button type="button" onClick={() => openLinkTarget(info())}>
                              {t(info().dir ? "edit.symlinkReveal" : "edit.symlinkOpen")}
                            </button>
                          </div>
                        </Show>
                      </div>
                    </div>
                  )}
                </Show>
              )}
            </Show>
          </div>
          <Show when={settings.showOutline && tab()?.md && !tab()?.link}>
            <aside class="edit-outline">
              <h3>{t("edit.outline")}</h3>
              <Show when={outline().length > 0} fallback={<p class="dim">{t("edit.noHeadings")}</p>}>
                <For each={outline()}>
                  {(h) => (
                    <button type="button" class="row-button outline-row" style={{ "padding-left": `${4 + (h.level - 1) * 10}px` }} title={h.text} onClick={() => jump(h.id)}>
                      {h.text}
                    </button>
                  )}
                </For>
              </Show>
              <h3>{t("edit.backlinks")}</h3>
              <Show when={(tab()?.backlinks?.hits.length ?? 0) > 0} fallback={<p class="dim">{t("edit.noBacklinks")}</p>}>
                <For each={tab()?.backlinks?.hits}>
                  {(hit) => (
                    <button type="button" class="row-button outline-row" title={`${hit.path}:${hit.line}\n${hit.text}`} onClick={() => openTab(hit.path, hit.line)}>
                      {hit.path}
                    </button>
                  )}
                </For>
              </Show>
            </aside>
          </Show>
        </div>
      </section>

      <Show when={quick()}>
        <div class="overlay" onClick={() => setQuick(false)}>
          <div
            ref={modal}
            class="dialog palette quick-open"
            role="dialog"
            aria-label={t("edit.quickOpen")}
            onClick={(e) => e.stopPropagation()}
            onKeyDown={(e) => {
              if (e.key === "Escape") {
                e.preventDefault();
                e.stopPropagation();
                setQuick(false);
              }
            }}
          >
            <input
              type="text"
              placeholder={searchableRepos().length > 0 ? t("edit.quickOpenNested") : t("edit.quickOpenPlaceholder")}
              value={quickText()}
              ref={(el) => queueMicrotask(() => el.focus())}
              onInput={(e) => (setQuickText(e.currentTarget.value), setQuickAt(0))}
              onKeyDown={(e) => {
                if (e.key === "ArrowDown") setQuickAt((i) => Math.max(0, Math.min(quickHits().length - 1, i + 1)));
                else if (e.key === "ArrowUp") setQuickAt((i) => Math.max(0, i - 1));
                else if (e.key === "Enter" && !composing(e)) {
                  const pick = quickHits()[quickAt()];
                  if (pick) {
                    openTab(pick);
                    setQuick(false);
                  }
                } else return;
                e.preventDefault();
                e.stopPropagation();
              }}
              spellcheck={false}
            />
            <ul ref={quickList}>
              <For each={quickHits()}>
                {(path, i) => (
                  <li classList={{ on: quickAt() === i() }} onMouseEnter={() => setQuickAt(i())} onClick={() => (openTab(path), setQuick(false))}>
                    <FileIcon name={baseOf(path)} />
                    <span>{baseOf(path)}</span>
                    <span class="dim quick-dir">{dirOf(path)}</span>
                  </li>
                )}
              </For>
              <Show when={quickHits().length === 0 && (quickRepo() ? !repoNames.loading : namesRead())}>
                <li class="dim">{t("edit.quickOpenNone")}</li>
              </Show>
            </ul>
          </div>
        </div>
      </Show>

      <Show when={historyOf()}>
        {(path) => (
          <FileHistory
            session={props.session}
            path={path()}
            onClose={() => setHistoryOf(undefined)}
            onShowCommit={(id) => (setHistoryOf(undefined), props.onShowCommit(id))}
            onError={props.onError}
          />
        )}
      </Show>

      <Show when={naming()}>
        {(request) => (
          <div class="overlay" onClick={() => setNaming(undefined)}>
            <form
              ref={modal}
              class="dialog naming"
              role="dialog"
              aria-label={request().title}
              onClick={(e) => e.stopPropagation()}
              onKeyDown={(e) => {
                if (e.key === "Escape" && !composing(e)) {
                  e.preventDefault();
                  e.stopPropagation();
                  setNaming(undefined);
                }
              }}
              onSubmit={(e) => {
                e.preventDefault();
                const name = new FormData(e.currentTarget).get("name")?.toString().trim().replace(/^\/+|\/+$/g, "") ?? "";
                if (!name) return;
                const run = request().run;
                setNaming(undefined);
                void run(name).catch(props.onError);
              }}
            >
              <h2>{request().title}</h2>
              <input name="name" type="text" value={request().value} ref={(el) => queueMicrotask(() => (el.focus(), el.setSelectionRange(el.value.lastIndexOf("/") + 1, el.value.length)))} spellcheck={false} />
              <p class="dim">{t("edit.nameHint")}</p>
              <div class="row end">
                <button type="button" class="secondary" onClick={() => setNaming(undefined)}>
                  {t("confirm.cancel")}
                </button>
                <button type="submit">{t("edit.ok")}</button>
              </div>
            </form>
          </div>
        )}
      </Show>
    </div>
  );
}
