// The Manage window: registering, tidying, and moving between repositories, in two sections.
//
// - Current: what is open now. The way into it (the trail), and the repository with its worktrees, submodules, and
//   repositories of its own inside; or, for a plain folder, the repositories found in it.
//   With a repository open, its remotes follow: their addresses, and adding, renaming, readdressing, and removing them.
//   None of those changes is undone in the app (they are settings, recorded as irreversible).
// - Remotes: the servers the repositories' remotes reach (connections), gathered from those remotes each time and
//   checked quietly. No hosting service's API is used, and nothing about a connection is stored.
// - Folders: what is on this computer. The registered entries, and parent folders registered as a whole with the
//   repositories found in each.
//
// Each section is one tree (`role="tree"`) with a detail pane beside it for the row the cursor is on. The row's `⋯`
// menu and the detail pane offer the same actions. There is no search box: typing a letter moves to the next row
// that starts with it, as trees do.

import { batch, createEffect, createMemo, createSignal, For, on, onCleanup, onMount, Show, untrack } from "solid-js";
import { api, type BranchList, type BrowseCopy, type ConnectionCheck, type OpResult, type RepoRemotes, type RemoteDetail, type RemoteDetails, type Summary, type WorktreeInfo } from "../api";
import { fold as foldText } from "../fold";
import { type HostKind, hostKind, otherProtocol, webPage } from "../remoteUrl";
import { formatBytes, formatNumber, formatTime, type MessageKey, t } from "../i18n";
import { composing } from "../ime";
import { type RepoSort, setSettings, settings } from "../settings";
import { keyOf, mac, shortcutKey, upKey } from "../shortcuts";
import ContextMenu, { copyText, type MenuItem, type MenuRequest } from "./ContextMenu";
import { modal } from "./dialogFocus";
import { followCursor } from "./followCursor";
import Icon, { type IconName } from "./Icon";
import ShortPath from "./ShortPath";
import {
  askFolder,
  badges,
  entryFor,
  entryRowBadges,
  isWslPath,
  joinPath,
  knownNested,
  loadBadges,
  moveEntry,
  nameOf,
  type NestedChild,
  registerRepo,
  rememberNested,
  type RowBadge,
  saveRoot,
  tail,
  topEntries,
  type TreeStep,
  trimPath,
  unregisterRepo,
  unregisterRoot,
  wslBadge,
} from "./repoStore";

export type ManageSection = "current" | "folders" | "remotes";
/** A way to add that the window starts right away, asked for from the Open window. */
export type ManageStart = "addRoot" | "clone";

type Kind = "repo" | "folder" | "worktree" | "submodule" | "submodule-missing" | "root" | "remotes" | "remote" | "connection" | "browse";

interface Row {
  key: string;
  path: string;
  label: string;
  depth: number;
  kind: Kind;
  /** Children it has: `undefined` when not looked into yet. */
  children?: number;
  open: boolean;
  current: boolean;
  missing: boolean;
  /** Current: the repositories around it, outermost first — the trail when it is opened. */
  ancestors?: TreeStep[];
  /** Current: relative to the open folder, for a submodule to check out. */
  rel?: string;
  ignored?: boolean;
  worktree?: WorktreeInfo;
  /** Folders: a registered entry shown at the top level (it can be dragged and removed). */
  registered?: boolean;
  /** Current: one of the open repository's remotes. */
  remote?: RemoteDetail;
  /** Remotes: a server, with the repositories that reach it. */
  connection?: Connection;
  /** Remotes: a repository's remote that reaches the connection above it. */
  use?: Use;
}

interface Use {
  path: string;
  remote: string;
  url: string;
}


/** A server reached one way: `https://host[:port]` or `ssh:host`. */
interface Connection {
  site: string;
  host: string;
  kind: HostKind;
  protocol: string;
  uses: Use[];
}

/// What kind of server a host name is, for the hosts known by name. Anything else is a plain Git server.

const HOST_KINDS: Record<HostKind, MessageKey> = {
  github: "host.github",
  gitlab: "host.gitlab",
  bitbucket: "host.bitbucket",
  forgejo: "host.forgejo",
  git: "host.git",
};

/// The servers the repositories' remotes reach, each with the remotes reaching it. A push address on another server
/// counts there too.
function gather(list: RepoRemotes[]): Connection[] {
  const map = new Map<string, Connection>();
  const add = (site: string, use: Use) => {
    let c = map.get(site);
    if (!c) {
      const host = site.replace(/^https?:\/\//, "").replace(/^ssh:/, "");
      c = { site, host, kind: hostKind(host), protocol: site.startsWith("ssh:") ? "ssh" : site.split(":")[0], uses: [] };
      map.set(site, c);
    }
    if (!c.uses.some((u) => u.path === use.path && u.remote === use.remote)) c.uses.push(use);
  };
  for (const repo of list) {
    for (const r of repo.remotes) {
      const use = { path: repo.path, remote: r.name, url: r.url };
      if (r.site) add(r.site, use);
      if (r.pushSite) add(r.pushSite, use);
    }
  }
  return [...map.values()].sort((a, b) => a.host.localeCompare(b.host) || a.protocol.localeCompare(b.protocol));
}

/// What checking each connection found, kept while the app runs.
const [checks, setChecks] = createSignal<Record<string, ConnectionCheck & { at: number }>>({});

interface Props {
  section: ManageSection;
  /** Folders: the row to start on. */
  focus?: string;
  start?: ManageStart;
  summary?: Summary;
  trail: TreeStep[];
  worktrees: WorktreeInfo[];
  /** Bumped when the repositories inside the open one came or went. */
  nestedRev: number;
  /** The app is opening something: opening another waits. */
  busy: boolean;
  /** Opens a registered entry (the caller goes to the worktree it remembers). */
  onOpen: (path: string) => void;
  /** Opens a repository inside the open one, with the way back out. */
  onGo: (path: string, trail: TreeStep[]) => void;
  /** Back to the repository at `at` in the trail. */
  onBack: (at: number) => void;
  onOpenWorktree: (path: string) => void;
  onNewWorktree?: () => void;
  onRemoveWorktree: (path: string) => void;
  onUpdateSubmodule: (rel: string) => void;
  /** Offers to make a folder (not a repository) one. */
  onInit: (path: string) => void;
  onNewFolder: () => void;
  onError: (e: unknown) => void;
  /** Cloning: closing waits until it ends or is cancelled. */
  onBusy: (busy: boolean) => void;
  /** The open repository's branches and remotes; a new value means they may have changed. */
  branches?: BranchList;
  /** The current branch's upstream and how far apart they are. */
  tracking?: { upstream: string | null; ahead: number; behind: number };
  /** An operation on the open repository is running. */
  opBusy: boolean;
  /** Runs an operation on the open repository the way the main window does. True when it succeeded. */
  runOp: (run: (session: number) => Promise<OpResult>, kind?: MessageKey) => Promise<boolean>;
  /** An address to fill in when the window starts on Clone. */
  cloneUrl?: string;
  /** Opens the window that browses a remote repository without cloning it, with an address filled in. */
  onOpenRemote: (url?: string) => void;
  /** Browsing: shows the files of the selected commit (or the newest). */
  onBrowseFiles: () => void;
  /** Browsing: updates from the server, or reaches further back with `deepen`. */
  onBrowseFetch: (deepen: boolean) => void;
  onClose: () => void;
}

const KIND_ICON: Record<Kind, IconName> = {
  repo: "repo",
  folder: "repo",
  worktree: "branch",
  submodule: "submodule",
  "submodule-missing": "submoduleMissing",
  root: "repo",
  remotes: "cloud",
  remote: "cloud",
  connection: "cloud",
  browse: "cloud",
};

const PROTOCOLS: Record<string, MessageKey> = {
  https: "protocol.https",
  http: "protocol.http",
  ssh: "protocol.ssh",
  git: "protocol.git",
  local: "protocol.local",
  other: "protocol.other",
};
const protocolName = (p: string) => (PROTOCOLS[p] ? t(PROTOCOLS[p]) : p);

type RemoteSheet = { mode: "add" | "edit" | "rename" | "remove" | "auth"; remote?: RemoteDetail; upstream?: boolean };

export default function RepoManager(props: Props) {
  const [section, setSection] = createSignal<ManageSection>(props.section);
  const [at, setAt] = createSignal(-1);
  const [opened, setOpened] = createSignal(new Set<string>());
  const [lists, setLists] = createSignal(new Map(knownNested));
  const [loading, setLoading] = createSignal(new Set<string>());
  const [heads, setHeads] = createSignal<Record<string, string>>({});
  const [menu, setMenu] = createSignal<MenuRequest>();
  const [dragging, setDragging] = createSignal("");
  /// What was just removed, with the way to put it back.
  const [removed, setRemoved] = createSignal<{ name: string; undo: () => void }>();
  /// A sheet over the list: what scanning a parent folder found, or the clone form.
  const [sheet, setSheet] = createSignal<"scan" | "clone" | "remote">();
  const [remoteInfo, setRemoteInfo] = createSignal<RemoteDetails>();
  const [remoteSheet, setRemoteSheet] = createSignal<RemoteSheet>();
  const [rName, setRName] = createSignal("");
  const [rUrl, setRUrl] = createSignal("");
  const [rPushOn, setRPushOn] = createSignal(false);
  const [rPushUrl, setRPushUrl] = createSignal("");
  const [rFetchAfter, setRFetchAfter] = createSignal(true);
  const [rWorking, setRWorking] = createSignal(false);
  const [conns, setConns] = createSignal<Connection[]>();
  /// The cache copy being browsed: its size.
  const [browseCopy, setBrowseCopy] = createSignal<BrowseCopy>();
  createEffect(
    on(
      () => props.summary?.browse && props.summary.path,
      (path) => {
        if (!path) return setBrowseCopy(undefined);
        void api.browseList().then((list) => setBrowseCopy(list.find((c) => trimPath(c.path) === trimPath(path))), () => undefined);
      },
    ),
  );
  const [checking, setChecking] = createSignal(new Set<string>());
  /// A connection to put the cursor on once the list shows it: by its server, or by a remote that reaches it.
  const [wantConn, setWantConn] = createSignal<{ site?: string; path?: string; remote?: string }>();
  /// A remote to put the cursor on once the list shows it (just added or renamed), or the group itself.
  const [wantRemote, setWantRemote] = createSignal<string | undefined>(props.focus === "remotes" && props.section === "current" ? "" : undefined);
  const [scan, setScan] = createSignal<{ path: string; found: string[] }>();
  const [cloneUrl, setCloneUrl] = createSignal(props.cloneUrl ?? "");
  const [cloneParent, setCloneParent] = createSignal(settings.lastParent ?? "");
  const [cloning, setCloning] = createSignal(false);
  const [scanning, setScanning] = createSignal("");
  let tree: HTMLDivElement | undefined;
  let dialog!: HTMLDivElement;
  followCursor(at, () => tree, ".on");

  createEffect(() => props.onBusy(cloning()));
  onCleanup(() => props.onBusy(false));

  onMount(() => {
    void loadBadges();
    queueMicrotask(() => tree?.focus());
    if (props.start === "clone") setSheet("clone");
    else if (props.start === "addRoot") void addRoot();
  });

  // ── Current ───────────────────────────────────────────

  const here = () => (props.summary ? trimPath(props.summary.path) : "");
  const isFolder = () => props.summary?.kind === "folder";
  const registeredHere = () => {
    const s = props.summary;
    return !!s && settings.repos.some((r) => r.path === s.path || r.path === s.main);
  };

  /// Reads what is inside the open one again whenever it changes or its insides come or go.
  createEffect(
    on(
      () => [props.summary?.session, props.nestedRev] as const,
      async ([session]) => {
        const s = props.summary;
        if (session == null || !s) return;
        const found = await api.nestedList(session).catch(() => undefined);
        if (!found || props.summary?.session !== session) return;
        rememberNested(s.path, found);
        setLists((m) => new Map(m).set(trimPath(s.path), knownNested.get(trimPath(s.path))!));
      },
    ),
  );

  /// The open repository's remotes, read again whenever its branches and remotes may have changed.
  createEffect(
    on(
      () => [props.summary?.session, props.branches, isFolder()] as const,
      async ([session, , folder]) => {
        if (session == null || folder) return setRemoteInfo(undefined);
        const got = await api.remoteList(session).catch(() => undefined);
        if (props.summary?.session === session) setRemoteInfo(got);
      },
    ),
  );

  /// Looks into a folder not visited, once.
  async function look(path: string) {
    if (lists().has(path) || loading().has(path)) return;
    setLoading((s) => new Set(s).add(path));
    const found = await api.nestedScan(path).catch(() => [] as string[]);
    const children: NestedChild[] = found.map((rel) => ({ rel, kind: "repo", ignored: false }));
    knownNested.set(path, children);
    batch(() => {
      setLists((m) => new Map(m).set(path, children));
      setLoading((s) => {
        const next = new Set(s);
        next.delete(path);
        return next;
      });
    });
  }

  const currentRows = createMemo<Row[]>(() => {
    const s = props.summary;
    if (!s) return [];
    const out: Row[] = [];
    // Browsing a remote: the work is that repository, view only. Worktrees, inner repositories, and remote settings
    // belong to a copy on disk; there is none.
    if (s.browse) {
      out.push({ key: "b:", path: "", label: s.name, depth: 0, kind: "browse", open: false, current: true, missing: false });
      return out;
    }
    const top = here();
    const name = s.linked ? `${s.repoName} › ${s.name}` : s.name;
    const others = props.worktrees.filter((w) => !w.current && !(w.bare && w.main));
    const inside = lists().get(top) ?? [];
    out.push({
      key: `c:${top}`,
      path: top,
      label: name,
      depth: 0,
      kind: isFolder() ? "folder" : "repo",
      children: others.length + inside.length,
      open: true,
      current: true,
      missing: false,
    });
    for (const w of others) {
      out.push({ key: `w:${w.path}`, path: w.path, label: w.name, depth: 1, kind: "worktree", open: false, current: false, missing: w.prunable, worktree: w });
    }
    const around = [...props.trail, { path: s.path, name: s.name }];
    // Depth first: a repository inside shows what is inside it when unfolded.
    const walk = (parent: string, list: NestedChild[], depth: number, ancestors: TreeStep[]) => {
      for (const c of list) {
        const path = joinPath(parent, c.rel);
        const children = lists().get(path);
        const open = opened().has(path);
        out.push({
          key: `n:${path}`,
          path,
          label: c.rel,
          depth,
          kind: c.kind,
          children: c.kind === "submodule-missing" ? 0 : children?.length,
          open,
          current: false,
          missing: false,
          ancestors,
          rel: depth === 1 ? c.rel : undefined,
          ignored: c.ignored,
        });
        if (open && children) walk(path, children, depth + 1, [...ancestors, { path, name: c.rel }]);
      }
    };
    walk(top, inside, 1, around);
    const info = remoteInfo();
    if (info && !isFolder()) {
      const open = !opened().has("closed:remotes");
      out.push({ key: "g:remotes", path: "", label: t("manage.remotes"), depth: 0, kind: "remotes", children: info.remotes.length, open, current: false, missing: false });
      if (open) {
        for (const rm of info.remotes) {
          out.push({ key: `rm:${rm.name}`, path: "", label: rm.name, depth: 1, kind: "remote", open: false, current: false, missing: false, remote: rm });
        }
      }
    }
    return out;
  });

  // ── Remotes (connections) ─────────────────────────────

  async function loadConnections() {
    const paths = new Set<string>();
    for (const r of settings.repos) paths.add(r.path);
    for (const root of settings.repoRoots) for (const p of root.found) paths.add(p);
    const s = props.summary;
    if (s && !isFolder() && !s.browse) paths.add(s.linked && s.main ? s.main : s.path);
    try {
      setConns(gather(await api.repoRemotes([...paths])));
    } catch (e) {
      setConns([]);
      props.onError(e);
    }
  }
  createEffect(on(section, (now) => now === "remotes" && void loadConnections()));

  async function checkConnection(c: Connection) {
    const use = c.uses[0];
    if (!use || checking().has(c.site)) return;
    setChecking((s) => new Set(s).add(c.site));
    try {
      const found = await api.connectionCheck(use.path, use.remote);
      setChecks((m) => ({ ...m, [c.site]: { ...found, at: Math.floor(Date.now() / 1000) } }));
    } catch (e) {
      props.onError(e);
    } finally {
      setChecking((s) => {
        const next = new Set(s);
        next.delete(c.site);
        return next;
      });
    }
  }

  const connRows = createMemo<Row[]>(() => {
    const out: Row[] = [];
    for (const c of conns() ?? []) {
      const open = opened().has(`conn:${c.site}`);
      out.push({ key: `cn:${c.site}`, path: "", label: c.host, depth: 0, kind: "connection", children: c.uses.length, open, current: false, missing: false, connection: c });
      if (open) {
        for (const u of c.uses) {
          out.push({ key: `cu:${c.site}:${u.path}:${u.remote}`, path: u.path, label: nameOf(u.path), depth: 1, kind: "repo", open: false, current: false, missing: false, use: u });
        }
      }
    }
    return out;
  });

  // The cursor goes to the connection asked for once the list shows it.
  createEffect(() => {
    const want = wantConn();
    if (!want || section() !== "remotes" || !conns()) return;
    const i = connRows().findIndex(
      (r) => r.kind === "connection" && (want.site ? r.connection!.site === want.site : r.connection!.uses.some((u) => u.path === want.path && u.remote === want.remote)),
    );
    untrack(() => setAt(Math.max(0, i)));
    setWantConn(undefined);
  });

  function showConnectionOf(remote: string) {
    const s = props.summary;
    if (!s) return;
    setWantConn({ path: s.linked && s.main ? s.main : s.path, remote });
    setSection("remotes");
    tree?.focus();
  }

  const connStatus = (c: Connection): RowBadge => {
    if (checking().has(c.site)) return { text: t("manage.connectionChecking") };
    const found = checks()[c.site];
    if (!found) return { text: t("manage.connectionUnchecked") };
    if (found.status === "ok") return { text: t("manage.connectionOk"), tone: "accent" };
    if (found.status === "auth") return { text: t("manage.connectionAuth"), tone: "warn" };
    if (found.status === "unreachable") return { text: t("manage.connectionUnreachable"), tone: "danger" };
    return { text: t("manage.connectionError"), tone: "danger", title: found.message ?? undefined };
  };

  // ── Folders ───────────────────────────────────────────

  const folderRows = createMemo<Row[]>(() => {
    const out: Row[] = [];
    const home = props.summary && (props.summary.linked && props.summary.main ? props.summary.main : props.summary.path);
    const entryRow = (path: string, depth: number, registered: boolean): Row => {
      const entry = entryFor(path);
      const b = badges()[path];
      return {
        key: `f:${path}`,
        path,
        label: entry.name,
        depth,
        kind: entry.kind === "folder" || b?.folder ? "folder" : "repo",
        open: false,
        current: path === home,
        missing: b?.problem === "missing",
        registered,
      };
    };
    for (const r of topEntries()) out.push(entryRow(r.path, 0, true));
    for (const root of settings.repoRoots) {
      const open = !opened().has(`closed:${root.path}`);
      out.push({ key: `r:${root.path}`, path: root.path, label: nameOf(root.path), depth: 0, kind: "root", children: root.found.length, open, current: false, missing: false });
      if (open) for (const p of root.found) out.push(entryRow(p, 1, false));
    }
    return out;
  });

  const rows = () => (section() === "current" ? currentRows() : section() === "remotes" ? connRows() : folderRows());
  const row = () => rows()[at()];

  // The cursor starts on the open one, or on the row asked for.
  createEffect(
    on(section, (now) => {
      untrack(() => {
        const list = rows();
        const want = now === "folders" && props.focus ? list.findIndex((r) => r.path === props.focus) : list.findIndex((r) => r.current);
        setAt(want >= 0 ? want : list.length ? 0 : -1);
      });
    }),
  );
  // The cursor goes to a remote just added or renamed, or to the remotes asked for, once the list shows it.
  createEffect(() => {
    const want = wantRemote();
    if (want === undefined || section() !== "current") return;
    const i = currentRows().findIndex((r) => (want === "" ? r.kind === "remotes" : r.key === `rm:${want}`));
    if (i < 0) return;
    untrack(() => setAt(i));
    setWantRemote(undefined);
  });
  // A list that got shorter keeps the cursor on a row.
  createEffect(() => {
    const n = rows().length;
    if (at() >= n) setAt(n - 1);
  });

  // Branches of the nested rows shown, read from files once each.
  createEffect(() => {
    const missing = currentRows()
      .filter((r) => (r.kind === "repo" || r.kind === "submodule") && !r.current && !(r.path in heads()))
      .map((r) => r.path);
    if (missing.length === 0) return;
    setHeads((h) => ({ ...h, ...Object.fromEntries(missing.map((p) => [p, ""])) }));
    void api
      .repoHeads(missing)
      .then((found) => setHeads((h) => ({ ...h, ...Object.fromEntries(found.map((b, i) => [missing[i], b.folder ? "" : b.branch || b.head?.slice(0, 8) || ""])) })))
      .catch(() => {});
  });

  const branchOf = (r: Row): string => {
    if (r.kind === "browse") return props.summary?.refs.find((x) => x.head)?.name ?? "";
    if (r.kind === "remote") return r.remote?.url ?? "";
    if (r.kind === "remotes" || r.kind === "connection") return "";
    if (r.kind === "worktree") return r.worktree?.branch ?? r.worktree?.head?.slice(0, 8) ?? "";
    if (section() === "current" && !r.current) return heads()[r.path] ?? "";
    if (r.current && section() === "current") {
      const w = props.worktrees.find((x) => x.current);
      if (w) return w.branch ?? w.head?.slice(0, 8) ?? "";
    }
    const b = badges()[r.path];
    return b?.ok && !b.folder ? b.branch || b.head : "";
  };

  const rowBadges = (r: Row): RowBadge[] => {
    if (r.kind === "connection") {
      const c = r.connection!;
      const out: RowBadge[] = [{ text: t(HOST_KINDS[c.kind]) }, { text: protocolName(c.protocol) }];
      if (c.protocol === "http") out.push({ text: t("manage.remoteInsecure"), tone: "warn", title: t("manage.remoteInsecureTip") });
      out.push({ text: t("manage.connectionRepoCount", { count: formatNumber(c.uses.length) }) });
      out.push(connStatus(c));
      return out;
    }
    if (r.use) return [{ text: t("manage.connectionVia", { name: r.use.remote }) }];
    if (r.kind === "remotes") {
      const out: RowBadge[] = [{ text: t("manage.remotesBadge", { count: formatNumber(r.children ?? 0) }) }];
      const tr = props.tracking;
      if (tr?.upstream && (tr.ahead > 0 || tr.behind > 0)) out.push({ text: `${tr.upstream} ↑${tr.ahead} ↓${tr.behind}` });
      return out;
    }
    if (r.kind === "remote") {
      const rm = r.remote!;
      const out: RowBadge[] = [{ text: protocolName(rm.protocol) }];
      if (rm.protocol === "http" || rm.pushProtocol === "http") out.push({ text: t("manage.remoteInsecure"), tone: "warn", title: t("manage.remoteInsecureTip") });
      if (rm.pushUrl) out.push({ text: t("manage.remotePushSeparate") });
      if (rm.head) out.push({ text: rm.head, title: t("manage.remoteHead") });
      return out;
    }
    if (r.kind === "root") {
      const when = settings.repoRoots.find((x) => x.path === r.path)?.scannedAt;
      const out: RowBadge[] = [];
      const wsl = wslBadge(r.path);
      if (wsl) out.push(wsl);
      out.push({ text: t("manage.rootBadge", { count: formatNumber(r.children ?? 0) }), title: when ? t("manage.scannedAt", { time: formatTime(Math.floor(when / 1000)) }) : undefined });
      return out;
    }
    if (r.kind === "worktree") {
      const w = r.worktree!;
      const out: RowBadge[] = [{ text: t("repos.worktreeTag") }];
      if (w.main) out.push({ text: t("worktree.main") });
      if (w.prunable) out.push({ text: t("repos.missing"), tone: "danger" });
      if (w.locked != null) out.push({ text: t("worktree.locked"), title: w.locked ? t("worktree.lockedWhy", { reason: w.locked }) : undefined });
      if ((w.changes ?? 0) > 0) out.push({ text: t("nested.changes", { count: w.changes! }), tone: "warn" });
      return out;
    }
    if (section() === "current") {
      const out: RowBadge[] = [];
      if (r.current) {
        out.push({ text: t("repos.current"), tone: "accent" });
        const wsl = wslBadge(r.path);
        if (wsl) out.push(wsl);
      }
      if (r.current && props.summary?.linked) out.push({ text: t("repos.worktreeTag") });
      if (r.kind === "repo") out.push({ text: t("repos.repoBadge") });
      if (r.kind === "folder") out.push({ text: t("folder.badge") });
      if (r.kind === "submodule") out.push({ text: t("work.submodule") });
      if (r.kind === "submodule-missing") out.push({ text: t("folder.submoduleMissing") });
      if (r.kind === "repo" && !r.current) out.push({ text: t("manage.nestedRepo") });
      if (r.ignored) out.push({ text: t("manage.ignored") });
      return out;
    }
    return entryRowBadges(entryFor(r.path), badges()[r.path], { current: r.current, detailed: true });
  };

  // ── Actions ───────────────────────────────────────────

  function setOpen(r: Row, open: boolean) {
    if (r.kind === "connection") {
      const key = `conn:${r.connection!.site}`;
      setOpened((s) => {
        const next = new Set(s);
        if (open) next.add(key);
        else next.delete(key);
        return next;
      });
      return;
    }
    if (r.kind === "root" || r.kind === "remotes") {
      // These start unfolded, so what is kept is that they were folded.
      const key = r.kind === "root" ? `closed:${r.path}` : "closed:remotes";
      setOpened((s) => {
        const next = new Set(s);
        if (open) next.delete(key);
        else next.add(key);
        return next;
      });
      return;
    }
    setOpened((s) => {
      const next = new Set(s);
      if (open) next.add(r.path);
      else next.delete(r.path);
      return next;
    });
    if (open && r.children === undefined) void look(r.path);
  }

  /// Parent folders fold, and so do the repositories inside the open one (what they hold is looked into on unfolding).
  const canFold = (r: Row) => (r.kind === "root" || r.kind === "remotes" || r.kind === "connection" || r.key.startsWith("n:")) && (r.children === undefined || r.children > 0);

  function showRemoved(name: string, undo: () => void) {
    setRemoved({ name, undo });
  }
  // The notice goes after a while, as notices elsewhere do.
  createEffect(
    on(removed, (now) => {
      if (!now) return;
      const timer = window.setTimeout(() => setRemoved(undefined), 8000);
      onCleanup(() => window.clearTimeout(timer));
    }),
  );

  async function rescan(path: string) {
    setScanning(path);
    try {
      saveRoot(path, await api.repoScan(path));
      void loadBadges();
    } catch (e) {
      props.onError(e);
    } finally {
      setScanning("");
    }
  }

  async function addFolder() {
    const path = await askFolder(t("manage.folderPrompt"));
    if (!path) return;
    registerRepo(trimPath(path));
    void loadBadges();
    setSection("folders");
    queueMicrotask(() => setAt(folderRows().findIndex((r) => r.path === trimPath(path))));
  }

  async function addRoot() {
    const path = await askFolder(t("manage.folderPrompt"));
    if (!path) return;
    setScanning(path);
    try {
      setScan({ path: trimPath(path), found: await api.repoScan(path) });
      setSheet("scan");
    } catch (e) {
      props.onError(e);
    } finally {
      setScanning("");
    }
  }

  function confirmRoot() {
    const s = scan();
    if (!s) return;
    saveRoot(s.path, s.found);
    setSheet(undefined);
    void loadBadges();
    queueMicrotask(() => {
      setAt(folderRows().findIndex((r) => r.key === `r:${s.path}`));
      tree?.focus();
    });
  }

  async function relocate(path: string) {
    const to = await askFolder(t("manage.folderPrompt"));
    if (!to) return;
    const dest = trimPath(to);
    if (settings.repos.some((r) => r.path === dest)) {
      unregisterRepo(path);
    } else {
      setSettings("repos", (r) => r.path === path, { path: dest, name: nameOf(dest), lastWorktree: undefined });
      setSettings("recentRepos", (list) => list.map((p) => (p === path ? dest : p)));
    }
    void loadBadges();
  }

  async function clone() {
    const url = cloneUrl().trim();
    const parent = cloneParent().trim();
    if (!url || !parent) return;
    setCloning(true);
    try {
      const path = await api.repoClone(url, parent);
      setSettings("lastParent", parent);
      setCloneUrl("");
      setSheet(undefined);
      props.onOpen(path);
      props.onClose();
    } catch (e) {
      props.onError(e);
    } finally {
      setCloning(false);
    }
  }

  /// The folder a clone would make: the address's last part without `.git`, as git names it.
  const cloneName = () =>
    cloneUrl()
      .trim()
      .replace(/[\\/]+$/, "")
      .replace(/\.git$/, "")
      .split(/[\\/:]/)
      .pop() ?? "";

  // ── Remotes ───────────────────────────────────────────

  const remoteBlocked = () => props.opBusy || props.busy || cloning() || rWorking();

  function beginRemote(mode: RemoteSheet["mode"], rm?: RemoteDetail, upstream = false) {
    const names = remoteInfo()?.remotes.map((x) => x.name) ?? [];
    batch(() => {
      setRemoteSheet({ mode, remote: rm, upstream });
      setRName(mode === "add" ? (names.length === 0 ? "origin" : names.includes("upstream") ? "" : "upstream") : (rm?.name ?? ""));
      setRUrl(mode === "edit" ? (rm?.url ?? "") : "");
      setRPushOn(!!rm?.pushUrl);
      setRPushUrl(rm?.pushUrl ?? "");
      setRFetchAfter(true);
      setSheet("remote");
    });
  }

  const remoteReady = () => {
    const m = remoteSheet();
    if (!m || remoteBlocked()) return false;
    if (m.mode === "add") return !!rName().trim() && !!rUrl().trim();
    if (m.mode === "rename") return !!rName().trim() && rName().trim() !== m.remote?.name;
    if (m.mode === "edit") return !!rUrl().trim() && (!rPushOn() || !!rPushUrl().trim());
    return true;
  };

  async function submitRemote() {
    const m = remoteSheet();
    if (!m || !remoteReady()) return;
    const name = rName().trim();
    const url = rUrl().trim();
    setRWorking(true);
    let ok = true;
    try {
      if (m.mode === "add") {
        ok = await props.runOp((s) => api.remoteAdd(s, name, url));
        if (ok) setWantRemote(name);
        // Fetching is its own step, with sign-in, progress, and cancel as any fetch has.
        if (ok && rFetchAfter()) void props.runOp((s) => api.fetchRemote(s, name), "remote.fetch");
      } else if (m.mode === "rename") {
        ok = await props.runOp((s) => api.remoteRename(s, m.remote!.name, name));
        if (ok) setWantRemote(name);
      } else if (m.mode === "edit") {
        const rm = m.remote!;
        if (url !== rm.url) ok = await props.runOp((s) => api.remoteSetUrl(s, rm.name, url, false));
        const push = rPushOn() ? rPushUrl().trim() : "";
        if (ok && push !== (rm.pushUrl ?? "")) ok = await props.runOp((s) => api.remoteSetUrl(s, rm.name, push, true));
      } else if (m.mode === "auth") {
        const rm = m.remote!;
        const s = props.summary;
        if (s) {
          await api.authResetRemote(s.session, rm.name);
          // The fetch makes git ask for a sign-in again.
          void props.runOp((id) => api.fetchRemote(id, rm.name), "remote.fetch");
        }
      } else {
        ok = await props.runOp((s) => api.remoteRemove(s, m.remote!.name));
        if (ok) setWantRemote("");
      }
    } catch (e) {
      ok = false;
      props.onError(e);
    } finally {
      setRWorking(false);
    }
    if (!ok) return;
    batch(() => {
      setSheet(undefined);
      setRemoteSheet(undefined);
    });
    tree?.focus();
  }

  function remoteActions(r: Row): (MenuItem | null)[] {
    if (r.kind === "remotes") {
      const names = remoteInfo()?.remotes.map((x) => x.name) ?? [];
      // A fork's helper: the original goes in as `upstream`. Which repository that is, only the user knows (no API).
      const fork = names.includes("origin") && !names.includes("upstream");
      return [
        { label: t("manage.remoteAdd"), run: () => beginRemote("add"), disabled: remoteBlocked() },
        ...(fork ? [{ label: t("manage.remoteAddUpstream"), run: () => beginRemote("add", undefined, true), disabled: remoteBlocked() }] : []),
        { label: t("manage.remoteFetchAll"), run: () => void props.runOp((s) => api.fetch(s), "remote.fetch"), disabled: remoteBlocked() || (r.children ?? 0) === 0 },
      ];
    }
    const rm = r.remote!;
    const other = otherProtocol(rm.url);
    const web = webPage(rm.url);
    const out: (MenuItem | null)[] = [
      { label: t("manage.remoteFetch", { name: rm.name }), run: () => void props.runOp((s) => api.fetchRemote(s, rm.name), "remote.fetch"), disabled: remoteBlocked() },
      { label: t("manage.remoteSetHead"), run: () => void props.runOp((s) => api.remoteSetHead(s, rm.name), "manage.remoteSetHead"), disabled: remoteBlocked() },
    ];
    if (rm.protocol === "https" || rm.protocol === "http") out.push({ label: t("manage.remoteSwitchAccount"), run: () => beginRemote("auth", rm), disabled: remoteBlocked() });
    if (web) out.push({ label: t("manage.remoteWeb"), run: () => void api.openUrl(web).catch(props.onError) });
    out.push(null);
    if (other) {
      out.push({
        label: other.to === "ssh" ? t("manage.remoteToSsh") : t("manage.remoteToHttps"),
        run: () => void props.runOp((s) => api.remoteSetUrl(s, rm.name, other.url, false)),
        disabled: remoteBlocked(),
      });
    }
    return [
      ...out,
      { label: t("manage.remoteEdit"), run: () => beginRemote("edit", rm), disabled: remoteBlocked() },
      { label: t("manage.remoteRename"), run: () => beginRemote("rename", rm), disabled: remoteBlocked() },
      { label: t("manage.remoteCopyUrl"), run: () => copyText(rm.url) },
      { label: t("manage.connectionShow"), run: () => showConnectionOf(rm.name) },
      null,
      { label: t("manage.remoteRemove"), run: () => beginRemote("remove", rm), disabled: remoteBlocked(), danger: true },
    ];
  }

  function openRow(r: Row | undefined) {
    if (!r || props.busy) return;
    if (r.kind === "remotes" || r.kind === "connection") return setOpen(r, !r.open);
    if (r.kind === "remote") return;
    if (r.kind === "root") return setOpen(r, !r.open);
    if (r.kind === "submodule-missing" || r.missing) return;
    if (section() === "current") {
      if (r.current) return props.onClose();
      props.onClose();
      if (r.kind === "worktree") props.onOpenWorktree(r.path);
      else props.onGo(r.path, r.ancestors ?? []);
      return;
    }
    if (r.current) return props.onClose();
    props.onClose();
    props.onOpen(entryFor(r.path).lastWorktree ?? r.path);
  }

  function remove(r: Row) {
    if (r.kind === "root") return showRemoved(tail(r.path), unregisterRoot(r.path));
    if (r.registered) showRemoved(r.label, unregisterRepo(r.path));
  }

  /// What can be done to a row: the `⋯` menu and the detail pane's buttons. The first one is what Enter does.
  function actions(r: Row): (MenuItem | null)[] {
    if (r.kind === "browse") {
      const url = props.summary?.browse ?? "";
      const web = webPage(url);
      return [
        { label: t("browse.files"), run: () => (props.onClose(), props.onBrowseFiles()) },
        { label: t("browse.update"), run: () => props.onBrowseFetch(false), disabled: props.opBusy },
        { label: t("browse.deepen"), run: () => props.onBrowseFetch(true), disabled: props.opBusy },
        null,
        { label: t("manage.clone"), run: () => (setCloneUrl(url.replace(/\/\/[^/@]*@/, "//")), setSheet("clone")) },
        ...(web ? [{ label: t("manage.remoteWeb"), run: () => void api.openUrl(web).catch(props.onError) }] : []),
        { label: t("manage.remoteCopyUrl"), run: () => void navigator.clipboard.writeText(url) },
      ];
    }
    if (r.kind === "remotes" || r.kind === "remote") return remoteActions(r);
    if (r.kind === "connection") {
      const c = r.connection!;
      return [
        { label: t("manage.connectionCheck"), run: () => void checkConnection(c), disabled: checking().has(c.site) },
        { label: r.open ? t("manage.fold") : t("manage.unfold"), run: () => setOpen(r, !r.open) },
        { label: t("manage.connectionReload"), run: () => void loadConnections() },
        null,
        { label: t("browse.openRemote"), run: () => props.onOpenRemote() },
      ];
    }
    if (r.use) {
      const u = r.use;
      const registered = settings.repos.some((x) => x.path === u.path) || settings.repoRoots.some((x) => x.found.includes(u.path));
      return [
        { label: t("manage.open"), run: () => openRow(r), disabled: props.busy },
        ...(registered
          ? [
              {
                label: t("manage.connectionShowInFolders"),
                run: () => {
                  setSection("folders");
                  queueMicrotask(() => setAt(folderRows().findIndex((x) => x.path === u.path)));
                },
              },
            ]
          : []),
        { label: t("manage.remoteCopyUrl"), run: () => copyText(u.url) },
        { label: t("manage.copyPath"), run: () => copyText(u.path) },
      ];
    }
    const out: (MenuItem | null)[] = [];
    const s = props.summary;
    const b = badges()[r.path];
    if (r.kind === "root") {
      out.push({ label: r.open ? t("manage.fold") : t("manage.unfold"), run: () => setOpen(r, !r.open) });
      out.push({ label: t("manage.rescan"), run: () => void rescan(r.path), disabled: !!scanning() });
      out.push({ label: t("manage.copyPath"), run: () => copyText(r.path) });
      out.push(null, { label: t("manage.removeFromList"), run: () => remove(r) });
      return out;
    }
    if (!r.current && r.kind !== "submodule-missing" && !r.missing) out.push({ label: t("manage.open"), run: () => openRow(r), disabled: props.busy });
    if (r.kind === "submodule-missing" && r.rel) out.push({ label: t("nested.submoduleUpdate"), run: () => (props.onClose(), props.onUpdateSubmodule(r.rel!)) });
    if (section() === "current" && r.current) {
      if (props.trail.length > 0) out.push({ label: t("tree.up"), run: () => props.onBack(props.trail.length - 1), disabled: props.busy });
      if (!isFolder() && props.onNewWorktree) out.push({ label: t("worktree.new"), run: () => (props.onClose(), props.onNewWorktree!()) });
      if (isFolder()) out.push({ label: t("norepo.init"), run: () => (props.onClose(), props.onInit(r.path)) });
      if (!registeredHere() && s) out.push({ label: t("manage.addToList"), run: () => registerRepo(s.linked && s.main ? s.main : s.path) });
    }
    if (section() === "current" && (r.kind === "repo" || r.kind === "submodule") && !r.current && !settings.repos.some((x) => x.path === r.path)) {
      out.push({ label: t("manage.addToList"), run: () => (registerRepo(r.path), void loadBadges()) });
    }
    if (section() === "folders" && b?.ok && b.folder) out.push({ label: t("norepo.init"), run: () => (props.onClose(), props.onInit(r.path)) });
    if (section() === "folders" && b?.problem === "unsafe-repository" && b.fix) out.push({ label: t("manage.copyFix"), run: () => copyText(b.fix!) });
    if (section() === "folders" && r.missing && r.registered) out.push({ label: t("manage.relocate"), run: () => void relocate(r.path) });
    out.push({ label: t("manage.copyPath"), run: () => copyText(r.path) });
    if (r.kind === "worktree" && !r.worktree?.main) out.push(null, { label: t("manage.removeWorktree"), run: () => (props.onClose(), props.onRemoveWorktree(r.path)), danger: true });
    if (section() === "folders" && r.registered) out.push(null, { label: t("manage.removeFromList"), run: () => remove(r) });
    return out;
  }

  function menuFor(r: Row, x: number, y: number) {
    setMenu({ x, y, items: actions(r) });
  }

  function addMenu(e: MouseEvent) {
    const box = (e.currentTarget as HTMLElement).getBoundingClientRect();
    const items: (MenuItem | null)[] = [
      { label: t("manage.addFolder"), run: () => void addFolder() },
      { label: t("manage.addRoot"), run: () => void addRoot() },
      { label: t("manage.newFolder"), run: () => (props.onClose(), props.onNewFolder()) },
      { label: t("manage.clone"), run: () => setSheet("clone") },
    ];
    if (props.summary && !isFolder() && props.onNewWorktree) items.push(null, { label: t("worktree.new"), run: () => (props.onClose(), props.onNewWorktree!()) });
    // Below the button; the menu pulls itself back inside the window when there is no room.
    setMenu({ x: box.left, y: box.bottom + 4, items });
  }

  // ── Keys ──────────────────────────────────────────────

  let typed = "";
  let typedAt = 0;
  /// Type-ahead: to the next row whose name starts with what was typed in the last moment.
  function typeAhead(ch: string) {
    const now = performance.now();
    typed = now - typedAt > 700 ? ch : typed + ch;
    typedAt = now;
    const list = rows();
    const want = foldText(typed);
    // The same letter again steps through the rows starting with it.
    const same = [...typed].every((c) => c === typed[0]);
    const needle = same ? foldText(typed[0]) : want;
    const from = same || typed.length === 1 ? at() + 1 : at();
    for (let k = 0; k < list.length; k++) {
      const i = (from + k) % list.length;
      if (foldText(nameOf(list[i].label)).startsWith(needle) || foldText(list[i].label).startsWith(needle)) return setAt(i);
    }
  }

  function onTreeKey(e: KeyboardEvent) {
    const list = rows();
    const r = row();
    const move = (to: number) => setAt(Math.max(0, Math.min(list.length - 1, to)));
    if (e.key === "ArrowDown") move(at() + 1);
    else if (e.key === "ArrowUp") move(at() - 1);
    else if (e.key === "PageDown") move(at() + 10);
    else if (e.key === "PageUp") move(at() - 10);
    else if (e.key === "Home") move(0);
    else if (e.key === "End") move(list.length - 1);
    else if (e.key === "ArrowRight" && r) {
      if (canFold(r) && !r.open) setOpen(r, true);
      else if (r.open && (r.children ?? 0) > 0) move(at() + 1);
    } else if (e.key === "ArrowLeft" && r) {
      if (canFold(r) && r.open) setOpen(r, false);
      else for (let i = at() - 1; i >= 0; i--) if (list[i].depth < r.depth) return void (setAt(i), e.preventDefault());
    } else if (e.key === "Enter" && !composing(e)) {
      const first = r && actions(r).find((a): a is MenuItem => !!a && !a.disabled);
      if (r && r.kind !== "remote" && r.kind !== "remotes" && (r.kind === "root" || !r.current)) openRow(r);
      else first?.run();
    } else if (e.key === "Delete" && r && section() === "folders" && (r.registered || r.kind === "root")) remove(r);
    else if (e.key === "Delete" && r?.kind === "remote" && !remoteBlocked()) beginRemote("remove", r.remote);
    else if ((e.key === "F10" && e.shiftKey) || e.key === "ContextMenu") {
      const el = tree?.querySelector<HTMLElement>(".mrow.on");
      const box = el?.getBoundingClientRect();
      if (r && box) menuFor(r, box.left + 40, box.bottom);
    } else if (e.key.length === 1 && e.key !== " " && !e.ctrlKey && !e.metaKey && !e.altKey) typeAhead(e.key);
    else return;
    e.preventDefault();
  }

  function onKey(e: KeyboardEvent) {
    if (e.defaultPrevented) return;
    const mod = e.ctrlKey || e.metaKey;
    const key = shortcutKey(e);
    if (e.key === "Escape" || (mod && e.shiftKey && !e.altKey && key === "o")) {
      if (sheet() && !cloning() && !rWorking()) (setSheet(undefined), setRemoteSheet(undefined), tree?.focus());
      else if (!cloning()) props.onClose();
    } else if (mod && !e.shiftKey && !e.altKey && (e.key === "1" || e.key === "2" || e.key === "3")) {
      setSection(e.key === "1" ? "current" : e.key === "2" ? "folders" : "remotes");
      tree?.focus();
    } else if (upKey(e) && section() === "current" && props.trail.length > 0 && !props.busy) props.onBack(props.trail.length - 1);
    else return;
    e.preventDefault();
    e.stopPropagation();
  }

  // ── View ──────────────────────────────────────────────

  const SECTIONS: { id: ManageSection; label: () => string; key: string }[] = [
    { id: "current", label: () => t("manage.current"), key: "1" },
    { id: "folders", label: () => t("manage.folders"), key: "2" },
    { id: "remotes", label: () => t("manage.connections"), key: "3" },
  ];

  const kindName = (r: Row): string => {
    const b = badges()[r.path];
    if (r.kind === "browse") return t("browse.kind");
    if (r.kind === "root") return t("manage.kindRoot");
    if (r.kind === "remotes") return t("manage.remotes");
    if (r.kind === "remote") return t("manage.remoteKind");
    if (r.kind === "connection") return t(HOST_KINDS[r.connection!.kind]);
    if (r.kind === "worktree") return t("repos.worktreeTag");
    if (r.kind === "submodule" || r.kind === "submodule-missing") return t("work.submodule");
    if (r.kind === "folder") return t("folder.badge");
    if (b?.bare) return t("manage.kindBare");
    return t("manage.kindRepo");
  };

  const Detail = () => (
    <Show when={row()} fallback={<p class="dim">{t("manage.noneSelected")}</p>}>
      {(r) => {
        const b = () => badges()[r().path];
        const shown = () => actions(r()).filter((a): a is MenuItem => !!a);
        return (
          <>
            <h3 class="mdetail-title">
              <Icon name={KIND_ICON[r().kind]} size={15} />
              <span>{r().kind === "root" ? nameOf(r().path) : r().label}</span>
            </h3>
            <dl class="mdetail-kv">
              <dt>{t("manage.kind")}</dt>
              <dd>
                {kindName(r())}
                {isWslPath(r().path) ? ` · ${t("repos.wsl")}` : ""}
              </dd>
              <Show when={r().path}>
                <dt>{t("manage.path")}</dt>
                <dd class="mono wrap">{r().path}</dd>
              </Show>
              <Show when={r().remote}>
                {(rm) => (
                  <>
                    <dt>{t("manage.remoteUrl")}</dt>
                    <dd class="mono wrap">{rm().url}</dd>
                    <dt>{t("manage.remotePushUrl")}</dt>
                    <dd class="mono wrap">{rm().pushUrl ?? <span class="dim">{t("manage.remotePushSame")}</span>}</dd>
                    <dt>{t("manage.remoteProtocol")}</dt>
                    <dd>
                      {protocolName(rm().protocol)}
                      {rm().protocol === "http" ? ` · ${t("manage.remoteInsecure")}` : ""}
                    </dd>
                    <Show when={rm().head}>
                      <dt>{t("manage.remoteHead")}</dt>
                      <dd class="mono">{rm().head}</dd>
                    </Show>
                    <dt>{t("manage.remoteBranches")}</dt>
                    <dd>{t("manage.remoteBranchCount", { count: formatNumber(rm().branches) })}</dd>
                    <dt>{t("manage.remoteTracking")}</dt>
                    <dd class="mono wrap">{rm().tracking.length > 0 ? rm().tracking.join(", ") : <span class="dim">{t("manage.remoteTrackingNone")}</span>}</dd>
                    <Show when={rm().allPushUrls.length > 1}>
                      <dt>{t("manage.remoteAllPush")}</dt>
                      <dd class="mono wrap">{rm().allPushUrls.join("\n")}</dd>
                    </Show>
                    <Show when={rm().settings.length > 0}>
                      <dt>{t("manage.remoteAdvanced")}</dt>
                      <dd class="mono wrap dim">
                        <For each={rm().settings}>{(x) => <div>{`${x.key} = ${x.value}`}</div>}</For>
                      </dd>
                    </Show>
                  </>
                )}
              </Show>
              <Show when={r().use}>
                {(u) => (
                  <>
                    <dt>{t("manage.remoteKind")}</dt>
                    <dd class="mono">{u().remote}</dd>
                    <dt>{t("manage.remoteUrl")}</dt>
                    <dd class="mono wrap">{u().url}</dd>
                  </>
                )}
              </Show>
              <Show when={r().connection}>
                {(c) => (
                  <>
                    <dt>{t("manage.connectionServer")}</dt>
                    <dd class="mono wrap">{c().host}</dd>
                    <dt>{t("manage.remoteProtocol")}</dt>
                    <dd>
                      {protocolName(c().protocol)}
                      {c().protocol === "http" ? ` · ${t("manage.remoteInsecure")}` : ""}
                    </dd>
                    <dt>{t("manage.connectionRepos")}</dt>
                    <dd>{t("manage.connectionRepoCount", { count: formatNumber(c().uses.length) })}</dd>
                    <dt>{t("manage.connectionStatus")}</dt>
                    <dd>
                      {connStatus(c()).text}
                      {checks()[c().site] ? ` · ${t("manage.connectionCheckedAt", { time: formatTime(checks()[c().site].at) })}` : ""}
                    </dd>
                    <Show when={checks()[c().site]?.head}>
                      <dt>{t("manage.remoteHead")}</dt>
                      <dd class="mono">{checks()[c().site].head}</dd>
                    </Show>
                    <Show when={checks()[c().site]?.status !== "ok" && checks()[c().site]?.message}>
                      <dt />
                      <dd class="mono wrap dim">{checks()[c().site].message}</dd>
                    </Show>
                    <dt />
                    <dd class="wrap dim">
                      {checks()[c().site]?.status === "auth" ? t("manage.connectionAuthHelp") : t("manage.connectionCheckHelp", { name: `${nameOf(c().uses[0].path)} · ${c().uses[0].remote}` })}
                    </dd>
                  </>
                )}
              </Show>
              <Show when={r().kind === "browse" && props.summary}>
                {(s) => (
                  <>
                    <dt>{t("manage.remoteUrl")}</dt>
                    <dd class="mono wrap">{s().browse}</dd>
                    <dt>{t("browse.commits")}</dt>
                    <dd>{t("browse.commitCount", { count: formatNumber(s().commits ?? 0) })}</dd>
                    <Show when={browseCopy()}>
                      {(c) => (
                        <>
                          <dt>{t("browse.cache")}</dt>
                          <dd>{formatBytes(c().size)}</dd>
                        </>
                      )}
                    </Show>
                    <dt />
                    <dd class="wrap dim">{t("browse.help")}</dd>
                  </>
                )}
              </Show>
              <Show when={r().kind === "remotes"}>
                <dt>{t("manage.remoteLastFetch")}</dt>
                <dd>{remoteInfo()?.fetchedAt ? formatTime(remoteInfo()!.fetchedAt!) : <span class="dim">{t("manage.remoteNeverFetched")}</span>}</dd>
                <Show when={props.tracking?.upstream}>
                  {(up) => (
                    <>
                      <dt>{t("manage.remoteCompare", { upstream: up() })}</dt>
                      <dd class="mono">{`↑${props.tracking!.ahead} ↓${props.tracking!.behind}`}</dd>
                    </>
                  )}
                </Show>
                <dt />
                <dd class="wrap dim">{(r().children ?? 0) === 0 ? t("manage.remoteNone") : t("manage.remoteHelp")}</dd>
              </Show>
              <Show when={branchOf(r())}>
                <dt>{t("manage.branch")}</dt>
                <dd class="mono">{branchOf(r())}</dd>
              </Show>
              <Show when={section() === "folders" && b()?.ok && !b()!.folder && !b()!.light}>
                <dt>{t("manage.changes")}</dt>
                <dd>{b()!.changes > 0 ? t("repos.changes", { count: b()!.changes }) : t("nested.clean")}</dd>
              </Show>
              <Show when={section() === "folders" && b()?.lastCommit}>
                <dt>{t("manage.lastCommit")}</dt>
                <dd>{formatTime(b()!.lastCommit!)}</dd>
              </Show>
              <Show when={r().kind === "root"}>
                <dt>{t("manage.found")}</dt>
                <dd>{t("manage.foundCount", { count: formatNumber(r().children ?? 0) })}</dd>
                <Show when={settings.repoRoots.find((x) => x.path === r().path)?.scannedAt}>
                  {(when) => (
                    <>
                      <dt>{t("manage.scanned")}</dt>
                      <dd>{formatTime(Math.floor(when() / 1000))}</dd>
                    </>
                  )}
                </Show>
              </Show>
              <Show when={b()?.problem === "unsafe-repository"}>
                <dt>{t("repos.unsafe")}</dt>
                <dd class="mono wrap">{b()!.fix ?? b()!.detail}</dd>
              </Show>
              <Show when={r().kind === "submodule-missing"}>
                <dt />
                <dd class="wrap dim">{t("folder.submoduleMissingTip")}</dd>
              </Show>
            </dl>
            <div class="mdetail-actions">
              <For each={shown()}>
                {(a, i) => (
                  <button type="button" class={i() === 0 ? "" : "secondary"} classList={{ "danger-text": !!a.danger }} disabled={a.disabled} onClick={() => a.run()}>
                    {a.label}
                  </button>
                )}
              </For>
            </div>
          </>
        );
      }}
    </Show>
  );

  const RowView = (p: { r: Row; i: number }) => {
    const r = () => p.r;
    const isFolderTab = () => section() === "folders";
    const lastWt = () => (isFolderTab() && r().kind !== "root" ? entryFor(r().path).lastWorktree : undefined);
    const displayPath = () => lastWt() ?? r().path;
    return (
      <div
        id={`mrow-${p.i}`}
        role="treeitem"
        aria-level={r().depth + 1}
        aria-expanded={canFold(r()) ? r().open : undefined}
        aria-selected={p.i === at()}
        aria-current={r().current ? "true" : undefined}
        class="mrow"
        classList={{
          on: p.i === at(),
          current: r().current,
          missing: r().missing,
          dim: r().kind === "submodule-missing",
          over: dragging() !== "" && dragging() !== r().path && !!r().registered,
          "has-path": isFolderTab(),
        }}
        style={{ "padding-left": `${6 + r().depth * 18}px` }}
        title={r().remote?.url ?? displayPath()}
        draggable={section() === "folders" && !!r().registered && settings.repoSort === "manual"}
        onDragStart={(e) => {
          setDragging(r().path);
          e.dataTransfer?.setData("text/plain", r().path);
        }}
        onDragEnd={() => setDragging("")}
        onDragOver={(e) => dragging() && r().registered && e.preventDefault()}
        onDrop={(e) => {
          e.preventDefault();
          if (r().registered) moveEntry(dragging(), r().path);
          setDragging("");
        }}
        onClick={() => (setAt(p.i), tree?.focus())}
        onDblClick={() => openRow(r())}
        onContextMenu={(e) => {
          e.preventDefault();
          setAt(p.i);
          menuFor(r(), e.clientX, e.clientY);
        }}
      >
        <span
          class="mrow-fold"
          aria-hidden="true"
          onClick={(e) => {
            if (!canFold(r())) return;
            e.stopPropagation();
            setAt(p.i);
            setOpen(r(), !r().open);
          }}
        >
          {loading().has(r().path) || scanning() === r().path ? "…" : canFold(r()) ? (r().open ? "▾" : "▸") : ""}
        </span>
        <span class={`mrow-icon k-${lastWt() ? "worktree" : r().kind}`} aria-hidden="true">
          <Icon name={lastWt() ? "branch" : KIND_ICON[r().kind]} size={14} />
        </span>
        <div class="mrow-body">
          <div class="mrow-top">
            <span class="mrow-name">
              {r().label}
              <Show when={lastWt()}>
                {(wt) => <span class="dim"> › {nameOf(wt())}</span>}
              </Show>
            </span>
            <span class="mrow-branch mono">{branchOf(r())}</span>
            <span class="spacer" />
            <span class="row-badges">
              <For each={rowBadges(r())}>
                {(b) => (
                  <span class={`rb${b.tone ? ` ${b.tone}` : ""}`} title={b.title}>
                    {b.text}
                  </span>
                )}
              </For>
            </span>
          </div>
          <Show when={isFolderTab()}>
            <ShortPath path={displayPath()} />
          </Show>
        </div>
        <button
          type="button"
          class="icon mrow-more"
          tabIndex={-1}
          title={t("manage.more")}
          aria-label={t("manage.more")}
          onClick={(e) => {
            e.stopPropagation();
            setAt(p.i);
            const box = e.currentTarget.getBoundingClientRect();
            menuFor(r(), box.left, box.bottom + 2);
          }}
        >
          <Icon name="more" size={14} />
        </button>
      </div>
    );
  };

  return (
    <div class="overlay manage-overlay" onClick={() => !cloning() && props.onClose()}>
      <div ref={(el) => ((dialog = el), modal(el))} class="dialog manage-window" role="dialog" aria-label={t("manage.title")} onClick={(e) => e.stopPropagation()} onKeyDown={onKey}>
        <header class="manage-head">
          <h2>{t("manage.title")}</h2>
          <button type="button" class="icon head-close" title={t("settings.close")} aria-label={t("settings.close")} disabled={cloning()} onClick={props.onClose}>
            ×
          </button>
        </header>
        <div class="manage-body">
          <nav class="manage-nav" role="tablist" aria-orientation="vertical" aria-label={t("manage.title")}>
            <For each={SECTIONS}>
              {(s) => (
                <button
                  type="button"
                  role="tab"
                  id={`manage-tab-${s.id}`}
                  aria-selected={section() === s.id}
                  aria-controls="manage-tree"
                  tabIndex={section() === s.id ? 0 : -1}
                  classList={{ on: section() === s.id }}
                  onClick={() => (setSection(s.id), tree?.focus())}
                  onKeyDown={(e) => {
                    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
                    e.preventDefault();
                    const order = SECTIONS.map((x) => x.id);
                    const step = e.key === "ArrowDown" ? 1 : order.length - 1;
                    const next = order[(order.indexOf(s.id) + step) % order.length];
                    setSection(next);
                    dialog.querySelector<HTMLElement>(`#manage-tab-${next}`)?.focus();
                  }}
                >
                  <Icon name={s.id === "current" ? "eye" : s.id === "remotes" ? "cloud" : "repo"} size={14} />
                  <span>{s.label()}</span>
                  <kbd class="manage-nav-key">{`${mac ? "⌘" : "Ctrl+"}${s.key}`}</kbd>
                </button>
              )}
            </For>
          </nav>
          <section class="manage-main" role="tabpanel" aria-labelledby={`manage-tab-${section()}`}>
            <Show when={section() === "current"}>
              <Show when={props.summary} fallback={<p class="dim manage-empty">{t("manage.nothingOpen")}</p>}>
                {(s) => (
                  <div class="manage-trail">
                    <span class="dim manage-group">{t("manage.location")}</span>
                    <For each={props.trail}>
                      {(step, i) => (
                        <>
                          <button type="button" class="secondary small-button" disabled={props.busy} title={step.path} onClick={() => props.onBack(i())}>
                            {step.name}
                          </button>
                          <span class="dim" aria-hidden="true">
                            ›
                          </span>
                        </>
                      )}
                    </For>
                    <span class="manage-crumb-here" title={s().path}>
                      {s().name}
                    </span>
                  </div>
                )}
              </Show>
            </Show>
            <Show when={section() === "remotes"}>
              <div class="manage-trail">
                <span class="dim manage-group">{t("manage.connectionsTitle")}</span>
                <span class="spacer" />
                <button type="button" class="secondary small-button" onClick={() => void loadConnections()}>
                  {t("manage.connectionReload")}
                </button>
              </div>
            </Show>
            <Show when={section() === "folders"}>
              <div class="manage-trail">
                <span class="dim manage-group">{t("manage.folders")}</span>
                <span class="spacer" />
                <label class="manage-sort">
                  <span class="dim">{t("manage.sort")}</span>
                  <select value={settings.repoSort} onChange={(e) => setSettings("repoSort", e.currentTarget.value as RepoSort)}>
                    <option value="manual">{t("manage.sortManual")}</option>
                    <option value="recent">{t("manage.sortRecent")}</option>
                    <option value="name">{t("manage.sortName")}</option>
                  </select>
                </label>
              </div>
            </Show>
            <Show when={section() === "current" && props.summary}>
              <div class="dim manage-group manage-group-row">{isFolder() ? t("manage.thisFolder") : t("manage.thisRepo")}</div>
            </Show>
            <div
              ref={tree}
              id="manage-tree"
              class="manage-tree"
              role="tree"
              tabIndex={0}
              aria-label={section() === "current" ? t("manage.current") : section() === "remotes" ? t("manage.connections") : t("manage.folders")}
              aria-activedescendant={at() >= 0 ? `mrow-${at()}` : undefined}
              onKeyDown={onTreeKey}
            >
              <For each={rows()}>{(r, i) => <RowView r={r} i={i()} />}</For>
              <Show when={section() === "folders" && rows().length === 0}>
                <div class="manage-empty">
                  <p class="dim">{t("manage.foldersEmpty")}</p>
                  <div class="row">
                    <button type="button" onClick={() => void addFolder()}>
                      {t("manage.addFolder")}
                    </button>
                    <button type="button" class="secondary" onClick={() => void addRoot()}>
                      {t("manage.addRoot")}
                    </button>
                    <button type="button" class="secondary" onClick={() => setSheet("clone")}>
                      {t("manage.clone")}
                    </button>
                  </div>
                </div>
              </Show>
              <Show when={section() === "remotes"}>
                <Show when={conns()} fallback={<p class="dim manage-none-inside">{t("manage.connectionsLoading")}</p>}>
                  <p class="dim manage-none-inside">{rows().length === 0 ? t("manage.connectionsEmpty") : t("manage.connectionsHelp")}</p>
                </Show>
              </Show>
              <Show when={section() === "current" && props.summary && rows().length === 1 && lists().has(here())}>
                <p class="dim manage-none-inside">{t("manage.noneInside")}</p>
              </Show>
            </div>
            <Show when={sheet()}>
              <div class="manage-sheet" role="group" aria-label={sheet() === "scan" ? t("manage.addRoot") : sheet() === "remote" ? t("manage.remotes") : t("manage.clone")}>
                <Show when={sheet() === "remote" && remoteSheet()}>
                  {(m) => (
                    <form
                      class="manage-remote-form"
                      onSubmit={(e) => {
                        e.preventDefault();
                        void submitRemote();
                      }}
                    >
                      <h3>
                        {m().mode === "add"
                          ? t("manage.remoteAdd").replace(/…$/, "")
                          : m().mode === "rename"
                            ? t("manage.remoteRename").replace(/…$/, "")
                            : m().mode === "edit"
                              ? t("manage.remoteEdit").replace(/…$/, "")
                              : m().mode === "auth"
                                ? t("manage.remoteAuthTitle", { name: m().remote!.name })
                                : t("manage.remoteRemoveTitle", { name: m().remote!.name })}
                        {m().mode === "edit" || m().mode === "rename" ? ` · ${m().remote!.name}` : ""}
                      </h3>
                      <Show when={m().mode === "add" || m().mode === "rename"}>
                        <label class="manage-field">
                          <span>{t("manage.remoteName")}</span>
                          <input
                            type="text"
                            value={rName()}
                            spellcheck={false}
                            autocomplete="off"
                            disabled={rWorking()}
                            ref={(el) => queueMicrotask(() => (m().mode === "rename" || !rName() ? el.focus() : undefined))}
                            onInput={(e) => setRName(e.currentTarget.value)}
                          />
                        </label>
                      </Show>
                      <Show when={m().mode === "add" || m().mode === "edit"}>
                        <label class="manage-field">
                          <span>{t("manage.remoteUrl")}</span>
                          <input
                            type="text"
                            value={rUrl()}
                            placeholder="https://example.com/team/project.git"
                            spellcheck={false}
                            autocomplete="off"
                            disabled={rWorking()}
                            ref={(el) => queueMicrotask(() => (m().mode === "edit" || rName() ? el.focus() : undefined))}
                            onInput={(e) => setRUrl(e.currentTarget.value)}
                          />
                        </label>
                      </Show>
                      <Show when={m().mode === "edit"}>
                        <label class="manage-check">
                          <input type="checkbox" checked={rPushOn()} disabled={rWorking()} onChange={(e) => setRPushOn(e.currentTarget.checked)} />
                          <span>{t("manage.remotePushSeparate")}</span>
                        </label>
                        <Show when={rPushOn()}>
                          <label class="manage-field">
                            <span>{t("manage.remotePushUrl")}</span>
                            <input type="text" value={rPushUrl()} spellcheck={false} autocomplete="off" disabled={rWorking()} onInput={(e) => setRPushUrl(e.currentTarget.value)} />
                          </label>
                        </Show>
                        <Show when={m().remote?.userInfo || rUrl().includes("***@") || rPushUrl().includes("***@")}>
                          <p class="dim">{t("manage.remoteMasked")}</p>
                        </Show>
                      </Show>
                      <Show when={m().mode === "add" && m().upstream}>
                        <p class="dim">{t("manage.remoteUpstreamHint")}</p>
                      </Show>
                      <Show when={m().mode === "add"}>
                        <label class="manage-check">
                          <input type="checkbox" checked={rFetchAfter()} disabled={rWorking()} onChange={(e) => setRFetchAfter(e.currentTarget.checked)} />
                          <span>{t("manage.remoteFetchAfter")}</span>
                        </label>
                      </Show>
                      <Show when={m().mode === "remove"}>
                        <p>{t("manage.remoteRemoveBody")}</p>
                        <Show when={m().remote!.branches > 0}>
                          <p>{t("manage.remoteRemoveBranches", { count: formatNumber(m().remote!.branches) })}</p>
                        </Show>
                        <Show when={m().remote!.tracking.length > 0}>
                          <p>{t("manage.remoteRemoveTracking", { names: m().remote!.tracking.join(", ") })}</p>
                        </Show>
                      </Show>
                      <Show when={m().mode === "auth"}>
                        <p>{t("manage.remoteAuthBody", { host: m().remote!.url.replace(/^https?:\/\/(?:[^@/]+@)?/, "").split("/")[0] })}</p>
                        <p>{t("manage.remoteAuthOthers")}</p>
                      </Show>
                      <Show when={m().mode !== "auth"}>
                        <p class="dim">{t("manage.remoteNoUndo")}</p>
                      </Show>
                      <div class="row manage-sheet-buttons">
                        <span class="spacer" />
                        <button
                          type="button"
                          class="secondary"
                          disabled={rWorking()}
                          ref={(el) => (m().mode === "remove" || m().mode === "auth") && queueMicrotask(() => el.focus())}
                          onClick={() => (setSheet(undefined), setRemoteSheet(undefined), tree?.focus())}
                        >
                          {t("remote.cancel")}
                        </button>
                        <button type="submit" classList={{ danger: m().mode === "remove" || m().mode === "auth" }} disabled={!remoteReady()}>
                          {m().mode === "add"
                            ? t("manage.remoteAddDo")
                            : m().mode === "rename"
                              ? t("manage.remoteRenameDo")
                              : m().mode === "edit"
                                ? t("manage.remoteSave")
                                : m().mode === "auth"
                                  ? t("manage.remoteAuthDo")
                                  : t("manage.remoteRemoveDo")}
                        </button>
                      </div>
                    </form>
                  )}
                </Show>
                <Show when={sheet() === "scan" && scan()}>
                  {(s) => (
                    <>
                      <h3>{t("manage.scanTitle", { path: s().path })}</h3>
                      <Show when={s().found.length > 0} fallback={<p class="dim">{t("manage.scanNone")}</p>}>
                        <p class="dim">{t("manage.foundCount", { count: formatNumber(s().found.length) })}</p>
                        <ul class="manage-scan-list">
                          <For each={s().found}>{(p) => <li class="mono">{p.startsWith(`${s().path}/`) ? p.slice(s().path.length + 1) : p}</li>}</For>
                        </ul>
                      </Show>
                      <div class="row manage-sheet-buttons">
                        <span class="spacer" />
                        <button type="button" class="secondary" onClick={() => setSheet(undefined)}>
                          {t("remote.cancel")}
                        </button>
                        <button type="button" ref={(el) => queueMicrotask(() => el.focus())} onClick={confirmRoot}>
                          {t("manage.registerRoot")}
                        </button>
                      </div>
                    </>
                  )}
                </Show>
                <Show when={sheet() === "clone"}>
                  <h3>{t("manage.clone")}</h3>
                  <label class="manage-field">
                    <span>{t("manage.cloneUrl")}</span>
                    <input
                      type="text"
                      value={cloneUrl()}
                      placeholder="https://example.com/team/project.git"
                      spellcheck={false}
                      disabled={cloning()}
                      ref={(el) => queueMicrotask(() => el.focus())}
                      onInput={(e) => setCloneUrl(e.currentTarget.value)}
                      onKeyDown={(e) => e.key === "Enter" && !composing(e) && void clone()}
                    />
                  </label>
                  <div class="manage-field">
                    <span>{t("manage.cloneWhere")}</span>
                    <span class="mono manage-field-value" title={cloneParent()}>
                      {cloneParent() || <span class="dim">{t("manage.cloneWhereNone")}</span>}
                    </span>
                    <button
                      type="button"
                      class="secondary"
                      disabled={cloning()}
                      onClick={async () => {
                        const picked = await askFolder(t("manage.folderPrompt"));
                        if (picked) setCloneParent(trimPath(picked));
                      }}
                    >
                      {t("app.browse")}
                    </button>
                  </div>
                  <p class="dim manage-clone-preview">{cloneParent() && cloneName() ? t("manage.clonePreview", { path: joinPath(cloneParent(), cloneName()) }) : " "}</p>
                  <div class="row manage-sheet-buttons">
                    <Show when={cloning()}>
                      <span class="dim">{t("repos.cloning")}</span>
                    </Show>
                    <span class="spacer" />
                    <Show
                      when={cloning()}
                      fallback={
                        <button type="button" class="secondary" onClick={() => setSheet(undefined)}>
                          {t("remote.cancel")}
                        </button>
                      }
                    >
                      <button type="button" class="secondary" onClick={() => void api.repoCloneCancel()}>
                        {t("manage.cloneStop")}
                      </button>
                    </Show>
                    <button type="button" disabled={cloning() || !cloneUrl().trim() || !cloneParent().trim()} onClick={() => void clone()}>
                      {t("manage.cloneAndOpen")}
                    </button>
                  </div>
                </Show>
              </div>
            </Show>
          </section>
          <aside class="manage-detail" aria-label={t("manage.detail")}>
            <Detail />
          </aside>
        </div>
        <footer class="manage-foot">
          <button type="button" class="secondary" aria-haspopup="menu" disabled={cloning()} onClick={addMenu}>
            <Icon name="plus" size={13} />
            {t("manage.add")}
          </button>
          <Show when={removed()}>
            {(r) => (
              <span class="manage-removed" role="status">
                {t("manage.removed", { name: r().name })}{" "}
                <button
                  type="button"
                  class="link"
                  onClick={() => {
                    r().undo();
                    setRemoved(undefined);
                    void loadBadges();
                  }}
                >
                  {t("manage.undo")}
                </button>
              </span>
            )}
          </Show>
          <span class="spacer" />
          <span class="dim manage-keys">{t("manage.keys", { up: keyOf("repoUp") })}</span>
        </footer>
        <Show when={menu()}>{(request) => <ContextMenu request={request()} onClose={() => (setMenu(undefined), tree?.focus())} />}</Show>
      </div>
    </div>
  );
}
