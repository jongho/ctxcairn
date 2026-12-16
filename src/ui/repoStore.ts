// What the Open and Manage windows share: the registered list and its helpers, the badges read for it, and what the
// repositories inside each folder were found to be.
//
// A repository and its worktrees are stored as one entry under the main worktree. Entries saved before that, for a
// linked worktree, are folded into their repository's entry when the badges show where they belong.

import { createSignal } from "solid-js";
import { api, isTauri, type NestedRepo, type RepoBadge, pickFolder } from "../api";
import { fold as foldText } from "../fold";
import { compareText, t } from "../i18n";
import { type RepoEntry, type RootEntry, setSettings, settings } from "../settings";

/// Counts as a match if the characters appear in order in the name. Higher scores for adjacent and earlier characters.
export function fuzzy(text: string, query: string): number {
  const hay = foldText(text);
  const needle = foldText(query);
  if (!needle) return 1;
  const at = hay.indexOf(needle);
  if (at >= 0) return 1000 - at;
  let score = 0;
  let from = 0;
  let run = 0;
  for (const ch of needle) {
    const found = hay.indexOf(ch, from);
    if (found < 0) return 0;
    run = found === from ? run + 1 : 0;
    score += 10 + run * 5 - Math.min(found - from, 9);
    from = found + 1;
  }
  return Math.max(1, score);
}

export const trimPath = (path: string) => path.replace(/[\\/]+$/, "");
export const nameOf = (path: string) => trimPath(path).split(/[\\/]/).pop() || path;
export const joinPath = (root: string, rel: string) => `${trimPath(root)}/${rel}`;

/// Long paths show only the last few segments. The end is what distinguishes them.
export const tail = (path: string) => {
  const parts = path.split(/[\\/]/).filter(Boolean);
  return parts.length > 4 ? `…/${parts.slice(-4, -1).join("/")}/${parts[parts.length - 1]}` : path;
};

const WSL_RE = /^(?:\\\\\?\\UNC\\|\\\\|\/\/)wsl(?:\.localhost|\$)(?:[\\/]([^\\/]+))?(?:[\\/](.*))?$/i;

/// Distribution name of a Windows WSL path (`\\wsl.localhost\Ubuntu\…` or `\\wsl$\Ubuntu\…`), or `null` otherwise.
export function wslDistro(path: string): string | null {
  const m = trimPath(path).match(WSL_RE);
  return m ? (m[1] ?? "") : null;
}

export const isWslPath = (path: string): boolean => wslDistro(path) !== null;

/// Splits a path into a shrinkable head and a kept tail so narrow rows elide the middle.
export function splitDisplayPath(path: string): { head: string; tail: string; full: string } {
  const raw = trimPath(path) || path;
  const wsl = raw.match(WSL_RE);
  let prefix = "";
  let sep = "/";
  let segs: string[] = [];

  if (wsl) {
    const distro = wsl[1] ?? "";
    const rest = (wsl[2] ?? "").replace(/\\/g, "/").replace(/^\/+/, "");
    prefix = distro ? `${distro}:/` : "/";
    segs = rest.split("/").filter(Boolean);
  } else {
    const clean = raw.startsWith("\\\\?\\UNC\\")
      ? `\\\\${raw.slice(8)}`
      : raw.startsWith("\\\\?\\")
        ? raw.slice(4)
        : raw;
    sep = clean.includes("\\") && !clean.includes("/") ? "\\" : "/";
    const drive = clean.match(/^([A-Za-z]:)(?:[\\/](.*))?$/);
    const unc = clean.match(/^(?:\\\\|\/\/)([^\\/]+)[\\/]([^\\/]+)(?:[\\/](.*))?$/);
    if (drive) {
      prefix = `${drive[1]}${sep}`;
      segs = (drive[2] ?? "").split(/[\\/]/).filter(Boolean);
    } else if (unc) {
      segs = (unc[3] ?? "").split(/[\\/]/).filter(Boolean);
      prefix = `${sep}${sep}${unc[1]}${sep}${unc[2]}${segs.length ? sep : ""}`;
    } else if (clean.startsWith("/") || clean.startsWith("\\")) {
      prefix = sep;
      segs = clean.slice(1).split(/[\\/]/).filter(Boolean);
    } else {
      segs = clean.split(/[\\/]/).filter(Boolean);
    }
  }

  const display = `${prefix}${segs.join(sep)}`;
  if (segs.length <= 1) return { head: "", tail: display, full: raw };
  if (segs.length === 2) return { head: `${prefix}${segs[0]}`, tail: `${sep}${segs[1]}`, full: raw };
  const two = `${sep}${segs.slice(-2).join(sep)}`;
  if (segs.length >= 4 && two.length <= 32) {
    return { head: `${prefix}${segs.slice(0, -2).join(sep)}`, tail: two, full: raw };
  }
  return { head: `${prefix}${segs.slice(0, -1).join(sep)}`, tail: `${sep}${segs[segs.length - 1]}`, full: raw };
}

export type EntryKind = "repo" | "folder";

export interface RowBadge {
  text: string;
  tone?: "accent" | "env" | "warn" | "danger";
  title?: string;
}

export function entryKind(entry: RepoEntry, badge?: RepoBadge): EntryKind {
  if (entry.kind === "folder" || badge?.folder) return "folder";
  return "repo";
}

export function entryKindLabel(kind: EntryKind): string {
  if (kind === "folder") return t("folder.badge");
  return t("repos.repoBadge");
}

export function wslBadge(path: string): RowBadge | undefined {
  const distro = wslDistro(path);
  if (distro === null) return undefined;
  return {
    text: t("repos.wsl"),
    tone: "env",
    title: distro ? `${t("repos.wsl")} (${distro})` : t("repos.wsl"),
  };
}

/// Badges shared between the Open and Manage (Folders) lists, most important first.
export function entryRowBadges(entry: RepoEntry, badge: RepoBadge | undefined, opts: { current: boolean; detailed?: boolean }): RowBadge[] {
  const out: RowBadge[] = [];
  if (opts.current) out.push({ text: t("repos.current"), tone: "accent" });
  const wsl = wslBadge(entry.path);
  if (wsl) out.push(wsl);
  out.push({ text: entryKindLabel(entryKind(entry, badge)) });
  if (!badge) return out;
  if (!badge.ok) {
    if (badge.problem === "missing") out.push({ text: t("repos.missing"), tone: "danger" });
    else if (badge.problem === "unsafe-repository")
      out.push({ text: t("repos.unsafe"), tone: "warn", title: t("repos.unsafeHint", { command: badge.fix ?? "" }) });
    else if (opts.detailed) out.push({ text: t("repos.unreadable"), tone: "danger", title: badge.detail ?? "" });
    return out;
  }
  if (opts.detailed && badge.bare) out.push({ text: t("worktree.bare") });
  if (badge.changes > 0) out.push({ text: t("nested.changes", { count: badge.changes }), tone: "warn" });
  if (opts.detailed && (badge.ahead > 0 || badge.behind > 0)) {
    out.push({ text: [badge.ahead > 0 ? `↑${badge.ahead}` : "", badge.behind > 0 ? `↓${badge.behind}` : ""].filter(Boolean).join(" ") });
  }
  return out;
}

/// Adds it if not in the list. Leaves it as is if already there.
export function registerRepo(path: string) {
  if (settings.repos.some((r) => r.path === path)) return;
  setSettings("repos", (list) => [...list, { path, name: nameOf(path), group: "", favorite: false }]);
}

export function touchRepo(path: string) {
  setSettings("recentRepos", (list) => [path, ...list.filter((p) => p !== path)].slice(0, 50));
}

/// Takes an entry off the list. Returns what puts it back where it was.
export function unregisterRepo(path: string): () => void {
  const at = settings.repos.findIndex((r) => r.path === path);
  if (at < 0) return () => {};
  const entry = { ...settings.repos[at] };
  setSettings("repos", (list) => list.filter((r) => r.path !== path));
  return () =>
    setSettings("repos", (list) => {
      if (list.some((r) => r.path === entry.path)) return list;
      const next = [...list];
      next.splice(Math.min(at, next.length), 0, entry);
      return next;
    });
}

/// Takes a parent folder off the list. Returns what puts it back where it was.
export function unregisterRoot(path: string): () => void {
  const at = settings.repoRoots.findIndex((r) => r.path === path);
  if (at < 0) return () => {};
  const entry = { ...settings.repoRoots[at], found: [...settings.repoRoots[at].found] };
  setSettings("repoRoots", (list) => list.filter((r) => r.path !== path));
  return () =>
    setSettings("repoRoots", (list) => {
      if (list.some((r) => r.path === entry.path)) return list;
      const next = [...list];
      next.splice(Math.min(at, next.length), 0, entry);
      return next;
    });
}

/// Registers a parent folder, or refreshes what was found in it.
export function saveRoot(path: string, found: string[]) {
  const entry: RootEntry = { path, found, scannedAt: Date.now() };
  if (settings.repoRoots.some((r) => r.path === path)) setSettings("repoRoots", (r) => r.path === path, entry);
  else setSettings("repoRoots", (list) => [...list, entry]);
}

/// Every repository a registered parent folder holds, so the list shows it there and not again on its own.
const underRoots = () => new Set(settings.repoRoots.flatMap((r) => r.found));

/// Registered entries that aren't under a parent folder, in the chosen order.
export function topEntries(sort = settings.repoSort): RepoEntry[] {
  const held = underRoots();
  const list = settings.repos.filter((r) => !held.has(r.path));
  if (sort === "name") return [...list].sort((a, b) => compareText(a.name, b.name));
  if (sort === "recent") {
    const rank = (p: string) => {
      const i = settings.recentRepos.indexOf(p);
      return i < 0 ? Number.MAX_SAFE_INTEGER : i;
    };
    return [...list].sort((a, b) => rank(a.path) - rank(b.path));
  }
  return list;
}

/// The entry for a path, registered or found under a parent folder. One found there has no entry until it is opened.
export const entryFor = (path: string): RepoEntry =>
  settings.repos.find((r) => r.path === path) ?? { path, name: nameOf(path), group: "", favorite: false };

/// Moves `from` to `to`'s place among the entries shown: dragged down, it goes after `to`; dragged up, before it.
export function moveEntry(from: string, to: string) {
  if (from === to) return;
  setSettings("repos", (list) => {
    const moving = list.find((r) => r.path === from);
    if (!moving || !list.some((r) => r.path === to)) return list;
    const down = list.indexOf(moving) < list.findIndex((r) => r.path === to);
    const rest = list.filter((r) => r.path !== from);
    rest.splice(rest.findIndex((r) => r.path === to) + (down ? 1 : 0), 0, moving);
    return rest;
  });
}

/// Moves entries saved for linked worktrees into their main worktree's entry. The recent list names the main entry
/// instead, so nothing points at the folded ones. Returns the main entries it had to create, which have no badge yet.
function foldLinked(linked: RepoBadge[]): string[] {
  const created: string[] = [];
  setSettings("repos", (list) => {
    const out = [...list];
    for (const b of linked) {
      const at = out.findIndex((r) => r.path === b.path);
      if (at < 0 || !b.main) continue;
      const entry = out[at];
      out.splice(at, 1);
      if (!out.some((r) => r.path === b.main)) {
        out.splice(at, 0, { ...entry, path: b.main, name: nameOf(b.main), lastWorktree: undefined });
        created.push(b.main);
      }
    }
    return out;
  });
  const mainOf = new Map(linked.filter((b) => b.main).map((b) => [b.path, b.main!]));
  setSettings("recentRepos", (list) => [...new Set(list.map((p) => mainOf.get(p) ?? p))]);
  return created;
}

/// Badges of the entries, by path, kept while the app runs so a window opened again shows the last ones at once.
const [badges, setBadges] = createSignal<Record<string, RepoBadge>>({});
export { badges };

/// Counts reads of the badges per window, so an older read answering late doesn't replace a newer one of the same window.
const badgeSeq = { open: 0, manage: 0 };

/// Reads the badges of what a window lists: the Open window's recent entries, or the Manage window's registered and
/// parent-folder entries. Each window reads only its own, so a long recent list (or slow WSL and network folders in
/// it) doesn't hold up the other window's badges.
export async function loadBadges(scope: "open" | "manage" = "manage") {
  const paths =
    scope === "open"
      ? [...new Set(settings.recentRepos)]
      : [...new Set([...settings.repos.map((r) => r.path), ...settings.repoRoots.flatMap((r) => r.found)])];
  if (paths.length === 0) return;
  const seq = ++badgeSeq[scope];
  try {
    const list = await api.repoBadges(paths);
    if (seq !== badgeSeq[scope]) return;
    setBadges((now) => ({ ...now, ...Object.fromEntries(list.map((b) => [b.path, b])) }));
    if (scope === "open") return;
    const linked = list.filter((b) => b.main && settings.repos.some((r) => r.path === b.path));
    const created = linked.length ? foldLinked(linked) : [];
    if (created.length) {
      const more = await api.repoBadges(created);
      if (seq !== badgeSeq[scope]) return;
      setBadges((now) => ({ ...now, ...Object.fromEntries(more.map((b) => [b.path, b])) }));
    }
  } catch (e) {
    console.error("repo_badges", e);
  }
}

/// One step of the way into repositories inside others, outermost first.
export interface TreeStep {
  path: string;
  name: string;
}

export type NestedKindShown = Exclude<NestedRepo["kind"], "worktree">;

/// What a folder holds, as the Manage window shows it under that folder.
export interface NestedChild {
  rel: string;
  kind: NestedKindShown;
  ignored: boolean;
}

/// Repositories inside each folder looked at, by absolute path, for as long as the app runs.
export const knownNested = new Map<string, NestedChild[]>();

/// Keeps what the open repository listed inside it, so the Manage window shows it after going elsewhere.
export function rememberNested(path: string, list: NestedRepo[]) {
  knownNested.set(
    trimPath(path),
    list
      .filter((n) => n.kind !== "worktree")
      .map((n) => ({ rel: n.path, kind: n.kind as NestedKindShown, ignored: n.ignored })),
  );
}

/// Asks for a folder: the system's folder window in the app, a typed path in a browser (the dev bridge).
export async function askFolder(prompt: string): Promise<string | null> {
  if (isTauri) return pickFolder();
  return window.prompt(prompt)?.trim() || null;
}
