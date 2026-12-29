// Screen assembly. Holds one repository's state (summary, selection, filter, search) and connects the panels.

import { batch, createEffect, createMemo, createSignal, For, on, onCleanup, onMount, Show } from "solid-js";
import { dayBefore, textDates, withoutTokens } from "./searchDates";
import { latestRelease, newer, type Release } from "./updates";
import { ApiError, api, beforeClose, onFileDrop, type PatchOf, type PatchSource, type PatchTarget, pickPatchSave, closeWindow, type BranchList, type DraftUsage, type GitInfo, pickFile, type RememberedAuth, type FileChangeDto, type Filter, type InitResult, isStale, isTauri, onEvent, onCloseTab, onOpenFile, onOpenSettings, setMenuText, type OpHistory, type OpResult, type RefDto, type Row, type Summary, type WorkStatus, type WorktreeInfo } from "./api";
import type { MessageKey } from "./i18n";
import { currentLanguage, userLanguages, formatBytes, formatClock, formatNumber, type Language, languages, t } from "./i18n";
import { type DefaultFileView, type DefaultMdView, EDIT_BACKGROUNDS, EDIT_TINTS, type EditBackground, type EditTint, type HanLang, look, MD_COLORS, MD_DIAGRAMS, type MdColors, type MdDiagrams, type Mode, setSettings, settings, type Theme } from "./settings";
import { isDark } from "./theme";
import wordmarkDark from "./assets/brand/ctxcairn-wordmark-dark.svg";
import wordmarkLight from "./assets/brand/ctxcairn-wordmark-light.svg";
import DetailPanel from "./ui/DetailPanel";
import CommitDiff from "./ui/CommitDiff";
import DiffView from "./ui/DiffView";
import NestedRepos from "./ui/NestedRepos";
import RepoManager, { type ManageSection, type ManageStart } from "./ui/RepoManager";
import OpenRepo from "./ui/OpenRepo";
import RemoteOpen from "./ui/RemoteOpen";
import BrowseFiles from "./ui/BrowseFiles";
import { cleanRemote, remoteKey, uniqueRemotes, withoutUser } from "./remoteUrl";
import NoRepo from "./ui/NoRepo";
import InitRepo from "./ui/InitRepo";
import NewFolder from "./ui/NewFolder";
import EditMode, { type EditHandle, type FileInfo, fileFormat } from "./ui/EditMode";
import FileView from "./ui/FileView";
import GraphCanvas, { type GraphHandle } from "./ui/GraphCanvas";
import Palette, { type Command } from "./ui/Palette";
import AuthDialog, { type AuthRequest } from "./ui/AuthDialog";
import Confirm, { type ConfirmRequest } from "./ui/Confirm";
import GitMissing, { InstallSteps } from "./ui/GitMissing";
import ConflictView from "./ui/ConflictView";
import ContextMenu, { copyText, type MenuItem, type MenuRequest, menuAt } from "./ui/ContextMenu";
import Sidebar from "./ui/Sidebar";
import History, { opLabel } from "./ui/History";
import BranchSwitch from "./ui/BranchSwitch";
import Icon, { type IconName } from "./ui/Icon";
import { askFolder, registerRepo, rememberNested, touchRepo, type TreeStep } from "./ui/repoStore";
import WorktreeCreate, { type WorktreeCreateRequest } from "./ui/WorktreeCreate";
import WorktreeRemove from "./ui/WorktreeRemove";
import PatchApply from "./ui/PatchApply";
import Shortcuts from "./ui/Shortcuts";
import ShortcutHints from "./ui/ShortcutHints";
import { type ShortcutId, keyOf, shortcutAttrs, upKey, shortcutDigit, shortcutKey, withKey } from "./shortcuts";
import WorkPanel, { type WorkSelection } from "./ui/WorkPanel";
import { ZOOM_MAX, ZOOM_MIN, modKey, zoomIn, zoomOut, zoomReset } from "./zoom";
import "./app.css";
import { hasVisibleModal, modal } from "./ui/dialogFocus";

const TEXT_INPUT_TYPES = new Set(["", "text", "search", "url", "email", "password", "tel"]);

/// Text inputs keep OS Cut/Copy/Paste menus and word-navigation shortcuts; all other targets suppress browser chrome.
/** Scrolls `el` to the middle of the nearest scrolling box around it, if that box doesn't show all of it. */
function centerIfHidden(el: HTMLElement) {
  let box = el.parentElement;
  while (box && !(box.scrollHeight > box.clientHeight && /auto|scroll/.test(getComputedStyle(box).overflowY))) box = box.parentElement;
  if (!box) return;
  const view = box.getBoundingClientRect();
  const row = el.getBoundingClientRect();
  if (row.top >= view.top && row.bottom <= view.bottom) return;
  box.scrollTop += row.top - view.top - (box.clientHeight - row.height) / 2;
}

function isEditableTarget(target: EventTarget | null): boolean {
  const el = target instanceof Element ? target : target instanceof Node ? target.parentElement : null;
  if (!el) return false;
  if (el instanceof HTMLElement && el.isContentEditable) return true;
  if (el instanceof HTMLTextAreaElement) return !el.readOnly && !el.disabled;
  if (el instanceof HTMLInputElement) {
    const type = (el.getAttribute("type") ?? "").toLowerCase();
    return TEXT_INPUT_TYPES.has(type) && !el.readOnly && !el.disabled;
  }
  return false;
}

/// List of screen modes. Adding a mode means adding one line here. Buttons, shortcuts (Ctrl/⌘ number), and the palette follow it.
/** What happens to unsaved edits in edit mode — `autoSave` and `keepDrafts` in settings, offered as one choice. */
type SaveMode = "keep" | "auto" | "off";

const MODES: { id: Mode; label: MessageKey; hint: MessageKey; command: MessageKey }[] = [
  { id: "git", label: "mode.git", hint: "mode.gitHint", command: "cmd.modeGit" },
  { id: "edit", label: "mode.edit", hint: "mode.editHint", command: "cmd.modeEdit" },
];

/// The three font settings. A few names are suggested, but any installed font can be used by typing its name.
/// (The webview doesn't provide a list of installed fonts, so it's typed in.)
const SANS = ["Pretendard", "Noto Sans KR", "Apple SD Gothic Neo", "Malgun Gothic", "Inter", "SF Pro Text", "Segoe UI", "Roboto", "Helvetica Neue", "NanumGothic"];
/// Each sample is in the UI language, so it shows the glyphs that language actually uses.
const FONTS: {
  key: "fontUi" | "fontText" | "fontCode";
  variable: string;
  /** Its weight setting, and the CSS variable that carries it. */
  weightVar: string;
  label: MessageKey;
  hint: MessageKey;
  sample: MessageKey;
  suggest: string[];
}[] = [
  {
    key: "fontUi",
    variable: "--font",
    weightVar: "--font-w",
    label: "settings.fontUi",
    hint: "settings.fontUiHint",
    sample: "settings.fontUiSample",
    suggest: SANS,
  },
  {
    key: "fontText",
    variable: "--text",
    weightVar: "--text-w",
    label: "settings.fontText",
    hint: "settings.fontTextHint",
    sample: "settings.fontTextSample",
    suggest: [...SANS, "Noto Serif KR", "AppleMyungjo", "NanumMyeongjo", "Georgia", "Times New Roman"],
  },
  {
    key: "fontCode",
    variable: "--mono",
    weightVar: "--mono-w",
    label: "settings.fontCode",
    hint: "settings.fontCodeHint",
    sample: "settings.fontCodeSample",
    suggest: ["JetBrains Mono", "Fira Code", "D2Coding", "SF Mono", "Menlo", "Monaco", "Cascadia Code", "Consolas", "Source Code Pro", "NanumGothicCoding", "Hack", "IBM Plex Mono"],
  },
];


/// Value of `<input type="date">` (local date) to Unix seconds. With `endOfDay`, the last second of that day.
function dateToSeconds(value: string, endOfDay: boolean): number | null {
  if (!value) return null;
  const d = new Date(`${value}T${endOfDay ? "23:59:59" : "00:00:00"}`);
  return Number.isNaN(d.getTime()) ? null : Math.floor(d.getTime() / 1000);
}

/** Search operators shown in the search help, each with an example that clicking adds to the search. */
const SEARCH_OPERATORS = [
  ["fix crash", "search.op.and"],
  ["fix OR bug", "search.op.or"],
  ["-wip", "search.op.not"],
  ['"pull request"', "search.op.phrase"],
  ["author:", "search.op.author"],
  ["title:", "search.op.subject"],
  ["id:", "search.op.id"],
  ["is:merge", "search.op.merge"],
  ["after:2026-01-01", "search.op.after"],
  ["before:2026-01-01", "search.op.before"],
] as const;

export default function App() {
  const [summary, setSummary] = createSignal<Summary>();
  // Every graph swap and background read step sets a new summary object. What children and effects key on is read
  // through these, which only change when the value does — otherwise each swap would start edit mode over, restart
  // Auto Pull, and the like.
  const sessionId = createMemo(() => summary()?.session);
  const repoPath = createMemo(() => summary()?.path);
  const repoName = createMemo(() => summary()?.name);
  const repoKind = createMemo(() => summary()?.kind);
  /// From opening a repository until its first status comes back (or turns out not to come, for a bare one).
  const [workPending, setWorkPending] = createSignal(false);
  const [error, setError] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  // Compared by commit id. Each graph swap (every few seconds while history loads) hands back a new row object for the
  // same commit; treating it as a new selection would reload the panels below it and lose their scroll and selection.
  const [selected, setSelected] = createSignal<Row | undefined>(undefined, { equals: (a, b) => a?.id === b?.id });
  const [file, setFile] = createSignal<FileChangeDto>();
  // Which commit the selected file belongs to. Prevents asking for the new commit's diff with the old file right after switching commits.
  const [fileCommit, setFileCommit] = createSignal<string>();
  const [viewingFile, setViewingFile] = createSignal(false);
  // One box serves both search and the text filter. "find" marks matches in the graph; "narrow" keeps only them.
  const [searchMode, setSearchMode] = createSignal<"find" | "narrow">("find");
  const [since, setSince] = createSignal("");
  const [until, setUntil] = createSignal("");
  const [query, setQuery] = createSignal("");
  /** `after:` and `before:` in the search text. While there, they set the date fields, which are locked. */
  const dates = createMemo(() => textDates(query()));
  const lockedSince = () => dates().after;
  const lockedUntil = () => (dates().before ? dayBefore(dates().before as string) : undefined);
  const sinceShown = () => lockedSince() ?? since();
  const untilShown = () => lockedUntil() ?? until();
  const [hits, setHits] = createSignal<number[]>([]);
  const [hitAt, setHitAt] = createSignal(0);
  const [drawMs, setDrawMs] = createSignal(0);
  const [palette, setPalette] = createSignal(false);
  const [showSettings, setShowSettings] = createSignal(false);
  // The git program in use. Undefined until the first check at startup.
  const [gitInfo, setGitInfo] = createSignal<GitInfo>();
  const [gitMissingClosed, setGitMissingClosed] = createSignal(false);
  const [gitPathDraft, setGitPathDraft] = createSignal(settings.gitPath);
  // Working changes. In `workMode` the staging screen takes the detail panel's place.
  const [work, setWork] = createSignal<WorkStatus>();
  const [workRev, setWorkRev] = createSignal(0);
  const [workMode, setWorkMode] = createSignal(false);
  const [workFile, setWorkFile] = createSignal<WorkSelection>();
  // The bottom diff pane closed with its × or Esc. It opens again when a commit or file is picked, even the same one.
  const [bottomClosed, setBottomClosed] = createSignal(false);
  /** The file open in edit mode, for the bottom bar. */
  const [editFile, setEditFile] = createSignal<FileInfo>();
  const [confirming, setConfirming] = createSignal<ConfirmRequest>();
  const [branches, setBranches] = createSignal<BranchList>();
  const [worktrees, setWorktrees] = createSignal<WorktreeInfo[]>([]);
  const [creatingWorktree, setCreatingWorktree] = createSignal<WorktreeCreateRequest>();
  const [removingWorktree, setRemovingWorktree] = createSignal<string>();
  // Operation history and the next operations to undo/redo.
  const [ops, setOps] = createSignal<OpHistory>();
  const [showHistory, setShowHistory] = createSignal(false);
  /// The Open window (`Ctrl/⌘ O`).
  const [showRepos, setShowRepos] = createSignal(false);
  /// The Open Remote window, with an address to fill in.
  const [remoteOpen, setRemoteOpen] = createSignal<{ url?: string; start?: boolean }>();
  /// Browsing a remote: its files are on screen.
  const [browseFiles, setBrowseFiles] = createSignal(false);
  /// A remote repository is being browsed (view only): edit mode, full-text search, and every change are off.
  const browsing = () => !!summary()?.browse;
  /// The Manage window (`Ctrl/⌘ Shift O`), the section it opens on, and in Folders the row to start on.
  const [manage, setManage] = createSignal<{ section: ManageSection; focus?: string; start?: ManageStart; url?: string }>();
  // The Manage window is cloning: it isn't closed from here either.
  const [reposBusy, setReposBusy] = createSignal(false);
  /// The folder the "Make a Git repository" dialog is open for.
  const [initFor, setInitFor] = createSignal<string>();
  const [newFolder, setNewFolder] = createSignal(false);
  const [showKeys, setShowKeys] = createSignal(false);
  /// The patch being applied: from a dropped file or the clipboard, or none yet (chosen in the dialog).
  const [patchApply, setPatchApply] = createSignal<{ source?: PatchSource }>();
  const [showBranches, setShowBranches] = createSignal(false);
  // Time taken to open (switch to) the repository. Shown in the bottom bar.
  const [switchMs, setSwitchMs] = createSignal(0);
  // One line saying something was undone/redone. Shown briefly, then disappears.
  const [flash, setFlash] = createSignal("");
  let flashTimer = 0;
  let historyQueued = false;
  const [menu, setMenu] = createSignal<MenuRequest>();
  /** Where the search help button is while its list of operators is open. */
  const [searchHelp, setSearchHelp] = createSignal<DOMRect>();
  /** A newer release than this one, found by the update check. */
  const [update, setUpdate] = createSignal<Release>();
  const [updateChecking, setUpdateChecking] = createSignal(false);
  /** "none" after a check asked for in settings found nothing newer, "failed" when it couldn't ask. */
  const [updateResult, setUpdateResult] = createSignal<"none" | "failed">();
  async function checkUpdate(asked = false) {
    setUpdateChecking(true);
    const latest = await latestRelease();
    setUpdateChecking(false);
    const found = latest && newer(latest.version, __APP_VERSION__) ? latest : undefined;
    setUpdate(found);
    if (asked) setUpdateResult(latest ? (found ? undefined : "none") : "failed");
  }
  const showUpdate = () => {
    const u = update();
    return u && settings.checkUpdates && u.version !== settings.skippedVersion ? u : undefined;
  };
  const openUpdate = (url: string) => {
    if (isTauri) api.openUrl(url).catch(fail);
    else window.open(url, "_blank", "noopener");
  };
  // A dev build is never announced an update (its version is the one being worked on). Setting
  // `ctxcairn.devUpdateCheck` in local storage turns the check on there, to try the notice.
  const updateCheckOn = () => settings.checkUpdates && (!import.meta.env.DEV || !!localStorage.getItem("ctxcairn.devUpdateCheck"));
  // A remote being browsed can't be edited: whatever asks for edit mode (a shortcut, a command) lands back in Git mode.
  createEffect(() => {
    if (browsing() && settings.mode === "edit") setSettings("mode", "git");
  });

  /// Browsing: brings the copy up to date with the server, or reaches `deepen` further back.
  async function browseFetch(deepen: boolean) {
    const s = summary();
    if (!s?.browse || opBusy()) return;
    setOpBusy(true);
    setJob({ kind: deepen ? "browse.deepen" : "browse.update", phase: "", percent: null });
    try {
      const next = await api.browseFetch(s.session, deepen);
      if (summary()?.session === s.session && next.generation !== summary()?.generation) await adopt(next);
    } catch (e) {
      fail(e);
    } finally {
      setOpBusy(false);
      setJob(undefined);
    }
  }

  async function remoteOpened(path: string, url: string) {
    if (await open(path, { register: false })) {
      // `…/repo` and `…/repo.git` are one entry: the address opened last replaces the other.
      setSettings("recentRemotes", (list) => uniqueRemotes([cleanRemote(url), ...list]).slice(0, 20));
      setSettings("recentAt", `u:${remoteKey(url)}`, Date.now());
      setRemoteOpen(undefined);
    }
  }

  /// The commit whose files the browser shows: the one selected, else what HEAD names.
  /// Kept by value: the summary is replaced on every history step, and the file browser must not start over then.
  const browseCommit = createMemo(
    () => {
      const s = summary();
      const head = s?.refs.find((r) => r.head) ?? s?.refs.find((r) => r.kind === "branch");
      return { id: selected()?.id ?? head?.target ?? "HEAD", label: selected()?.id ? selected()!.id.slice(0, 8) : (head?.name ?? "HEAD") };
    },
    undefined,
    { equals: (a, b) => a.id === b.id && a.label === b.label },
  );

  createEffect(() => {
    if (!updateCheckOn()) return;
    const first = window.setTimeout(() => void checkUpdate(), 10_000);
    const daily = window.setInterval(() => void checkUpdate(), 24 * 60 * 60 * 1000);
    onCleanup(() => (window.clearTimeout(first), window.clearInterval(daily)));
  });
  // Esc closes the search help wherever focus is (it stays on the "?" button after a click), before anything else
  // takes the key, and returns to the search box.
  createEffect(() => {
    if (!searchHelp()) return;
    const onEsc = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.preventDefault();
      e.stopPropagation();
      setSearchHelp(undefined);
      searchBox?.focus();
    };
    window.addEventListener("keydown", onEsc, true);
    onCleanup(() => window.removeEventListener("keydown", onEsc, true));
  });
  const openMenu = (event: MouseEvent, items: (MenuItem | null)[]) => setMenu(menuAt(event, items));
  let sidebar: { beginCreate: () => void } | undefined;
  // The running remote operation. The core sends progress as events.
  const [job, setJob] = createSignal<{ kind: MessageKey; phase: string; percent: number | null }>();
  /// Browsing: how many fetches of file contents are running for the session shown (see `browseFetching`).
  const [contentFetches, setContentFetches] = createSignal(0);
  createEffect(on(() => summary()?.session, () => setContentFetches(0)));
  const [opBusy, setOpBusy] = createSignal(false);
  // Auto Pull. A round runs in the background and doesn't take `opBusy`, so typing and committing aren't interrupted
  // every minute; remote operations started meanwhile wait for the round instead (see `afterAutoRound`).
  const [autoRunning, setAutoRunning] = createSignal(false);
  /// Why the last round brought nothing in although it could have: a held-back reason, or a failure.
  const [autoHeld, setAutoHeld] = createSignal<{ reason: string; files?: string[]; message?: string }>();
  const [autoChecked, setAutoChecked] = createSignal(0);
  let autoRound: Promise<void> | undefined;
  /// Pull was asked for while a round was running. When the round ends without bringing everything in, the manual
  /// pull carries on from there, so the click isn't lost.
  let pullAfterAuto = false;
  // Dialogs for git password prompts. Shown one after another when several overlap.
  const [authQueue, setAuthQueue] = createSignal<AuthRequest[]>([]);
  // A remote operation is blocked by failed auth. Kept in the banner until signed in.
  const [authNeeded, setAuthNeeded] = createSignal(false);
  const [remembered, setRemembered] = createSignal<RememberedAuth[]>([]);
  const [draftUsage, setDraftUsage] = createSignal<DraftUsage>();
  /// The settings' two switches as the one choice Settings shows.
  const saveMode = (): SaveMode => (settings.autoSave ? "auto" : settings.keepDrafts ? "keep" : "off");
  /// What Settings shows from the core: remembered sign-ins and the space drafts take.
  const refreshRemembered = () => {
    void api.authList().then(setRemembered).catch(() => setRemembered([]));
    void api.draftUsage().then(setDraftUsage).catch(() => setDraftUsage(undefined));
  };
  let commitBox: HTMLTextAreaElement | undefined;
  let graph: GraphHandle | undefined;
  let edit: EditHandle | undefined;
  let searchBox!: HTMLInputElement;

  /// For errors of known kind, prepends friendly wording. What git said stays below it as is.
  const KNOWN: Record<string, MessageKey> = {
    auth: "error.auth",
    "push-rejected": "error.pushRejected",
    "local-changes": "error.localChanges",
    "branch-in-worktree": "error.branchInWorktree",
    "lock-held": "error.lockHeld",
    "holds-worktree": "error.holdsWorktree",
    "holds-submodule": "error.holdsSubmodule",
    "submodule-unregistered": "error.submoduleUnregistered",
    "unsafe-repository": "error.unsafeRepository",
    "nested-repository": "error.nestedRepository",
    submodule: "error.submodule",
    busy: "error.busy",
    timeout: "error.timeout",
    changed: "error.changed",
    "preview-changed": "error.previewChanged",
    "no-worktree": "error.noWorktree",
    "no-repository": "error.noRepository",
    "not-found": "error.notFound",
    "unreadable-link": "error.unreadableLink",
    io: "error.io",
    encoding: "error.encoding",
    "too-large": "error.tooLarge",
    git: "error.git",
  };
  const fail = (e: unknown) => {
    // A user cancellation isn't an error.
    if (e instanceof ApiError && e.code === "cancelled") return;
    if (e instanceof ApiError && e.code === "auth") setAuthNeeded(true);
    const hint = e instanceof ApiError && KNOWN[e.code] ? `${t(KNOWN[e.code])}\n\n` : "";
    const text = e instanceof Error ? e.message : typeof e === "object" && e && "message" in e ? String(e.message) : String(e);
    if (!isStale(e)) setError(hint + text);
    // If rejected because the state changed in the meantime, read the new state and sync the screen.
    else void refreshWork();
  };

  /// Rereads the operation history. Even if one write bumps the state several times, it's read only once.
  function refreshHistory() {
    if (historyQueued) return;
    historyQueued = true;
    queueMicrotask(async () => {
      historyQueued = false;
      const s = summary();
      if (!s) return setOps(undefined);
      try {
        const ops = await api.opHistory(s.session);
        if (summary()?.session === s.session) setOps(ops);
      } catch {
        // Failing to read history doesn't affect anything else. Only the undo button is disabled.
        if (summary()?.session === s.session) setOps(undefined);
      }
    });
  }

  /// Undo and redo. Asks first only when undoing an already pushed commit.
  function undoRedo(way: "undo" | "redo", confirmed = false) {
    const s = summary();
    const next = way === "undo" ? ops()?.undo : ops()?.redo;
    if (!s || opBusy()) return;
    if (!next) return say(t(way === "undo" ? "undo.nothing" : "undo.nothingRedo"));
    if (next.warning === "pushed" && !confirmed) {
      return setConfirming({
        title: t("undo.pushedTitle"),
        body: t("undo.pushedBody", { kind: opLabel(next.kind), summary: next.summary }),
        note: t("undo.pushedNote"),
        ok: t("undo.undo"),
        run: () => undoRedo(way, true),
      });
    }
    setOpBusy(true);
    void (async () => {
      try {
        const result = await (way === "undo" ? api.opUndo(s.session) : api.opRedo(s.session));
        adoptWork(result.status);
        setBranches(result.branches);
        setOps(result.history);
        if (result.generation !== summary()?.generation) await adopt(await api.summary(s.session));
        say(t(way === "undo" ? "undo.done" : "undo.redone", { kind: opLabel(result.kind), summary: result.summary }));
      } catch (e) {
        // Close the history panel so it doesn't cover the error message.
        setShowHistory(false);
        fail(e);
        void refreshWork();
      } finally {
        setOpBusy(false);
      }
    })();
  }

  /// Measures frame intervals of graph scrolling (for performance measurement). The result stays up until clicked away.
  async function benchScroll() {
    if (!graph) return;
    setFlash(t("bench.running"));
    window.clearTimeout(flashTimer);
    const r = await graph.benchScroll(8);
    const f = (n: number) => n.toFixed(1);
    setFlash(
      `scroll ${r.frames} frames / ${f(r.seconds)} s = ${f(r.frames / r.seconds)} fps · gap ms: median ${f(r.median)} · p95 ${f(r.p95)} · p99 ${f(r.p99)} · max ${f(r.max)} · over 20ms ${r.over20.toFixed(2)}% · rows ${summary()?.rows} · dpr ${window.devicePixelRatio}`,
    );
  }

  /// ⌘W (Ctrl+W) — closes the current tab, not the window. In edit mode with tabs, closes that tab.
  /// Git mode and edit mode with no tabs have no tab to close. Closing the window then would quit the app on a habitual ⌘W, so
  /// nothing is closed, and the user is told the window closes with ⇧⌘W.
  function closeCurrent() {
    if (settings.mode === "edit" && edit?.closeActive()) return;
    say(t("app.closeHint", { keys: keyOf("closeWindow") }));
  }

  function say(text: string) {
    setFlash(text);
    window.clearTimeout(flashTimer);
    flashTimer = window.setTimeout(() => setFlash(""), 4000);
  }

  /// Same status, apart from how long it took to read (`readMs` differs every time).
  const sameWork = (a: WorkStatus | undefined, b: WorkStatus) => !!a && JSON.stringify({ ...a, readMs: 0 }) === JSON.stringify({ ...b, readMs: 0 });

  /// Order of status reads. A status read started before another status was taken in (an operation's result, which
  /// is read after the operation) is older than it: if it arrives late it must not show staged files as unstaged again.
  let workTicket = 0;
  let adoptedTicket = 0;

  /// Updates the working-folder status. If the selected file disappeared from the list, the selection is cleared.
  /// `ticket` is taken when a status read starts; one with no ticket is read now, after an operation.
  function adoptWork(next: WorkStatus, ticket = ++workTicket) {
    if (ticket <= adoptedTicket) return;
    adoptedTicket = ticket;
    refreshHistory();
    batch(() => {
      setWork(next);
      setWorkRev((r) => r + 1);
      // The worktree list is reread only when worktrees change, but a branch switch or commit here moves this
      // worktree's branch and HEAD. The status has both, so the current row follows without asking git again.
      const here = worktrees().find((w) => w.current);
      if (here && (here.branch !== next.branch || here.head !== next.head)) {
        setWorktrees((list) => list.map((w) => (w.current ? { ...w, branch: next.branch, head: next.head } : w)));
      }
      const picked = workFile();
      if (picked) {
        const list = picked.staged ? next.staged : [...next.conflicted, ...next.unstaged, ...next.untracked];
        if (!list.some((e) => e.path === picked.path)) setWorkFile(undefined);
      }
    });
  }

  /// Rereads the worktree list. Only on opening and when the worktrees change — each other worktree costs a `git status`.
  async function refreshWorktrees() {
    const s = summary();
    // A browsed remote's copy is the app's own cache, not a worktree of the user's.
    if (!s || s.kind === "folder" || s.browse) return setWorktrees([]);
    try {
      const list = await api.worktrees(s.session);
      if (summary()?.session === s.session) setWorktrees(list);
    } catch (e) {
      // A late failure from a repository already left must not empty the one now open.
      if (summary()?.session === s.session) setWorktrees([]);
      console.error("worktrees", e);
    }
  }

  async function refreshWork() {
    const s = summary();
    if (!s) return;
    // A folder has no status. Coming back to it is when `git init` run outside is checked for, in case the
    // watcher is off or missed it.
    if (s.kind === "folder") {
      setWork(undefined);
      setBranches(undefined);
      const repo = await api.checkRepo(s.session).catch(() => false);
      // Another folder or repository opened meanwhile: this one isn't to be reopened.
      if (summary()?.session !== s.session) return;
      if (repo) void becameRepo(s.path);
      // The folder watch reports files coming and going, not edits: open tabs are read again here, on coming back.
      else setWorkRev((r) => r + 1);
      return;
    }
    // A remote being browsed has no working folder to read, and no branch to change.
    if (s.browse) {
      batch(() => (setWork(undefined), setWorkPending(false), setBranches(undefined)));
      return;
    }
    // Answers that come after another repository was opened belong to the one left; they change nothing now.
    const here = () => summary()?.session === s.session;
    try {
      const ticket = ++workTicket;
      const status = await api.status(s.session);
      if (!here()) return;
      adoptWork(status, ticket);
      const branches = await api.branches(s.session);
      if (here()) setBranches(branches);
    } catch (e) {
      if (!here()) return;
      // A repository without a working folder (bare) has no staging screen at all. Its branches are still read:
      // creating and removing worktrees needs them, and a bare repository is the usual base of worktrees.
      setWork(undefined);
      setWorkPending(false);
      // A remote being browsed is view only: without the list, no menu offers to change a branch.
      const bare = e instanceof Error && "code" in e && e.code === "no-worktree" && !s.browse;
      const branches = bare ? await api.branches(s.session).catch(() => undefined) : undefined;
      if (here()) setBranches(branches);
      if (!bare) console.error("status", e);
    }
  }

  /// The screen when leaving a repository, restored as is on return. Hidden refs and filters are remembered by the core's session.
  const views = new Map<string, { selectedId?: string; topRow: number; offset: number; query: string; workMode: boolean }>();

  const secondsToDate = (seconds: number | null) => {
    if (seconds == null) return "";
    const d = new Date(seconds * 1000);
    const p = (n: number) => String(n).padStart(2, "0");
    return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`;
  };

  /// Opens a repository inside the open one (a submodule or one of its own), given relative to the working folder.
  async function openNested(rel: string) {
    const s = summary();
    if (!s) return;
    const nextTrail = [...trail(), { path: s.path, name: s.name }];
    await open(`${s.path.replace(/[\\/]+$/, "")}/${rel.replace(/\/+$/, "")}`, { register: false, trail: nextTrail });
  }

  /// A repository inside became ignored: the overview and the count read it again.
  function nestedIgnored() {
    setNestedRev((n) => n + 1);
    void countNested();
  }

  /// Checks out a submodule not checked out yet, with progress and Cancel as a fetch has.
  async function updateSubmodule(rel: string) {
    await runOp((id) => api.submoduleUpdate(id, rel), "nested.submoduleUpdate");
    setNestedRev((n) => n + 1);
    void countNested();
  }

  /// Back to the repository at `at` in the trail.
  async function backTo(at: number) {
    const before = trail();
    const target = before[at];
    if (!target) return;
    await open(target.path, { register: false, trail: before.slice(0, at) });
  }

  /// Opens a repository in the repository tree, with the way back out it came by.
  async function goTree(path: string, steps: TreeStep[]) {
    await open(path, { register: false, trail: steps });
  }

  /// Up to the repository (or folder) this one was gone into from.
  function goUp() {
    const steps = trail();
    if (steps.length > 0 && !busy()) void backTo(steps.length - 1);
  }

  /// What the changes list shows for a repository of its own inside this one: it has no diff, only ways out.
  const NestedRepoNotice = (p: { path: string }) => (
    <div class="notice nested-notice">
      <strong>{t("work.nestedRepoTitle")}</strong>
      <p>{t("work.nestedRepoBody", { path: p.path })}</p>
      <div class="row">
        <button class="secondary" onClick={() => openNested(p.path)}>
          {t("folder.openNested")}
        </button>
        <button
          class="secondary"
          onClick={async () => {
            const session = sessionId();
            if (session == null) return;
            try {
              const status = await api.ignoreNested(session, p.path);
              if (sessionId() !== session) return;
              adoptWork(status);
              nestedIgnored();
            } catch (e) {
              if (sessionId() === session) fail(e);
            }
          }}
        >
          {t("work.ignoreNested")}
        </button>
      </div>
    </div>
  );

  /// Copies a patch of what a diff shows. Text that isn't UTF-8 can't be copied exactly; saving it keeps it as is.
  async function copyPatch(of: PatchOf) {
    const session = sessionId();
    if (session == null) return;
    try {
      const patch = await api.patchText(session, of);
      await navigator.clipboard.writeText(patch.text);
      if (!patch.exact) setError(t("patch.notExact"));
    } catch (e) {
      fail(e);
    }
  }

  /// Saves a patch of what a diff shows to a file chosen in a dialog.
  async function savePatch(of: PatchOf) {
    const session = sessionId();
    if (session == null) return;
    try {
      const { name } = await api.patchText(session, of);
      const to = await pickPatchSave(name);
      if (to && sessionId() === session) await api.patchSave(session, of, to);
    } catch (e) {
      fail(e);
    }
  }

  /// Context menu items making a patch of `of`: wherever a diff shows.
  const patchItems = (of: PatchOf): MenuItem[] => [
    { label: t("patch.copy"), run: () => void copyPatch(of) },
    { label: t("patch.save"), run: () => void savePatch(of) },
  ];

  /// Opens the dialog applying a patch. Only a repository with a working folder takes one.
  function applyPatch(source?: PatchSource) {
    if (!work() || busy() || hasVisibleModal()) return;
    batch(() => {
      setSettings("mode", "git");
      setPatchApply({ source });
    });
  }

  async function applyPatchFromClipboard() {
    const text = await navigator.clipboard.readText().catch(() => "");
    applyPatch(text.trim() ? { text } : undefined);
  }

  /// What the bottom pane's diff is a patch of, if it shows one: a working file, a commit's file, or a whole commit.
  function shownPatch(): PatchOf | undefined {
    if (workMode()) {
      const f = workFile();
      const w = work();
      if (!f || !w) return undefined;
      const list = f.staged ? w.staged : [...w.conflicted, ...w.unstaged, ...w.untracked];
      const entry = list.find((e) => e.path === f.path);
      // A conflict has its own screen, and a repository inside has no diff.
      if (!entry || entry.code === "U" || entry.nestedRepo) return undefined;
      return { kind: "work", staged: f.staged, paths: [f.path] };
    }
    const commit = selected()?.id;
    if (!commit) return undefined;
    const f = fileCommit() === commit ? file() : undefined;
    if (f && viewingFile()) return undefined;
    return f ? { kind: "commit", id: commit, path: f.path } : { kind: "commit", id: commit };
  }

  /// After applying: the changes list, and the graph when commits were made.
  async function patchApplied(status: WorkStatus, to: PatchTarget) {
    adoptWork(status);
    const s = summary();
    if (to === "commit" && s) {
      try {
        await adopt(await api.summary(s.session));
      } catch (e) {
        fail(e);
      }
    }
  }

  /// Menu items switching to the branches on a graph row: one each, or going to the worktree that has it checked out.
  /// Switching to the current branch, or the remote branch it tracks, changes nothing, so they aren't offered.
  /// `short` also leaves out a remote branch whose local branch is on the row or exists, as that local one is what
  /// switching to it would check out.
  function switchChoices(row: Row, short: boolean): MenuItem[] {
    const refs = row.refs.filter((r) => r.kind !== "tag" && !r.head && r.name !== work()?.upstream);
    const locals = branches()?.branches ?? [];
    const seen = new Set<string>();
    return refs
      .filter((r) => {
        if (!short || r.kind !== "remote") return true;
        const name = r.name.slice(r.name.indexOf("/") + 1);
        return !refs.some((o) => o.kind === "branch" && o.name === name) && !locals.some((b) => b.upstream === r.name || b.name === name);
      })
      .flatMap((r) => {
        // Another worktree's HEAD, a branch checked out there, or a remote branch whose local branch is: go to that
        // worktree instead, as git won't check the branch out twice. A worktree is offered once, however many of the
        // row's labels lead to it.
        let elsewhere = r.kind === "worktree" || r.kind === "branch" ? r.worktree : null;
        if (r.kind === "remote") {
          const name = r.name.slice(r.name.indexOf("/") + 1);
          elsewhere = locals.find((b) => b.upstream === r.name || b.name === name)?.worktree ?? null;
        }
        if (elsewhere) {
          if (seen.has(elsewhere)) return [];
          seen.add(elsewhere);
          return [{ label: t("worktree.openNamed", { name: elsewhere.split(/[\\/]/).filter(Boolean).pop() ?? elsewhere }), run: (): void => void open(elsewhere) }];
        }
        return [{ label: t("menu.switchTo", { name: r.name }), disabled: opBusy() || !branches() || !work(), run: (): void => branchActions.switchTo(r.name) }];
      });
  }

  /// Double-click (or Enter) on a graph row: switch to its branch. With several, a menu asks which.
  function activateRow(row: Row, at: { x: number; y: number }) {
    const choices = switchChoices(row, true).filter((c) => !c.disabled);
    if (choices.length === 1) choices[0].run();
    else if (choices.length > 1) setMenu({ x: at.x, y: at.y, items: [{ label: t("menu.pickSwitch"), disabled: true, run: () => {} }, null, ...choices] });
  }

  /// Opens a file in edit mode. A file that is gone (a commit's file since moved or deleted) stays here with an error
  /// instead of switching to an empty tab.
  async function openInEdit(path: string) {
    const session = sessionId();
    if (session != null) {
      try {
        await api.localPath(session, path);
      } catch (e) {
        if (sessionId() !== session) return;
        if (e instanceof ApiError && e.code === "not-found") return void setError(t("error.fileGone", { path }));
        // Anything else is for edit mode to report as it opens the file.
      }
      // Another repository was opened meanwhile: the path belongs to the one left.
      if (sessionId() !== session) return;
    }
    setSettings("mode", "edit");
    edit?.open(path);
  }

  /// Opens a file the system handed over (from the preview app, say) in edit mode: in the repository or folder on screen
  /// if it is in there, otherwise in its own folder, or the repository that is in.
  async function openHandedFile(): Promise<boolean> {
    const given = await api.fileToOpen().catch(() => null);
    if (!given) return false;
    // In what is open already: shown there, with nothing else on screen changed.
    const here = summary();
    if (here && !here.browse) {
      const inside = await api.pathInside(here.session, given).catch(() => null);
      if (summary()?.session !== here.session) return true;
      if (inside) {
        await openInEdit(inside);
        return true;
      }
    }
    // `\` separates folders only on Windows; elsewhere it may be part of a name.
    const slashes = (path: string) => (/^([a-z]:|\\\\)/i.test(path) ? path.replace(/\\/g, "/") : path);
    const file = slashes(given);
    const at = file.lastIndexOf("/");
    const dir = file.slice(0, at) || "/";
    // Not added to the list, nor remembered as the last one open: it was opened for one file.
    if ((await open(/^[a-z]:$/i.test(dir) ? `${dir}/` : dir, { register: false, visit: true })) !== true) return true;
    const from = summary()?.openedFrom;
    setOpenedFrom(undefined);
    await openInEdit(`${from ? `${from}/` : ""}${file.slice(at + 1)}`);
    return true;
  }

  /// "View changes" from edit mode — opens that file's diff in Git mode's working changes.
  function showChanges(path: string) {
    const w = work();
    const unstaged = w ? [...w.conflicted, ...w.unstaged, ...w.untracked].some((e) => e.path === path) : true;
    batch(() => {
      setSettings("mode", "git");
      setWorkMode(true);
      setWorkFile({ path, staged: !unstaged });
    });
  }

  /// The mode in use before a folder (no repository) switched to edit mode, given back when a repository opens again,
  /// unless the mode was changed meanwhile. A folder has only edit mode, but that isn't a choice to remember.
  let modeBeforeFolder: Mode | undefined;
  /// Set while `open` itself switches the mode, so that switch isn't taken for the user's choice.
  let switchingMode = false;
  const isFolder = () => summary()?.kind === "folder";
  createEffect(
    on(
      () => settings.mode,
      () => {
        if (switchingMode) switchingMode = false;
        else if (isFolder()) modeBeforeFolder = undefined;
      },
      { defer: true },
    ),
  );
  /// The folder asked for when a repository above it opened instead, until dismissed.
  const [openedFrom, setOpenedFrom] = createSignal<{ target: string; rel: string } | undefined>();

  /// Saves (or keeps as drafts) what is being edited. False if something couldn't be: the edit screen has said why.
  const flushEdits = async () => (edit ? await edit.flush().catch((e) => (fail(e), false)) : true);

  /// A remembered selection that reopening a repository couldn't place yet: its commit wasn't read so far, or the core
  /// was already on a newer generation than the screen. `adopt` places it once the screen has a generation where it is.
  let restoring: { session: number; id: string; offset: number } | undefined;

  /// The repositories (or folders) left to go into one inside them, outermost first. Going back to one drops the rest.
  const [trail, setTrail] = createSignal<{ path: string; name: string }[]>([]);
  /// A number bumped whenever the repositories inside the open one come or go.
  const [nestedRev, setNestedRev] = createSignal(0);
  /// Reads what is inside the open one, so the Manage window shows it at once, after going elsewhere too.
  async function countNested() {
    const s = summary();
    if (!s) return;
    const found = await api.nestedList(s.session).catch(() => []);
    if (summary()?.session !== s.session) return;
    rememberNested(s.path, found);
  }

  /// Opens a repository, worktree, or a folder git doesn't manage. Returns whether it opened.
  /// `visit` also leaves the last-opened and recent repositories alone.
  /// `register: false` leaves the repository list alone (a repository only looked into, from the one around it).
  /// `trail` replaces the breadcrumb trail atomically once the open succeeds (defaults to clearing it).
  /// Counts opens: one overtaken by a later (a slow repository, then a quick one) leaves the screen to the later.
  let openSeq = 0;
  /// Opens a repository or folder. `undefined` when another open overtook this one: neither done nor failed.
  async function open(
    target: string,
    opts: { asFolder?: boolean; register?: boolean; visit?: boolean; trail?: { path: string; name: string }[] } = {},
  ): Promise<boolean | undefined> {
    if (!target.trim()) return false;
    const seq = ++openSeq;
    // Save the text being edited before leaving. Going to another repository closes edit-mode tabs.
    const flushed = await flushEdits();
    if (seq !== openSeq) return undefined;
    if (!flushed) return false;
    let rev = edit?.editRev();
    restoring = undefined;
    setBusy(true);
    setError("");
    const started = performance.now();
    try {
      const leaving = summary();
      if (leaving) {
        const anchor = graph?.anchor();
        views.set(leaving.path, {
          selectedId: selected()?.id,
          topRow: anchor?.topRow ?? 0,
          offset: anchor?.selectedOffset ?? 0,
          query: query(),
          workMode: workMode(),
        });
      }
      const entry = settings.repos.find((r) => r.path === target.trim());
      const next = await api.openRepo(target.trim(), opts.asFolder ?? entry?.asFolder ?? false);
      if (seq !== openSeq) {
        if (next.session !== leaving?.session) void api.closeRepo(next.session).catch(() => {});
        return undefined;
      }
      // Typing may have arrived while opening the target folder. Flush again before discarding the old session.
      while (edit && edit.editRev() !== rev) {
        rev = edit.editRev();
        const flushedAfter = await flushEdits();
        if (seq !== openSeq) {
          if (next.session !== leaving?.session) void api.closeRepo(next.session).catch(() => {});
          return undefined;
        }
        if (!flushedAfter) {
          if (next.session !== leaving?.session) void api.closeRepo(next.session).catch(() => {});
          return false;
        }
      }
      const view = leaving?.path === next.path ? undefined : views.get(next.path);
      batch(() => {
        setSummary(next);
        setSelected(undefined);
        setFile(undefined);
        setViewingFile(false);
        // A session left open still has its filter. Match the search box and dates to it.
        const narrowed = next.filter.text.trim() !== "";
        setSearchMode(narrowed ? "narrow" : "find");
        setQuery(narrowed ? next.filter.text : (view?.query ?? ""));
        setSince(secondsToDate(next.filter.since));
        setUntil(secondsToDate(next.filter.until));
        setHits([]);
        setWork(undefined);
        setWorkPending(next.kind === "repo" && !next.browse);
        setBrowseFiles(false);
        setWorktrees([]);
        setWorkMode(view?.workMode ?? false);
        setWorkFile(undefined);
        setShowRepos(false);
        setOpenedFrom(next.openedFrom ? { target: target.trim(), rel: next.openedFrom } : undefined);
        if (next.kind === "folder") {
          if (settings.mode !== "edit") {
            modeBeforeFolder = settings.mode;
            switchingMode = true;
            setSettings("mode", "edit");
          }
        } else if (next.browse) {
          // A remote being browsed has no files to edit: Git mode only, and the mode left goes back afterwards.
          if (settings.mode !== "git") {
            modeBeforeFolder ??= settings.mode;
            switchingMode = true;
            setSettings("mode", "git");
          }
        } else if (modeBeforeFolder) {
          if (settings.mode !== modeBeforeFolder) {
            switchingMode = true;
            setSettings("mode", modeBeforeFolder);
          }
          modeBeforeFolder = undefined;
        }
      });
      void refreshWork();
      void refreshWorktrees();
      void refreshHistory();
      if (next.browse) {
        // Not a repository of the user's: it stays out of the list, the recent repositories, and the last one opened.
        setTrail([]);
        return true;
      }
      // A visit (a folder opened for one file handed over) isn't where the next start should go, nor a recent one.
      if (!opts.visit) setSettings("lastRepo", next.path);
      // A repository and its worktrees are one entry in the list, kept under the main worktree. The entry remembers
      // which worktree was open last, so opening it goes back there.
      const home = next.linked && next.main ? next.main : next.path;
      if (opts.register !== false) registerRepo(home);
      setTrail(opts.trail ?? []);
      void countNested();
      setNestedRev((n) => n + 1);
      setSettings("repos", (r) => r.path === home, {
        lastWorktree: home === next.path ? undefined : next.path,
        kind: next.kind === "folder" ? "folder" : undefined,
        ...(opts.asFolder !== undefined ? { asFolder: opts.asFolder || undefined } : {}),
      });
      if (!opts.visit) touchRepo(home);
      if (view) {
        // Restore the position after handling the graph switching to the new repository.
        requestAnimationFrame(async () => {
          if (summary()?.session !== next.session) return;
          let row: number | null | undefined;
          if (view.selectedId) {
            // Row numbers belong to one generation. An answer older than the screen is asked again; one from a newer
            // generation, or a commit not read yet, is left to `adopt`, which runs for every generation the screen takes.
            for (let attempt = 0; attempt < 3; attempt++) {
              const located = await api.locate(next.session, [view.selectedId]).catch(() => undefined);
              const now = summary();
              if (!now || now.session !== next.session) return;
              if (!located || located.generation > now.generation) break;
              if (located.generation === now.generation) {
                row = located.rows[0];
                break;
              }
            }
            if (row == null && !selected()) restoring = { session: next.session, id: view.selectedId, offset: view.offset };
          }
          if (summary()?.session !== next.session) return;
          if (row != null) {
            graph?.restore(row, view.offset);
            graph?.select(row, "keep", true);
          } else graph?.restore(view.topRow, 0);
          if (view.query) void search(view.query);
        });
      }
      setSwitchMs(performance.now() - started);
      return true;
    } catch (e) {
      if (seq !== openSeq) return undefined;
      fail(e);
      return false;
    } finally {
      if (seq === openSeq) setBusy(false);
    }
  }

  /// `git init` ran in the open folder: open it again, now as a repository. Tabs stay, since the folder is the same.
  let reopening = false;
  async function becameRepo(path: string) {
    // The init dialog made it: that reopens it itself, in the mode it chose.
    if (reopening || initFor()) return;
    reopening = true;
    try {
      if (await open(path, { asFolder: false })) say(t("folder.becameRepo"));
    } finally {
      reopening = false;
    }
  }

  /// A folder was made a repository: open it as one. With a first commit, Git mode shows it; without, the working
  /// changes wait to be committed. A step that failed after `git init` is reported, the repository stays.
  async function initDone(result: InitResult) {
    setSettings("repos", (r) => r.path === result.path, { kind: undefined, asFolder: undefined });
    // Kept set until the repository is open, so the watcher noticing `.git` doesn't reopen it a second time.
    const opened = await open(result.path, { asFolder: false });
    setInitFor(undefined);
    if (!opened) return;
    batch(() => {
      setSettings("mode", "git");
      setWorkMode(!result.committed);
    });
    if (result.committed) requestAnimationFrame(() => graph?.select(0, "center"));
    if (result.failedStep) {
      const key = `init.failedStep.${result.failedStep}` as MessageKey;
      setError(`${t(key)}\n\n${result.message ?? ""}`);
    }
  }

  async function folderMade(path: string, repo: boolean, parent: string, initError?: unknown) {
    setNewFolder(false);
    setSettings("lastParent", parent);
    // Git mode only for the new repository: if it didn't open, the screen is still the one before.
    if ((await open(path, { asFolder: false })) && repo) setSettings("mode", "git");
    if (initError !== undefined) fail(initError);
  }

  /// Opens a repository-list entry, or a path remembered as last opened. A worktree that no longer opens (removed
  /// outside the app) falls back to its repository's main worktree.
  async function openEntry(target: string) {
    // Saved first, apart from opening: a save that fails stops here, and must not count as the worktree being gone.
    if (!(await flushEdits())) return;
    // Overtaken by another open (`undefined`) is not the worktree being gone either.
    if ((await open(target)) !== false) return;
    const owner = settings.repos.find((r) => r.lastWorktree === target);
    if (!owner) return;
    setSettings("repos", (r) => r.path === owner.path, { lastWorktree: undefined });
    if (await open(owner.path)) setError("");
  }

  /// Forgets everything remembered about a removed worktree, so nothing points at the folder any more.
  function forgetWorktree(path: string) {
    views.delete(path);
    setSettings("recentRepos", (list) => list.filter((p) => p !== path));
    setSettings("editState", path, undefined!);
    setSettings("repos", (r) => r.lastWorktree === path, { lastWorktree: undefined });
  }

  const worktreeActions = {
    open: (path: string) => void open(path),
    create: (request: WorktreeCreateRequest) => branches() && setCreatingWorktree(request),
    remove: (path: string) => setRemovingWorktree(path),
    lock: async (path: string, lock: boolean) => {
      const s = summary();
      if (!s) return;
      try {
        setWorktrees(await api.worktreeLock(s.session, path, lock));
      } catch (e) {
        fail(e);
      }
    },
    repair: async (path: string) => {
      const s = summary();
      if (!s) return;
      try {
        setWorktrees(await api.worktreeRepair(s.session, path));
      } catch (e) {
        fail(e);
      }
    },
    /// Shows what `git worktree prune` would forget, then does it on confirmation.
    prune: async () => {
      const s = summary();
      if (!s) return;
      try {
        const lines = await api.worktreePrune(s.session, true);
        if (lines.length === 0) return say(t("worktree.pruneNothing"));
        setConfirming({
          title: t("worktree.pruneTitle"),
          body: t("worktree.pruneBody"),
          items: lines,
          // Pruning a worktree that only moved with the repository loses what "Repair" could have kept.
          note: worktrees().some((w) => w.movedTo)
            ? t("worktree.pruneMoved", { names: worktrees().filter((w) => w.movedTo).map((w) => w.name).join(", ") })
            : undefined,
          ok: t("worktree.pruneOk"),
          safe: true,
          run: async () => {
            try {
              await api.worktreePrune(s.session, false);
              const before = worktrees();
              const after = await api.worktrees(s.session);
              for (const gone of before.filter((w) => !after.some((a) => a.path === w.path))) forgetWorktree(gone.path);
              setWorktrees(after);
            } catch (e) {
              fail(e);
            }
          },
        });
      } catch (e) {
        fail(e);
      }
    },
  };

  /// Keeps the previous ref objects (and the list itself) where nothing changed, so lists keyed on them — the sidebar's
  /// branches and tags — keep their rows instead of rebuilding them on every step of a large history read.
  function keepRefs(next: Summary, now: Summary | undefined): Summary {
    if (!now || now.session !== next.session) return next;
    const old = new Map(now.refs.map((r) => [r.fullName, r]));
    const same = (a: RefDto, b: RefDto) =>
      a.name === b.name && a.kind === b.kind && a.target === b.target && a.hidden === b.hidden && a.head === b.head && a.worktree === b.worktree;
    let changed = next.refs.length !== now.refs.length;
    const refs = next.refs.map((r, i) => {
      const o = old.get(r.fullName);
      if (o && same(o, r)) {
        if (now.refs[i] !== o) changed = true;
        return o;
      }
      changed = true;
      return r;
    });
    return { ...next, refs: changed ? refs : now.refs };
  }

  /// After the graph changes (filter, hide, external commit), restores the previous position and selection.
  async function adopt(next: Summary) {
    const before = graph?.anchor();
    const keepId = selected()?.id;
    next = keepRefs(next, summary());
    setSummary(next);
    if (keepId && before) {
      const located = await api.locate(next.session, [keepId]).catch(() => undefined);
      // Something newer was shown meanwhile (another repository, or a later view of this one); it places itself.
      if (summary()?.session !== next.session || summary()?.generation !== next.generation) return;
      const row = located?.rows[0];
      if (row != null) {
        if (before.selectedRow >= 0) graph?.restore(row, before.selectedOffset);
        graph?.select(row, "keep", true);
      } else if (next.loading) {
        // The selected commit is older than what has been read so far. It stays selected and a later step finds its row.
        graph?.clearSelection();
      } else {
        // The selected commit was filtered out. While filtering by text, go to the first match, as search does.
        setSelected(undefined);
        setFile(undefined);
        if (narrowing() && (next.rows ?? 0) > 0) graph?.select(0, "center");
      }
    }
    if (restoring && (restoring.session !== next.session || selected())) restoring = undefined;
    const pending = restoring;
    if (pending) {
      const located = await api.locate(next.session, [pending.id]).catch(() => undefined);
      if (summary()?.session !== next.session || summary()?.generation !== next.generation || restoring !== pending) return;
      const same = located?.generation === next.generation;
      const row = same ? located.rows[0] : undefined;
      if (row != null && !selected()) {
        graph?.restore(row, pending.offset);
        graph?.select(row, "keep", true);
        restoring = undefined;
      } else if (!located || selected() || (same && !next.loading)) {
        // Gone for good (filtered out, or history fully read without it), or the user picked a commit meanwhile.
        restoring = undefined;
      }
    }
    if (query() && searchMode() === "find") void search(query());
  }

  /// Runs a branch or remote command and syncs the screen with the result. Only one runs at a time.
  /// Runs one operation on the open repository and takes in what it changed. True when it succeeded.
  async function runOp(run: (session: number) => Promise<OpResult>, kind?: MessageKey): Promise<boolean> {
    if (kind) await afterAutoRound();
    const s = summary();
    if (!s || opBusy()) return false;
    setOpBusy(true);
    if (kind) setJob({ kind, phase: "", percent: null });
    try {
      const result = await run(s.session);
      // A successful exchange with the remote means auth worked.
      if (kind) setAuthNeeded(false);
      adoptWork(result.status);
      setBranches(result.branches);
      if (result.generation !== summary()?.generation) await adopt(await api.summary(s.session));
      return true;
    } catch (e) {
      // If a remote operation failed for a reason other than auth, auth passed.
      if (kind && !(e instanceof ApiError && e.code === "auth")) setAuthNeeded(false);
      fail(e);
      // Even on failure, some things may have changed (e.g. fetch succeeded for only one remote).
      void refreshWork();
      return false;
    } finally {
      setOpBusy(false);
      setJob(undefined);
    }
  }

  // While viewing changes, no commit is selected in the graph —
  // the screen below shows the working folder, and a selected graph row would make it look like that commit is being viewed.
  createEffect(
    on(workMode, (on) => {
      if (!on) return;
      graph?.clearSelection();
      batch(() => {
        setSelected(undefined);
        setFile(undefined);
      });
    }),
  );

  // Every time the mode changes and the Git screen shows again, *always* redo the blur fix once.
  // Relying only on ResizeObserver misses some cases — see `refresh` in GraphCanvas for details.
  // Wait two frames so it runs after layout finishes.
  createEffect(
    on(
      () => settings.mode,
      (mode) => {
        if (mode !== "git") return;
        requestAnimationFrame(() => requestAnimationFrame(() => graph?.refresh()));
      },
      { defer: true },
    ),
  );

  /// Merges a branch into the current branch. Shows what will happen first and lets the user choose merge or rebase.
  async function combine(name: string) {
    const s = summary();
    const current = work()?.branch ?? work()?.head?.slice(0, 8) ?? "HEAD";
    if (!s || opBusy()) return;
    let p;
    try {
      p = await api.mergePreview(s.session, name);
    } catch (e) {
      return fail(e);
    }
    const title = t("combine.title", { name, current });
    if (p.upToDate) {
      return setConfirming({ title, body: t("combine.upToDate", { name }), safe: true, single: true, ok: t("settings.close"), run: () => undefined });
    }
    const counts = t("combine.counts", { incoming: p.incoming, mine: p.mine });
    const outlook = p.fastForward
      ? t("combine.fastForward")
      : !p.checked
        ? t("combine.unknown")
        : p.conflicts.length > 0
          ? t("combine.conflicts")
          : t("combine.clean");
    const after = () => {
      // If stopped on conflicts, go to the working-changes screen so they can be resolved.
      if (work()?.state.kind !== "none") setWorkMode(true);
    };
    setConfirming({
      title,
      body: `${counts} ${outlook}`,
      items: p.conflicts,
      note: p.fastForward ? undefined : t("combine.note"),
      safe: true,
      ok: t("combine.merge"),
      run: () => void runOp((id) => api.merge(id, name)).then(after),
      // When it only needs to fast-forward, rebase gives the same result. Fewer choices.
      alt: p.fastForward ? undefined : { label: t("combine.rebase"), run: () => void runOp((id) => api.rebase(id, name)).then(after) },
    });
  }

  /// Continue, skip, or abort during a merge or rebase.
  const opActions = {
    proceed: () => void runOp((id) => api.opContinue(id)),
    skip: () =>
      setConfirming({ title: t("op.skipTitle"), body: t("op.skipBody"), ok: t("op.skip"), run: () => void runOp((id) => api.opSkip(id)) }),
    abort: () =>
      setConfirming({ title: t("op.abortTitle"), body: t("op.abortBody"), ok: t("op.abort"), run: () => void runOp((id) => api.opAbort(id)) }),
  };

  /// Syncs the screen with the result of resolving conflicts (or of another command).
  async function adoptOp(result: OpResult) {
    adoptWork(result.status);
    setBranches(result.branches);
    const s = summary();
    if (s && result.generation !== s.generation) {
      try {
        await adopt(await api.summary(s.session));
      } catch (e) {
        fail(e);
      }
    }
  }

  /// Pull. If branches diverged and no reconcile method is set, asks for the method and retries.
  async function pull(mode: "merge" | "rebase" | null) {
    await afterAutoRound();
    const s = summary();
    if (!s || opBusy()) return;
    setOpBusy(true);
    setJob({ kind: "remote.pull", phase: "", percent: null });
    try {
      const result = await api.pull(s.session, mode);
      setAuthNeeded(false);
      setAutoHeld(undefined);
      adoptWork(result.status);
      setBranches(result.branches);
      if (result.generation !== summary()?.generation) await adopt(await api.summary(s.session));
    } catch (e) {
      if (e instanceof ApiError && e.code === "pull-diverged" && mode === null) {
        setConfirming({
          title: t("pull.divergedTitle"),
          body: t("pull.divergedBody"),
          note: t("pull.divergedNote"),
          safe: true,
          ok: t("pull.merge"),
          run: () => void pull("merge"),
          alt: { label: t("pull.rebase"), run: () => void pull("rebase") },
        });
      } else fail(e);
      await refreshWork();
      // Stopped on conflicts: they are resolved on Git mode's working-changes screen, wherever the pull started.
      if (work()?.state.kind !== "none")
        batch(() => {
          setSettings("mode", "git");
          setWorkMode(true);
        });
    } finally {
      setOpBusy(false);
      setJob(undefined);
      // Once the operation ends, any remaining password dialog has no owner.
      setAuthQueue([]);
    }
  }

  /// The Pull buttons. A pull already running is left to finish, with a word that it is running, rather than started
  /// again. Open files with unsaved edits are saved first: the pull rewrites files on disk, and an edit left unsaved
  /// would then collide with what came in.
  function requestPull() {
    if (autoRunning()) {
      pullAfterAuto = true;
      return say(t("pull.alreadyRunning"));
    }
    if (opBusy()) {
      if (job()?.kind === "remote.pull") say(t("pull.alreadyRunning"));
      return;
    }
    const unsaved = edit?.unsaved() ?? [];
    if (unsaved.length === 0) return void pull(null);
    setConfirming({
      title: t("pull.unsavedTitle"),
      body: t("pull.unsavedBody", { count: formatNumber(unsaved.length) }),
      items: unsaved,
      safe: true,
      ok: t("pull.saveAndPull"),
      run: () => void edit?.saveAll().then((saved) => (saved ? pull(null) : undefined)),
    });
  }

  const hasRemote = () => (branches()?.remotes.length ?? 0) > 0;

  const autoOn = createMemo(() => {
    const path = repoPath();
    return !!path && settings.autoPull.includes(path);
  });

  function toggleAutoPull() {
    const s = summary();
    if (!s) return;
    const on = !autoOn();
    setSettings("autoPull", (list) => (on ? [...list, s.path] : list.filter((p) => p !== s.path)));
    if (!on) setAutoHeld(undefined);
  }

  /// Resolves once no Auto Pull round is running, so a remote operation started meanwhile follows it instead of
  /// failing as busy.
  async function afterAutoRound() {
    while (autoRound) await autoRound;
  }

  /// One Auto Pull round. Rounds don't overlap, and none starts while another remote operation runs.
  function runAutoRound(): Promise<void> {
    if (autoRound) return autoRound;
    const s = summary();
    if (!s || opBusy()) return Promise.resolve();
    setAutoRunning(true);
    const round = (async () => {
      let pullNow = false;
      try {
        const fetched = await api.autoFetch(s.session);
        if (summary()?.session !== s.session || !autoOn()) return;
        const r = Array.isArray(fetched) ? await api.autoPull(s.session, fetched, edit?.unsaved() ?? []) : fetched;
        if (summary()?.session !== s.session) return;
        setAuthNeeded(false);
        setAutoChecked(Date.now());
        setAutoHeld(r.held ? { reason: r.held, files: r.files } : undefined);
        // A quiet round (nothing received, status as it was) leaves the screens alone: bumping the work revision
        // would reread the file tree, diffs, and open viewers every interval for nothing.
        if (r.received > 0 || !sameWork(work(), r.result.status)) adoptWork(r.result.status);
        setBranches(r.result.branches);
        if (r.result.generation !== summary()?.generation) await adopt(await api.summary(s.session));
        if (r.received > 0) say(t("autoPull.received", { count: formatNumber(r.received) }));
        // Held back with something to bring in: a manual pull asked for meanwhile goes on from here.
        if (r.held === "diverged" || r.held === "overlap") pullNow = pullAfterAuto;
        else if (pullAfterAuto && r.received === 0 && !r.held) say(t("pull.upToDate"));
      } catch (e) {
        if (summary()?.session !== s.session || (e instanceof ApiError && e.code === "busy")) return;
        setAutoChecked(Date.now());
        // A round nobody started shows no error dialog. The button says why it is resting.
        if (e instanceof ApiError && e.code === "auth") {
          setAuthNeeded(true);
          setAutoHeld({ reason: "auth" });
        } else setAutoHeld({ reason: "error", message: e instanceof Error ? e.message.split("\n")[0] : String(e) });
        // The manual pull asked for meanwhile shows the failure itself, with the usual dialog.
        pullNow = pullAfterAuto;
      } finally {
        pullAfterAuto = false;
        autoRound = undefined;
        setAutoRunning(false);
      }
      if (pullNow) requestPull();
    })();
    autoRound = round;
    return round;
  }

  /// "30 seconds", "5 minutes".
  const every = (seconds: number) =>
    seconds < 60 ? t("time.seconds", { count: formatNumber(seconds) }) : t("time.minutes", { count: formatNumber(Math.round(seconds / 60)) });

  const AUTO_INTERVALS = [30, 60, 300, 900];

  /// The Auto Pull button's tooltip: on or off, how often, when last checked, and why it is resting.
  function autoTitle() {
    if (!autoOn()) return t("autoPull.hintOff", { interval: every(settings.autoPullInterval) });
    const lines = [t("autoPull.hintOn", { interval: every(settings.autoPullInterval) })];
    const held = autoHeld();
    if (held) {
      const files = held.files?.length ? held.files.slice(0, 5).join(", ") + (held.files.length > 5 ? " …" : "") : "";
      lines.push(t("autoPull.paused", { reason: t(`autoPull.held.${held.reason}` as MessageKey, { files, message: held.message ?? "" }) }));
    }
    if (autoChecked()) lines.push(t("autoPull.checked", { time: formatClock(autoChecked()) }));
    lines.push(t("autoPull.menuHint"));
    return lines.join("\n");
  }

  function autoPullMenu(e: MouseEvent) {
    e.preventDefault();
    openMenu(e, [
      { label: autoOn() ? t("autoPull.turnOff") : t("autoPull.turnOn"), run: toggleAutoPull },
      { label: t("autoPull.checkNow"), disabled: !autoOn() || autoRunning() || opBusy(), run: () => void runAutoRound() },
      null,
      ...AUTO_INTERVALS.map((seconds) => ({
        label: `${t("autoPull.every", { interval: every(seconds) })}${settings.autoPullInterval === seconds ? "  ✓" : ""}`,
        run: () => setSettings("autoPullInterval", seconds),
      })),
    ]);
  }

  /// Signs in again — trying a fetch makes git ask for the password.
  const login = () => void runOp((id) => api.fetch(id), "remote.fetch");
  /// Clears stored credentials for the current branch's remote (else origin, else the first remote) and signs in again.
  async function switchAccount() {
    const s = summary();
    const list = branches();
    if (!s || !list) return;
    const tracked = work()?.upstream?.split("/")[0];
    const remote = list.remotes.find((r) => r.name === tracked) ?? list.remotes.find((r) => r.name === "origin") ?? list.remotes[0];
    if (!remote) return;
    try {
      await api.authResetRemote(s.session, remote.name);
      login();
    } catch (e) {
      fail(e);
    }
  }

  /// Switches via the branch button at the top. Text being edited in edit mode is saved first —
  /// switching changes file contents, so unsaved text must not be left on top of the old branch's content.
  async function switchBranch(name: string) {
    setShowBranches(false);
    if (!(await flushEdits())) return;
    await runOp((s) => api.branchSwitch(s, name));
  }
  /// Why the branch can't be switched. Empty string if it can.
  const switchBlocked = () => {
    const w = work();
    if (!w) return t("work.noWorktree");
    if (w.state.kind !== "none") return t("branch.switchBusy");
    return "";
  };

  const branchActions = {
    create: async (name: string, doSwitch: boolean) => {
      const at = selected()?.id ?? null;
      if (doSwitch && !(await flushEdits())) return;
      await runOp((s) => api.branchCreate(s, name, at, doSwitch));
    },
    // Also reached by double-clicking a branch, with no menu to disable it: checked here. Edits are saved (or kept as
    // drafts) first, as when switching from the branch list.
    switchTo: (name: string) => {
      if (opBusy() || switchBlocked()) return;
      void (async () => {
        if (!(await flushEdits())) return;
        await runOp((s) => api.branchSwitch(s, name));
      })();
    },
    rename: (name: string, to: string) => void runOp((s) => api.branchRename(s, name, to)),
    combine: (name: string) => void combine(name),
    pushTo: (remote: string, name: string, tag: boolean, upstream: boolean) =>
      void runOp((s) => api.pushTo(s, remote, name, tag, upstream), "remote.push"),
    setUpstream: (branch: string, upstream: string | null) => void runOp((s) => api.branchSetUpstream(s, branch, upstream)),
    deleteOnRemote: (remote: string, name: string, tag: boolean) =>
      setConfirming({
        title: t("remoteRef.deleteTitle"),
        body: t(tag ? "remoteRef.deleteTagBody" : "remoteRef.deleteBranchBody", { remote, name }),
        ok: t("confirm.delete"),
        run: () => void runOp((s) => api.remoteRefDelete(s, remote, name, tag), "remote.push"),
      }),
    remove: (name: string) =>
      setConfirming({
        title: t("branch.deleteTitle"),
        body: t("branch.deleteBody", { name }),
        ok: t("confirm.delete"),
        run: async () => {
          const s = summary();
          if (!s) return;
          try {
            const result = await api.branchDelete(s.session, name, false);
            adoptWork(result.status);
            setBranches(result.branches);
            await adopt(await api.summary(s.session));
          } catch (e) {
            // git refuses to delete an unmerged branch. Explain what would be lost and ask once more.
            if (e instanceof ApiError && e.message.includes("not fully merged")) {
              setConfirming({
                title: t("branch.forceTitle"),
                body: t("branch.forceBody", { name }),
                ok: t("confirm.delete"),
                run: () => void runOp((session) => api.branchDelete(session, name, true)),
              });
            } else fail(e);
          }
        },
      }),
  };

  /// For a first push with several remotes, push to `origin`, or the first remote if there's none.
  const pushTarget = () => {
    const list = branches();
    const current = list?.branches.find((b) => b.current);
    if (!list || !current || current.upstream) return null;
    return (list.remotes.find((r) => r.name === "origin") ?? list.remotes[0])?.name ?? null;
  };

  async function applyView(hidden: string[], nextFilter: Filter) {
    const s = summary();
    if (!s) return;
    try {
      const next = await api.setView(s.session, hidden, nextFilter);
      // An older request answering last must not replace the newer view shown.
      const shown = summary();
      if (shown?.session === s.session && next.generation > shown.generation) await adopt(next);
    } catch (e) {
      if (summary()?.session === s.session) fail(e);
    }
  }

  const hiddenRefs = () => summary()?.refs.filter((r) => r.hidden).map((r) => r.fullName) ?? [];

  // Filter input is sent only once after a short pause.
  let filterTimer: number | undefined;
  createEffect(
    on(
      (): Filter => ({
        text: searchMode() === "narrow" ? query() : "",
        offset: -new Date().getTimezoneOffset(),
        since: dateToSeconds(sinceShown(), false),
        until: dateToSeconds(untilShown(), true),
      }),
      (next) => {
        window.clearTimeout(filterTimer);
        // Don't rebuild if already viewing with that filter (right after opening a repository).
        const now = summary()?.filter;
        if (now && JSON.stringify({ ...now, text: now.text.trim() }) === JSON.stringify({ ...next, text: next.text.trim() })) return;
        filterTimer = window.setTimeout(() => void applyView(hiddenRefs(), next), 250);
      },
      { defer: true },
    ),
  );

  async function search(text: string) {
    const s = summary();
    if (!s) return;
    if (!text.trim()) {
      setHits([]);
      return;
    }
    try {
      const result = await api.search(s.session, s.generation, text);
      // A slower earlier search, or one for a view no longer shown, must not replace what the box asks for now.
      const now = summary();
      if (now?.session !== s.session || now.generation !== s.generation || searchMode() !== "find" || query() !== text) return;
      setHits(result.rows);
      setHitAt(0);
      if (result.rows.length) graph?.select(result.rows[0], "center");
    } catch (e) {
      fail(e);
    }
  }

  let searchTimer: number | undefined;
  function onQuery(text: string) {
    setQuery(text);
    window.clearTimeout(searchTimer);
    // While narrowing, the filter effect sends the text instead.
    if (searchMode() === "find") searchTimer = window.setTimeout(() => void search(text), 200);
  }

  /** Switches the search box between marking matches and keeping only them, with the same text. */
  function setSearchKind(kind: "find" | "narrow") {
    if (searchMode() === kind) return;
    window.clearTimeout(searchTimer);
    batch(() => {
      setSearchMode(kind);
      setHits([]);
    });
    if (kind === "find") void search(query());
  }

  /** Enter and the arrows step through the matches. While filtering, every row left in the graph is one. */
  function stepHit(by: number) {
    if (searchMode() === "narrow") {
      const rows = summary()?.rows ?? 0;
      if (!narrowing() || !rows) return;
      const at = selected()?.idx ?? -1;
      graph?.select(at < 0 ? (by > 0 ? 0 : rows - 1) : (at + by + rows) % rows, "center");
      return;
    }
    const all = hits();
    if (!all.length) return;
    const next = (hitAt() + by + all.length) % all.length;
    setHitAt(next);
    graph?.select(all[next], "center");
  }

  /** "2 / 15" beside the search box, or nothing when there is nothing to step through. */
  const hitCount = () => {
    if (!query().trim()) return "";
    if (searchMode() === "narrow") {
      const rows = summary()?.rows ?? 0;
      if (!rows) return t("search.none");
      const at = selected()?.idx ?? -1;
      return t("search.count", { current: at < 0 ? "–" : formatNumber(at + 1), total: formatNumber(rows) });
    }
    return hits().length ? t("search.count", { current: hitAt() + 1, total: formatNumber(hits().length) }) : t("search.none");
  };
  const canStep = () => (searchMode() === "narrow" ? narrowing() && (summary()?.rows ?? 0) > 0 : hits().length > 0);

  /// To the commit HEAD and `id` share last: where the two lines of history part.
  async function goMergeBase(id: string) {
    const s = summary();
    if (!s) return;
    try {
      const base = await api.mergeBase(s.session, id);
      if (!base) return say(t("nav.noMergeBase"));
      if (base === id) say(t("nav.inCurrent"));
      await jumpOrSay(base);
    } catch (e) {
      fail(e);
    }
  }

  /// To the nearest commit along `id`'s line where history parts: older (down the graph) or newer.
  async function goFork(id: string, older: boolean) {
    const s = summary();
    if (!s) return;
    try {
      const at = await api.fork(s.session, id, older);
      if (!at) return say(t(older ? "nav.noOlderFork" : "nav.noNewerFork"));
      await jumpOrSay(at);
    } catch (e) {
      fail(e);
    }
  }

  async function goMerge(id: string, older: boolean) {
    const s = summary();
    if (!s) return;
    try {
      const at = await api.mergeNav(s.session, id, older);
      if (!at) return say(t(older ? "nav.noOlderMerge" : "nav.noNewerMerge"));
      await jumpOrSay(at);
    } catch (e) {
      fail(e);
    }
  }

  /// The name for HEAD in menus: its branch, or HEAD when detached.
  // A browsed remote has no branch of its own: HEAD is on the server's default branch (`origin/main`).
  const headName = () => branches()?.branches.find((b) => b.current)?.name ?? summary()?.refs.find((r) => r.head)?.name ?? "HEAD";

  async function jumpOrSay(commit: string) {
    const s = summary();
    if (!s) return;
    const located = await api.locate(s.session, [commit]).catch(() => undefined);
    const row = located?.rows[0];
    // Found, but left out of the graph by the search or the hidden refs.
    if (row == null) return say(t("nav.notShown", { id: commit.slice(0, 8) }));
    graph?.select(row, "center");
  }

  async function jump(commit: string) {
    const s = summary();
    if (!s) return;
    const located = await api.locate(s.session, [commit]).catch(() => undefined);
    const row = located?.rows[0];
    if (row != null) graph?.select(row, "center");
  }

  // After switching commits, the selected file isn't from that commit.
  createEffect(
    on(
      () => selected()?.id,
      () => {
        setFile(undefined);
        setViewingFile(false);
      },
      { defer: true },
    ),
  );

  // Working-folder watching runs only while the setting is on and the window is visible. While hidden, the core rests too.
  const [visible, setVisible] = createSignal(!document.hidden);
  createEffect(
    on(
      // Only when the repository or the on/off value changes. Not called again on every graph swap.
      () => [sessionId(), settings.watchWorktree && visible()] as const,
      ([session, on], before) => {
        if (session === undefined) return;
        void api.setWorkWatch(session, on).catch(() => undefined);
        // When re-enabled after resting, read once to sync. If the repository was just opened, the opening side already read it.
        if (on && before && before[0] === session && !before[1]) void refreshWork();
      },
    ),
  );

  // Auto Pull checks on a timer while it is on for this folder and the window is visible — like the watcher, it rests
  // while hidden. A round also runs right away when it turns on, the window shows again, or another folder opens.
  let autoTimer = 0;
  createEffect(
    on(
      () => [sessionId(), autoOn() && visible(), settings.autoPullInterval] as const,
      ([session, on], before) => {
        window.clearInterval(autoTimer);
        if (session !== before?.[0]) {
          setAutoHeld(undefined);
          setAutoChecked(0);
        }
        if (session === undefined || !on) return;
        void runAutoRound();
        autoTimer = window.setInterval(() => void runAutoRound(), Math.max(15, settings.autoPullInterval) * 1000);
      },
    ),
  );
  onCleanup(() => window.clearInterval(autoTimer));

  /// Leaves search and moves focus to the graph, so arrows, PageUp/PageDown, and Home/End can move
  /// between commits right away. If a commit was picked via search, movement starts from it.
  function focusGraph() {
    graph?.focus();
  }

  const isFiltered = () => {
    const s = summary();
    return !!s && s.rows !== s.commits;
  };
  /** Whether any filter field has a value — what "Clear filter" would undo. */
  const narrowing = () => searchMode() === "narrow" && !!query().trim();

  /** Whether the working folder has anything to show — with nothing changed, the bottom pane has nothing to say. */
  const workDirty = () => {
    const w = work();
    return !!w && w.stagedTotal + w.unstagedTotal + w.untrackedTotal + w.conflicted.length > 0;
  };
  const bottomOpen = () => settings.showBottom && !bottomClosed() && (workMode() ? workDirty() : !!selected());
  createEffect(on([() => selected()?.id, workFile, workMode], () => setBottomClosed(false), { defer: true }));

  /// When the area above the diff pane gets shorter (the pane opens or is dragged up), a selected file row it now
  /// covers is scrolled to the middle of its list. The graph does the same for its selected row on its own.
  function watchTop(top: HTMLDivElement) {
    let before = 0;
    const observer = new ResizeObserver(() => {
      const now = top.clientHeight;
      if (before > 0 && now < before) {
        for (const row of top.querySelectorAll<HTMLElement>(".file-row.on")) centerIfHidden(row);
      }
      before = now;
    });
    observer.observe(top);
    onCleanup(() => observer.disconnect());
  }
  const hasFilter = () => narrowing() || !!sinceShown() || !!untilShown();
  // A date the search text sets replaces the field's own, so taking it out of the text leaves the field empty rather
  // than bringing back an older date nobody sees meanwhile.
  createEffect(() => {
    if (lockedSince()) setSince("");
    if (lockedUntil()) setUntil("");
  });
  /** Takes `after:` (or `before:`) out of the search text, which unlocks its date field. */
  const dropDates = (kind: "after" | "before") => {
    const d = dates();
    onQuery(withoutTokens(query(), kind === "after" ? d.afterTokens : d.beforeTokens));
  };
  /** The × inside a filter field. It keeps its place when there is nothing to clear, so the bar never moves. */
  const clearButton = (value: () => string, clear: () => void, label: string) => (
    <button type="button" class="icon" disabled={!value()} title={label} aria-label={label} onClick={clear}>
      ×
    </button>
  );
  const clearFilter = () => {
    batch(() => {
      if (searchMode() === "narrow") setQuery("");
      else if (lockedSince() || lockedUntil()) setQuery(withoutTokens(query(), [...dates().afterTokens, ...dates().beforeTokens]));
      setSince("");
      setUntil("");
    });
    // Finding with what is left of the text: nothing left (only dates were typed) clears the marks, which the new
    // view's own search, run only for a non-empty box, wouldn't.
    if (searchMode() === "find") {
      window.clearTimeout(searchTimer);
      void search(query());
    }
  };

  /// Asks for a folder and opens it, as the Open window's Open Folder… does (without registering it).
  async function openPicked() {
    const path = await askFolder(t("open.folderPrompt"));
    if (path) void open(path, { register: false });
  }

  /// The open one's path from the repository it was gone into from, for the bar's name button.
  const insideName = () => {
    const s = summary();
    const outer = trail()[trail().length - 1];
    if (!s || !outer) return s?.name ?? "";
    const base = outer.path.replace(/[\\/]+$/, "");
    return s.path.startsWith(`${base}/`) ? s.path.slice(base.length + 1) : s.name;
  };

  const repoButtonTip = () => {
    const s = summary();
    if (!s) return withKey(t("cmd.open"), "openRepo");
    const outer = trail()[trail().length - 1];
    return [s.path, outer ? t("manage.outer", { name: outer.name }) : "", withKey(t("manage.buttonTip"), "manage")].filter(Boolean).join("\n");
  };

  const commands: Command[] = [
    { title: "cmd.open", key: "openRepo", icon: "repo", run: () => setShowRepos(true) },
    { title: "browse.openRemote", icon: "cloud", run: () => setRemoteOpen({}) },
    { title: "cmd.search", key: "search", icon: "search", run: () => searchBox?.focus() },
    { title: "cmd.filter", icon: "filter", run: () => (setSearchKind("narrow"), searchBox?.focus()) },
    { title: "cmd.clearFilter", icon: "filterOff", run: clearFilter },
    { title: "cmd.toggleSidebar", key: "sidebar", icon: "sidebar", run: () => setSettings(settings.mode === "edit" ? "showEditSide" : "showSidebar", (v) => !v) },
    { title: "cmd.toggleDetail", icon: "panelRight", run: () => setSettings("showDetail", (v) => !v) },
    { title: "cmd.toggleBottom", icon: "panelBottom", run: () => setSettings("showBottom", (v) => !v) },
    { title: "cmd.diffMode", icon: "columns", run: () => setSettings("diffMode", (m) => (m === "unified" ? "split" : "unified")) },
    { title: "cmd.settings", key: "settings", icon: "gear", run: () => (refreshRemembered(), setShowSettings(true)) },
    { title: "keys.title", icon: "keys", run: () => setShowKeys(true) },
    { title: "patch.applyCmd", icon: "branch", run: () => applyPatch() },
    { title: "patch.applyClipboardCmd", icon: "branch", run: () => void applyPatchFromClipboard() },
    { title: "manage.openCurrent", key: "manage", icon: "repo", run: () => setManage({ section: "current" }) },
    { title: "manage.openFolders", icon: "repo", run: () => setManage({ section: "folders" }) },
    { title: "manage.openRemotes", icon: "cloud", run: () => setManage({ section: "current", focus: "remotes" }) },
    { title: "manage.openConnections", icon: "cloud", run: () => setManage({ section: "remotes" }) },
    { title: "tree.up", key: "repoUp", icon: "repo", run: goUp },
    { title: "branch.switchTitle", icon: "branch", run: () => !switchBlocked() && setShowBranches(true) },
    ...MODES.map((m) => ({ title: m.command, key: (m.id === "git" ? "modeGit" : "modeEdit") as ShortcutId, icon: (m.id === "git" ? "branch" : "editor") as IconName, run: () => setSettings("mode", m.id) })),
    { title: "cmd.themeSystem", icon: "monitor", run: () => setSettings("theme", "system") },
    { title: "cmd.themeLight", icon: "sun", run: () => setSettings("theme", "light") },
    { title: "cmd.themeDark", icon: "moon", run: () => setSettings("theme", "dark") },
    { title: "cmd.zoomIn", key: "zoom", icon: "zoomIn", run: zoomIn },
    { title: "cmd.zoomOut", icon: "zoomOut", run: zoomOut },
    { title: "cmd.zoomReset", icon: "zoomReset", run: zoomReset },
    {
      title: "cmd.initRepo",
      icon: "repo",
      run: () => {
        const s = summary();
        if (s?.kind === "folder") setInitFor(s.path);
      },
    },
    { title: "cmd.newFolder", icon: "repo", run: () => setNewFolder(true) },
    {
      title: "cmd.openFolderOnly",
      icon: "repo",
      run: () => {
        const from = openedFrom();
        if (from) void open(from.target, { asFolder: true });
      },
    },
    { title: "cmd.quickOpen", key: "quickOpen", icon: "file", run: () => !browsing() && (setSettings("mode", "edit"), edit?.quickOpen()) },
    { title: "cmd.findInFiles", key: "findInFiles", icon: "search", run: () => !browsing() && (setSettings("mode", "edit"), edit?.find()) },
    { title: "cmd.replaceInFiles", icon: "search", run: () => (setSettings("mode", "edit"), edit?.find(true)) },
    { title: "edit.refreshTree", icon: "refresh", run: () => (setSettings("mode", "edit"), edit?.focusTree(), edit?.refreshTree()) },
    { title: "cmd.benchScroll", icon: "gauge", run: () => void benchScroll() },
    { title: "cmd.undo", key: "undo", icon: "undo", run: () => undoRedo("undo") },
    { title: "cmd.redo", key: "redo", icon: "redo", run: () => undoRedo("redo") },
    { title: "cmd.history", icon: "clock", run: () => setShowHistory(true) },
    { title: "cmd.fetch", icon: "refresh", run: () => void runOp((id) => api.fetch(id), "remote.fetch") },
    { title: "cmd.pull", icon: "branch", run: requestPull },
    { title: "cmd.push", icon: "branch", run: () => void runOp((id) => api.push(id, pushTarget()), "remote.push") },
    { title: "cmd.autoPull", icon: "refresh", run: toggleAutoPull },
    {
      title: "cmd.work",
      icon: "changes",
      // In edit mode, the current file's changes, as its button shows them. Otherwise Git mode's working changes —
      // switching to Git mode from edit mode, where setting the work view alone showed nothing.
      run: () => {
        if (settings.mode === "edit" && edit?.showChanges()) return;
        batch(() => {
          setSettings("mode", "git");
          setWorkMode(true);
        });
      },
    },
    {
      title: "cmd.commitFocus",
      icon: "commit",
      run: () => {
        setWorkMode(true);
        queueMicrotask(() => commitBox?.focus());
      },
    },
  ];

  // The app menu's "Settings…" follows the UI language too.
  createEffect(() => {
    // Guessing a file's encoding leans toward the old encodings of the user's languages.
    api.setLanguages(userLanguages()).catch(() => {});
  });
  // The preview app looks the way this one does. Written once things settle: a font name changes on every key typed.
  let lookTimer: number | undefined;
  createEffect(() => {
    const now = look();
    window.clearTimeout(lookTimer);
    lookTimer = window.setTimeout(() => void api.shareLook(now).catch((e) => console.error("share_look", e)), 400);
  });
  onCleanup(() => window.clearTimeout(lookTimer));
  createEffect(() => {
    currentLanguage();
    setMenuText({ settings: `${t("app.settings")}…`, "close-tab": t("menubar.closeTab"), "close-window": t("menubar.closeWindow") });
  });

  /// Finds git (settings path → PATH → usual install locations) and makes the core run it.
  async function locateGit(): Promise<GitInfo | undefined> {
    try {
      const info = await api.gitLocate(settings.gitPath);
      setGitInfo(info);
      setGitMissingClosed(false);
      return info;
    } catch (e) {
      fail(e);
    }
  }

  /// Saves the git path from settings and checks it. A repository already open keeps the git it started with, so it is reopened.
  async function changeGitPath(path: string) {
    setGitPathDraft(path);
    const current = summary();
    setSettings("gitPath", path.trim());
    const before = gitInfo()?.path;
    const info = await locateGit();
    const openNow = summary();
    if (!info?.found || info.path === before || !current || openNow?.session !== current.session) return;
    // Edits are saved only now that a reopen is needed. If that fails the repository stays open on the old git, and
    // the user is told so instead of seeing the new path as if it were already in use.
    if (!(await flushEdits())) return void setError(t("settings.gitReopenPending"));
    if (summary()?.session !== openNow.session) return;
    await api.closeRepo(openNow.session).catch(() => null);
    await open(openNow.path).catch(fail);
  }

  onMount(async () => {
    const stop = onEvent(async (event) => {
      const s = summary();
      // Password-prompt events don't belong to a repository. Check them first.
      if (event.type === "authPrompt") {
        const { id, kind, text, target, user } = event;
        return void setAuthQueue((queue) => [...queue, { id, kind, text, target, user }]);
      }
      if (!s || event.session !== s.session) return;
      if (event.type === "folderBecameRepo") return void becameRepo(s.path);
      if (event.type === "workChanged") return void refreshWork();
      if (event.type === "filesChanged") return void edit?.filesChanged(event.dirs);
      if (event.type === "openFilesChanged") return void edit?.openFilesChanged(event.paths);
      if (event.type === "nestedReposChanged") return void edit?.nestedReposChanged(event.paths);
      if (event.type === "nestedChanged") {
        setNestedRev((n) => n + 1);
        return void countNested();
      }
      if (event.type === "worktreesChanged") {
        // Branch markers come with the branch list.
        void refreshWorktrees();
        return void api.branches(s.session).then(
          (list) => summary()?.session === s.session && setBranches(list),
          () => undefined,
        );
      }
      if (event.type === "jobProgress") return void setJob((j) => j && { ...j, phase: event.phase, percent: event.percent });
      if (event.type === "browseFetching") {
        if (event.session === summary()?.session) setContentFetches((n) => Math.max(0, n + (event.active ? 1 : -1)));
        return;
      }
      if (event.type !== "repoChanged" || event.generation <= s.generation) return;
      try {
        const next = await api.summary(s.session);
        // While history is read in the background these events come in quick succession. An answer that
        // arrives after a newer one must not take the graph back a step.
        const now = summary();
        // Also dropped when another repository was opened meanwhile — adopting it would take the screen back there.
        if (!now || now.session !== next.session || next.generation <= now.generation) return;
        await adopt(next);
      } catch (e) {
        fail(e);
      }
    });
    /// The key that opens (and closes) the repository tree: Ctrl/⌘ Shift O.
    const treeKey = (e: KeyboardEvent) => (e.metaKey || e.ctrlKey) && !e.altKey && e.shiftKey && shortcutKey(e) === "o";
    const onKey = (e: KeyboardEvent) => {
      // With Alt the key is someone else's: ⌥⌘F is the editor's replace on Mac, and Windows reports AltGr, which types
      // characters (`@`, `}`, `ś`), as Ctrl+Alt.
      const mod = (e.metaKey || e.ctrlKey) && !e.altKey;
      const key = shortcutKey(e);
      // While a modal dialog is visible, keep workspace shortcuts behind it from firing (allowing Escape and toggling
      // the active top-level dialog off with its own shortcut).
      if (hasVisibleModal()) {
        if (authQueue().length > 0) {
          if (e.key === "Escape") e.preventDefault();
          return;
        }
        if (e.key === "Escape") {
          if (e.defaultPrevented) return;
          if (confirming()) {
            confirming()?.cancel?.();
            setConfirming(undefined);
          } else if (searchHelp()) setSearchHelp(undefined);
          else if (palette()) setPalette(false);
          else if (manage()) {
            if (!reposBusy()) setManage(undefined);
          }
          else if (patchApply()) setPatchApply(undefined);
          else if (showKeys()) setShowKeys(false);
          else if (showHistory()) setShowHistory(false);
          else if (showSettings()) setShowSettings(false);
          else if (showBranches()) setShowBranches(false);
          // Its own keys close it when focus is inside; this is for focus left outside it.
          else if (showRepos()) setShowRepos(false);
          else if (gitInfo()?.found === false && !gitMissingClosed()) setGitMissingClosed(true);
          e.preventDefault();
          return;
        }
        if (palette() && !confirming() && ((mod && key === "k") || (mod && e.shiftKey && key === "p") || e.key === "F1")) {
          setPalette(false);
          e.preventDefault();
        } else if (showSettings() && !confirming() && mod && (e.key === "," || e.code === "Comma")) {
          setShowSettings(false);
          e.preventDefault();
        } else if (manage() && !confirming() && treeKey(e)) {
          if (!reposBusy()) setManage(undefined);
          e.preventDefault();
        } else if (showRepos() && !confirming() && mod && !e.shiftKey && !e.altKey && (key === "o" || (key === "p" && settings.mode === "git"))) {
          setShowRepos(false);
          e.preventDefault();
        }
        return;
      }
      // Command palette — Ctrl/⌘ K is the native one; Ctrl/⌘ Shift P and F1 are for hands used to other editors.
      if ((mod && key === "k") || (mod && e.shiftKey && key === "p") || e.key === "F1") {
        setPalette((v) => !v);
        e.preventDefault();
      } else if (mod && e.shiftKey && key === "w" && isTauri && modKey !== "⌘") {
        // Windows and Linux app. On Mac the menu receives ⇧⌘W directly.
        closeWindow();
        e.preventDefault();
      } else if (mod && !e.shiftKey && key === "w" && isTauri && modKey !== "⌘") {
        // Windows and Linux app. On Mac the menu receives ⌘W first and reports it as `close-tab`.
        closeCurrent();
        e.preventDefault();
      } else if (mod && (e.key === "," || e.code === "Comma")) {
        // By place too: Cyrillic layouts type `б` there.
        refreshRemembered();
        setShowSettings((v) => !v);
        e.preventDefault();
      } else if (mod && !e.shiftKey && key === "b") {
        // Sidebar — each mode has a different left panel.
        setSettings(settings.mode === "edit" ? "showEditSide" : "showSidebar", (v) => !v);
        e.preventDefault();
      } else if (mod && e.shiftKey && key === "e" && summary()) {
        setSettings("mode", "edit");
        edit?.focusTree();
        e.preventDefault();
      } else if (mod && e.shiftKey && key === "h" && summary()) {
        // Replace in files — opens the search box and the replace box together.
        setSettings("mode", "edit");
        edit?.find(true);
        e.preventDefault();
      } else if (e.ctrlKey && !e.metaKey && !e.altKey && e.shiftKey && key === "g" && summary()) {
        // Ctrl even on Mac, as listed: ⌘⇧G there is the editor's "find previous".
        if (settings.mode === "edit" && edit?.showChanges()) {
          e.preventDefault();
          return;
        }
        batch(() => (setSettings("mode", "git"), setWorkMode(true)));
        e.preventDefault();
      } else if (e.altKey && !e.metaKey && !e.ctrlKey && key === "z") {
        // By the letter typed, or by place where Alt turns it into another character (Ω on Mac).
        setSettings("viewWrap", (v) => !v);
        e.preventDefault();
      } else if (e.ctrlKey && e.key === "Tab" && settings.mode === "edit") {
        edit?.cycle(e.shiftKey ? -1 : 1);
        e.preventDefault();
      } else if (e.ctrlKey && e.shiftKey && (e.key === "PageUp" || e.key === "PageDown") && settings.mode === "edit") {
        edit?.moveTab(e.key === "PageUp" ? -1 : 1);
        e.preventDefault();
      } else if (mod && (["=", "+", "-", "_"].includes(e.key) || shortcutDigit(e) === 0)) {
        // Zoom. Depending on keyboard layout + is Shift+=, so = is accepted too. The character comes first: on German
        // layouts `=` is Shift+0, which by place alone would read as "reset".
        if (e.key === "-" || e.key === "_") zoomOut();
        else if (e.key === "=" || e.key === "+") zoomIn();
        else zoomReset();
        e.preventDefault();
      } else if (mod && MODES[(shortcutDigit(e) ?? 0) - 1]) {
        // Ctrl/⌘ 1 · 2 switch modes.
        setSettings("mode", MODES[(shortcutDigit(e) ?? 0) - 1].id);
        e.preventDefault();
      } else if (mod && !e.shiftKey && shortcutKey(e) === "f") {
        // In edit mode it's find in the current file (the same box whether editing or viewing).
        if (settings.mode === "edit") {
          if (!summary()) {
            if (isTauri) e.preventDefault();
            return;
          }
          edit?.findInFile();
          e.preventDefault();
          return;
        }
        // "To the nearest search" — inside a diff or file viewer, its own find takes it (the viewer handles it directly).
        // While typing (commit message) it isn't intercepted. Elsewhere it goes to commit search.
        const target = e.target as HTMLElement | null;
        if (target?.closest(".viewer") || target?.tagName === "TEXTAREA") return;
        if (!summary()) {
          if (isTauri) e.preventDefault();
          return;
        }
        searchBox?.focus();
        searchBox?.select();
        e.preventDefault();
      } else if (mod && e.shiftKey && shortcutKey(e) === "f" && summary()) {
        // Find in folder belongs to edit mode. Pressing it anywhere goes there.
        setSettings("mode", "edit");
        edit?.find();
        e.preventDefault();
      } else if (mod && !e.shiftKey && settings.mode === "edit" && key === "p" && summary()) {
        edit?.quickOpen();
        e.preventDefault();
      } else if (mod && !e.shiftKey && shortcutKey(e) === "s") {
        // Save even when focus is outside the editor. Also keeps the browser's "Save Page" from appearing anywhere in the app.
        if (settings.mode === "edit") edit?.save();
        if (settings.mode === "edit" || isTauri) e.preventDefault();
      } else if (treeKey(e)) {
        // The Manage window, on what is open now: the way in, and the repositories inside to go into.
        setManage({ section: "current" });
        e.preventDefault();
      } else if (upKey(e) && !isEditableTarget(e.target)) {
        // Up to the repository this one was gone into from. In a text field or the editor the key deletes, as there.
        goUp();
        e.preventDefault();
      } else if (mod && !e.shiftKey && (shortcutKey(e) === "o" || (shortcutKey(e) === "p" && settings.mode === "git"))) {
        // Quick repository switch. In edit mode Ctrl/⌘ P is quick file open, so P is taken only in Git mode (O works anywhere).
        setShowRepos((v) => !v);
        e.preventDefault();
      } else if (mod && !e.shiftKey && (key === "p" || key === "g") && isTauri) {
        // Prevent browser Print and Find-Next dialogs when unhandled (e.g. outside the editor or on welcome screen).
        if (!e.defaultPrevented) e.preventDefault();
      } else if (e.key === "F3" && isTauri) {
        if (!e.defaultPrevented) e.preventDefault();
      } else if (mod && e.shiftKey && shortcutKey(e) === "b") {
        // For measurement. Also in the command palette.
        void benchScroll();
        e.preventDefault();
      } else if (mod && shortcutKey(e) === "z") {
        // In a text field, that field's own undo comes first. Editing a commit message must not undo a commit.
        const el = e.target as HTMLElement | null;
        if (el && (el.tagName === "INPUT" || el.tagName === "TEXTAREA" || el.isContentEditable)) return;
        undoRedo(e.shiftKey ? "redo" : "undo");
        e.preventDefault();
      } else if (e.key === "Escape") {
        // With no dialog open, Esc first closes the notices at the top: the error, the short message and "opened from".
        // The update notice stays: its × skips that version for good.
        // Not while composing: there Esc cancels the composition.
        if (!e.defaultPrevented && !e.isComposing && (error() || flash() || openedFrom())) {
          batch(() => (setError(""), setFlash(""), setOpenedFrom(undefined)));
          e.preventDefault();
          return;
        }
        // Then the bottom diff pane — unless a field or a viewer's own find took it.
        if (!e.defaultPrevented && settings.mode === "git" && bottomOpen() && !isEditableTarget(e.target)) {
          setBottomClosed(true);
          e.preventDefault();
        }
      }
    };
    // When coming back after editing files in an editor — the working folder isn't watched, so reread here.
    // With Auto Pull on, coming back also checks the remote — unless a round ran moments ago.
    const onFocus = () => {
      void refreshWork();
      if (autoOn() && Date.now() - autoChecked() > 10_000) void runAutoRound();
    };
    const onVisibility = () => setVisible(!document.hidden);
    const onContextMenu = (e: MouseEvent) => {
      if (!isTauri || e.defaultPrevented || isEditableTarget(e.target)) return;
      e.preventDefault();
      const selected = window.getSelection()?.toString() ?? "";
      if (selected) openMenu(e, [{ label: t("menu.copy"), run: () => copyText(selected) }]);
      else setMenu(undefined);
    };
    // Suppress browser-only accelerators (reload, back/forward, view source, downloads, find-next, caret browsing)
    // in capture phase so child inputs calling `stopPropagation()` cannot pass them through to the WebView.
    const blockBrowserKeys = (e: KeyboardEvent) => {
      if (!isTauri) return;
      const mod = e.metaKey || e.ctrlKey;
      const key = shortcutKey(e);
      if (
        // Not Ctrl+Shift+U: Linux input methods (IBus) use it to type a character by its code.
        (mod && (key === "r" || (key === "u" && !e.shiftKey) || key === "j")) ||
        e.key === "F5" ||
        e.key === "F7" ||
        // Find, Open, Print, Save Page, and Find Next while a dialog is open: the app's own uses of these keys are
        // behind it, and inputs in dialogs stop them on their way up.
        (hasVisibleModal() && ((mod && !e.altKey && (key === "f" || key === "o" || key === "p" || key === "s" || key === "g")) || e.key === "F3")) ||
        (e.altKey && !mod && (e.key === "ArrowLeft" || e.key === "ArrowRight") && !isEditableTarget(e.target))
      ) {
        e.preventDefault();
      }
    };
    window.addEventListener("contextmenu", onContextMenu);
    window.addEventListener("keydown", blockBrowserKeys, true);
    window.addEventListener("keydown", onKey);
    // In the Mac app, the app menu's "Settings…" receives ⌘, first. When it comes from the menu, open (don't toggle closed).
    // The Mac app menu takes ⌘, and ⌘W before the page does, so the guard for an open dialog is repeated here: neither
    // reaches past one to the screen behind.
    const stopOpenFile = onOpenFile(() => void openHandedFile());
    const stopMenu = onOpenSettings(() => {
      if (hasVisibleModal() && !showSettings()) return;
      refreshRemembered();
      setShowSettings(true);
    });
    const stopClose = onCloseTab(() => {
      if (!hasVisibleModal()) closeCurrent();
    });
    // A patch file dropped on the window in Git mode opens the dialog applying it, as file managers and IDEs do.
    const isPatch = (name: string) => /\.(patch|diff)$/i.test(name);
    const stopDrop = onFileDrop((paths) => {
      const file = paths.find(isPatch);
      if (file && settings.mode === "git") applyPatch({ file });
    });
    // The browser preview has no paths, only the file's contents.
    const onDragOver = (e: DragEvent) => {
      if (!isTauri && settings.mode === "git" && e.dataTransfer?.types.includes("Files")) e.preventDefault();
    };
    const onDrop = (e: DragEvent) => {
      const file = [...(e.dataTransfer?.files ?? [])].find((f) => isPatch(f.name));
      if (isTauri || !file || settings.mode !== "git") return;
      e.preventDefault();
      void file.text().then((text) => applyPatch({ text }));
    };
    window.addEventListener("dragover", onDragOver);
    window.addEventListener("drop", onDrop);
    window.addEventListener("focus", onFocus);
    document.addEventListener("visibilitychange", onVisibility);
    // Unsaved edits are written as drafts before the window closes or is left, not only when their timer fires.
    const onBlur = () => void edit?.flushDrafts();
    window.addEventListener("blur", onBlur);
    const stopBeforeClose = beforeClose(async () => !confirming() && await flushEdits(), onBlur);
    onCleanup(() => {
      stop();
      stopMenu();
      stopOpenFile();
      stopClose();
      stopDrop();
      window.removeEventListener("dragover", onDragOver);
      window.removeEventListener("drop", onDrop);
      window.removeEventListener("contextmenu", onContextMenu);
      window.removeEventListener("keydown", blockBrowserKeys, true);
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("focus", onFocus);
      window.removeEventListener("blur", onBlur);
      stopBeforeClose();
      document.removeEventListener("visibilitychange", onVisibility);
      window.clearTimeout(filterTimer);
      window.clearTimeout(searchTimer);
    });
    // git must be chosen before anything runs it.
    await locateGit();
    if (await openHandedFile()) return;
    const initial = (await api.initialRepo().catch(() => null)) ?? settings.lastRepo;
    if (initial) await openEntry(initial);
  });

  // The window in CSS pixels. The webview's zoom already shrinks innerWidth; the browser preview zooms with CSS, so divide there.
  const viewSize = () => {
    const zoom = isTauri ? 1 : settings.zoom || 1;
    return { w: window.innerWidth / zoom, h: window.innerHeight / zoom };
  };
  const [view, setView] = createSignal(viewSize());
  const onResize = () => setView(viewSize());
  window.addEventListener("resize", onResize);
  onCleanup(() => window.removeEventListener("resize", onResize));
  createEffect(on(() => settings.zoom, onResize, { defer: true }));

  // Side panel sizes as stored, unless the window (at 200% zoom, say) is too small for them and the graph: then they give way
  // together so the graph keeps GRAPH_MIN. The stored sizes stay, so the panels come back when there is room again.
  const GRAPH_MIN = 280;
  const shown = createMemo(() => {
    const side = settings.showSidebar ? settings.sidebarWidth : 0;
    const detail = settings.showDetail ? settings.detailWidth : 0;
    const over = side + detail + GRAPH_MIN - view().w;
    const k = over > 0 && side + detail > 0 ? Math.max(0, 1 - over / (side + detail)) : 1;
    // The bottom pane gives way in CSS instead (.bottom shrinks before .top goes under its min-height).
    return { sidebarWidth: Math.max(120, side * k), detailWidth: Math.max(200, detail * k), bottomHeight: settings.bottomHeight, fitted: k < 1 };
  });

  /// Sets a panel's size by hand. When the side panels are, or would be, squeezed, what is shown becomes what is stored
  /// (the user is laying them out for this window now) and the other side panel gives up the room, so the graph keeps GRAPH_MIN.
  function resize(key: "sidebarWidth" | "detailWidth" | "bottomHeight", value: number) {
    const now = shown();
    if (key === "bottomHeight") return setSettings(key, value);
    const other = key === "sidebarWidth" ? "detailWidth" : "sidebarWidth";
    const otherShown = other === "sidebarWidth" ? settings.showSidebar : settings.showDetail;
    if (!now.fitted && value + (otherShown ? now[other] : 0) + GRAPH_MIN <= view().w) return setSettings(key, value);
    const otherMin = other === "sidebarWidth" ? 120 : 200;
    if (otherShown) value = Math.max(Math.min(value, Math.floor(view().w - GRAPH_MIN - otherMin)), Math.round(Math.min(now[key], value)));
    batch(() => {
      setSettings("sidebarWidth", Math.round(now.sidebarWidth));
      setSettings("detailWidth", Math.round(now.detailWidth));
      setSettings(key, value);
      if (otherShown) setSettings(other, Math.max(otherMin, Math.min(Math.round(now[other]), Math.floor(view().w - GRAPH_MIN - value))));
    });
  }

  /// Resizes a panel by dragging its border. `sign` relates the drag direction to the direction the size grows.
  function drag(key: "sidebarWidth" | "detailWidth" | "bottomHeight", axis: "x" | "y", sign: 1 | -1, min: number, max: number) {
    return (e: PointerEvent) => {
      const start = axis === "x" ? e.clientX : e.clientY;
      const size = shown()[key];
      const move = (m: PointerEvent) => {
        const delta = ((axis === "x" ? m.clientX : m.clientY) - start) * sign;
        resize(key, Math.max(min, Math.min(max, size + delta)));
      };
      const stop = () => {
        window.removeEventListener("pointermove", move);
        window.removeEventListener("pointerup", stop);
      };
      window.addEventListener("pointermove", move);
      window.addEventListener("pointerup", stop);
      e.preventDefault();
    };
  }

  /// A panel border: dragged with the mouse, or focused with Tab and moved with the arrow keys (Shift for bigger steps).
  function splitter(key: "sidebarWidth" | "detailWidth" | "bottomHeight", axis: "x" | "y", sign: 1 | -1, min: number, max: number, label: MessageKey) {
    return {
      role: "separator" as const,
      tabIndex: 0,
      "aria-orientation": axis === "x" ? ("vertical" as const) : ("horizontal" as const),
      "aria-label": t(label),
      // A panel squeezed to fit a small window goes below the drag minimum; the range has to include it.
      get "aria-valuemin"() {
        return Math.min(min, Math.round(shown()[key]));
      },
      "aria-valuemax": max,
      get "aria-valuenow"() {
        return Math.round(shown()[key]);
      },
      onPointerDown: drag(key, axis, sign, min, max),
      onKeyDown: (e: KeyboardEvent) => {
        const keys = axis === "x" ? ["ArrowLeft", "ArrowRight"] : ["ArrowUp", "ArrowDown"];
        const dir = keys.indexOf(e.key);
        if (dir < 0) return;
        e.preventDefault();
        const step = (e.shiftKey ? 64 : 16) * (dir === 1 ? 1 : -1) * sign;
        resize(key, Math.max(min, Math.min(max, Math.round(shown()[key]) + step)));
      },
    };
  }

  return (
    <div class="app">
      <form
        class="toolbar"
        onSubmit={(e) => e.preventDefault()}
      >
        <img class="brand" src={isDark() ? wordmarkDark : wordmarkLight} alt="CtxCairn" draggable={false} />
        <div class="segmented mode-switch" role="group">
          <For each={MODES}>
            {(m) => (
              <button
                type="button"
                classList={{ on: settings.mode === m.id }}
                title={m.id === "edit" && browsing() ? t("browse.noEdit") : t(m.hint)}
                disabled={m.id === "edit" && browsing()}
                {...shortcutAttrs(m.id === "git" ? "modeGit" : "modeEdit")}
                onClick={() => setSettings("mode", m.id)}
              >
                {t(m.label)}
              </button>
            )}
          </For>
        </div>
        {/* The Open window (Ctrl+O), next to what is open. */}
        <button
          type="button"
          class="secondary tool-button open-button"
          disabled={busy()}
          title={withKey(t("cmd.open"), "openRepo")}
          aria-label={t("cmd.open")}
          {...shortcutAttrs("openRepo")}
          onClick={() => setShowRepos(true)}
        >
          <Icon name="folderOpen" />
        </button>
        {/* What is open: opens the Manage window on it. Inside another repository it shows the path from there and a
            subfolder icon, so being inside is plain without naming the outer one on the bar. */}
        <button
          type="button"
          class="secondary repo-button"
          disabled={busy()}
          title={repoButtonTip()}
          {...(summary() ? shortcutAttrs("manage") : {})}
          onClick={() => (summary() ? setManage({ section: "current" }) : setShowRepos(true))}
        >
          <Icon name={trail().length > 0 ? "subfolder" : summary()?.linked ? "branch" : "repo"} />
          <span class="repo-button-name">
            {/* A linked worktree shows which repository it belongs to, so editing the wrong copy is hard to miss. */}
            <Show when={summary()?.linked} fallback={trail().length > 0 ? insideName() : (summary()?.name ?? t("repos.title"))}>
              {summary()!.repoName}
              <span class="dim"> › </span>
              <span class="repo-button-worktree">{summary()!.name}</span>
            </Show>
          </span>
        </button>
        {/* The current branch. Click to switch to another. Can't switch during a merge or rebase. */}
        <Show when={work()}>
          {(w) => (
            <button
              type="button"
              class="secondary branch-button"
              disabled={opBusy() || !!switchBlocked()}
              title={switchBlocked() || `${t("branch.current")}: ${w().branch ?? w().head?.slice(0, 8) ?? ""}\n${t("branch.switchTitle")}`}
              onClick={() => setShowBranches(true)}
            >
              <Icon name="branch" />
              <span class="branch-button-name">{w().branch ?? `${w().head?.slice(0, 8) ?? "HEAD"} (${t("branch.detached")})`}</span>
              <Show when={w().ahead > 0}>
                <span class="dim">↑{w().ahead}</span>
              </Show>
              <Show when={w().behind > 0}>
                <span class="dim">↓{w().behind}</span>
              </Show>
              <span class="dim">▾</span>
            </button>
          )}
        </Show>
        {/* In the branch button's place, at the same height, so the bar doesn't shift. */}
        <Show when={isFolder()}>
          <button type="button" class="secondary branch-button no-git" title={t("folder.noGitTip")} onClick={() => setInitFor(summary()!.path)}>
            <Icon name="branch" />
            <span class="branch-button-name">{t("folder.noGit")}</span>
          </button>
        </Show>
        {/* Pull and Auto Pull, on the bar both modes share — pulling from edit mode needs no trip to Git mode.
            Shown whenever a repository is open and disabled where it doesn't apply, so the bar never shifts. */}
        <Show when={summary()}>
          <div class="segmented pull-group" role="group">
            <button
              type="button"
              disabled={!hasRemote() || !work()?.upstream || (opBusy() && job()?.kind !== "remote.pull")}
              title={!hasRemote() ? t("remote.none") : work()?.upstream ? t("remote.pullHint") : t("pull.noUpstream")}
              onClick={requestPull}
            >
              <span aria-hidden="true">↓</span>
              {t("remote.pull")}
              <Show when={(work()?.behind ?? 0) > 0}>
                <span class="pull-count">{formatNumber(work()!.behind)}</span>
              </Show>
            </button>
            <button
              type="button"
              class="auto-pull"
              classList={{ on: autoOn(), held: autoOn() && !!autoHeld(), running: autoRunning() || (opBusy() && job()?.kind === "remote.pull") }}
              disabled={!hasRemote()}
              aria-pressed={autoOn()}
              title={hasRemote() ? autoTitle() : t("remote.none")}
              onClick={toggleAutoPull}
              onContextMenu={autoPullMenu}
            >
              <Icon name="refresh" />
              {t("autoPull.label")}
              {/* Always laid out, only hidden, so the warning appearing doesn't move the buttons beside it. */}
              <span class="auto-pull-dot" classList={{ shown: autoOn() && !!autoHeld() }} aria-hidden="true" />
            </button>
            <button type="button" class="pull-menu" disabled={!hasRemote()} title={t("autoPull.menu")} aria-label={t("autoPull.menu")} onClick={autoPullMenu}>
              <span aria-hidden="true">▾</span>
            </button>
          </div>
        </Show>
        <span class="spacer" />
        <div class="segmented undo-buttons" role="group">
          <button
            type="button"
            disabled={opBusy() || !ops()?.undo}
            {...shortcutAttrs("undo")}
            title={`${withKey(t("undo.undo"), "undo")}${ops()?.undo ? ` — ${opLabel(ops()!.undo!.kind)}: ${ops()!.undo!.summary}` : ""}`}
            aria-label={t("undo.undo")}
            onClick={() => undoRedo("undo")}
          >
            <span class="undo-glyph" aria-hidden="true">↶</span>
          </button>
          <button
            type="button"
            disabled={opBusy() || !ops()?.redo}
            {...shortcutAttrs("redo")}
            title={`${withKey(t("undo.redo"), "redo")}${ops()?.redo ? ` — ${opLabel(ops()!.redo!.kind)}: ${ops()!.redo!.summary}` : ""}`}
            aria-label={t("undo.redo")}
            onClick={() => undoRedo("redo")}
          >
            <span class="undo-glyph" aria-hidden="true">↷</span>
          </button>
          <button type="button" disabled={!summary()} title={t("undo.history")} aria-label={t("undo.history")} onClick={() => setShowHistory(true)}>
            <Icon name="clock" />
            <span class="tool-label">{t("undo.history")}</span>
          </button>
        </div>
        <Show when={showUpdate()}>
          {(u) => (
            <span class="update-notice" role="status">
              <button type="button" class="update-link" title={t("update.openHint")} onClick={() => openUpdate(u().url)}>
                {t("update.available", { version: u().version })}
              </button>
              <button
                type="button"
                class="icon update-close"
                title={t("update.skip")}
                aria-label={t("update.skip")}
                onClick={() => setSettings("skippedVersion", u().version)}
              >
                ×
              </button>
            </span>
          )}
        </Show>
        <button type="button" class="secondary tool-button" onClick={() => setPalette(true)} title={withKey(t("app.palette"), "palette")} {...shortcutAttrs("palette")}>
          <Icon name="command" />
          <span class="tool-label">{t("app.palette")}</span>
        </button>
        <button type="button" class="secondary tool-button" onClick={() => (refreshRemembered(), setShowSettings(true))} title={withKey(t("app.settings"), "settings")} {...shortcutAttrs("settings")}>
          <Icon name="gear" />
          <span class="tool-label">{t("app.settings")}</span>
        </button>
      </form>

      <Show when={flash()}>
        <div class="notice flash toast" role="status" onClick={() => setFlash("")}>
          {flash()}
        </div>
      </Show>
      <Show when={openedFrom()}>
        {(from) => (
          <div class="notice flash opened-from" role="status">
            <span>{t("folder.openedFrom", { name: summary()?.name ?? "" })}</span>
            <button type="button" class="quiet" onClick={() => void open(from().target, { asFolder: true })}>
              {t("folder.openOnly")}
            </button>
            <button type="button" class="quiet" title={t("settings.close")} aria-label={t("settings.close")} onClick={() => setOpenedFrom(undefined)}>
              ×
            </button>
          </div>
        )}
      </Show>
      <Show when={error()}>
        <div class="notice error" role="alert">
          <div class="notice-head">
            <strong>{t("error.title")}</strong>
            <button type="button" class="quiet" title={t("settings.close")} aria-label={t("settings.close")} onClick={() => setError("")}>
              ×
            </button>
          </div>
          {/* Shows what git and hooks said as is, line breaks included, selectable so commands can be copied. */}
          <pre>{error()}</pre>
        </div>
      </Show>

      <Show
        when={summary()}
        fallback={
          // The screen on first run or with no repository open. Shows what can be done and recent repositories right away.
          <div class="welcome">
            <div class="welcome-box">
              <h1>{t("welcome.title")}</h1>
              <p class="dim welcome-lead">{t("welcome.lead")}</p>
              <p>{t("app.empty")}</p>
              <p class="dim">{t("app.emptyHint")}</p>
              <p>
                {/* Straight to the folder picker: on first run the Open window would have nothing to pick from. */}
                <button type="button" onClick={() => void openPicked()}>
                  {t("welcome.open")}
                </button>{" "}
                <button type="button" class="secondary" onClick={() => setNewFolder(true)}>
                  {t("welcome.newFolder")}
                </button>
              </p>
              <h3 class="settings-section">{t("welcome.recent")}</h3>
              <Show when={settings.recentRepos.length > 0} fallback={<p class="dim">{t("welcome.noRecent")}</p>}>
                <ul class="welcome-recent">
                  <For each={settings.recentRepos.slice(0, 6)}>
                    {(repo) => (
                      <li>
                        <button type="button" class="quiet" title={repo} onClick={() => void open(repo)}>
                          {repo.replace(/[\\/]+$/, "").split(/[\\/]/).pop()}
                        </button>
                        <span class="dim">{repo}</span>
                      </li>
                    )}
                  </For>
                </ul>
              </Show>
              <h3 class="settings-section">{t("welcome.tips")}</h3>
              <div class="shortcut-row">
                <span>{t("welcome.tipOpen")}</span>
                <span class="shortcut-keys">
                  <kbd>{keyOf("openRepo")}</kbd>
                </span>
              </div>
              <div class="shortcut-row">
                <span>{t("welcome.tipPalette")}</span>
                <span class="shortcut-keys">
                  <kbd>{keyOf("palette")}</kbd>
                </span>
              </div>
              <div class="shortcut-row">
                <span>{t("welcome.tipSettings")}</span>
                <span class="shortcut-keys">
                  <kbd>{keyOf("settings")}</kbd>
                </span>
              </div>
              <p>
                <button type="button" class="quiet" onClick={() => setShowKeys(true)}>
                  {t("welcome.tipKeys")}
                </button>
              </p>
            </div>
          </div>
        }
      >
        {(s) => (
          <>
            {/* Switching modes hides screens instead of removing them. The selected commit, scroll, and text being edited stay. */}
            <div class="mode-pane" classList={{ hidden: settings.mode !== "edit" }}>
              {/* A remote being browsed has no folder to list or edit: the edit screen isn't made for it at all. */}
              <Show when={!browsing()}>
              <EditMode
                session={sessionId()!}
                repo={repoName()!}
                root={repoPath()!}
                work={work()}
                rev={workRev()}
                active={settings.mode === "edit"}
                onShowChanges={showChanges}
                onRefreshStatus={() => void refreshWork()}
                onFile={setEditFile}
                onOpenWorktree={(path) => void open(path)}
                onOpenNested={(rel) => void openNested(rel)}
                onManageNested={() => setManage({ section: "current" })}
                onSubmoduleUpdate={isFolder() || opBusy() ? undefined : (rel) => void updateSubmodule(rel)}
                nestedRev={nestedRev()}
                folder={repoKind() === "folder"}
                onShowCommit={(id) => (batch(() => (setSettings("mode", "git"), setWorkMode(false))), void jump(id))}
                onError={fail}
                onNotice={say}
                confirm={setConfirming}
                menu={openMenu}
                handle={(h) => (edit = h)}
              />
              </Show>
            </div>
            <div class="mode-pane" classList={{ hidden: settings.mode !== "git" }}>
            <Show
              when={!isFolder()}
              fallback={
                <NoRepo onOpenOther={() => setShowRepos(true)} onInit={() => setInitFor(s().path)}>
                  <NestedRepos session={s().session} root={s().path} variant="overview" rev={nestedRev()} shown={settings.mode === "git"} onOpen={(rel) => void openNested(rel)} onManage={() => setManage({ section: "current" })} />
                </NoRepo>
              }
            >
            <div class="filterbar">
              <span class="field grow" classList={{ active: narrowing() }}>
                <span class="field-icon" aria-hidden="true">
                  <Icon name={searchMode() === "narrow" ? "filter" : "search"} />
                </span>
                <input
                  ref={searchBox}
                  type="search"
                  {...shortcutAttrs("search")}
                  aria-label={t("search.placeholder")}
                  placeholder={t("search.placeholder")}
                  value={query()}
                  onInput={(e) => onQuery(e.currentTarget.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") stepHit(e.shiftKey ? -1 : 1);
                    else if (e.key === "Escape") {
                      // Leave search and go to the graph. The text and results stay.
                      e.preventDefault();
                      e.stopPropagation();
                      focusGraph();
                    }
                  }}
                />
                {clearButton(query, () => onQuery(""), t("search.clear"))}
              </span>
              <button
                type="button"
                class="quiet search-help-button"
                classList={{ on: !!searchHelp() }}
                title={t("search.help")}
                aria-label={t("search.help")}
                aria-expanded={!!searchHelp()}
                onClick={(e) => setSearchHelp(searchHelp() ? undefined : e.currentTarget.getBoundingClientRect())}
              >
                ?
              </button>
              <div class="segmented" role="group" aria-label={t("search.kind")}>
                <button
                  type="button"
                  classList={{ on: searchMode() === "find" }}
                  aria-pressed={searchMode() === "find"}
                  title={t("search.findHint")}
                  onClick={() => setSearchKind("find")}
                >
                  {t("search.find")}
                </button>
                <button
                  type="button"
                  classList={{ on: searchMode() === "narrow" }}
                  aria-pressed={searchMode() === "narrow"}
                  title={t("search.narrowHint")}
                  onClick={() => setSearchKind("narrow")}
                >
                  {t("search.narrow")}
                </button>
              </div>
              <span class="dim hit-count">{hitCount()}</span>
              <button class="quiet" title={t("search.prev")} aria-label={t("search.prev")} disabled={!canStep()} onClick={() => stepHit(-1)}>
                ↑
              </button>
              <button class="quiet" title={t("search.next")} aria-label={t("search.next")} disabled={!canStep()} onClick={() => stepHit(1)}>
                ↓
              </button>
              <span class="divider" />
              <span class="range-label" classList={{ on: !!sinceShown() || !!untilShown() }}>
                <Icon name="filter" /> {t("filter.range")}
              </span>
              <span class="field date" classList={{ active: !!sinceShown(), locked: !!lockedSince() }}>
                <input
                  type="date"
                  aria-label={t("filter.since")}
                  title={lockedSince() ? t("filter.lockedSince", { words: dates().afterTokens.map((x) => x.text).join(" ") }) : t("filter.since")}
                  value={sinceShown()}
                  disabled={!!lockedSince()}
                  onInput={(e) => setSince(e.currentTarget.value)}
                />
                {lockedSince()
                  ? clearButton(sinceShown, () => dropDates("after"), t("filter.dropWords", { words: dates().afterTokens.map((x) => x.text).join(" ") }))
                  : clearButton(since, () => setSince(""), t("filter.clearSince"))}
              </span>
              <span class="dim range-sep">~</span>
              <span class="field date" classList={{ active: !!untilShown(), locked: !!lockedUntil() }}>
                <input
                  type="date"
                  aria-label={t("filter.until")}
                  title={lockedUntil() ? t("filter.lockedUntil", { words: dates().beforeTokens.map((x) => x.text).join(" ") }) : t("filter.until")}
                  value={untilShown()}
                  disabled={!!lockedUntil()}
                  onInput={(e) => setUntil(e.currentTarget.value)}
                />
                {lockedUntil()
                  ? clearButton(untilShown, () => dropDates("before"), t("filter.dropWords", { words: dates().beforeTokens.map((x) => x.text).join(" ") }))
                  : clearButton(until, () => setUntil(""), t("filter.clearUntil"))}
              </span>
              <span class="pill" classList={{ idle: !isFiltered() }}>
                {isFiltered()
                  ? t("filter.active", { rows: formatNumber(s().rows ?? 0), commits: formatNumber(s().commits ?? 0) })
                  : t("filter.total", { count: formatNumber(s().commits ?? 0) })}
              </span>
              <button class="quiet" disabled={hiddenRefs().length === 0} title={t("refs.showAllHint")} onClick={() => void applyView([], s().filter)}>
                {hiddenRefs().length ? t("refs.showHidden", { count: formatNumber(hiddenRefs().length) }) : t("refs.noneHidden")}
              </button>
              <button class="quiet" disabled={!hasFilter()} onClick={clearFilter}>
                {t("filter.clear")}
              </button>
            </div>

            <div class="body">
              <Show when={settings.showSidebar}>
                <div class="pane" style={{ width: `${shown().sidebarWidth}px` }}>
                  <Sidebar
                    summary={s()}
                    branches={branches()}
                    working={!!work()}
                    worktrees={worktrees()}
                    worktreeActions={worktreeActions}
                    // The lists stop at a limit; the totals don't, and the work strip counts with them too.
                    currentChanges={work() && work()!.stagedTotal + work()!.unstagedTotal + work()!.untrackedTotal + work()!.conflicted.length}
                    newAt={selected()?.id.slice(0, 8)}
                    busy={opBusy()}
                    selectedCommit={workMode() ? undefined : selected()?.id}
                    actions={branchActions}
                    onHidden={(hidden) => void applyView(hidden, s().filter)}
                    onJump={jump}
                    mergeBase={{ name: headName(), go: (id) => void goMergeBase(id) }}
                    menu={openMenu}
                    handle={(h) => (sidebar = h)}
                  />
                </div>
                <div class="splitter v" {...splitter("sidebarWidth", "x", 1, 140, 480, "layout.resizeSidebar")} />
              </Show>
              <div class="center">
                <div class="top" ref={watchTop}>
                  <div class="graph-column">
                    <Show
                      when={work()}
                      // Held in place until the first status arrives, so the graph below doesn't shrink (and redraw) then.
                      fallback={
                        <Show when={summary()?.browse} fallback={<Show when={workPending() && repoKind() === "repo"}><div class="work-strip" aria-hidden="true" /></Show>}>
                          {(url) => (
                            <div class="work-strip browse-strip">
                              <span class="work-main">
                                <Icon name="cloud" size={14} />
                                <strong>{t("browse.viewOnlyShort")}</strong>
                                <span class="dim mono">{url()}</span>
                              </span>
                              <Show when={!job() && contentFetches() > 0}>
                                <span class="dim">{t("browse.fetchingContents")}</span>
                                <button class="quiet" onClick={() => void api.cancelJob(summary()!.session).catch(() => undefined)}>
                                  {t("remote.cancel")}
                                </button>
                              </Show>
                              <Show
                                when={job()}
                                fallback={
                                  <>
                                    <button class="secondary small-button" onClick={() => setBrowseFiles(true)}>
                                      {t("browse.files")}
                                    </button>
                                    <button class="secondary small-button" title={t("browse.updateHint")} disabled={opBusy()} onClick={() => void browseFetch(false)}>
                                      {t("browse.update")}
                                    </button>
                                    <button class="secondary small-button" title={t("browse.deepenHint")} disabled={opBusy()} onClick={() => void browseFetch(true)}>
                                      {t("browse.deepen")}
                                    </button>
                                    <button
                                      class="secondary small-button"
                                      onClick={() => setManage({ section: "folders", start: "clone", url: withoutUser(url()) })}
                                    >
                                      {t("manage.clone")}
                                    </button>
                                  </>
                                }
                              >
                                {(j) => (
                                  <>
                                    <span class="dim">
                                      {t(j().kind)} {j().phase} {j().percent != null ? `${j().percent}%` : ""}
                                    </span>
                                    <button class="quiet" onClick={() => void api.cancelJob(summary()!.session).catch(() => undefined)}>
                                      {t("remote.cancel")}
                                    </button>
                                  </>
                                )}
                              </Show>
                            </div>
                          )}
                        </Show>
                      }
                    >
                      {(w) => (
                        <div class="work-strip" classList={{ on: workMode() }}>
                          <button class="work-main" onClick={() => batch(() => (setWorkMode(true), setBottomClosed(false)))}>
                            <span class="work-dot" classList={{ dirty: workDirty() }} />
                            <strong>{t("work.title")}</strong>
                            <span class="dim">
                              {workDirty()
                                ? t("work.counts", { staged: formatNumber(w().stagedTotal), unstaged: formatNumber(w().unstagedTotal + w().untrackedTotal + w().conflicted.length) })
                                : t("work.clean")}
                            </span>
                          </button>
                          <span class="branch-now" title={w().upstream ?? t("branch.noUpstream")}>
                            {w().branch ?? w().head?.slice(0, 8) ?? ""}
                            <Show when={w().ahead > 0}>
                              <span class="plus"> ↑{w().ahead}</span>
                            </Show>
                            <Show when={w().behind > 0}>
                              <span class="minus"> ↓{w().behind}</span>
                            </Show>
                          </span>
                          <Show
                            when={job()}
                            fallback={
                              <Show when={(branches()?.remotes.length ?? 0) > 0} fallback={<span class="dim">{t("remote.none")}</span>}>
                                <Show when={authNeeded()}>
                                  <span class="pill danger" title={t("auth.neededHint")}>
                                    {t("auth.needed")}
                                  </span>
                                  <button class="small-button" title={t("auth.neededHint")} disabled={opBusy()} onClick={login}>
                                    {t("auth.login")}
                                  </button>
                                  <button class="secondary small-button" title={t("auth.switchHint")} disabled={opBusy()} onClick={() => void switchAccount()}>
                                    {t("auth.switch")}
                                  </button>
                                </Show>
                                <button class="secondary small-button" title={t("remote.fetchHint")} disabled={opBusy()} onClick={() => void runOp((id) => api.fetch(id), "remote.fetch")}>
                                  {t("remote.fetch")}
                                </button>
                                <button
                                  class="secondary small-button"
                                  title={t("remote.pullHint")}
                                  disabled={!w().upstream || (opBusy() && job()?.kind !== "remote.pull")}
                                  onClick={requestPull}
                                >
                                  {t("remote.pull")}
                                </button>
                                <button
                                  class="secondary small-button"
                                  title={pushTarget() ? t("remote.pushTo", { remote: pushTarget()! }) : t("remote.pushHint")}
                                  disabled={opBusy() || !w().branch}
                                  onClick={(e) => {
                                    const remotes = branches()?.remotes ?? [];
                                    // A first push with several remotes: which one is asked, the usual one first.
                                    if (pushTarget() && remotes.length > 1) {
                                      const box = e.currentTarget.getBoundingClientRect();
                                      const order = [pushTarget()!, ...remotes.map((r) => r.name).filter((n) => n !== pushTarget())];
                                      setMenu({
                                        x: box.left,
                                        y: box.bottom + 4,
                                        items: [
                                          { label: t("remote.pickPush"), disabled: true, run: () => {} },
                                          null,
                                          ...order.map((name) => ({ label: t("remote.pushTo", { remote: name }), run: () => void runOp((id) => api.push(id, name), "remote.push") })),
                                        ],
                                      });
                                      return;
                                    }
                                    void runOp((id) => api.push(id, pushTarget()), "remote.push");
                                  }}
                                >
                                  {t("remote.push")}
                                </button>
                              </Show>
                            }
                          >
                            {(running) => (
                              <span class="job">
                                <span>{t("remote.running", { kind: t(running().kind) })}</span>
                                <Show when={running().phase}>
                                  <span class="dim">
                                    {running().phase} {running().percent != null ? `${running().percent}%` : ""}
                                  </span>
                                  <progress max="100" value={running().percent ?? undefined} />
                                </Show>
                                <button class="quiet" onClick={() => void api.cancelJob(s().session).catch(() => undefined)}>
                                  {t("remote.cancel")}
                                </button>
                              </span>
                            )}
                          </Show>
                        </div>
                      )}
                    </Show>
                    <Show when={work() && work()!.state.kind !== "none" ? work() : undefined}>
                      {(w) => (
                        <div class="op-strip" role="status">
                          <strong>{t(`op.${w().state.kind}` as MessageKey)}</strong>
                          <span class="op-label" title={w().state.label}>
                            {w().state.label}
                          </span>
                          <Show when={w().state.total > 0}>
                            <span class="dim">{t("op.step", { step: w().state.step, total: w().state.total })}</span>
                          </Show>
                          <span classList={{ minus: w().conflicted.length > 0, plus: w().conflicted.length === 0 }}>
                            {w().conflicted.length > 0 ? t("op.conflicts", { count: w().conflicted.length }) : t("op.ready")}
                          </span>
                          <span class="spacer" />
                          <button class="small-button" disabled={opBusy() || w().conflicted.length > 0} onClick={opActions.proceed}>
                            {t("op.continue")}
                          </button>
                          <Show when={w().state.kind === "rebase"}>
                            <button class="secondary small-button" disabled={opBusy()} onClick={opActions.skip}>
                              {t("op.skip")}
                            </button>
                          </Show>
                          <button class="secondary small-button" disabled={opBusy()} onClick={opActions.abort}>
                            {t("op.abort")}
                          </button>
                        </div>
                      )}
                    </Show>
                    {/* A repository with no commits yet (just made with `git init`) has nothing to draw. */}
                    <Show
                      when={s().commits !== 0 || s().loading}
                      fallback={
                        <div class="empty">
                          <p>{t("graph.noCommits")}</p>
                          <p>
                            <button type="button" class="secondary small-button" onClick={() => setWorkMode(true)}>
                              {t("graph.noCommitsAction")}
                            </button>
                          </p>
                        </div>
                      }
                    >
                      <GraphCanvas
                        summary={s()}
                        hits={hits()}
                        // When the user picks a commit, leave the working-changes screen. Restoring a selection doesn't switch screens.
                        onSelect={(row, restored) => batch(() => (setSelected(row), row && !restored && (setWorkMode(false), setBottomClosed(false))))}
                        onDrawMs={setDrawMs}
                        handle={(h) => (graph = h)}
                        onActivate={(row, at) => activateRow(row, at)}
                        onMerge={(row, older) => void goMerge(row.id, older)}
                        onFork={(row, older) => void goFork(row.id, older)}
                        onContext={(row, event) =>
                          openMenu(event, [
                            // Switch straight to a branch on this commit.
                            ...switchChoices(row, false),
                            { label: t("menu.newBranchHere"), disabled: !branches() || !work() || !settings.showSidebar, run: () => sidebar?.beginCreate() },
                            {
                              label: t("worktree.newHere"),
                              disabled: !branches(),
                              run: () => worktreeActions.create({ mode: "new", start: row.id, startLabel: row.id.slice(0, 8) }),
                            },
                            null,
                            { label: t("nav.mergeBase", { name: headName() }), disabled: row.head, run: () => void goMergeBase(row.id) },
                            // Newer above older, as in the graph (and as ↑ is above ↓).
                            { label: withKey(t("nav.newerMerge"), "graphMerge", 1), run: () => void goMerge(row.id, false) },
                            { label: withKey(t("nav.olderMerge"), "graphMerge", 0), run: () => void goMerge(row.id, true) },
                            { label: withKey(t("nav.newerFork"), "graphFork", 1), run: () => void goFork(row.id, false) },
                            { label: withKey(t("nav.olderFork"), "graphFork", 0), run: () => void goFork(row.id, true) },
                            null,
                            ...patchItems({ kind: "commit", id: row.id }),
                            null,
                            { label: t("menu.copyId"), run: () => copyText(row.id) },
                            { label: t("menu.copySubject"), run: () => copyText(row.subject) },
                          ])
                        }
                      />
                    </Show>
                  </div>
                  <Show when={settings.showDetail}>
                    <div class="splitter v" {...splitter("detailWidth", "x", -1, 240, 720, "layout.resizeDetail")} />
                    <div class="pane" style={{ width: `${shown().detailWidth}px` }}>
                      <Show
                        when={workMode() && work()}
                        fallback={<DetailPanel session={sessionId()!} commit={selected()?.id} selectedPath={file()?.path} onFile={(f) => batch(() => (setFile(f), setFileCommit(selected()?.id), setViewingFile(false), setBottomClosed(false)))}
                            onJump={jump}
                            onFileMenu={(event, f) =>
                              openMenu(event, [
                                { label: t("menu.viewDiff"), run: () => batch(() => (setFile(f), setFileCommit(selected()?.id), setViewingFile(false))) },
                                { label: t("menu.viewFile"), disabled: f.status === "D" || f.submodule, run: () => batch(() => (setFile(f), setFileCommit(selected()?.id), setViewingFile(true))) },
                                // Opens the current file in the working folder, not this commit's content.
                                { label: t("menu.openInEdit"), disabled: f.status === "D" || f.submodule, run: () => openInEdit(f.path) },
                                null,
                                ...(selected() ? patchItems({ kind: "commit", id: selected()!.id, path: f.path }) : []),
                                null,
                                { label: t("menu.copyPath"), run: () => copyText(f.path) },
                              ])
                            }
                          />
                        }
                      >
                        {(w) => (
                          <WorkPanel
                            session={sessionId()!}
                            status={w()}
                            selected={workFile()}
                            onSelect={(f) => batch(() => (setWorkFile(f), setBottomClosed(false)))}
                            onOpenInEdit={openInEdit}
                            onOpenNested={openNested}
                            onNestedIgnored={nestedIgnored}
                            onStatus={adoptWork}
                            onCommitted={async () => {
                              // Swap in the graph so the new commit is at the top.
                              try {
                                await adopt(await api.summary(s().session));
                              } catch (e) {
                                fail(e);
                              }
                            }}
                            onError={fail}
                            confirm={setConfirming}
                            messageRef={(el) => (commitBox = el)}
                            menu={openMenu}
                            patchItems={patchItems}
                            onApplyPatch={() => applyPatch()}
                          />
                        )}
                      </Show>
                    </div>
                  </Show>
                </div>
                <Show when={bottomOpen()}>
                  <div class="splitter h" {...splitter("bottomHeight", "y", -1, 120, 900, "layout.resizeBottom")} />
                  <div
                    class="bottom"
                    style={{ height: `${shown().bottomHeight}px` }}
                    // A patch of the diff shown. With text selected, the menu copies it as anywhere else.
                    onContextMenu={(e) => {
                      if (e.defaultPrevented || window.getSelection()?.toString()) return;
                      const of = shownPatch();
                      if (!of) return;
                      e.preventDefault();
                      openMenu(e, patchItems(of));
                    }}
                  >
                    <button type="button" class="quiet bottom-close" title={t("bottom.close")} aria-label={t("bottom.close")} onClick={() => setBottomClosed(true)}>
                      ×
                    </button>
                    <Show
                      when={workMode()}
                      fallback={
                        <Show
                          when={fileCommit() === selected()?.id ? file() : undefined}
                          fallback={
                            <CommitDiff
                              session={sessionId()!}
                              commit={selected()!.id}
                              onOpen={(f) => batch(() => (setFile(f), setFileCommit(selected()?.id), setViewingFile(false)))}
                            />
                          }
                        >
                          {(f) => (
                            <Show
                              when={viewingFile()}
                              fallback={
                                <DiffView
                                  session={sessionId()!}
                                  source={{ kind: "commit", id: selected()!.id }}
                                  path={f().path}
                                  status={f().status}
                                  oldPath={f().oldPath}
                                  onOpenFile={f().submodule ? undefined : () => setViewingFile(true)}
                                  onBack={() => setFile(undefined)}
                                />
                              }
                            >
                              <FileView
                                session={sessionId()!}
                                commit={selected()!.id}
                                path={f().path}
                                onBack={() => setViewingFile(false)}
                                confirm={setConfirming}
                              />
                            </Show>
                          )}
                        </Show>
                      }
                    >
                      <Show when={workFile()} fallback={<div class="notice">{t("diff.pick")}</div>}>
                        {(f) => {
                          const entry = () => {
                            const w = work();
                            const list = w ? (f().staged ? w.staged : [...w.conflicted, ...w.unstaged, ...w.untracked]) : [];
                            return list.find((e) => e.path === f().path);
                          };
                          // Reactive, not an `if` run once: picking a conflicted file after a changed one (or back)
                          // must swap the view, and this callback isn't rerun while some file stays picked.
                          return (
                            <Show when={!entry()?.nestedRepo} fallback={<NestedRepoNotice path={f().path} />}>
                            <Show
                              when={entry()?.code === "U"}
                              fallback={
                                <DiffView
                                  session={sessionId()!}
                                  source={{ kind: "work", staged: f().staged, rev: workRev() }}
                                  path={f().path}
                                  status={entry()?.code ?? "M"}
                                  oldPath={entry()?.oldPath}
                                  onStatus={adoptWork}
                                  onError={fail}
                                  confirm={setConfirming}
                                  head={work()?.head}
                                />
                              }
                            >
                              <ConflictView
                                session={sessionId()!}
                                path={f().path}
                                kind={work()?.state.kind ?? "merge"}
                                rev={workRev()}
                                onResult={(result) => void adoptOp(result)}
                                onError={fail}
                              />
                            </Show>
                            </Show>
                          );
                        }}
                      </Show>
                    </Show>
                  </div>
                </Show>
              </div>
            </div>
            </Show>
            </div>

            {/* Both modes share the bottom bar — the zoom buttons must be in the same spot in every mode. */}
            <footer class="hud">
              <span title={s().path}>{s().name}</span>
              <span>{s().kind === "folder" ? t("folder.badge") : t(s().loading ? "hud.loading" : "hud.commits", { count: formatNumber(s().commits ?? 0) })}</span>
              <Show when={settings.showPerf}>
                <span title={`refs ${s().refsMs.toFixed(1)} · walk ${s().walkMs.toFixed(1)} · topo ${s().topoMs.toFixed(1)} · filter ${s().filterMs.toFixed(1)} · layout ${s().layoutMs.toFixed(1)}`}>
                  {t("hud.open", { ms: s().totalMs.toFixed(1) })}
                </span>
                <span>{t("hud.switch", { ms: switchMs().toFixed(0) })}</span>
              </Show>
              {/* In Edit mode the work bar isn't on screen: a job started from here (getting a submodule) shows here. */}
              <Show when={settings.mode === "edit" ? job() : undefined}>
                {(running) => (
                  <span class="hud-zoom hud-job">
                    {t("remote.running", { kind: t(running().kind) })}
                    <Show when={running().phase}> · {running().phase} {running().percent != null ? `${running().percent}%` : ""}</Show>
                    <button type="button" onClick={() => void api.cancelJob(s().session).catch(() => undefined)}>
                      {t("remote.cancel")}
                    </button>
                  </span>
                )}
              </Show>
              <span class="spacer" />
              <Show when={!isTauri}>
                <span>{t("hud.bridge")}</span>
              </Show>
              <Show when={settings.showPerf}>
                <span>{t("hud.draw", { ms: drawMs().toFixed(2) })}</span>
              </Show>
              <Show when={settings.mode === "edit" && editFile()}>
                {(info) => {
                  const format = () => fileFormat(info());
                  // Converting is offered only for files that can be saved.
                  const editable = () => info().editable;
                  const choose = (event: MouseEvent) => {
                    const { format: file, convert } = info();
                    const current = convert ?? file.eol;
                    const kinds = file.eol === "cr" || convert === "cr" ? ["lf", "crlf", "cr"] : ["lf", "crlf"];
                    openMenu(
                      event,
                      kinds.map((eol) => ({
                        label: t("eol.convertTo", { eol: eol.toUpperCase() }),
                        disabled: eol === current,
                        run: () => edit?.convertEol(eol),
                      })),
                    );
                  };
                  return (
                    <span class="hud-zoom hud-format">
                      <button type="button" title={format().hint} disabled={!editable()} onClick={choose}>
                        {format().label}
                      </button>
                    </span>
                  );
                }}
              </Show>
              <span class="hud-zoom">
                <button
                  type="button"
                  title={withKey(t("settings.zoomOut"), "zoom", 1)}
                  aria-label={t("settings.zoomOut")}
                  {...shortcutAttrs("zoom", 1)}
                  disabled={settings.zoom <= ZOOM_MIN}
                  onClick={zoomOut}
                >
                  −
                </button>
                <button type="button" class="hud-zoom-value" title={withKey(t("settings.zoomReset"), "zoom", 2)} {...shortcutAttrs("zoom", 2)} onClick={zoomReset}>
                  {Math.round(settings.zoom * 100)}%
                </button>
                <button
                  type="button"
                  title={withKey(t("settings.zoomIn"), "zoom", 0)}
                  aria-label={t("settings.zoomIn")}
                  {...shortcutAttrs("zoom", 0)}
                  disabled={settings.zoom >= ZOOM_MAX}
                  onClick={zoomIn}
                >
                  +
                </button>
              </span>
            </footer>
          </>
        )}
      </Show>

      <Show when={palette()}>
        <Palette commands={commands} onClose={() => setPalette(false)} />
      </Show>
      <Show when={patchApply() && sessionId() != null && work()}>
        <PatchApply
          session={sessionId()!}
          source={patchApply()!.source}
          onApplied={(status, to) => void patchApplied(status, to)}
          onError={fail}
          onClose={() => setPatchApply(undefined)}
        />
      </Show>
      <Show when={menu()}>{(request) => <ContextMenu request={request()} onClose={() => setMenu(undefined)} />}</Show>
      <Show when={showBranches() && branches() && summary()}>
        <BranchSwitch
          branches={branches()!}
          refs={summary()!.refs}
          onPick={(name) => void switchBranch(name)}
          onOpenWorktree={(path) => (setShowBranches(false), void open(path))}
          onClose={() => setShowBranches(false)}
        />
      </Show>
      <Show when={creatingWorktree() && summary() && branches()}>
        <WorktreeCreate
          session={sessionId()!}
          location={settings.worktreeLocation === "sibling" ? "sibling" : "inside"}
          base={settings.worktreeLocation === "custom" && settings.worktreeBase.trim() ? settings.worktreeBase.trim() : undefined}
          onSettings={() => (setCreatingWorktree(undefined), setShowSettings(true))}
          branches={branches()!}
          request={creatingWorktree()!}
          onCreated={(path, openAfter) => {
            setCreatingWorktree(undefined);
            void refreshWorktrees();
            if (openAfter) void open(path);
          }}
          onError={fail}
          onClose={() => setCreatingWorktree(undefined)}
        />
      </Show>
      <Show when={removingWorktree() && summary()}>
        <WorktreeRemove
          session={sessionId()!}
          path={removingWorktree()!}
          onRemoved={(list) => {
            forgetWorktree(removingWorktree()!);
            setRemovingWorktree(undefined);
            setWorktrees(list);
            void refreshWork();
          }}
          onUnlocked={setWorktrees}
          onError={fail}
          onClose={() => setRemovingWorktree(undefined)}
        />
      </Show>
      <Show when={showKeys()}>
        <Shortcuts onClose={() => setShowKeys(false)} />
      </Show>
      <ShortcutHints />
      <Show when={showRepos()}>
        <OpenRepo
          home={summary() && (summary()!.linked && summary()!.main ? summary()!.main! : summary()!.path)}
          onOpen={(p) => void openEntry(p)}
          onOpenFolder={(p) => void open(p, { register: false })}
          onManage={(path, start) => (setShowRepos(false), setManage({ section: "folders", focus: path, start }))}
          onOpenRemote={(url) => (setShowRepos(false), setRemoteOpen({ url, start: !!url }))}
          onNewFolder={() => setNewFolder(true)}
          onClose={() => setShowRepos(false)}
        />
      </Show>
      <Show when={remoteOpen()} keyed>
        {(r) => (
          <RemoteOpen
            url={r.url}
            start={r.start}
            onOpened={remoteOpened}
            onClone={(url) => batch(() => (setRemoteOpen(undefined), setManage({ section: "folders", start: "clone", url })))}
            onClose={() => setRemoteOpen(undefined)}
          />
        )}
      </Show>
      <Show when={browseFiles() && browsing() && sessionId()}>
        {(session) => (
          <Show when={browseCommit()} keyed>
            {(c) => <BrowseFiles session={session()} commit={c.id} label={c.label} onError={fail} confirm={setConfirming} onClose={() => setBrowseFiles(false)} />}
          </Show>
        )}
      </Show>
      <Show when={manage()} keyed>
        {(m) => (
          <RepoManager
            section={m.section}
            focus={m.focus}
            start={m.start}
            summary={summary()}
            trail={trail()}
            worktrees={worktrees()}
            nestedRev={nestedRev()}
            busy={busy()}
            onOpen={(p) => void openEntry(p)}
            onGo={(path, steps) => void goTree(path, steps)}
            onBack={(at) => void backTo(at)}
            onOpenWorktree={(p) => void open(p)}
            onNewWorktree={branches() ? () => worktreeActions.create({ mode: "new" }) : undefined}
            onRemoveWorktree={(p) => worktreeActions.remove(p)}
            onUpdateSubmodule={(rel) => void updateSubmodule(rel)}
            onInit={(path) => setInitFor(path)}
            onNewFolder={() => setNewFolder(true)}
            onError={fail}
            onBusy={setReposBusy}
            branches={branches()}
            tracking={work() ? { upstream: work()!.upstream, ahead: work()!.ahead, behind: work()!.behind } : undefined}
            opBusy={opBusy()}
            runOp={runOp}
            cloneUrl={m.url}
            onOpenRemote={(url) => (setManage(undefined), setRemoteOpen({ url, start: !!url }))}
            onBrowseFiles={() => setBrowseFiles(true)}
            onBrowseFetch={(deepen) => void browseFetch(deepen)}
            onClose={() => setManage(undefined)}
          />
        )}
      </Show>
      {/* Keyed: another folder gets a fresh dialog, not this one's preview. */}
      <Show when={initFor()} keyed>
        {(path) => <InitRepo path={path} onDone={initDone} onError={fail} onClose={() => setInitFor(undefined)} />}
      </Show>
      <Show when={newFolder()}>
        <NewFolder
          parent={settings.lastParent || summary()?.path.replace(/[\\/][^\\/]+[\\/]?$/, "") || ""}
          git={gitInfo()?.found !== false}
          onCreated={(path, repo, parent, initError) => void folderMade(path, repo, parent, initError)}
          onError={fail}
          onClose={() => setNewFolder(false)}
        />
      </Show>
      <Show when={showHistory() && ops()}>
        {(history) => (
          <History
            history={history()}
            busy={opBusy()}
            onUndo={() => undoRedo("undo")}
            onRedo={() => undoRedo("redo")}
            onClose={() => setShowHistory(false)}
          />
        )}
      </Show>
      <Show when={gitInfo()?.found === false && !gitMissingClosed() && !showSettings() ? gitInfo() : undefined}>
        {(info) => (
          <GitMissing
            info={info()}
            onRecheck={() => void locateGit()}
            onSettings={() => (setGitMissingClosed(true), setShowSettings(true))}
            onClose={() => setGitMissingClosed(true)}
          />
        )}
      </Show>
      <Show when={searchHelp()}>
        {(at) => (
          <>
            <div class="popover-backdrop" onClick={() => setSearchHelp(undefined)} />
            <div
              ref={modal}
              class="search-help"
              role="dialog"
              aria-label={t("search.help")}
              style={{ top: `${at().bottom + 6}px`, left: `${Math.max(8, Math.min(at().right - 460, window.innerWidth - 468))}px` }}
              onKeyDown={(e) => {
                if (e.key === "Escape") {
                  e.preventDefault();
                  e.stopPropagation();
                  setSearchHelp(undefined);
                }
              }}
            >
              <strong>{t("search.helpTitle")}</strong>
              <small class="dim">{t("search.helpPick")}</small>
              <For each={SEARCH_OPERATORS}>
                {([example, key]) => (
                  <button
                    type="button"
                    class="search-help-row"
                    onClick={() => {
                      const now = query().trimEnd();
                      onQuery(now ? `${now} ${example}` : example);
                      setSearchHelp(undefined);
                      searchBox?.focus();
                    }}
                  >
                    <code>{example}</code>
                    <span>{t(key)}</span>
                  </button>
                )}
              </For>
              <small class="dim">{t("search.helpMergeNote")}</small>
            </div>
          </>
        )}
      </Show>
      <Show when={showSettings()}>
        <div class="overlay" onClick={() => setShowSettings(false)}>
          <div ref={modal} class="dialog settings" role="dialog" aria-label={t("app.settings")} onClick={(e) => e.stopPropagation()}>
            <div class="row settings-head">
              <h2>{t("app.settings")}</h2>
              {/* Which build is running. A dev build says so, so it isn't mistaken for a release. */}
              <small class="dim app-version">{t(import.meta.env.DEV ? "app.versionDev" : "app.version", { version: __APP_VERSION__ })}</small>
              <span class="spacer" />
              <button type="button" class="secondary small-button" onClick={() => (setShowSettings(false), setShowKeys(true))}>
                <Icon name="keys" /> {t("keys.title")}
              </button>
            </div>
            {/* The sections are one long page: these jump to each. */}
            <nav class="segmented settings-nav" aria-label={t("settings.sections")}>
              <For each={["secGeneral", "secLook", "secGit", "secEditor", "secAuth"] as const}>
                {(sec) => (
                  <button type="button" onClick={() => document.getElementById(`settings-${sec}`)?.scrollIntoView({ block: "start", behavior: "smooth" })}>
                    {t(`settings.${sec}`)}
                  </button>
                )}
              </For>
            </nav>
            <h3 class="settings-section" id="settings-secGeneral">
              <Icon name="general" /> {t("settings.secGeneral")}
            </h3>
            <div class="setting-row">
              <span>
                {t("update.setting")}
                <br />
                <small class="dim">
                  {t("update.settingHint", { version: __APP_VERSION__ })}
                  <Show when={updateResult() === "none"}> {t("update.upToDate")}</Show>
                  <Show when={updateResult() === "failed"}> {t("update.failed")}</Show>
                  <Show when={update()}>
                    {(u) => (
                      <>
                        {" "}
                        <button type="button" class="link-button" onClick={() => openUpdate(u().url)}>
                          {t("update.available", { version: u().version })}
                        </button>
                      </>
                    )}
                  </Show>
                </small>
              </span>
              <span class="row">
                <button type="button" class="secondary small-button" disabled={updateChecking()} onClick={() => void checkUpdate(true)}>
                  {t(updateChecking() ? "update.checking" : "update.checkNow")}
                </button>
                <label class="check">
                  <input type="checkbox" checked={settings.checkUpdates} onChange={(e) => setSettings("checkUpdates", e.currentTarget.checked)} />
                  {t("update.auto")}
                </label>
              </span>
            </div>
            <label>
              <span>{t("settings.language")}</span>
              <select value={currentLanguage()} onChange={(e) => setSettings("language", e.currentTarget.value as Language)}>
                <For each={Object.entries(languages)}>{([code, lang]) => <option value={code}>{lang.name}</option>}</For>
              </select>
            </label>
            <label>
              <span>{t("settings.dateFormat")}</span>
              <select value={settings.dateFormat} onChange={(e) => setSettings("dateFormat", e.currentTarget.value as "iso" | "locale")}>
                <option value="iso">{t("settings.dateIso")}</option>
                <option value="locale">{t("settings.dateLocale")}</option>
              </select>
            </label>
            <label>
              <span>
                {t("settings.hanLang")}
                <br />
                <small class="dim">{t("settings.hanLangHint")}</small>
              </span>
              <select value={settings.hanLang} onChange={(e) => setSettings("hanLang", e.currentTarget.value as HanLang)}>
                <option value="auto">{t("settings.hanAuto")}</option>
                <option value="ja" lang="ja">日本語</option>
                <option value="zh-Hans" lang="zh-Hans">简体中文</option>
                <option value="zh-Hant" lang="zh-Hant">繁體中文</option>
                <option value="ko" lang="ko">한국어</option>
              </select>
            </label>
            <label>
              <span>
                {t("settings.startMode")}
                <br />
                <small class="dim">{t("settings.startModeHint")}</small>
              </span>
              <select value={settings.startMode} onChange={(e) => setSettings("startMode", e.currentTarget.value as Mode | "last")}>
                <For each={MODES}>{(m) => <option value={m.id}>{t(m.label)}</option>}</For>
                <option value="last">{t("settings.startLast")}</option>
              </select>
            </label>
            <label>
              <span>
                {t("settings.perf")}
                <br />
                <small class="dim">{t("settings.perfHint")}</small>
              </span>
              <input type="checkbox" checked={settings.showPerf} onChange={(e) => setSettings("showPerf", e.currentTarget.checked)} />
            </label>
            <h3 class="settings-section" id="settings-secLook">
              <Icon name="look" /> {t("settings.secLook")}
            </h3>
            <label>
              <span>{t("settings.theme")}</span>
              <select value={settings.theme} onChange={(e) => setSettings("theme", e.currentTarget.value as Theme)}>
                <option value="system">{t("settings.themeSystem")}</option>
                <option value="light">{t("settings.themeLight")}</option>
                <option value="dark">{t("settings.themeDark")}</option>
              </select>
            </label>
            <div class="setting-row">
              <span>
                {t("settings.zoom")}
                <br />
                <small class="dim">{t("settings.zoomHint")}</small>
              </span>
              <span class="row zoom-control">
                <button type="button" class="secondary small-button" title={t("settings.zoomOut")} aria-label={t("settings.zoomOut")} disabled={settings.zoom <= ZOOM_MIN} onClick={zoomOut}>
                  −
                </button>
                <button type="button" class="quiet" title={t("settings.zoomReset")} onClick={zoomReset}>
                  {Math.round(settings.zoom * 100)}%
                </button>
                <button type="button" class="secondary small-button" title={t("settings.zoomIn")} aria-label={t("settings.zoomIn")} disabled={settings.zoom >= ZOOM_MAX} onClick={zoomIn}>
                  +
                </button>
              </span>
            </div>
            <For each={FONTS}>
              {(font) => (
                <div class="font-setting">
                  <label class="font-setting-label" for={`font-${font.key}`}>
                    {t(font.label)}
                    <br />
                    <small class="dim">{t(font.hint)}</small>
                  </label>
                  <div class="row">
                    <input
                      id={`font-${font.key}`}
                      type="text"
                      list={`fonts-${font.key}`}
                      placeholder={t("settings.fontDefault")}
                      value={settings[font.key]}
                      onChange={(e) => setSettings(font.key, e.currentTarget.value.trim())}
                      spellcheck={false}
                    />
                    <button type="button" class="secondary small-button" disabled={!settings[font.key]} onClick={() => setSettings(font.key, "")}>
                      {t("settings.fontReset")}
                    </button>
                  </div>
                  <datalist id={`fonts-${font.key}`}>
                    <For each={font.suggest}>{(name) => <option value={name} />}</For>
                  </datalist>
                  <span class="font-sample" style={{ "font-family": `var(${font.variable})`, "font-weight": `var(${font.weightVar})` }}>
                    {t(font.sample)}
                  </span>
                </div>
              )}
            </For>
            <label>
              <span>
                {t("settings.docFonts")}
                <br />
                <small class="dim">{t("settings.docFontsHint")}</small>
              </span>
              <select value={settings.docFonts} onChange={(e) => setSettings("docFonts", e.currentTarget.value as "system" | "bundled")}>
                <option value="system">{t("settings.docFontsSystem")}</option>
                <option value="bundled">{t("settings.docFontsBundled")}</option>
              </select>
            </label>
            <h3 class="settings-section" id="settings-secGit">
              <Icon name="branch" /> {t("settings.secGit")}
            </h3>
            <div class="git-path">
              <span>
                {t("settings.gitPath")}
                <br />
                <small class="dim">{t("settings.gitPathHint")}</small>
              </span>
              <div class="row">
                <input
                  class="git-path-input"
                  value={gitPathDraft()}
                  placeholder={t("settings.gitPathAuto")}
                  spellcheck={false}
                  onInput={(e) => setGitPathDraft(e.currentTarget.value)}
                  onChange={(e) => void changeGitPath(e.currentTarget.value)}
                />
                <Show when={isTauri}>
                  <button type="button" class="secondary small-button" onClick={() => void pickFile().then((p) => (p ? changeGitPath(p) : undefined))}>
                    {t("settings.gitBrowse")}
                  </button>
                </Show>
                <button type="button" class="secondary small-button" onClick={() => void changeGitPath(gitPathDraft())}>
                  {t("settings.gitRecheck")}
                </button>
              </div>
              <Show when={gitInfo()}>
                {(info) => (
                  <>
                    <Show when={info().customError}>
                      <p class="notice warn">{t("settings.gitCustomBroken", { error: info().customError })}</p>
                    </Show>
                    <Show
                      when={info().found}
                      fallback={
                        <>
                          <p class="notice error">{t("settings.gitNotFound")}</p>
                          <InstallSteps os={info().os} />
                        </>
                      }
                    >
                      <small class="dim git-path-using" title={info().path}>
                        {t("settings.gitUsing", { version: info().version })} · {t(`settings.gitSource.${info().source}` as MessageKey)} — <code>{info().path}</code>
                      </small>
                    </Show>
                  </>
                )}
              </Show>
            </div>
            <label>
              <span>{t("settings.diffMode")}</span>
              <select value={settings.diffMode} onChange={(e) => setSettings("diffMode", e.currentTarget.value as "unified" | "split")}>
                <option value="unified">{t("diff.unified")}</option>
                <option value="split">{t("diff.split")}</option>
              </select>
            </label>
            <label>
              <span>
                {t("settings.worktreeLocation")}
                <br />
                <small class="dim">{t("settings.worktreeLocationHint")}</small>
              </span>
              <select
                value={settings.worktreeLocation || "inside"}
                onChange={(e) => setSettings("worktreeLocation", e.currentTarget.value as "inside" | "sibling" | "custom")}
              >
                <option value="inside">{t("settings.worktreeInside")}</option>
                <option value="sibling">{t("settings.worktreeSibling")}</option>
                <option value="custom">{t("settings.worktreeCustom")}</option>
              </select>
            </label>
            <Show when={settings.worktreeLocation === "custom"}>
              <label>
                <span>{t("settings.worktreeBase")}</span>
                <input
                  type="text"
                  value={settings.worktreeBase}
                  placeholder={t("settings.worktreeBaseHint")}
                  spellcheck={false}
                  // Kept on every keystroke: closing Settings with Escape removes the input without a `change` event.
                  // Trimmed only when done, so a space can still be typed inside a folder name.
                  onInput={(e) => setSettings("worktreeBase", e.currentTarget.value)}
                  onChange={(e) => setSettings("worktreeBase", e.currentTarget.value.trim())}
                />
              </label>
            </Show>
            <label>
              <span>
                {t("settings.watch")}
                <br />
                <small class="dim">{t("settings.watchHint")}</small>
              </span>
              <input type="checkbox" checked={settings.watchWorktree} onChange={(e) => setSettings("watchWorktree", e.currentTarget.checked)} />
            </label>
            <label>
              <span>
                {t("settings.autoPullInterval")}
                <br />
                <small class="dim">{t("settings.autoPullIntervalHint")}</small>
              </span>
              <select value={settings.autoPullInterval} onChange={(e) => setSettings("autoPullInterval", Number(e.currentTarget.value))}>
                <For each={AUTO_INTERVALS}>{(seconds) => <option value={seconds}>{every(seconds)}</option>}</For>
              </select>
            </label>
            <h3 class="settings-section" id="settings-secEditor">
              <Icon name="editor" /> {t("settings.secEditor")}
            </h3>
            <label>
              <span>
                {t("edit.defaultFileView")}
                <br />
                <small class="dim">{t("edit.defaultFileViewHint")}</small>
              </span>
              <select value={settings.defaultFileView} onChange={(e) => setSettings("defaultFileView", e.currentTarget.value as DefaultFileView)}>
                <option value="last">{t("edit.lastView")}</option>
                <option value="edit">{t("edit.edit")}</option>
                <option value="view">{t("edit.view")}</option>
              </select>
            </label>
            <label>
              <span>
                {t("edit.defaultMdView")}
                <br />
                <small class="dim">{t("edit.defaultMdViewHint")}</small>
              </span>
              <select value={settings.defaultMdView} onChange={(e) => setSettings("defaultMdView", e.currentTarget.value as DefaultMdView)}>
                <option value="last">{t("edit.lastView")}</option>
                <option value="edit">{t("edit.edit")}</option>
                <option value="view">{t("edit.view")}</option>
                <option value="split">{t("edit.split")}</option>
              </select>
            </label>
            {/* Auto save and keeping drafts answer one question — what happens to unsaved edits — so they are one choice.
                Auto save keeps drafts too, quietly, for the moment before a save or a save that failed. */}
            <label>
              <span>
                {t("edit.protect")}
                <br />
                <small class="dim">{t(`edit.protectHint.${saveMode()}`, { limit: formatBytes(draftUsage()?.limit ?? 100 * 1024 * 1024) })}</small>
              </span>
              <select
                value={saveMode()}
                onChange={(e) => {
                  const mode = e.currentTarget.value as SaveMode;
                  batch(() => {
                    setSettings("autoSave", mode === "auto");
                    setSettings("keepDrafts", mode !== "off");
                  });
                }}
              >
                <option value="keep">{t("edit.protect.keep")}</option>
                <option value="auto">{t("edit.protect.auto")}</option>
                <option value="off">{t("edit.protect.off")}</option>
              </select>
            </label>
            <Show when={draftUsage()?.count}>
              <div class="row draft-usage">
                <small class="dim">{t("edit.draftUsage", { count: draftUsage()!.count, size: formatBytes(draftUsage()!.bytes) })}</small>
                <span class="spacer" />
                <button
                  type="button"
                  class="quiet"
                  onClick={() =>
                    setConfirming({
                      title: t("edit.draftClearTitle"),
                      body: t("edit.draftClearBody"),
                      ok: t("edit.draftClear"),
                      run: () => void api.draftClear().then(refreshRemembered).catch(fail),
                    })
                  }
                >
                  {t("edit.draftClear")}
                </button>
              </div>
            </Show>
            <label>
              <span>
                {t("edit.hideIgnored")}
                <br />
                <small class="dim">{t("edit.hideIgnoredHint")}</small>
              </span>
              <input type="checkbox" checked={settings.hideIgnored} onChange={(e) => setSettings("hideIgnored", e.currentTarget.checked)} />
            </label>
            <label>
              <span>
                {t("edit.wrap")}
                <br />
                <small class="dim">{t("edit.wrapHint")}</small>
              </span>
              <input type="checkbox" checked={settings.viewWrap} onChange={(e) => setSettings("viewWrap", e.currentTarget.checked)} />
            </label>
            <label>
              <span>
                {t("edit.pretty")}
                <br />
                <small class="dim">{t("edit.prettyHint")}</small>
              </span>
              <input type="checkbox" checked={settings.viewPretty} onChange={(e) => setSettings("viewPretty", e.currentTarget.checked)} />
            </label>
            <label>
              <span>
                {t("edit.background")}
                <br />
                <small class="dim">{t("edit.backgroundHint")}</small>
              </span>
              <select value={settings.editBackground} onChange={(e) => setSettings("editBackground", e.currentTarget.value as EditBackground)}>
                <For each={EDIT_BACKGROUNDS}>{(name) => <option value={name}>{t(`edit.bg.${name}`)}</option>}</For>
              </select>
            </label>
            {/* Not a <label>: a click on the text would press the first swatch. */}
            <div class="setting-row">
              <span id="edit-tint-label">
                {t("edit.tint")}
                <br />
                <small class="dim">{t("edit.tintHint")}</small>
              </span>
              {/* The colors themselves, with a sample letter, so the choice shows what editing will look like. */}
              <div
                class="tint-swatches"
                role="radiogroup"
                aria-labelledby="edit-tint-label"
                onKeyDown={(e) => {
                  const step = e.key === "ArrowRight" || e.key === "ArrowDown" ? 1 : e.key === "ArrowLeft" || e.key === "ArrowUp" ? -1 : 0;
                  if (!step) return;
                  e.preventDefault();
                  const i = (EDIT_TINTS.indexOf(settings.editTint) + step + EDIT_TINTS.length) % EDIT_TINTS.length;
                  setSettings("editTint", EDIT_TINTS[i]);
                  e.currentTarget.querySelectorAll<HTMLButtonElement>("button")[i]?.focus();
                }}
              >
                <For each={EDIT_TINTS}>
                  {(name) => (
                    <button
                      type="button"
                      role="radio"
                      class={`tint-swatch tint-${name}`}
                      classList={{ on: settings.editTint === name }}
                      aria-checked={settings.editTint === name}
                      tabIndex={settings.editTint === name ? 0 : -1}
                      title={t(`edit.tint.${name}`)}
                      aria-label={t(`edit.tint.${name}`)}
                      onClick={() => setSettings("editTint", name as EditTint)}
                    >
                      <span aria-hidden="true">Aa</span>
                    </button>
                  )}
                </For>
              </div>
            </div>
            <label>
              <span>
                {t("edit.mdColors")}
                <br />
                <small class="dim">{t("edit.mdColorsHint")}</small>
              </span>
              <select value={settings.mdColors} onChange={(e) => setSettings("mdColors", e.currentTarget.value as MdColors)}>
                <For each={MD_COLORS}>{(name) => <option value={name}>{t(`edit.mdColors.${name}`)}</option>}</For>
              </select>
            </label>
            <label>
              <span>
                {t("edit.mdDiagrams")}
                <br />
                <small class="dim">{t("edit.mdDiagramsHint")}</small>
              </span>
              <select value={settings.mdDiagrams} onChange={(e) => setSettings("mdDiagrams", e.currentTarget.value as MdDiagrams)}>
                <For each={MD_DIAGRAMS}>{(name) => <option value={name}>{t(`edit.mdDiagrams.${name}`)}</option>}</For>
              </select>
            </label>
            <h3 class="settings-section" id="settings-secAuth">
              <Icon name="auth" /> {t("settings.secAuth")}
            </h3>
            <section class="auth-list">
              <header>
                <span>
                  {t("auth.remembered")}
                  <br />
                  <small class="dim">{t("auth.rememberedHint")}</small>
                </span>
                <button class="quiet" disabled={remembered().length === 0} onClick={() => void api.authForget(null).then(refreshRemembered)}>
                  {t("auth.forgetAll")}
                </button>
              </header>
              <Show when={remembered().length > 0} fallback={<p class="dim">{t("auth.rememberedNone")}</p>}>
                <ul>
                  <For each={remembered()}>
                    {(entry) => (
                      <li>
                        <span class="auth-entry" title={entry.target}>
                          {entry.target}
                          <small class="dim">
                            {" "}
                            {t(`auth.kind.${entry.kind}` as MessageKey)}
                            {entry.user ? ` · ${entry.user}` : ""}
                          </small>
                        </span>
                        {/* Clears the name and password for the same place together. One alone is meaningless. */}
                        <button class="quiet" onClick={() => void api.authForget(entry.target).then(refreshRemembered)}>
                          {t("auth.forget")}
                        </button>
                      </li>
                    )}
                  </For>
                </ul>
              </Show>
            </section>
            <div class="row end">
              <button onClick={() => setShowSettings(false)}>{t("settings.close")}</button>
            </div>
          </div>
        </div>
      </Show>
      {/* Last, so they stand over the dialog that asked for them (Settings, Repos, History): overlays share one layer,
          and the later one is drawn on top. A sign-in prompt can come while a confirmation is open, so it goes last. */}
      <Show when={confirming()}>{(request) => <Confirm request={request()} onClose={() => setConfirming(undefined)} />}</Show>
      {/* Keyed: the next prompt gets a fresh dialog, never the previous one's name, password, or checkbox. */}
      <Show when={authQueue()[0]} keyed>
        {(request) => (
          <AuthDialog
            request={request}
            onDone={() => {
              setAuthQueue((queue) => queue.filter((q) => q.id !== request.id));
              refreshRemembered();
            }}
          />
        )}
      </Show>
    </div>
  );
}
