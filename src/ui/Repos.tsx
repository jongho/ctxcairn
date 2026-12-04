// Repository list and quick-switch window. With no query, shown by favorites and groups; once typing starts,
// narrowed to name matches in most-recently-used order. Badges (branch, change count, ahead/behind) are read once
// without sessions when the window opens.
//
// A repository and its worktrees are one entry, kept under the main worktree; the open repository's worktrees are
// listed above the entries. Entries saved before that, for a linked worktree, are folded into their repository's
// entry when the badges show where they belong.

import { createMemo, createSignal, For, Match, onMount, Show, Switch } from "solid-js";
import { api, isTauri, pickFolder, type RepoBadge, type WorktreeInfo } from "../api";
import { t } from "../i18n";
import { copyText } from "./ContextMenu";
import { type RepoEntry, setSettings, settings } from "../settings";

/// Counts as a match if the characters appear in order in the name. Higher scores for adjacent and earlier characters.
export function fuzzy(text: string, query: string): number {
  const hay = text.toLowerCase();
  const needle = query.toLowerCase();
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
/// unless it has none, and is a favorite if either was; if it didn't exist, it takes the linked entry's place, group,
/// and favorite. The recent list names the main entry instead, so nothing points at the folded ones. Returns the main
/// entries it had to create, which have no badge yet.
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
        out.splice(at, 0, { path: b.main, name: nameOf(b.main), group: entry.group, favorite: entry.favorite });
        created.push(b.main);
      } else {
        const merged = { ...main, group: main.group || entry.group, favorite: main.favorite || entry.favorite };
        out = out.map((r) => (r === main ? merged : r));
      }
    }
    return out;
  });
  const mainOf = new Map(linked.filter((b) => b.main).map((b) => [b.path, b.main!]));
  setSettings("recentRepos", (list) => [...new Set(list.map((p) => mainOf.get(p) ?? p))]);
  return created;
}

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
  onClose: () => void;
  onError: (e: unknown) => void;
}) {
  const [query, setQuery] = createSignal("");
  const [badges, setBadges] = createSignal<Record<string, RepoBadge>>({});
  // The entry whose `safe.directory` command was just copied.
  const [copied, setCopied] = createSignal("");
  const [at, setAt] = createSignal(0);
  const [adding, setAdding] = createSignal("");
  const [cloneUrl, setCloneUrl] = createSignal("");
  const [busy, setBusy] = createSignal("");
  const [note, setNote] = createSignal("");
  const [editing, setEditing] = createSignal("");
  const [dragging, setDragging] = createSignal("");
  let box!: HTMLInputElement;

  async function loadBadges() {
    const paths = settings.repos.map((r) => r.path);
    if (paths.length === 0) return;
    try {
      const list = await api.repoBadges(paths);
      setBadges(Object.fromEntries(list.map((b) => [b.path, b])));
      const linked = list.filter((b) => b.main);
      const created = linked.length ? fold(linked) : [];
      // Badges are keyed by path, so an entry made by folding has none until it is read.
      if (created.length) {
        const more = await api.repoBadges(created);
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

  /// The open repository's worktrees, narrowed by the query like the entries.
  const family = createMemo(() => {
    if (props.worktrees.length < 2) return [];
    const q = query().trim().toLowerCase();
    return props.worktrees.filter((w) => !q || w.name.toLowerCase().includes(q) || (w.branch ?? "").toLowerCase().includes(q));
  });

  /// The open repository's entry. While its worktrees are listed above, it is shown there — star and group on their
  /// heading — instead of again among the entries.
  const homeEntry = () => settings.repos.find((r) => r.path === (props.home ?? props.current));
  const merged = () => family().length > 0 && !!homeEntry();

  /// While searching, matches by score then recency; otherwise favorites → groups.
  const sections = createMemo<{ title: string; items: RepoEntry[] }[]>(() => {
    const q = query().trim();
    const skip = merged() ? homeEntry()?.path : undefined;
    const repos = settings.repos.filter((r) => r.path !== skip);
    const recent = (p: string) => {
      const i = settings.recentRepos.indexOf(p);
      return i < 0 ? 999 : i;
    };
    if (q) {
      const scored = repos
        .map((r) => ({
          r,
          // Paths match almost everything if scattered characters count. Only count contiguous matches.
          score: Math.max(fuzzy(r.name, q), r.path.toLowerCase().includes(q.toLowerCase()) ? 50 : 0, r.group.toLowerCase().includes(q.toLowerCase()) ? 60 : 0) }))
        .filter((x) => x.score > 0)
        .sort((a, b) => b.score - a.score || recent(a.r.path) - recent(b.r.path));
      return [{ title: "", items: scored.map((x) => x.r) }];
    }
    const out: { title: string; items: RepoEntry[] }[] = [];
    const favorites = repos.filter((r) => r.favorite);
    if (favorites.length) out.push({ title: t("repos.favorites"), items: favorites });
    const groups = new Map<string, RepoEntry[]>();
    for (const r of repos.filter((r) => !r.favorite)) {
      const list = groups.get(r.group) ?? [];
      list.push(r);
      groups.set(r.group, list);
    }
    // Ungrouped ones go last.
    for (const [group, items] of [...groups].sort((a, b) => (a[0] === "" ? 1 : b[0] === "" ? -1 : a[0].localeCompare(b[0])))) {
      out.push({ title: group || (out.length ? t("repos.ungrouped") : ""), items });
    }
    return out;
  });
  const flat = createMemo(() => sections().flatMap((s) => s.items));
  /// Where opening an entry goes: the worktree it was last left in.
  const target = (repo: RepoEntry) => repo.lastWorktree ?? repo.path;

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
          if (e.key === "Enter" && !e.isComposing) {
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

  /// Moves `from` to `to`'s position. If the groups differ, it joins that group.
  function move(from: string, to: string) {
    if (from === to) return;
    setSettings("repos", (list) => {
      const moving = list.find((r) => r.path === from);
      const target = list.find((r) => r.path === to);
      if (!moving || !target) return list;
      const rest = list.filter((r) => r.path !== from);
      const index = rest.findIndex((r) => r.path === to);
      rest.splice(index, 0, { ...moving, group: target.group, favorite: target.favorite });
      return rest;
    });
  }

  async function add(path: string) {
    const target = path.trim();
    if (!target) return;
    setBusy("add");
    try {
      // Open it to confirm it's a repository, and register it by its working-folder path (a subfolder works too).
      props.onOpen(target);
      setAdding("");
    } finally {
      setBusy("");
    }
  }

  async function scan(dir: string) {
    const target = dir.trim();
    if (!target) return;
    setBusy("scan");
    setNote("");
    try {
      const found = await api.repoScan(target);
      const fresh = found.filter((p) => !settings.repos.some((r) => r.path === p));
      // Use the scanned folder's name as the group, so things added together are easy to spot.
      const group = nameOf(target);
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
    const list = flat();
    if (e.key === "ArrowDown") setAt((i) => Math.min(list.length - 1, i + 1));
    else if (e.key === "ArrowUp") setAt((i) => Math.max(0, i - 1));
    else if (e.key === "Enter" && !e.isComposing) {
      const pick = list[at()];
      if (pick) props.onOpen(target(pick));
    } else if (e.key === "Escape") props.onClose();
    else return;
    e.preventDefault();
  }

  return (
    <div class="overlay" onClick={props.onClose}>
      <div class="dialog repos" role="dialog" aria-label={t("repos.title")} onClick={(e) => e.stopPropagation()}>
        <input
          ref={box}
          class="repos-search"
          type="text"
          placeholder={t("repos.search")}
          value={query()}
          onInput={(e) => {
            setQuery(e.currentTarget.value);
            setAt(0);
          }}
          onKeyDown={onKey}
          spellcheck={false}
        />
        <div class="repos-list">
          <Show when={family().length > 0 || (props.onNewWorktree && !query().trim())}>
            <h3 class="group-head">
              <Show when={merged() ? homeEntry() : undefined} fallback={<span>{t("worktree.listTitle")}</span>}>
                {(repo) => (
                  <span class="repos-home">
                    <button
                      type="button"
                      class="repo-star"
                      classList={{ on: repo().favorite }}
                      title={t("repos.favorite")}
                      onClick={() => update(repo().path, { favorite: !repo().favorite })}
                    >
                      {repo().favorite ? "★" : "☆"}
                    </button>
                    <span>{t("worktree.listOf", { name: repo().name })}</span>
                    {groupControl(repo())}
                  </span>
                )}
              </Show>
              <Show when={props.onNewWorktree}>
                {(create) => (
                  <button type="button" class="quiet" onClick={() => create()()}>
                    {t("worktree.new")}
                  </button>
                )}
              </Show>
            </h3>
            <For each={family()}>
              {(wt) => (
                <div
                  class="repo-row"
                  classList={{ current: wt.current, missing: wt.prunable }}
                  title={wt.path}
                  onClick={() => !wt.current && !wt.prunable && !wt.bare && props.onOpenWorktree(wt.path)}
                >
                  <span class="repo-star" />
                  <span class="repo-name">{wt.name}</span>
                  <span class="repo-path dim">{tail(wt.path)}</span>
                  <span class="repo-badge">
                    <span class="repo-branch">{wt.branch ?? wt.head?.slice(0, 8) ?? ""}</span>
                    <Show when={(wt.changes ?? 0) > 0}>
                      <span class="repo-changes" title={t("repos.changes", { count: wt.changes ?? 0 })}>
                        ●{wt.changes}
                      </span>
                    </Show>
                  </span>
                </div>
              )}
            </For>
          </Show>
          <Show when={flat().length > 0 || merged()} fallback={<p class="dim repos-empty">{settings.repos.length ? t("repos.noMatch") : t("repos.empty")}</p>}>
            <For each={sections()}>
              {(section) => (
                <>
                  <Show when={section.title}>
                    <h3>{section.title}</h3>
                  </Show>
                  <For each={section.items}>
                    {(repo) => {
                      const badge = () => badges()[repo.path];
                      return (
                        <div
                          class="repo-row"
                          classList={{
                            at: flat()[at()]?.path === repo.path,
                            current: (props.home ?? props.current) === repo.path,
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
                          onClick={() => props.onOpen(target(repo))}
                        >
                          <button
                            type="button"
                            class="repo-star"
                            classList={{ on: repo.favorite }}
                            title={t("repos.favorite")}
                            onClick={(e) => {
                              e.stopPropagation();
                              update(repo.path, { favorite: !repo.favorite });
                            }}
                          >
                            {repo.favorite ? "★" : "☆"}
                          </button>
                          <span class="repo-name">{repo.name}</span>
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
                                  <span class="repo-branch">{b().branch || b().head}</span>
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
                            title={t("repos.remove")}
                            onClick={(e) => {
                              e.stopPropagation();
                              remove(repo.path);
                            }}
                          >
                            ×
                          </button>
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
              if (e.key === "Enter" && !e.isComposing) void add(adding());
              e.stopPropagation();
            }}
            spellcheck={false}
          />
          <Show when={isTauri}>
            <button type="button" class="secondary" onClick={async () => setAdding((await pickFolder()) ?? adding())}>
              {t("app.browse")}
            </button>
          </Show>
          <button type="button" disabled={!!busy() || !adding().trim()} onClick={() => void add(adding())}>
            {t("repos.add")}
          </button>
          <button type="button" class="secondary" disabled={!!busy() || !adding().trim()} title={t("repos.scanHint")} onClick={() => void scan(adding())}>
            {t("repos.scan")}
          </button>
        </div>
        <div class="repos-add">
          <input
            class="repos-path"
            type="text"
            placeholder={t("repos.clonePlaceholder")}
            value={cloneUrl()}
            onInput={(e) => setCloneUrl(e.currentTarget.value)}
            onKeyDown={(e) => e.stopPropagation()}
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
        <p class="dim repos-foot">{t("repos.foot")}</p>
      </div>
    </div>
  );
}
