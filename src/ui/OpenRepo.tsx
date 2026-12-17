// The Open window: recent entries only, and nothing else. Typing narrows the list; there is no empty search box until
// then. Registering, removing, and the rest are in the Manage window.

import { createMemo, createSignal, For, onMount, Show } from "solid-js";
import { type MessageKey, t } from "../i18n";
import { describeUrl, type HostKind, remoteKey, remoteName } from "../remoteUrl";
import { composing } from "../ime";
import { type RepoEntry, settings } from "../settings";
import { shortcutKey } from "../shortcuts";
import { modal } from "./dialogFocus";
import { followCursor } from "./followCursor";
import Icon from "./Icon";
import type { ManageStart } from "./RepoManager";
import ShortPath from "./ShortPath";
import { askFolder, badges, entryFor, entryKind, entryRowBadges, fuzzy, loadBadges, nameOf } from "./repoStore";

interface Item {
  /** A repository or folder; for a remote, a stand-in holding its address and name. */
  entry: RepoEntry;
  /** A remote repository's address: it opens to browse instead. */
  remote?: string;
  /** Heading of the section it starts, if it starts one. */
  section?: string;
}

const HOSTS: Record<HostKind, MessageKey> = {
  github: "host.github",
  gitlab: "host.gitlab",
  bitbucket: "host.bitbucket",
  forgejo: "host.forgejo",
  git: "host.git",
};

/// A remote row's badges, as the Manage window's Remotes rows show them: the server's kind and how it is reached.
function remoteBadges(url: string): { text: string; tone?: string; title?: string }[] {
  const about = describeUrl(url);
  if (!about || about.protocol === "local") return [];
  const out: { text: string; tone?: string; title?: string }[] = [{ text: t(HOSTS[about.kind]) }, { text: t(`protocol.${about.protocol}` as MessageKey) }];
  if (about.protocol === "http") out.push({ text: t("manage.remoteInsecure"), tone: "warn", title: t("manage.remoteInsecureTip") });
  return out;
}

export default function OpenRepo(props: {
  /** The open repository's entry: its main worktree. */
  home?: string;
  /** Opens an entry. The caller goes to the worktree it remembers, if any. */
  onOpen: (path: string) => void;
  /** Opens a folder that isn't registered, without registering it. */
  onOpenFolder: (path: string) => void;
  /** The Manage window's Folders section, on `path` when given, or starting one of its ways to add. */
  onManage: (path?: string, start?: ManageStart) => void;
  /** Opens the Open Remote window: browsing a remote repository without cloning it. With an address, opens that. */
  onOpenRemote: (url?: string) => void;
  onNewFolder: () => void;
  onClose: () => void;
}) {
  const [query, setQuery] = createSignal("");
  // Typing in an input method shows the filter row before any text lands in it.
  const [typing, setTyping] = createSignal(false);
  const [at, setAt] = createSignal(0);
  // An entry whose folder is gone, picked: it says so instead of opening.
  const [gone, setGone] = createSignal("");
  // Focus is in the filter or the list: Enter and the highlighted row belong to them, not to a button.
  const [inList, setInList] = createSignal(false);
  let input!: HTMLInputElement;
  let list: HTMLDivElement | undefined;
  let folderButton!: HTMLButtonElement;
  followCursor(at, () => list, ".on");

  // Open Folder… has focus until typing starts: with nothing typed the window offers the folder picker, and the
  // list is a Tab or an arrow key away.
  onMount(() => {
    folderButton.focus();
    void loadBadges("open");
  });

  /// Back to the button once the filter is cleared.
  function clearFilter() {
    setQuery("");
    setAt(0);
    folderButton.focus();
  }

  /// Unfiltered: recent repositories, folders, and remotes, most recently opened first, deduplicated. Entries opened
  /// before times were kept have none: they follow, repositories before remotes, each list in its own order.
  const all = createMemo<Item[]>(() => {
    const seen = new Set<string>();
    const out: (Item & { at: number; order: number })[] = [];
    for (const path of settings.recentRepos) {
      if (seen.has(path)) continue;
      seen.add(path);
      out.push({ entry: entryFor(path), at: settings.recentAt[`r:${path}`] ?? 0, order: out.length });
    }
    for (const url of settings.recentRemotes) {
      out.push({
        entry: { path: url, name: remoteName(url), group: "", favorite: false },
        remote: url,
        at: settings.recentAt[`u:${remoteKey(url)}`] ?? 0,
        order: out.length,
      });
    }
    out.sort((a, b) => b.at - a.at || a.order - b.order);
    return out.map(({ entry, remote }, i) => ({ entry, remote, section: i === 0 ? t("open.recent") : undefined }));
  });

  const items = createMemo<Item[]>(() => {
    const q = query().trim();
    if (!q) return all();
    const lower = q.toLowerCase();
    const pathHit = (entry: RepoEntry) =>
      entry.path.toLowerCase().includes(lower) || (entry.lastWorktree?.toLowerCase().includes(lower) ?? false);
    // Equal matches keep the recent list's order (repositories and remotes by when they were opened). A remote keeps
    // its address, so picking it browses it rather than opening the address as a folder.
    return all()
      .map(({ entry, remote }, order) => ({ entry, remote, order, score: Math.max(fuzzy(entry.name, q), pathHit(entry) ? 50 : 0) }))
      .filter((x) => x.score > 0)
      .sort((a, b) => b.score - a.score || a.order - b.order)
      .map(({ entry, remote }) => ({ entry, remote }));
  });

  function pick(item: Item | undefined) {
    if (!item) return;
    if (item.remote) return props.onOpenRemote(item.remote);
    if (badges()[item.entry.path]?.problem === "missing") return void setGone(item.entry.path);
    if (item.entry.path === props.home) return props.onClose();
    props.onOpen(item.entry.lastWorktree ?? item.entry.path);
  }

  /// The Open window gives way to the folder picker, as it does to Open Remote: it closes first, so a cancelled pick
  /// leaves the main window, with focus back where it was before the Open window, not this window over it.
  async function openFolder() {
    props.onClose();
    const path = await askFolder(t("open.folderPrompt"));
    if (path) props.onOpenFolder(path);
  }

  const isToggleKey = (e: KeyboardEvent) => {
    const key = shortcutKey(e);
    return (e.metaKey || e.ctrlKey) && !e.shiftKey && !e.altKey && (key === "o" || (key === "p" && settings.mode === "git"));
  };

  /// A key that types a character, or starts an input method: it goes to the filter wherever focus is.
  const types = (e: KeyboardEvent) =>
    !e.ctrlKey && !e.metaKey && !e.altKey && (e.isComposing || e.key === "Process" || (e.key.length === 1 && !(e.key === " " && document.activeElement !== input)));

  function onKey(e: KeyboardEvent) {
    const count = items().length;
    const listKeys = ["ArrowDown", "ArrowUp", "PageDown", "PageUp"];
    if (e.key === "Escape" || isToggleKey(e)) {
      // The filter goes first, then the window.
      if (e.key === "Escape" && query()) clearFilter();
      else props.onClose();
    } else if (types(e)) {
      // Not prevented: the character lands in the filter once it has focus.
      if (document.activeElement !== input) input.focus();
      return;
    } else if (listKeys.includes(e.key) && !inList()) {
      // From a button the first arrow moves into the list, onto the row already highlighted.
      list?.focus();
    } else if (e.key === "Enter" && !inList()) return;
    else if (e.key === "ArrowDown") setAt((i) => Math.min(count - 1, i + 1));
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
      <div
        ref={modal}
        class="dialog palette open-window"
        classList={{ "in-list": inList() }}
        role="dialog"
        aria-label={t("open.title")}
        onClick={(e) => e.stopPropagation()}
        onKeyDown={onKey}
        onFocusIn={(e) => setInList(e.target === input || e.target === list)}
      >
        <header class="open-head" classList={{ filtering: filtering() }}>
          <h2 aria-hidden={filtering()}>{t("open.title")}</h2>
          <label class="open-filter">
            <span class="dim">{t("open.filter")}</span>
            <input
              ref={input}
              type="text"
              value={query()}
              // Out of the Tab order while it isn't shown.
              tabIndex={filtering() ? 0 : -1}
              aria-label={t("open.filterLabel")}
              role="combobox"
              aria-expanded="true"
              aria-controls="open-list"
              aria-activedescendant={items().length ? `open-row-${at()}` : undefined}
              spellcheck={false}
              onCompositionStart={() => setTyping(true)}
              onCompositionEnd={() => setTyping(false)}
              onInput={(e) => {
                const value = e.currentTarget.value;
                setGone("");
                if (value === "" && !typing()) return clearFilter();
                setQuery(value);
                setAt(0);
              }}
            />
            <span class="dim open-filter-key">{t("open.filterClear")}</span>
          </label>
          <button type="button" class="icon head-close" title={t("settings.close")} aria-label={t("settings.close")} onClick={props.onClose}>
            ×
          </button>
        </header>
        <Show
          when={items().length > 0}
          fallback={
            <Show
              when={all().length > 0}
              fallback={
                <Show
                  when={settings.repos.length > 0 || settings.repoRoots.length > 0}
                  fallback={
                    // First run: nothing opened or registered yet. Open Folder… is the button below; these are the other ways in.
                    <div class="open-start">
                      <p class="open-start-title">{t("open.empty")}</p>
                      <p class="dim">{t("open.emptyHint")}</p>
                      <div class="open-start-actions">
                        <button type="button" class="secondary" onClick={() => props.onManage(undefined, "addRoot")}>
                          {t("open.startRoot")}
                        </button>
                        <button type="button" class="secondary" onClick={() => props.onManage(undefined, "clone")}>
                          {t("open.startClone")}
                        </button>
                        <button type="button" class="secondary" onClick={() => props.onOpenRemote()}>
                          {t("browse.openRemote")}
                        </button>
                        <button type="button" class="secondary" onClick={() => (props.onClose(), props.onNewFolder())}>
                          {t("open.startNewFolder")}
                        </button>
                      </div>
                    </div>
                  }
                >
                  {/* Nothing opened yet, but entries are registered: those live in Manage (the button below). */}
                  <p class="dim open-empty">{t("open.emptyRegistered")}</p>
                </Show>
              }
            >
              <p class="dim open-empty">{t("open.noMatch")}</p>
            </Show>
          }
        >
        <div
          ref={list}
          id="open-list"
          class="open-list"
          role="listbox"
          tabIndex={0}
          aria-label={t("open.title")}
          aria-activedescendant={items().length ? `open-row-${at()}` : undefined}
        >
          <For each={items()}>
            {(item, i) => {
              const badge = () => (item.remote ? undefined : badges()[item.entry.path]);
              const current = () => !item.remote && item.entry.path === props.home;
              const kind = () => entryKind(item.entry, badge());
              const rowBadges = () => (item.remote ? remoteBadges(item.remote) : entryRowBadges(item.entry, badge(), { current: current() }));
              const displayPath = () => item.entry.lastWorktree ?? item.entry.path;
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
                    title={displayPath()}
                    onMouseMove={() => setAt(i())}
                    onClick={() => pick(item)}
                  >
                    <span
                      class="repo-icon"
                      classList={{ "wt-icon": !!item.entry.lastWorktree, "folder-icon": !item.entry.lastWorktree && kind() === "folder" }}
                      aria-hidden="true"
                    >
                      <Icon name={item.remote ? "cloud" : item.entry.lastWorktree ? "branch" : "repo"} size={14} />
                    </span>
                    <div class="repo-body">
                      <div class="repo-top">
                        <span class="repo-name">
                          {item.entry.name}
                          <Show when={item.entry.lastWorktree}>
                            {(wt) => <span class="dim"> › {nameOf(wt())}</span>}
                          </Show>
                        </span>
                        <span class="repo-branch">{badge()?.ok && !badge()!.folder ? badge()!.branch || badge()!.head : ""}</span>
                        <span class="spacer" />
                        <span class="row-badges">
                          <For each={rowBadges()}>
                            {(b) => (
                              <span class={`rb${b.tone ? ` ${b.tone}` : ""}`} title={b.title}>
                                {b.text}
                              </span>
                            )}
                          </For>
                        </span>
                      </div>
                      {/* A remote's address as it is: shortened as a path, its `//` would read as one `/`. */}
                      <Show when={!item.remote} fallback={<span class="repo-path mono"><span class="repo-path-tail">{item.remote}</span></span>}>
                        <ShortPath path={displayPath()} />
                      </Show>
                    </div>
                  </div>
                </>
              );
            }}
          </For>
        </div>
        </Show>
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
          <button ref={folderButton} type="button" class="secondary" data-autofocus onClick={() => void openFolder()}>
            {t("open.openFolder")}
          </button>
          <button type="button" class="secondary" onClick={() => props.onOpenRemote()}>
            {t("browse.openRemote")}
          </button>
          <button type="button" class="secondary" onClick={() => props.onManage()}>
            {t("open.manage")}
          </button>
          <span class="spacer" />
          <span class="dim">{items().length > 0 ? t("open.keys") : ""}</span>
        </footer>
        <span class="sr-only" aria-live="polite">
          {query() ? t("open.count", { count: items().length }) : ""}
        </span>
      </div>
    </div>
  );
}
