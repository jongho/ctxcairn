// User settings, kept in browser storage (localStorage).

import { createEffect, createRoot } from "solid-js";
import { createStore } from "solid-js/store";
import type { Language } from "./i18n";
import { cleanRemote, remoteKey, uniqueRemotes } from "./remoteUrl";

export interface Settings {
  language: Language;
  /** Dates as `2026-12-09 14:05` (`iso`), or the way the language writes them (`locale`). */
  dateFormat: "iso" | "locale";
  /** Which language's forms Han characters take in files, diffs, and commit messages. `auto`: the UI language, or the
   *  system's when the UI language doesn't write Han characters. */
  hanLang: HanLang;
  /** The three fonts. Empty means the default font. Names are written exactly as the font is named on the OS. */
  /** UI font — tree, menus, buttons, lists. */
  fontUi: string;
  /** Body font — text for reading, like rendered documents and commit messages. */
  fontText: string;
  /** Code font — editor, diff, file view, commit ids. */
  fontCode: string;
  /** How heavy each font's ordinary text is. Emphasis goes up with it, so it stays apart from the text around it. */
  fontUiWeight: FontWeight;
  fontTextWeight: FontWeight;
  fontCodeWeight: FontWeight;
  /** Word and Hangul documents: `system` uses a font the document names when it is installed and the bundled fonts
   *  only for missing ones; `bundled` always uses the bundled fonts, so a document looks the same on every machine. */
  docFonts: "system" | "bundled";
  /** Screen colors. `system` follows the OS light/dark setting. */
  theme: Theme;
  diffMode: "unified" | "split";
  filesView: "list" | "tree";
  sidebarWidth: number;
  detailWidth: number;
  bottomHeight: number;
  /** Graph column width. 0 sizes it automatically to the lane count. */
  graphWidth: number;
  showSidebar: boolean;
  /** Git mode sidebar groups folded to their title: `branch`, `remote`, `tag`, `worktree`. */
  foldedRefs: string[];
  showDetail: boolean;
  showBottom: boolean;
  lastRepo: string;
  /** The folder a new folder was last made in. */
  lastParent?: string;
  /** The git program, or the folder holding it. Empty finds git automatically (PATH, then usual install locations). */
  gitPath: string;
  /** Notice working-folder file changes immediately. When off, reread only when returning to the app window. */
  watchWorktree: boolean;
  /** Check for a newer release and say so. */
  checkUpdates: boolean;
  /** A version whose notice was closed. It isn't shown again; a later one is. */
  skippedVersion: string;
  /**
   * Working folders with Auto Pull on: the current branch follows its upstream, fast-forwarding when new commits arrive.
   * Kept per folder, so turning it on where an AI agent's work lands leaves other repositories and worktrees alone.
   */
  autoPull: string[];
  /** Seconds between Auto Pull checks while the window is visible. */
  autoPullInterval: number;
  /**
   * Where new worktrees are suggested. Empty until the user picks one, meaning the current default (`.worktrees/` in
   * the repository), so a change of default reaches everyone who never chose.
   */
  worktreeLocation: "" | "inside" | "sibling" | "custom";
  /** The folder new worktrees go in when `worktreeLocation` is `custom`. */
  worktreeBase: string;
  /** Current screen mode. */
  mode: Mode;
  /** Mode at app launch. `last` opens in the last mode. */
  startMode: Mode | "last";
  /** Zoom. 1 is 100%. */
  zoom: number;
  /** Edit mode — save when typing pauses. When off, save only with Ctrl/⌘ S. */
  autoSave: boolean;
  /** Edit mode — keep unsaved edits (drafts) between runs, outside the files, until saved or thrown away. */
  keepDrafts: boolean;
  /** Edit mode — hide files git ignores in the tree. */
  hideIgnored: boolean;
  /** Edit mode — show the outline and the list of documents pointing to this one. */
  showOutline: boolean;
  /** Show how long the core, a repository switch, and drawing took in the bottom bar. */
  showPerf: boolean;
  editTreeWidth: number;
  /** Show edit mode's left panel (explorer, search). */
  showEditSide: boolean;
  /** Edit mode view — wrap long lines at the screen width. */
  viewWrap: boolean;
  /** Edit mode view — show JSON, YAML, and XML prettified (indented and foldable). */
  viewPretty: boolean;
  /** Edit mode — pattern drawn behind a file while viewing it (the editable surface stays plain). */
  editBackground: EditBackground;
  /** Edit mode — background tint behind a file while viewing it. Each tint has a light and a dark shade. */
  editTint: EditTint;
  /** Edit mode — text width of rendered Markdown. Narrow (readable line length), wide, or window width. */
  mdWidth: "narrow" | "wide" | "full";
  /** Edit mode — colors of rendered Markdown (headings, tables, quotes). `plain` keeps them single-color; `docs` is the default. Every set
   *  works in both light and dark: its colors are mixed with the theme's own text and background. */
  mdColors: MdColors;
  /** Edit mode — how Mermaid diagrams are drawn. `auto` uses the Markdown color theme's colors (Mermaid's own default
   *  when that is `plain`); the others are Mermaid's themes, in their dark version when the app is dark. */
  mdDiagrams: MdDiagrams;
  /** Edit mode — initial mode when opening a regular file. */
  defaultFileView: DefaultFileView;
  /** Edit mode — initial mode when opening a Markdown or HTML file. */
  defaultMdView: DefaultMdView;
  /** The state a regular file was last switched to. Used when `defaultFileView` is `last`. */
  lastFileView: Exclude<DefaultFileView, "last">;
  /** The state a Markdown or HTML document was last switched to. Used when `defaultMdView` is `last`. */
  lastMdView: Exclude<DefaultMdView, "last">;
  /** Edit-mode screen per repository — open tabs, selected tab, expanded folders. Keyed by repository path. */
  editState: Record<string, EditState>;
  /** Registered repositories. List order is display order. */
  repos: RepoEntry[];
  /** Paths of recently opened repositories (most recent first). Used for quick switch order. */
  recentRepos: string[];
  /** Remote repositories browsed lately (most recent first), without user info. */
  recentRemotes: string[];
  /** When each recent entry was last opened (ms): `r:<path>` for a repository or folder, `u:<remoteKey>` for a
   *  remote. The Open window interleaves the two lists by it. */
  recentAt: Record<string, number>;
  /** Parent folders registered as a whole: the repositories found inside show under each. */
  repoRoots: RootEntry[];
  /** Order of the registered list in the Manage window. A saved `manual` (no longer offered) becomes `recent`. */
  repoSort: RepoSort;
  /** Order of the recent remotes in the Manage window. The list itself stays newest first. */
  remoteSort: RemoteSort;
}

export type RepoSort = "recent" | "name";
const REPO_SORTS: RepoSort[] = ["recent", "name"];
export type RemoteSort = "recent" | "name";
const REMOTE_SORTS: RemoteSort[] = ["recent", "name"];

/** A folder that holds repositories, registered as a whole. */
export interface RootEntry {
  path: string;
  /** When it was last looked through, in milliseconds since 1970. */
  scannedAt?: number;
  /** Repositories found inside at that time, absolute. A copy: the folders may have changed since. */
  found: string[];
}

export interface EditState {
  tabs: { path: string; pinned: boolean }[];
  active: string;
  expanded: string[];
}

export interface RepoEntry {
  path: string;
  name: string;
  /** Group name. Empty string if none. Not shown: the list has no groups. Kept so the stored value stays as it was. */
  group: string;
  favorite: boolean;
  /** The worktree of this repository opened last. Opening the entry goes there. Absent for the main one. */
  lastWorktree?: string;
  /** Opened as a plain folder (no repository) last time. Set again by each open. */
  kind?: "folder";
  /** Inside a repository, the user chose to open just this folder. */
  asFolder?: boolean;
}

export const HAN_LANGS = ["auto", "ja", "zh-Hans", "zh-Hant", "ko"] as const;
export type HanLang = (typeof HAN_LANGS)[number];

export type Theme = "system" | "light" | "dark";

/** Screen modes. When adding a mode, add it here and to the mode list in `App.tsx`. */
export type Mode = "git" | "edit";

export const DEFAULT_FILE_VIEWS = ["last", "view", "edit"] as const;
/** `last`: the state the last regular file was switched to (`lastFileView`). */
export type DefaultFileView = (typeof DEFAULT_FILE_VIEWS)[number];
export const EDIT_BACKGROUNDS = ["none", "grid", "dots", "ruled", "graph"] as const;
export type EditBackground = (typeof EDIT_BACKGROUNDS)[number];
export const EDIT_TINTS = ["default", "cream", "mint", "sky", "lavender"] as const;
export type EditTint = (typeof EDIT_TINTS)[number];
export const MD_COLORS = ["plain", "calm", "docs", "notebook", "report", "editorial"] as const;
export type MdColors = (typeof MD_COLORS)[number];
export const MD_DIAGRAMS = ["auto", "default", "classic", "neo", "redux"] as const;
export type MdDiagrams = (typeof MD_DIAGRAMS)[number];
export const DEFAULT_MD_VIEWS = ["last", "view", "edit", "split"] as const;
/** `last`: the state the last Markdown or HTML document was switched to (`lastMdView`). */
export type DefaultMdView = (typeof DEFAULT_MD_VIEWS)[number];
/// Font weights offered, as CSS numbers. Stored as numbers, so labels can change without touching saved settings.
export const FONT_WEIGHTS = [300, 400, 500] as const;
export type FontWeight = (typeof FONT_WEIGHTS)[number];
/// Emphasis for each weight. Every weight must have one: adding a weight above fails to compile until it does.
const MEDIUM_OF: Record<FontWeight, number> = { 300: 500, 400: 500, 500: 600 };
const BOLD_OF: Record<FontWeight, number> = { 300: 600, 400: 600, 500: 700 };
/// `<b>` and `<strong>` where `bolder` (what browsers use) falls short: from 300 it gives only 400.
const STRONG_OF: Record<FontWeight, number | undefined> = { 300: 700, 400: undefined, 500: undefined };
/// Headings and table headers in rendered documents (700 by default in browsers).
const TEXT_BOLD_OF: Record<FontWeight, number> = { 300: 700, 400: 700, 500: 700 };

const KEY = "ctxcairn.settings.v1";

/// Settings of how things look, which the preview app takes over from the main app.
const LOOK = ["language", "dateFormat", "hanLang", "fontUi", "fontText", "fontCode", "docFonts", "theme", "editBackground", "editTint", "mdWidth", "mdColors", "mdDiagrams"] as const;
const pickLook = (from: Partial<Settings>) => Object.fromEntries(LOOK.filter((key) => typeof from[key] === "string").map((key) => [key, from[key]]));
export const look = () => pickLook(settings);

function load(): Settings {
  const defaults: Settings = {
    // Initially follows the OS language. If unknown or unsupported, i18n shows English.
    language: (navigator.language ?? "").slice(0, 2).toLowerCase() as Language,
    dateFormat: "iso",
    hanLang: "auto",
    fontUi: "",
    fontText: "",
    fontCode: "",
    fontUiWeight: 400,
    fontTextWeight: 400,
    fontCodeWeight: 400,
    docFonts: "system",
    theme: "system",
    diffMode: "unified",
    filesView: "list",
    sidebarWidth: 220,
    detailWidth: 380,
    bottomHeight: 340,
    graphWidth: 0,
    showSidebar: true,
    foldedRefs: [],
    showDetail: true,
    showBottom: true,
    lastRepo: "",
    gitPath: "",
    watchWorktree: true,
    checkUpdates: true,
    skippedVersion: "",
    autoPull: [],
    autoPullInterval: 300,
    worktreeLocation: "",
    worktreeBase: "",
    mode: "git",
    startMode: "last",
    zoom: 1,
    autoSave: false,
    keepDrafts: true,
    hideIgnored: false,
    showOutline: true,
    showPerf: false,
    editTreeWidth: 260,
    showEditSide: true,
    viewWrap: false,
    viewPretty: false,
    editBackground: "grid",
    editTint: "default",
    mdWidth: "narrow",
    mdColors: "docs",
    mdDiagrams: "auto",
    defaultFileView: "last",
    defaultMdView: "last",
    // Where `last` starts before anything has been switched: files to edit, documents to read.
    lastFileView: "edit",
    lastMdView: "view",
    editState: {},
    repos: [],
    recentRepos: [],
    recentRemotes: [],
    recentAt: {},
    repoRoots: [],
    repoSort: "recent",
    remoteSort: "recent",
  };
  try {
    // Even if the stored value is corrupt or storage is unavailable, it starts with defaults.
    const stored = JSON.parse(localStorage.getItem(KEY) ?? "{}");
    // In the preview app: the main app's look, which wins over the one kept from an earlier window.
    Object.assign(stored, pickLook((window as { __CTXCAIRN_LOOK__?: Partial<Settings> }).__CTXCAIRN_LOOK__ ?? {}));
    // The grid used to be an on/off switch (`editGrid`). Carry it over to the pattern choice.
    if (stored.editBackground === undefined && typeof stored.editGrid === "boolean") stored.editBackground = stored.editGrid ? "grid" : "none";
    delete stored.editGrid;
    const saved: Settings = { ...defaults, ...stored };
    if (!EDIT_BACKGROUNDS.includes(saved.editBackground)) saved.editBackground = defaults.editBackground;
    if (!EDIT_TINTS.includes(saved.editTint)) saved.editTint = defaults.editTint;
    if (!MD_COLORS.includes(saved.mdColors)) saved.mdColors = defaults.mdColors;
    if (!MD_DIAGRAMS.includes(saved.mdDiagrams)) saved.mdDiagrams = defaults.mdDiagrams;
    if (!DEFAULT_FILE_VIEWS.includes(saved.defaultFileView)) saved.defaultFileView = defaults.defaultFileView;
    if (!DEFAULT_MD_VIEWS.includes(saved.defaultMdView)) saved.defaultMdView = defaults.defaultMdView;
    if (saved.lastFileView !== "view" && saved.lastFileView !== "edit") saved.lastFileView = defaults.lastFileView;
    if (!["view", "edit", "split"].includes(saved.lastMdView)) saved.lastMdView = defaults.lastMdView;
    if (!HAN_LANGS.includes(saved.hanLang)) saved.hanLang = defaults.hanLang;
    if (!["system", "light", "dark"].includes(saved.theme)) saved.theme = defaults.theme;
    // The weight choice is off the settings for now, so every font is Regular, whatever was chosen before. The
    // settings and what applies them stay, to bring the choice back.
    for (const key of ["fontUiWeight", "fontTextWeight", "fontCodeWeight"] as const) saved[key] = 400;
    if (!Array.isArray(saved.foldedRefs)) saved.foldedRefs = [];
    if (!Array.isArray(saved.repoRoots)) saved.repoRoots = [];
    if (!Array.isArray(saved.recentRemotes)) saved.recentRemotes = [];
    if (!saved.recentAt || typeof saved.recentAt !== "object" || Array.isArray(saved.recentAt)) saved.recentAt = {};
    // Lists kept before addresses were matched loosely may hold one repository twice (`…/repo` and `…/repo.git`).
    saved.recentRemotes = uniqueRemotes(saved.recentRemotes.filter((u: unknown): u is string => typeof u === "string").map(cleanRemote));
    // Times only for entries still listed, so the record doesn't grow without end.
    {
      const listed = new Set([...(saved.recentRepos ?? []).map((p: string) => `r:${p}`), ...saved.recentRemotes.map((u: string) => `u:${remoteKey(u)}`)]);
      saved.recentAt = Object.fromEntries(Object.entries(saved.recentAt).filter(([k, v]) => listed.has(k) && typeof v === "number"));
    }
    if (!REPO_SORTS.includes(saved.repoSort)) saved.repoSort = defaults.repoSort;
    if (!REMOTE_SORTS.includes(saved.remoteSort)) saved.remoteSort = defaults.remoteSort;
    if (saved.dateFormat !== "locale") saved.dateFormat = "iso";
    if (saved.docFonts !== "bundled") saved.docFonts = "system";
    // If a start mode is set, open in that mode regardless of the last mode.
    if (saved.startMode !== "last") saved.mode = saved.startMode;
    return saved;
  } catch {
    return defaults;
  }
}

/// Removes characters from a font name that would break CSS. The name is wrapped in quotes as one unit.
export const cleanFont = (name: string) => name.replace(/["'\\;{}<>]/g, "").trim().slice(0, 80);

export const [settings, setSettings] = createStore<Settings>(load());

/// Settings waiting to be written. Dragging a splitter changes them on every frame; storage is written once it stops
/// (and right away when the window goes away), not each time.
let unsaved: string | undefined;
let saveTimer: number | undefined;
function saveNow() {
  window.clearTimeout(saveTimer);
  if (unsaved === undefined) return;
  try {
    localStorage.setItem(KEY, unsaved);
  } catch {
    // Failing to save doesn't stop this run.
  }
  unsaved = undefined;
}
window.addEventListener("pagehide", saveNow);
window.addEventListener("beforeunload", saveNow);
document.addEventListener("visibilitychange", () => document.visibilityState === "hidden" && saveNow());

createRoot(() => {
  createEffect(() => {
    unsaved = JSON.stringify(settings);
    window.clearTimeout(saveTimer);
    saveTimer = window.setTimeout(saveNow, 300);
  });
  createEffect(() => {
    // Fonts override the CSS variables. The default fonts are appended after the chosen one so characters missing from that
    // font (Hangul, etc.) still render, as they do on PCs without the font installed.
    const root = document.documentElement.style;
    for (const [name, value] of [
      ["--font", settings.fontUi],
      ["--text", settings.fontText],
      ["--mono", settings.fontCode],
    ] as const) {
      const family = cleanFont(value);
      if (family) root.setProperty(`${name}-pick`, `"${family}",`);
      else root.removeProperty(`${name}-pick`);
    }
    // Weights, and the emphasis that goes with each (`app.css` declares the same for 400 as defaults).
    const ui = settings.fontUiWeight;
    const text = settings.fontTextWeight;
    const code = settings.fontCodeWeight;
    for (const [name, value] of [
      ["--font-w", ui],
      ["--font-w-medium", MEDIUM_OF[ui]],
      ["--font-w-bold", BOLD_OF[ui]],
      ["--text-w", text],
      ["--text-w-medium", MEDIUM_OF[text]],
      ["--text-w-semibold", BOLD_OF[text]],
      ["--text-w-bold", TEXT_BOLD_OF[text]],
      ["--mono-w", code],
      ["--mono-w-bold", BOLD_OF[code]],
    ] as const) {
      root.setProperty(name, String(value));
    }
    // `<b>` and `<strong>` stay `bolder` (see `app.css`) except from a Light weight, where that would be only 400.
    for (const [name, weight] of [
      ["--font-w-strong", ui],
      ["--text-w-strong", text],
    ] as const) {
      if (STRONG_OF[weight]) root.setProperty(name, String(STRONG_OF[weight]));
      else root.removeProperty(name);
    }
    // CSS picks colors from this attribute. When following the system, the attribute is removed and @media takes over.
    if (settings.theme === "system") delete document.documentElement.dataset.theme;
    else document.documentElement.dataset.theme = settings.theme;
    // Markdown colors, the same way: no attribute is the plain look.
    if (settings.mdColors === "plain") delete document.documentElement.dataset.mdColors;
    else document.documentElement.dataset.mdColors = settings.mdColors;
    // Diagram style, read by the Mermaid drawing code: no attribute is `auto`.
    if (settings.mdDiagrams === "auto") delete document.documentElement.dataset.mdDiagrams;
    else document.documentElement.dataset.mdDiagrams = settings.mdDiagrams;
  });
});

/// The state a regular file opens in, with `last` resolved.
export const startFileView = (): Exclude<DefaultFileView, "last"> =>
  settings.defaultFileView === "last" ? settings.lastFileView : settings.defaultFileView;
/// The state a Markdown or HTML document opens in, with `last` resolved.
export const startMdView = (): Exclude<DefaultMdView, "last"> =>
  settings.defaultMdView === "last" ? settings.lastMdView : settings.defaultMdView;
/// Remembers a state the person switched to, for `last`.
export function rememberView(md: boolean, mode: "view" | "edit" | "split") {
  if (md) {
    if (settings.lastMdView !== mode) setSettings("lastMdView", mode);
  } else if (mode !== "split" && settings.lastFileView !== mode) setSettings("lastFileView", mode);
}
