// The Open window: where to go next, and nothing else. Recent entries first, then the registered list and what each
// registered parent folder holds. Typing narrows the list; there is no empty search box until then. Registering,
// removing, and the rest are in the Manage window.

import { createMemo, createSignal, For, onMount, Show } from "solid-js";
import { t } from "../i18n";
import { composing } from "../ime";
import { type RepoEntry, settings } from "../settings";
import { shortcutKey } from "../shortcuts";
import { modal } from "./dialogFocus";
import { followCursor } from "./followCursor";
import Icon from "./Icon";
import { askFolder, badges, entryFor, fuzzy, loadBadges, nameOf, tail, topEntries } from "./repoStore";

const RECENT = 5;

interface Item {
  entry: RepoEntry;
  /** Heading of the section it starts, if it starts one. */
  section?: string;
}

export default function OpenRepo(props: {
  /** The open repository's entry: its main worktree. */
  home?: string;
  /** Opens an entry. The caller goes to the worktree it remembers, if any. */
  onOpen: (path: string) => void;
  /** Opens a folder that isn't registered, without registering it. */
  onOpenFolder: (path: string) => void;
  /** The Manage window's Folders section, on `path` when given. */
  onManage: (path?: string) => void;
  onClose: () => void;
}) {
  const [query, setQuery] = createSignal("");
  // Typing in an input method shows the filter row before any text lands in it.
  const [typing, setTyping] = createSignal(false);
  const [at, setAt] = createSignal(0);
  // An entry whose folder is gone, picked: it says so instead of opening.
  const [gone, setGone] = createSignal("");
  let input!: HTMLInputElement;
  let list: HTMLDivElement | undefined;
  followCursor(at, () => list, ".on");

  onMount(() => {
    input.focus();
    void loadBadges();
  });

  /// Unfiltered: recent, the registered list, then each parent folder. Each path once, where it first appears.
  const all = createMemo<Item[]>(() => {
    const seen = new Set<string>();
    const out: Item[] = [];
    const add = (paths: string[], section: string) => {
      let first = true;
      for (const path of paths) {
        if (seen.has(path)) continue;
        seen.add(path);
        out.push({ entry: entryFor(path), section: first ? section : undefined });
        first = false;
      }
    };
    add(settings.recentRepos.slice(0, RECENT), t("open.recent"));
    add(
      topEntries("manual").map((r) => r.path),
      t("open.registered"),
    );
    for (const root of settings.repoRoots) add(root.found, tail(root.path));
    return out;
  });

  const items = createMemo<Item[]>(() => {
    const q = query().trim();
    if (!q) return all();
    const lower = q.toLowerCase();
    const rank = (p: string) => {
      const i = settings.recentRepos.indexOf(p);
      return i < 0 ? Number.MAX_SAFE_INTEGER : i;
    };
    return all()
      .map(({ entry }) => ({ entry, score: Math.max(fuzzy(entry.name, q), entry.path.toLowerCase().includes(lower) ? 50 : 0) }))
      .filter((x) => x.score > 0)
      .sort((a, b) => b.score - a.score || rank(a.entry.path) - rank(b.entry.path))
      .map(({ entry }) => ({ entry }));
  });

  function pick(item: Item | undefined) {
    if (!item) return;
    if (badges()[item.entry.path]?.problem === "missing") return void setGone(item.entry.path);
    if (item.entry.path === props.home) return props.onClose();
    props.onOpen(item.entry.lastWorktree ?? item.entry.path);
  }

  async function openFolder() {
    const path = await askFolder(t("open.folderPrompt"));
    if (path) props.onOpenFolder(path);
  }

  const isToggleKey = (e: KeyboardEvent) => {
    const key = shortcutKey(e);
    return (e.metaKey || e.ctrlKey) && !e.shiftKey && !e.altKey && (key === "o" || (key === "p" && settings.mode === "git"));
  };

  function onKey(e: KeyboardEvent) {
    const count = items().length;
    if (e.key === "Escape" || isToggleKey(e)) {
      // The filter goes first, then the window.
      if (e.key === "Escape" && query()) {
        setQuery("");
        setAt(0);
      } else props.onClose();
    } else if (e.key === "ArrowDown") setAt((i) => Math.min(count - 1, i + 1));
    else if (e.key === "ArrowUp") setAt((i) => Math.max(0, i - 1));
    else if (e.key === "PageDown") setAt((i) => Math.min(count - 1, i + 10));
    else if (e.key === "PageUp") setAt((i) => Math.max(0, i - 10));
    else if (e.key === "Enter" && !composing(e)) pick(items()[at()]);
    else return;
    e.preventDefault();
    e.stopPropagation();
  }

  const filtering = () => typing() || query() !== "";

  return (
    <div class="overlay" onClick={props.onClose}>
      <div ref={modal} class="dialog palette open-window" role="dialog" aria-label={t("open.title")} onClick={(e) => e.stopPropagation()} onKeyDown={onKey}>
        <header class="open-head" classList={{ filtering: filtering() }}>
          <h2 aria-hidden={filtering()}>{t("open.title")}</h2>
          <label class="open-filter">
            <span class="dim">{t("open.filter")}</span>
            <input
              ref={input}
              type="text"
              value={query()}
              aria-label={t("open.filterLabel")}
              role="combobox"
              aria-expanded="true"
              aria-controls="open-list"
              aria-activedescendant={items().length ? `open-row-${at()}` : undefined}
              spellcheck={false}
              onCompositionStart={() => setTyping(true)}
              onCompositionEnd={() => setTyping(false)}
              onInput={(e) => {
                setQuery(e.currentTarget.value);
                setAt(0);
                setGone("");
              }}
            />
            <span class="dim open-filter-key">{t("open.filterClear")}</span>
          </label>
          <button type="button" class="icon head-close" title={t("settings.close")} aria-label={t("settings.close")} onClick={props.onClose}>
            ×
          </button>
        </header>
        <div ref={list} id="open-list" class="open-list" role="listbox" aria-label={t("open.title")}>
          <For each={items()}>
            {(item, i) => {
              const badge = () => badges()[item.entry.path];
              const current = () => item.entry.path === props.home;
              const folder = () => item.entry.kind === "folder" || badge()?.folder;
              return (
                <>
                  <Show when={item.section}>
                    <div class="open-section" role="presentation">
                      {item.section}
                    </div>
                  </Show>
                  <div
                    id={`open-row-${i()}`}
                    role="option"
                    aria-selected={i() === at()}
                    class="open-row"
                    classList={{ on: i() === at(), current: current(), missing: badge()?.problem === "missing" }}
                    title={item.entry.path}
                    onMouseMove={() => setAt(i())}
                    onClick={() => pick(item)}
                  >
                    <span class="repo-icon" classList={{ "wt-icon": !!item.entry.lastWorktree }} aria-hidden="true">
                      <Icon name={item.entry.lastWorktree ? "branch" : "repo"} size={14} />
                    </span>
                    <span class="repo-name">
                      {item.entry.name}
                      <Show when={item.entry.lastWorktree}>
                        {(wt) => <span class="dim"> › {nameOf(wt())}</span>}
                      </Show>
                    </span>
                    <span class="repo-branch">{badge()?.ok && !badge()!.folder ? badge()!.branch || badge()!.head : ""}</span>
                    <span class="spacer" />
                    <span class="row-badges">
                      <Show when={current()}>
                        <span class="rb accent">{t("repos.current")}</span>
                      </Show>
                      <Show when={folder()}>
                        <span class="rb">{t("folder.badge")}</span>
                      </Show>
                      <Show when={badge()?.problem === "missing"}>
                        <span class="rb danger">{t("repos.missing")}</span>
                      </Show>
                      <Show when={badge()?.problem === "unsafe-repository"}>
                        <span class="rb warn">{t("repos.unsafe")}</span>
                      </Show>
                      <Show when={(badge()?.changes ?? 0) > 0}>
                        <span class="rb warn">{t("nested.changes", { count: badge()!.changes })}</span>
                      </Show>
                    </span>
                  </div>
                </>
              );
            }}
          </For>
          <Show when={items().length === 0}>
            <p class="dim open-empty">
              {settings.repos.length || settings.recentRepos.length || settings.repoRoots.length ? t("open.noMatch") : t("open.empty")}{" "}
              <button type="button" class="link" onClick={() => void openFolder()}>
                {t("open.openFolder")}
              </button>
            </p>
          </Show>
        </div>
        <Show when={gone()}>
          {(path) => (
            <p class="open-gone" role="alert">
              {t("open.gone", { name: nameOf(path()) })}{" "}
              <button type="button" class="link" onClick={() => props.onManage(path())}>
                {t("open.showInManage")}
              </button>
            </p>
          )}
        </Show>
        <footer class="open-foot">
          <button type="button" class="secondary" onClick={() => void openFolder()}>
            {t("open.openFolder")}
          </button>
          <button type="button" class="secondary" onClick={() => props.onManage()}>
            {t("open.manage")}
          </button>
          <span class="spacer" />
          <span class="dim">{t("open.keys")}</span>
        </footer>
        <span class="sr-only" aria-live="polite">
          {query() ? t("open.count", { count: items().length }) : ""}
        </span>
      </div>
    </div>
  );
}
