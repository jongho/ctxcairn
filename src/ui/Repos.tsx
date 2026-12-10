// Repository list and quick-switch window. Repositories are listed at level 1 (by group, or narrowed by query),
// and linked worktrees of the open repository appear directly beneath it as indented level-2 tree rows.
// Badges (branch, change count, ahead/behind) are read once without sessions when the window opens.
//
// A repository and its worktrees are stored as one entry under the main worktree. Entries saved before that, for a
// linked worktree, are folded into their repository's entry when the badges show where they belong.

import { composing } from "../ime";
import { fold as foldText } from "../fold";
import { createEffect, createMemo, createSignal, For, Match, onCleanup, onMount, Show, Switch, untrack } from "solid-js";
import { api, isTauri, pickFolder, type RepoBadge, type WorktreeInfo } from "../api";
import { compareText, t } from "../i18n";
import { copyText } from "./ContextMenu";
import Icon from "./Icon";
import { type RepoEntry, setSettings, settings } from "../settings";
import { shortcutKey } from "../shortcuts";
import { followCursor } from "./followCursor";
import { modal } from "./dialogFocus";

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

/// Long paths show only the last few segments. The end is what distinguishes them.
const tail = (path: string) => {
  const parts = path.split(/[\\/]/).filter(Boolean);
  return parts.length > 4 ? `…/${parts.slice(-4, -1).join("/")}` : path;
};

const nameOf = (path: string) => path.replace(/[\\/]+$/, "").split(/[\\/]/).pop() || path;

/// Adds it if not in the list. Leaves it as is if already there.
export function registerRepo(path: string) {
  if (settings.repos.some((r) => r.path === path)) return;
  setSettings("repos", (list) => [...list, { path, name: nameOf(path), group: "", favorite: false }]);
}

export function touchRepo(path: string) {
  setSettings("recentRepos", (list) => [path, ...list.filter((p) => p !== path)].slice(0, 50));
}

/// Moves entries saved for linked worktrees into their main worktree's entry. The main entry keeps its own group
/// unless it has none; if it didn't exist, it takes the linked entry's place and group. The recent list names the
/// main entry instead, so nothing points at the folded ones. Returns the main entries it had to create, which have
/// no badge yet.
function fold(linked: RepoBadge[]): string[] {
  const created: string[] = [];
  setSettings("repos", (list) => {
    let out = [...list];
    for (const b of linked) {
      const at = out.findIndex((r) => r.path === b.path);
      if (at < 0 || !b.main) continue;
      const entry = out[at];
      const main = out.find((r) => r.path === b.main);
      out.splice(at, 1);
      if (!main) {
        out.splice(at, 0, { path: b.main, name: nameOf(b.main), group: entry.group, favorite: false });
        created.push(b.main);
      } else {
        const merged = { ...main, group: main.group || entry.group };
        out = out.map((r) => (r === main ? merged : r));
      }
    }
    return out;
  });
  const mainOf = new Map(linked.filter((b) => b.main).map((b) => [b.path, b.main!]));
  setSettings("recentRepos", (list) => [...new Set(list.map((p) => mainOf.get(p) ?? p))]);
  return created;
}

type NavItem =
  | { key: string; kind: "repo"; repo: RepoEntry }
  | { key: string; kind: "worktree"; wt: WorktreeInfo };

export default function Repos(props: {
  /** The open worktree. */
  current?: string;
  /** The open repository's entry: its main worktree. */
  home?: string;
  /** The open repository's worktrees. */
  worktrees: WorktreeInfo[];
  /** Opens an entry. The caller goes to the worktree it remembers, if any. */
  onOpen: (path: string) => void;
  onOpenWorktree: (path: string) => void;
  onNewWorktree?: () => void;
  /** Offers to make a listed folder (not a repository) one. */
  onInit: (path: string) => void;
  onNewFolder: () => void;
  onClose: () => void;
  onError: (e: unknown) => void;
  /** Whether it is cloning or scanning: closing then waits, as with its own keys. */
  onBusy?: (busy: boolean) => void;
}) {
  const [query, setQuery] = createSignal("");
  const [badges, setBadges] = createSignal<Record<string, RepoBadge>>({});
  // The entry whose `safe.directory` command was just copied.
  const [copied, setCopied] = createSignal("");
  // -1 means no keyboard focus highlight until the user navigates with arrow keys or types a search query.
  const [at, setAt] = createSignal(-1);
  let dialogBox: HTMLDivElement | undefined;
  followCursor(at, () => dialogBox, ".at");
  const [adding, setAdding] = createSignal("");
  const [cloneUrl, setCloneUrl] = createSignal("");
  const [busy, setBusy] = createSignal("");
  const [note, setNote] = createSignal("");
  const [editing, setEditing] = createSignal("");
  const [dragging, setDragging] = createSignal("");
  let box!: HTMLInputElement;

  /// Counts reads of the badges, so an older read answering late doesn't replace a newer.
  let badgeSeq = 0;
  async function loadBadges() {
    const paths = settings.repos.map((r) => r.path);
    if (paths.length === 0) return;
    const seq = ++badgeSeq;
    try {
      const list = await api.repoBadges(paths);
      if (seq !== badgeSeq) return;
      setBadges(Object.fromEntries(list.map((b) => [b.path, b])));
      const linked = list.filter((b) => b.main);
      const created = linked.length ? fold(linked) : [];
      // Badges are keyed by path, so an entry made by folding has none until it is read.
      if (created.length) {
        const more = await api.repoBadges(created);
        if (seq !== badgeSeq) return;
        setBadges((now) => ({ ...now, ...Object.fromEntries(more.map((b) => [b.path, b])) }));
      }
    } catch (e) {
      console.error("repo_badges", e);
    }
  }

  onMount(() => {
    box.focus();
    void loadBadges();
  });

  const homePath = () => props.home ?? props.current;
  const mainWorktree = createMemo(() => props.worktrees.find((w) => w.main));
  const currentWorktree = createMemo(() => props.worktrees.find((w) => w.current));

  /// Child worktrees displayed as indented tree rows beneath the open repository.
  /// For a normal repository, the main worktree is the parent row itself, so only linked worktrees appear below it.
  /// For a bare repository, every non-bare worktree appears below the bare parent row.
  const childWorktrees = createMemo(() => {
    if (props.worktrees.length === 0) return [];
    const bare = mainWorktree()?.bare;
    return props.worktrees.filter((w) => (bare ? !w.bare : !w.main));
  });

  const repoMatchScore = (r: RepoEntry, q: string) =>
    Math.max(
      fuzzy(r.name, q),
      r.path.toLowerCase().includes(q.toLowerCase()) ? 50 : 0,
      r.group.toLowerCase().includes(q.toLowerCase()) ? 60 : 0,
    );

  const worktreeMatchScore = (w: WorktreeInfo, q: string) =>
    Math.max(
      fuzzy(w.name, q),
      (w.branch ?? "").toLowerCase().includes(q.toLowerCase()) ? 80 : 0,
      w.path.toLowerCase().includes(q.toLowerCase()) ? 50 : 0,
    );

  /// Linked worktrees shown under a given repository row, narrowed by the query when searching.
  const childrenOf = (repo: RepoEntry): WorktreeInfo[] => {
    if (repo.path !== homePath()) return [];
    const list = childWorktrees();
    if (list.length === 0) return [];
    const q = query().trim();
    if (!q) return list;
    const matched = list.filter((w) => worktreeMatchScore(w, q) > 0);
    return matched.length > 0 ? matched : list;
  };

  /// While searching, matches by score then recency (including repositories whose linked worktrees match);
  /// otherwise grouped alphabetically with ungrouped entries last.
  const sections = createMemo<{ title: string; items: RepoEntry[] }[]>(() => {
    const q = query().trim();
    const repos = settings.repos;
    const recent = (p: string) => {
      const i = settings.recentRepos.indexOf(p);
      return i < 0 ? 999 : i;
    };
    if (q) {
      const scored = repos
        .map((r) => {
          let score = repoMatchScore(r, q);
          if (r.path === homePath()) {
            for (const w of childWorktrees()) {
              score = Math.max(score, worktreeMatchScore(w, q));
            }
          }
          return { r, score };
        })
        .filter((x) => x.score > 0)
        .sort((a, b) => b.score - a.score || recent(a.r.path) - recent(b.r.path));
      return [{ title: "", items: scored.map((x) => x.r) }];
    }
    const groups = new Map<string, RepoEntry[]>();
    for (const r of repos) {
      const list = groups.get(r.group) ?? [];
      list.push(r);
      groups.set(r.group, list);
    }
    const out: { title: string; items: RepoEntry[] }[] = [];
    // Ungrouped entries go last.
    for (const [group, items] of [...groups].sort((a, b) => (a[0] === "" ? 1 : b[0] === "" ? -1 : compareText(a[0], b[0])))) {
      out.push({ title: group || (out.length ? t("repos.ungrouped") : ""), items });
    }
    return out;
  });

  /// Flat list of all visible rows (repositories and indented worktree children) in display order for keyboard navigation.
  const navItems = createMemo<NavItem[]>(() => {
    const out: NavItem[] = [];
    for (const section of sections()) {
      for (const repo of section.items) {
        out.push({ key: `repo:${repo.path}`, kind: "repo", repo });
        for (const wt of childrenOf(repo)) {
          out.push({ key: `wt:${wt.path}`, kind: "worktree", wt });
        }
      }
    }
    return out;
  });

  const firstDirectMatch = (q: string): number => {
    const items = navItems();
    if (!q || items.length === 0) return -1;
    const direct = items.findIndex((item) =>
      item.kind === "repo" ? repoMatchScore(item.repo, q) > 0 : worktreeMatchScore(item.wt, q) > 0,
    );
    return direct >= 0 ? direct : 0;
  };

  /// Where opening a non-active repository entry goes: the worktree it was last left in.
  const target = (repo: RepoEntry) => repo.lastWorktree ?? repo.path;

  function activate(item: NavItem) {
    // While cloning or scanning, opening another repository would close the list and with it the Cancel button.
    if (busy()) return;
    if (item.kind === "worktree") {
      if (item.wt.current) props.onClose();
      else if (!item.wt.prunable && !item.wt.bare) props.onOpenWorktree(item.wt.path);
      return;
    }
    const repo = item.repo;
    if (homePath() === repo.path) {
      const main = mainWorktree();
      if (main?.bare) return;
      if (props.current === repo.path || main?.current) props.onClose();
      else if (!main?.prunable) props.onOpenWorktree(main?.path ?? repo.path);
      return;
    }
    props.onOpen(target(repo));
  }

  /// Display name of the currently open repository (for the status bar at the top of the dialog).
  const openRepoName = () => {
    const p = homePath();
    if (!p) return "";
    return settings.repos.find((r) => r.path === p)?.name ?? nameOf(p);
  };

  const openBranch = () => {
    const cur = currentWorktree();
    if (cur) return cur.branch ?? cur.head?.slice(0, 8) ?? "";
    const b = homePath() ? badges()[homePath()!] : undefined;
    return b?.ok ? b.branch || b.head : "";
  };

  /// The group button of an entry, or its name box while being changed.
  const groupControl = (repo: RepoEntry) => (
    <Show
      when={editing() === repo.path}
      fallback={
        <button
          type="button"
          class="repo-group"
          title={t("repos.setGroup")}
          onClick={(e) => {
            e.stopPropagation();
            setEditing(repo.path);
          }}
        >
          {repo.group || t("repos.noGroup")}
        </button>
      }
    >
      <input
        class="small repo-group-input"
        type="text"
        value={repo.group}
        placeholder={t("repos.groupName")}
        ref={(el) => queueMicrotask(() => el.focus())}
        onClick={(e) => e.stopPropagation()}
        onKeyDown={(e) => {
          e.stopPropagation();
          if (e.key === "Enter" && !composing(e)) {
            update(repo.path, { group: e.currentTarget.value.trim() });
            setEditing("");
          } else if (e.key === "Escape") setEditing("");
        }}
        onBlur={(e) => {
          update(repo.path, { group: e.currentTarget.value.trim() });
          setEditing("");
        }}
      />
    </Show>
  );

  const update = (path: string, patch: Partial<RepoEntry>) =>
    setSettings("repos", (r) => r.path === path, patch);
  const remove = (path: string) => setSettings("repos", (list) => list.filter((r) => r.path !== path));

  /// Moves `from` to `to`'s position: dragged down, it goes after `to`; dragged up, before it — so it can reach the
  /// row just below and the last place. If the groups differ, it joins that group.
  function move(from: string, to: string) {
    if (from === to) return;
    setSettings("repos", (list) => {
      const moving = list.find((r) => r.path === from);
      const dest = list.find((r) => r.path === to);
      if (!moving || !dest) return list;
      // Up or down as seen on screen: groups are shown in their own order, not the list's.
      const shown = untrack(sections).flatMap((section) => section.items.map((r) => r.path));
      const [a, b] = [shown.indexOf(from), shown.indexOf(to)];
      const down = a >= 0 && b >= 0 ? a < b : list.indexOf(moving) < list.indexOf(dest);
      const rest = list.filter((r) => r.path !== from);
      const index = rest.findIndex((r) => r.path === to) + (down ? 1 : 0);
      rest.splice(index, 0, { ...moving, group: dest.group });
      return rest;
    });
  }

  async function add(path: string) {
    const dest = path.trim();
    if (!dest) return;
    setBusy("add");
    try {
      // Open it to confirm it's a repository, and register it by its working-folder path (a subfolder works too).
      props.onOpen(dest);
      setAdding("");
    } finally {
      setBusy("");
    }
  }

  async function scan(dir: string) {
    const dest = dir.trim();
    if (!dest) return;
    setBusy("scan");
    setNote("");
    try {
      const found = await api.repoScan(dest);
      const fresh = found.filter((p) => !settings.repos.some((r) => r.path === p));
      // Use the scanned folder's name as the group, so things added together are easy to spot.
      const group = nameOf(dest);
      setSettings("repos", (list) => [...list, ...fresh.map((p) => ({ path: p, name: nameOf(p), group, favorite: false }))]);
      setNote(t("repos.scanned", { found: found.length, added: fresh.length }));
      void loadBadges();
    } catch (e) {
      props.onError(e);
    } finally {
      setBusy("");
    }
  }

  async function clone() {
    const url = cloneUrl().trim();
    const dir = adding().trim();
    if (!url || !dir) return setNote(t("repos.cloneNeeds"));
    setBusy("clone");
    setNote(t("repos.cloning"));
    try {
      const path = await api.repoClone(url, dir);
      setCloneUrl("");
      setNote("");
      props.onOpen(path);
    } catch (e) {
      setNote("");
      props.onError(e);
    } finally {
      setBusy("");
    }
  }

  function onKey(e: KeyboardEvent) {
    const list = navItems();
    if (e.key === "ArrowDown") {
      if (list.length > 0) setAt((i) => Math.min(list.length - 1, i + 1));
    } else if (e.key === "ArrowUp") {
      if (list.length > 0) setAt((i) => (i <= 0 ? 0 : i - 1));
    } else if (e.key === "Enter" && !composing(e)) {
      const pick = at() >= 0 ? list[at()] : query().trim() ? list[firstDirectMatch(query().trim())] : undefined;
      if (pick) activate(pick);
    } else return;
    e.preventDefault();
  }

  const isToggleKey = (e: KeyboardEvent) => {
    const mod = e.metaKey || e.ctrlKey;
    const key = shortcutKey(e);
    return mod && !e.shiftKey && !e.altKey && (key === "o" || (key === "p" && settings.mode === "git"));
  };

  // Swapping Clone -> Cancel or disabling Scan/Add drops focus to document.body; keep it inside the dialog so Escape
  // and Ctrl/⌘ O still reach this dialog's busy guard without stealing focus from a dialog stacked above it.
  createEffect(() => props.onBusy?.(!!busy()));
  onCleanup(() => props.onBusy?.(false));
  createEffect(() => {
    busy();
    queueMicrotask(() => {
      const now = document.activeElement;
      if (dialogBox?.isConnected && (!now || now === document.body)) dialogBox.focus({ preventScroll: true });
    });
  });

  return (
    <div class="overlay" onClick={() => !busy() && props.onClose()}>
      <div
        ref={(e) => ((dialogBox = e), modal(e))}
        class="dialog repos"
        role="dialog"
        aria-label={t("repos.title")}
        onClick={(e) => e.stopPropagation()}
        onKeyDown={(e) => {
          if (e.key === "Escape" || isToggleKey(e)) {
            e.preventDefault();
            e.stopPropagation();
            if (!busy()) props.onClose();
          }
        }}
      >
        <input
          ref={box}
          class="repos-search"
          type="text"
          placeholder={t("repos.search")}
          value={query()}
          onInput={(e) => {
            const v = e.currentTarget.value;
            setQuery(v);
            setAt(v.trim() ? firstDirectMatch(v.trim()) : -1);
          }}
          onKeyDown={onKey}
          spellcheck={false}
        />
        <Show when={props.current}>
          {(curPath) => {
            const curWt = () => currentWorktree();
            const isLinked = () => !!curWt() && !curWt()!.main;
            return (
              <div class="repos-current-bar">
                <div class="repos-current-info">
                  <span class="repo-current-pill">{t("repos.current")}</span>
                  <span class="repos-current-repo">
                    <Icon name="repo" size={13} />
                    <span>{openRepoName()}</span>
                  </span>
                  <Show
                    when={isLinked()}
                    fallback={
                      <>
                        <Show when={childWorktrees().length > 0 && !curWt()?.bare}>
                          <span class="repo-main-tag">{t("worktree.main")}</span>
                        </Show>
                        <Show when={curWt()?.bare}>
                          <span class="dim">{t("worktree.bare")}</span>
                        </Show>
                      </>
                    }
                  >
                    <span class="repos-current-sep dim" aria-hidden="true">
                      ›
                    </span>
                    <span class="repos-current-wt">
                      <Icon name="branch" size={13} />
                      <span>{curWt()!.name}</span>
                    </span>
                    <span class="repo-wt-tag">{t("repos.worktreeTag")}</span>
                  </Show>
                  <Show when={openBranch()}>
                    {(br) => <span class="repo-branch">{br()}</span>}
                  </Show>
                  <span class="repo-path dim" title={curPath()}>
                    {tail(curPath())}
                  </span>
                </div>
                <Show when={props.onNewWorktree}>
                  {(create) => (
                    <button type="button" class="small-button repos-new-wt" disabled={!!busy()} onClick={() => create()()}>
                      {t("worktree.new")}
                    </button>
                  )}
                </Show>
              </div>
            );
          }}
        </Show>
        <div class="repos-list">
          <Show when={navItems().length > 0} fallback={<p class="dim repos-empty">{settings.repos.length ? t("repos.noMatch") : t("repos.empty")}</p>}>
            <For each={sections()}>
              {(section) => (
                <>
                  <Show when={section.title}>
                    <h3>{section.title}</h3>
                  </Show>
                  <For each={section.items}>
                    {(repo) => {
                      const badge = () => badges()[repo.path];
                      const isOpenRepo = () => homePath() === repo.path;
                      const kids = () => childrenOf(repo);
                      const isMainCurrent = () =>
                        isOpenRepo() && (mainWorktree() ? mainWorktree()!.current : props.current === repo.path);
                      const hasActiveChild = () => isOpenRepo() && !isMainCurrent() && !!currentWorktree();
                      const isBare = () => (isOpenRepo() && mainWorktree()?.bare) || badge()?.bare;
                      const rowKey = `repo:${repo.path}`;
                      return (
                        <div class="repo-entry" classList={{ "has-children": kids().length > 0 }}>
                          <div
                            class="repo-row is-repo"
                            classList={{
                              at: at() >= 0 && navItems()[at()]?.key === rowKey,
                              current: isMainCurrent(),
                              "has-active-child": hasActiveChild(),
                              missing: badge()?.problem === "missing",
                              over: dragging() !== "" && dragging() !== repo.path,
                            }}
                            draggable={!query()}
                            onDragStart={(e) => {
                              setDragging(repo.path);
                              e.dataTransfer?.setData("text/plain", repo.path);
                            }}
                            onDragEnd={() => setDragging("")}
                            onDragOver={(e) => dragging() && e.preventDefault()}
                            onDrop={(e) => {
                              e.preventDefault();
                              move(dragging(), repo.path);
                              setDragging("");
                            }}
                            onClick={() => activate({ key: rowKey, kind: "repo", repo })}
                          >
                            <span class="repo-icon" aria-hidden="true">
                              <Icon name="repo" size={14} />
                            </span>
                            <span class="repo-name-cell">
                              <span class="repo-name">{repo.name}</span>
                              <Show when={isOpenRepo() && childWorktrees().length > 0 && !isBare()}>
                                <span class="repo-main-tag">{t("worktree.main")}</span>
                              </Show>
                              <Show when={isMainCurrent()}>
                                <span class="repo-current-pill">{t("repos.current")}</span>
                              </Show>
                            </span>
                            <span class="repo-path dim" title={repo.path}>
                              {tail(repo.path)}
                            </span>
                            <span class="repo-badge">
                              <Show when={badge()} fallback={<span class="dim">…</span>}>
                                {(b) => (
                                  <Show
                                    when={b().ok}
                                    fallback={
                                      <Switch
                                        fallback={
                                          <span class="repo-gone" title={b().detail ?? ""}>
                                            {t("repos.unreadable")}
                                          </span>
                                        }
                                      >
                                        <Match when={b().problem === "missing"}>
                                          <span class="repo-gone">{t("repos.missing")}</span>
                                        </Match>
                                        {/* git won't trust a folder someone else owns. Trusting it is the user's call, so
                                            the command git suggests is only offered for copying. */}
                                        <Match when={b().problem === "unsafe-repository"}>
                                          <span class="repo-gone" title={t("repos.unsafeHint", { command: b().fix ?? "" })}>
                                            {t("repos.unsafe")}
                                          </span>
                                          <Show when={b().fix}>
                                            {(fix) => (
                                              <button
                                                type="button"
                                                class="repo-group"
                                                title={fix()}
                                                onClick={(e) => {
                                                  e.stopPropagation();
                                                  copyText(fix());
                                                  setCopied(repo.path);
                                                }}
                                              >
                                                {copied() === repo.path ? t("repos.copied") : t("repos.copyFix")}
                                              </button>
                                            )}
                                          </Show>
                                        </Match>
                                      </Switch>
                                    }
                                  >
                                    <Show
                                      when={!b().folder}
                                      fallback={
                                        <>
                                          <span class="dim">{t("folder.badge")}</span>
                                          <button
                                            type="button"
                                            class="repo-group"
                                            disabled={!!busy()}
                                            onClick={(e) => {
                                              e.stopPropagation();
                                              props.onInit(repo.path);
                                            }}
                                          >
                                            {t("norepo.init")}
                                          </button>
                                        </>
                                      }
                                    >
                                      <span class="repo-branch">{b().branch || b().head}</span>
                                    </Show>
                                    <Show when={b().bare}>
                                      <span class="dim">{t("worktree.bare")}</span>
                                    </Show>
                                    <Show when={b().changes > 0}>
                                      <span class="repo-changes" title={t("repos.changes", { count: b().changes })}>
                                        ●{b().changes}
                                      </span>
                                    </Show>
                                    <Show when={b().ahead > 0}>
                                      <span>↑{b().ahead}</span>
                                    </Show>
                                    <Show when={b().behind > 0}>
                                      <span>↓{b().behind}</span>
                                    </Show>
                                  </Show>
                                )}
                              </Show>
                            </span>
                            {groupControl(repo)}
                            <button
                              type="button"
                              class="repo-remove"
                              disabled={!!busy()}
                              title={t("repos.remove")}
                              aria-label={t("repos.remove")}
                              onClick={(e) => {
                                e.stopPropagation();
                                remove(repo.path);
                              }}
                            >
                              ×
                            </button>
                          </div>
                          <Show when={kids().length > 0}>
                            <div class="repo-children">
                              <For each={kids()}>
                                {(wt) => {
                                  const wtKey = `wt:${wt.path}`;
                                  return (
                                    <div
                                      class="repo-row is-worktree"
                                      classList={{
                                        at: at() >= 0 && navItems()[at()]?.key === wtKey,
                                        current: wt.current,
                                        missing: wt.prunable,
                                      }}
                                      title={wt.path}
                                      onClick={() => activate({ key: wtKey, kind: "worktree", wt })}
                                    >
                                      <span class="repo-icon wt-icon" aria-hidden="true">
                                        <Icon name="branch" size={13} />
                                      </span>
                                      <span class="repo-name-cell">
                                        <span class="repo-name">{wt.name}</span>
                                        <span class="repo-wt-tag">{t("repos.worktreeTag")}</span>
                                        <Show when={wt.current}>
                                          <span class="repo-current-pill">{t("repos.current")}</span>
                                        </Show>
                                        <Show when={wt.locked != null}>
                                          <span
                                            class="dim repo-lock"
                                            title={wt.locked ? t("worktree.lockedWhy", { reason: wt.locked }) : t("worktree.locked")}
                                          >
                                            <Icon name="auth" size={11} />
                                          </span>
                                        </Show>
                                      </span>
                                      <span class="repo-path dim" title={wt.path}>
                                        {tail(wt.path)}
                                      </span>
                                      <span class="repo-badge">
                                        <Show
                                          when={!wt.prunable}
                                          fallback={<span class="repo-gone">{t("repos.missing")}</span>}
                                        >
                                          <span class="repo-branch">{wt.branch ?? wt.head?.slice(0, 8) ?? ""}</span>
                                          <Show when={(wt.changes ?? 0) > 0}>
                                            <span class="repo-changes" title={t("repos.changes", { count: wt.changes ?? 0 })}>
                                              ●{wt.changes}
                                            </span>
                                          </Show>
                                        </Show>
                                      </span>
                                    </div>
                                  );
                                }}
                              </For>
                            </div>
                          </Show>
                        </div>
                      );
                    }}
                  </For>
                </>
              )}
            </For>
          </Show>
        </div>
        <div class="repos-add">
          <input
            class="repos-path"
            type="text"
            placeholder={t("repos.pathPlaceholder")}
            value={adding()}
            onInput={(e) => setAdding(e.currentTarget.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !composing(e) && !busy() && adding().trim()) void add(adding());
              if (e.key !== "Escape" && !isToggleKey(e)) e.stopPropagation();
            }}
            spellcheck={false}
          />
          <Show when={isTauri}>
            <button type="button" class="secondary" disabled={!!busy()} onClick={async () => setAdding((await pickFolder()) ?? adding())}>
              {t("app.browse")}
            </button>
          </Show>
          <button type="button" disabled={!!busy() || !adding().trim()} onClick={() => void add(adding())}>
            {t("repos.add")}
          </button>
          <button type="button" class="secondary" disabled={!!busy() || !adding().trim()} title={t("repos.scanHint")} onClick={() => void scan(adding())}>
            {t("repos.scan")}
          </button>
          <button type="button" class="secondary" disabled={!!busy()} onClick={() => props.onNewFolder()}>
            {t("newFolder.title")}
          </button>
        </div>
        <div class="repos-add">
          <input
            class="repos-path"
            type="text"
            placeholder={t("repos.clonePlaceholder")}
            value={cloneUrl()}
            onInput={(e) => setCloneUrl(e.currentTarget.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !composing(e) && !busy() && cloneUrl().trim()) void clone();
              if (e.key !== "Escape" && !isToggleKey(e)) e.stopPropagation();
            }}
            spellcheck={false}
          />
          <Show
            when={busy() === "clone"}
            fallback={
              <button type="button" class="secondary" disabled={!!busy() || !cloneUrl().trim()} title={t("repos.cloneHint")} onClick={() => void clone()}>
                {t("repos.clone")}
              </button>
            }
          >
            <button type="button" class="secondary" onClick={() => void api.repoCloneCancel()}>
              {t("remote.cancel")}
            </button>
          </Show>
        </div>
        <Show when={note()}>
          <p class="dim repos-note">{note()}</p>
        </Show>
        <div class="repos-foot-row">
          <p class="dim repos-foot">{t("repos.foot")}</p>
          <button type="button" class="secondary small-button" disabled={!!busy()} onClick={props.onClose}>
            {t("settings.close")}
          </button>
        </div>
      </div>
    </div>
  );
}
