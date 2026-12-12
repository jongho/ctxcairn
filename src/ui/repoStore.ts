// What the Open and Manage windows share: the registered list and its helpers, the badges read for it, and what the
// repositories inside each folder were found to be.
//
// A repository and its worktrees are stored as one entry under the main worktree. Entries saved before that, for a
// linked worktree, are folded into their repository's entry when the badges show where they belong.

import { createSignal } from "solid-js";
import { api, isTauri, type NestedRepo, type RepoBadge, pickFolder } from "../api";
import { fold as foldText } from "../fold";
import { compareText } from "../i18n";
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

/// Counts reads of the badges, so an older read answering late doesn't replace a newer.
let badgeSeq = 0;

/// Reads the badges of the registered entries and of what the parent folders hold.
export async function loadBadges() {
  const paths = [...new Set([...settings.repos.map((r) => r.path), ...settings.repoRoots.flatMap((r) => r.found)])];
  if (paths.length === 0) return;
  const seq = ++badgeSeq;
  try {
    const list = await api.repoBadges(paths);
    if (seq !== badgeSeq) return;
    setBadges((now) => ({ ...now, ...Object.fromEntries(list.map((b) => [b.path, b])) }));
    const linked = list.filter((b) => b.main && settings.repos.some((r) => r.path === b.path));
    const created = linked.length ? foldLinked(linked) : [];
    if (created.length) {
      const more = await api.repoBadges(created);
      if (seq !== badgeSeq) return;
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
