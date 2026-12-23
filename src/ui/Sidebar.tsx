// Branch, remote, tag, and worktree lists. Clicking a name goes to that commit; checkboxes toggle it in the graph.
// Branches are created, switched, renamed, and deleted here.

import { holdsFolded } from "../fold";
import { createEffect, createMemo, createSignal, For, on, onCleanup, Show } from "solid-js";
import type { BranchInfo, BranchList, RefDto, Summary, WorktreeInfo } from "../api";
import type { WorktreeCreateRequest } from "./WorktreeCreate";
import { type MessageKey, t } from "../i18n";
import { copyText, type MenuItem } from "./ContextMenu";
import Icon, { refIcon } from "./Icon";
import { setSettings, settings } from "../settings";

export interface BranchActions {
  create: (name: string, doSwitch: boolean) => void;
  switchTo: (name: string) => void;
  rename: (name: string, to: string) => void;
  remove: (name: string) => void;
  /** Merges this branch into the current branch (opens the dialog to choose merge or rebase). */
  combine: (name: string) => void;
  /** Pushes one branch or tag to a remote; a branch with no upstream tracks the one it makes. */
  pushTo?: (remote: string, name: string, tag: boolean, upstream: boolean) => void;
  /** Sets the remote branch a branch tracks (`origin/main`), or stops tracking with null. */
  setUpstream?: (branch: string, upstream: string | null) => void;
  /** Deletes a branch or tag on a remote, after asking. */
  deleteOnRemote?: (remote: string, name: string, tag: boolean) => void;
}

interface Props {
  summary: Summary;
  /** Branches, also read for a bare repository so worktrees can be made from them. */
  branches: BranchList | undefined;
  /** The open repository has a working folder. Switching, creating, renaming, deleting, and merging branches need one. */
  working: boolean;
  /** Worktrees of the repository. The group shows when there is more than the main one, or the main one is bare. */
  worktrees: WorktreeInfo[];
  worktreeActions: {
    open: (path: string) => void;
    create: (request: WorktreeCreateRequest) => void;
    remove: (path: string) => void;
    lock: (path: string, lock: boolean) => void;
    prune: () => void;
    repair: (path: string) => void;
  };
  /** Changed files in the worktree being viewed, from its live status. */
  currentChanges: number | undefined;
  /** Text indicating where a new branch starts (short id of the selected commit). Current position if absent. */
  newAt: string | undefined;
  busy: boolean;
  /** The commit selected in the graph. Refs pointing to it are highlighted. */
  selectedCommit: string | undefined;
  actions: BranchActions;
  /** Replaces the whole set of hidden refs (full names). */
  onHidden: (hidden: string[]) => void;
  onJump: (commit: string) => void;
  /** To where a commit's history parts from HEAD's, with HEAD's name for the menu. */
  mergeBase?: { name: string; go: (commit: string) => void };
  /** Opens the context menu. */
  menu: (event: MouseEvent, items: (MenuItem | null)[]) => void;
  /** Provides a handle so the "new branch" input can be opened from outside (used by the graph's menu). */
  handle?: (h: { beginCreate: () => void }) => void;
}

const GROUPS: { kind: string; title: MessageKey }[] = [
  { kind: "branch", title: "refs.branches" },
  { kind: "remote", title: "refs.remotes" },
  { kind: "tag", title: "refs.tags" },
];

/// How many tags show before "show all".
const TAGS_SHOWN = 10;
const byVersion = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });

export default function Sidebar(props: Props) {
  const [pattern, setPattern] = createSignal("");
  const [allTags, setAllTags] = createSignal(false);
  // One small name input is shared by new branch and rename.
  const [editing, setEditing] = createSignal<{ rename?: string }>();
  const [name, setName] = createSignal("");
  // The last clicked ref. When several refs point to the same commit, the clicked one is shown strongest.
  const [picked, setPicked] = createSignal("");
  // The branch being dragged. Dropping it on the current branch merges.
  const [dragging, setDragging] = createSignal("");
  const [dropOver, setDropOver] = createSignal(false);
  // Compared folded, as searches are: a name written on macOS can be stored decomposed and look the same.
  const hit = (text: string | null | undefined) => !pattern().trim() || holdsFolded(text ?? "", pattern().trim());
  /// A worktree's ref is named after its folder, but its row in the list matches its branch too. "Show only" keeps the
  /// same worktrees the list shows.
  const matches = (r: RefDto) =>
    hit(r.name) || (r.kind === "worktree" && hit(props.worktrees.find((wt) => wt.path === r.worktree)?.branch));
  const shown = createMemo(() => props.summary.refs.filter(matches));
  const hidden = () => props.summary.refs.filter((r) => r.hidden).map((r) => r.fullName);

  // "Only search results in the graph": while on and there is a search, the graph follows the search as it is typed.
  // What was hidden before comes back when it is turned off or the search is emptied.
  const [onlyFound, setOnlyFound] = createSignal(false);
  let before: string[] | undefined;
  let typing: ReturnType<typeof setTimeout> | undefined;
  onCleanup(() => clearTimeout(typing));
  createEffect(
    on([() => onlyFound() && pattern().trim() !== "", pattern], ([filtering]) => {
      clearTimeout(typing);
      if (filtering) {
        before ??= hidden();
        // Each change reloads the graph, so wait for a pause in typing.
        typing = setTimeout(() => {
          const next = props.summary.refs.filter((r) => !matches(r)).map((r) => r.fullName);
          const now = hidden();
          if (next.length !== now.length || next.some((n) => !now.includes(n))) props.onHidden(next);
        }, 250);
      } else if (before) {
        const back = before;
        before = undefined;
        props.onHidden(back);
      }
    }, { defer: true }),
  );
  // Another repository: its refs have other names, so neither the remembered hidden list nor a pending update applies.
  createEffect(
    on(
      () => props.summary.session,
      (session, previous) => {
        if (previous === undefined || session === previous) return;
        clearTimeout(typing);
        before = undefined;
        setOnlyFound(false);
      },
    ),
  );
  const info = (ref: RefDto): BranchInfo | undefined => props.branches?.branches.find((b) => b.fullName === ref.fullName);
  /// Another worktree has this branch checked out, so git won't switch to or delete it here.
  const elsewhere = (ref: RefDto) => (ref.kind === "branch" ? ref.worktree : null);
  /// The graph's ref for another worktree's `HEAD`. Absent for the one being viewed, or one with no commit.
  const worktreeRef = (wt: WorktreeInfo) => props.summary.refs.find((r) => r.kind === "worktree" && r.worktree === wt.path);
  const worktreesShown = createMemo(() =>
    props.worktrees.filter((wt) => hit(wt.name) || hit(wt.branch)),
  );

  /// A worktree for a remote branch. The local branch following it, if one is free; otherwise a new one named after it
  /// that follows it — as "Track and Switch" does, but in its own folder.
  function worktreeFromRemote(ref: RefDto) {
    const short = ref.name.slice(ref.name.indexOf("/") + 1);
    const all = props.branches?.branches ?? [];
    const local = all.find((b) => b.upstream === ref.name) ?? all.find((b) => b.name === short);
    if (local && !local.current && !local.worktree) return props.worktreeActions.create({ mode: "existing", branch: local.name });
    props.worktreeActions.create({ mode: "new", start: ref.fullName, startLabel: ref.name, newName: local ? "" : short, track: true });
  }

  /// A group folded to its title. A search opens every group, so what it finds is seen.
  const folded = (kind: string) => settings.foldedRefs.includes(kind) && !pattern().trim();
  const fold = (kind: string) =>
    setSettings("foldedRefs", (now) => (now.includes(kind) ? now.filter((k) => k !== kind) : [...now, kind]));
  /// The kind's icon in its color, as on the graph's badges: a branch, a remote branch, a tag or a worktree.
  const RefIcon = (p: { kind: string }) => (
    <span class={`ref-icon ref-icon-${p.kind}`} aria-hidden="true">
      <Icon name={refIcon(p.kind)} size={11} />
    </span>
  );
  /// The group title as a button that folds the group, as a folder in a tree.
  const FoldTitle = (p: { kind: string; title: MessageKey; count: number }) => (
    <button
      type="button"
      class="section-title section-fold"
      aria-expanded={!folded(p.kind)}
      title={t(folded(p.kind) ? "refs.unfold" : "refs.fold")}
      onClick={() => fold(p.kind)}
    >
      <span class="fold-mark" aria-hidden="true">
        {folded(p.kind) ? "▸" : "▾"}
      </span>
      <RefIcon kind={p.kind} />
      {t(p.title)} <span class="dim">{p.count}</span>
    </button>
  );

  function toggle(ref: RefDto) {
    const now = new Set(hidden());
    if (ref.hidden) now.delete(ref.fullName);
    else now.add(ref.fullName);
    props.onHidden([...now]);
  }

  function begin(rename?: string) {
    setName(rename ?? "");
    setEditing({ rename });
  }

  props.handle?.({ beginCreate: () => begin() });

  /// Context menu for one ref row. Same actions as the buttons shown on hover, plus copy and hide.
  function refMenu(event: MouseEvent, ref: RefDto) {
    const can = !!props.branches && props.working && !props.busy;
    const items: (MenuItem | null)[] = [];
    const other = elsewhere(ref);
    if (other) {
      items.push({ label: t("worktree.open"), run: () => props.worktreeActions.open(other) });
    } else if (ref.kind === "branch") {
      items.push({ label: t("branch.switch"), disabled: !can || ref.head, run: () => props.actions.switchTo(ref.name) });
      items.push({
        label: t("worktree.newFromBranch"),
        // A bare repository's HEAD branch isn't checked out anywhere, so a worktree can take it.
        disabled: !props.branches || props.busy || (ref.head && props.working),
        run: () => props.worktreeActions.create({ mode: "existing", branch: ref.name }),
      });
    } else if (ref.kind === "remote") {
      items.push({ label: t("menu.trackAndSwitch"), disabled: !can, run: () => props.actions.switchTo(ref.name) });
      items.push({ label: t("worktree.newFromRemote"), disabled: !props.branches || props.busy, run: () => worktreeFromRemote(ref) });
    } else if (ref.kind === "tag") {
      // A tag can't be checked out as a branch: without one by default, or a new branch starting there.
      items.push({
        label: t("worktree.newFromTag"),
        disabled: !props.branches || props.busy,
        run: () => props.worktreeActions.create({ mode: "detached", start: ref.fullName, startLabel: ref.name }),
      });
    }
    if (ref.kind !== "tag") {
      items.push({ label: t("menu.combine"), disabled: !can || ref.head, run: () => props.actions.combine(ref.name) });
    }
    items.push({ label: t("menu.jump"), disabled: ref.hidden, run: () => props.onJump(ref.target) });
    const base = props.mergeBase;
    if (base && !ref.head) items.push({ label: t("nav.mergeBase", { name: base.name }), run: () => base.go(ref.target) });
    if (ref.kind === "branch") {
      items.push(null);
      items.push({ label: t("branch.rename"), disabled: !can, run: () => begin(ref.name) });
      items.push({ label: t("branch.delete"), disabled: !can || ref.head || !!elsewhere(ref), danger: true, run: () => props.actions.remove(ref.name) });
    }
    remoteItems(ref, items);
    items.push(null);
    items.push({ label: ref.hidden ? t("menu.show") : t("menu.hide"), run: () => toggle(ref) });
    // Hide everything except this one. To undo, "Show all" right below (or at the top).
    items.push({
      label: t(ref.kind === "tag" ? "menu.onlyTag" : "menu.onlyBranch"),
      run: () => props.onHidden(props.summary.refs.filter((r) => r.fullName !== ref.fullName).map((r) => r.fullName)),
    });
    items.push({ label: t("refs.showAll"), disabled: hidden().length === 0, run: () => props.onHidden([]) });
    items.push({ label: t("menu.copyName"), run: () => copyText(ref.name) });
    props.menu(event, items);
  }

  /// What can be done with a ref on the remotes: push it to one, track one, delete it on one.
  function remoteItems(ref: RefDto, items: (MenuItem | null)[]) {
    const remotes = props.branches?.remotes.map((r) => r.name) ?? [];
    if (remotes.length === 0 || !props.branches) return;
    const disabled = props.busy;
    if (ref.kind === "branch") {
      const info = props.branches.branches.find((b) => b.name === ref.name);
      items.push(null);
      for (const r of remotes) {
        items.push({ label: t("remote.pushTo", { remote: r }), disabled, run: () => props.actions.pushTo?.(r, ref.name, false, !info?.upstream) });
      }
      for (const r of remotes) {
        const up = `${r}/${ref.name}`;
        if (info?.upstream === up || !props.summary.refs.some((x) => x.kind === "remote" && x.name === up)) continue;
        items.push({ label: t("branch.trackRemote", { upstream: up }), disabled, run: () => props.actions.setUpstream?.(ref.name, up) });
      }
      if (info?.upstream) items.push({ label: t("branch.untrack"), disabled, run: () => props.actions.setUpstream?.(ref.name, null) });
    } else if (ref.kind === "tag") {
      items.push(null);
      for (const r of remotes) items.push({ label: t("tag.pushTo", { remote: r }), disabled, run: () => props.actions.pushTo?.(r, ref.name, true, false) });
      for (const r of remotes) items.push({ label: t("tag.deleteOn", { remote: r }), disabled, danger: true, run: () => props.actions.deleteOnRemote?.(r, ref.name, true) });
    } else if (ref.kind === "remote") {
      // The remote's own name may hold `/`: the longest one the ref starts with is it.
      const remote = remotes.filter((r) => ref.name.startsWith(`${r}/`)).sort((a, b) => b.length - a.length)[0];
      const branch = remote && ref.name.slice(remote.length + 1);
      if (!remote || !branch || branch === "HEAD") return;
      items.push(null, { label: t("remoteRef.delete"), disabled, danger: true, run: () => props.actions.deleteOnRemote?.(remote, branch, false) });
    }
  }

  function submit(doSwitch: boolean) {
    const value = name().trim();
    const mode = editing();
    if (!value || !mode) return;
    if (mode.rename) props.actions.rename(mode.rename, value);
    else props.actions.create(value, doSwitch);
    setEditing(undefined);
  }

  return (
    <aside class="sidebar">
      <div class="sidebar-tools">
        <input
          class="small"
          type="search"
          aria-label={t("refs.pattern")}
          placeholder={t("refs.pattern")}
          value={pattern()}
          onInput={(e) => setPattern(e.currentTarget.value)}
        />
        <label class="check" classList={{ dim: !pattern().trim() }} title={t("refs.onlyFoundHint")}>
          <input type="checkbox" checked={onlyFound()} disabled={!pattern().trim()} onChange={(e) => setOnlyFound(e.currentTarget.checked)} />
          {t("refs.onlyFound")}
        </label>
        <Show when={props.branches && props.working}>
          <Show
            when={editing()}
            fallback={
              <button class="secondary small-button" disabled={props.busy} onClick={() => begin()}>
                + {props.newAt ? t("branch.newAt", { at: props.newAt }) : t("branch.newHead")}
              </button>
            }
          >
            {(mode) => (
              <form
                class="name-form"
                onSubmit={(e) => {
                  e.preventDefault();
                  submit(!mode().rename);
                }}
              >
                <input
                  class="small"
                  type="text"
                  placeholder={mode().rename ? `${mode().rename} →` : t("branch.name")}
                  value={name()}
                  onInput={(e) => setName(e.currentTarget.value)}
                  onKeyDown={(e) => e.key === "Escape" && setEditing(undefined)}
                  ref={(el) => queueMicrotask(() => el.focus())}
                  spellcheck={false}
                />
                <div class="row">
                  <Show
                    when={mode().rename}
                    fallback={
                      <>
                        <button type="submit" class="quiet" disabled={!name().trim()}>
                          {t("branch.createSwitch")}
                        </button>
                        <button type="button" class="quiet" disabled={!name().trim()} onClick={() => submit(false)}>
                          {t("branch.create")}
                        </button>
                      </>
                    }
                  >
                    <button type="submit" class="quiet" disabled={!name().trim()}>
                      {t("branch.rename")}
                    </button>
                  </Show>
                  <button type="button" class="quiet" onClick={() => setEditing(undefined)}>
                    {t("confirm.cancel")}
                  </button>
                </div>
              </form>
            )}
          </Show>
        </Show>
      </div>
      <div class="sidebar-list">
        <For each={GROUPS}>
          {(group) => {
            // Tags newest first, by version: `v0.10.0` above `v0.9.0`. With many, only the latest show until asked.
            const refs = () => {
              const list = shown().filter((r) => r.kind === group.kind);
              return group.kind === "tag" ? [...list].sort((a, b) => byVersion.compare(b.name, a.name)) : list;
            };
            const few = () => group.kind === "tag" && !allTags() && !pattern().trim() && refs().length > TAGS_SHOWN + 5;
            const listed = () => (few() ? refs().slice(0, TAGS_SHOWN) : refs());
            // Hidden refs of this kind, including ones the name search doesn't list.
            const hiddenHere = () => props.summary.refs.filter((r) => r.kind === group.kind && r.hidden).map((r) => r.fullName);
            return (
              <Show when={refs().length > 0}>
                <section>
                  <h3>
                    <FoldTitle kind={group.kind} title={group.title} count={refs().length} />
                    <span class="spacer" />
                    <button
                      type="button"
                      class="link"
                      title={t("refs.hideAllHint")}
                      disabled={refs().every((r) => r.hidden)}
                      onClick={() => props.onHidden([...new Set([...hidden(), ...refs().map((r) => r.fullName)])])}
                    >
                      {t("refs.hideAll")}
                    </button>
                    <button
                      type="button"
                      class="link"
                      disabled={hiddenHere().length === 0}
                      onClick={() => props.onHidden(hidden().filter((n) => !hiddenHere().includes(n)))}
                    >
                      {hiddenHere().length ? t("refs.showAllCount", { count: hiddenHere().length }) : t("refs.showAll")}
                    </button>
                  </h3>
                  <Show when={!folded(group.kind)}>
                  <ul>
                    <For each={listed()}>
                      {(ref) => (
                        <li
                          classList={{
                            off: ref.hidden,
                            head: ref.head,
                            // While dragging, indicate where it can be dropped (the current branch).
                            target: ref.head && !!dragging(),
                            over: ref.head && dropOver(),
                            // Refs pointing to the selected commit are light; the one clicked directly is strong.
                            same: !ref.hidden && ref.target === props.selectedCommit,
                            on: !ref.hidden && ref.target === props.selectedCommit && picked() === ref.fullName,
                          }}
                          aria-current={ref.head ? "true" : undefined}
                          // Dragging a branch onto the current branch merges it.
                          draggable={group.kind !== "tag" && !ref.head && !ref.hidden && !!props.branches && props.working}
                          onDragStart={(e) => {
                            setDragging(ref.name);
                            e.dataTransfer?.setData("text/plain", ref.name);
                            if (e.dataTransfer) e.dataTransfer.effectAllowed = "link";
                          }}
                          onDragEnd={() => (setDragging(""), setDropOver(false))}
                          onDragOver={(e) => {
                            if (!ref.head || !dragging()) return;
                            e.preventDefault();
                            setDropOver(true);
                          }}
                          onDragLeave={() => ref.head && setDropOver(false)}
                          onDrop={(e) => {
                            if (!ref.head || !dragging()) return;
                            e.preventDefault();
                            const name = dragging();
                            setDragging("");
                            setDropOver(false);
                            props.actions.combine(name);
                          }}
                          title={ref.head && dragging() ? t("combine.dropHint") : undefined}
                          onContextMenu={(e) => {
                            setPicked(ref.fullName);
                            refMenu(e, ref);
                          }}
                        >
                          <input type="checkbox" checked={!ref.hidden} onChange={() => toggle(ref)} title={t("refs.toggle")} />
                          <button
                            class="ref-name"
                            title={ref.head ? `${ref.name} — ${t("branch.current")}` : ref.name}
                            disabled={ref.hidden}
                            onClick={() => {
                              setPicked(ref.fullName);
                              props.onJump(ref.target);
                            }}
                            onDblClick={() => {
                              const other = elsewhere(ref);
                              if (other) props.worktreeActions.open(other);
                              else if (group.kind !== "tag" && !ref.head) props.actions.switchTo(ref.name);
                            }}
                          >
                            <Show when={ref.head}>
                              <span class="head-mark" aria-hidden="true">
                                ●
                              </span>
                            </Show>
                            <RefIcon kind={group.kind} />
                            {ref.name}
                          </button>
                          <Show when={elsewhere(ref)}>
                            {(path) => (
                              <span class="in-worktree" title={t("branch.inWorktree", { path: path() })}>
                                <Icon name="repo" size={11} />
                              </span>
                            )}
                          </Show>
                          <Show when={info(ref)}>
                            {(b) => (
                              <span class="track">
                                <Show when={b().ahead > 0}>
                                  <span class="plus">↑{b().ahead}</span>
                                </Show>
                                <Show when={b().behind > 0}>
                                  <span class="minus">↓{b().behind}</span>
                                </Show>
                                <Show when={b().gone}>
                                  <span class="dim" title={t("branch.gone")}>
                                    ⌀
                                  </span>
                                </Show>
                              </span>
                            )}
                          </Show>
                          <Show when={props.branches && props.working && group.kind !== "tag"}>
                            <span class="ref-actions">
                              <Show
                                when={elsewhere(ref)}
                                fallback={
                                  <Show when={!ref.head}>
                                    <button class="icon" title={t("branch.switch")} aria-label={t("branch.switch")} disabled={props.busy} onClick={() => props.actions.switchTo(ref.name)}>
                                      ⇄
                                    </button>
                                  </Show>
                                }
                              >
                                {(other) => (
                                  <button class="icon" title={t("worktree.open")} aria-label={t("worktree.open")} onClick={() => props.worktreeActions.open(other())}>
                                    ⇄
                                  </button>
                                )}
                              </Show>
                              <Show when={group.kind === "branch"}>
                                <button class="icon" title={t("branch.rename")} aria-label={t("branch.rename")} disabled={props.busy} onClick={() => begin(ref.name)}>
                                  ✎
                                </button>
                                <Show when={!ref.head && !elsewhere(ref)}>
                                  <button class="icon" title={t("branch.delete")} aria-label={t("branch.delete")} disabled={props.busy} onClick={() => props.actions.remove(ref.name)}>
                                    ✕
                                  </button>
                                </Show>
                              </Show>
                            </span>
                          </Show>
                        </li>
                      )}
                    </For>
                  </ul>
                  <Show when={group.kind === "tag" && !pattern().trim() && refs().length > TAGS_SHOWN + 5}>
                    <button type="button" class="link sidebar-more" onClick={() => setAllTags((v) => !v)}>
                      {allTags() ? t("refs.fewerTags") : t("refs.moreTags", { count: refs().length })}
                    </button>
                  </Show>
                  </Show>
                </section>
              </Show>
            );
          }}
        </For>
        <Show when={(props.worktrees.length > 1 || props.worktrees.some((wt) => wt.bare)) && worktreesShown().length > 0}>
          <section class="worktrees">
            <h3 class="group-head">
              <FoldTitle kind="worktree" title="refs.worktrees" count={worktreesShown().length} />
              <Show when={props.branches}>
                <button class="icon" title={t("worktree.new")} aria-label={t("worktree.new")} onClick={() => props.worktreeActions.create({ mode: "new" })}>
                  +
                </button>
              </Show>
            </h3>
            <Show when={!folded("worktree")}>
            <ul>
              <For each={worktreesShown()}>
                {(wt) => {
                  const ref = () => worktreeRef(wt);
                  // The list is reread only when worktrees change, but a commit in another worktree moves its HEAD
                  // through a shared branch. The graph's ref for that HEAD follows every repository change, so it wins.
                  const head = () => ref()?.target ?? wt.head;
                  const changes = () => (wt.current ? props.currentChanges : wt.changes) ?? 0;
                  const title = () =>
                    [
                      wt.path,
                      wt.current ? t("worktree.current") : "",
                      wt.nested ? t("worktree.nested") : "",
                      wt.bare ? t("worktree.bareWhy") : "",
                      wt.locked != null ? (wt.locked ? t("worktree.lockedWhy", { reason: wt.locked }) : t("worktree.locked")) : "",
                      wt.movedTo ? t("worktree.moved", { path: wt.movedTo }) : wt.prunable ? t("worktree.prunable") : "",
                    ]
                      .filter(Boolean)
                      .join("\n");
                  return (
                    <li
                      classList={{
                        head: wt.current,
                        off: !!ref()?.hidden || wt.prunable,
                        same: !wt.current && !ref()?.hidden && !!head() && head() === props.selectedCommit,
                      }}
                      aria-current={wt.current ? "true" : undefined}
                      onContextMenu={(e) =>
                        props.menu(e, [
                          { label: t("worktree.open"), disabled: wt.current || wt.bare || wt.prunable, run: () => props.worktreeActions.open(wt.path) },
                          { label: t("worktree.jump"), disabled: !head() || !!ref()?.hidden, run: () => void (head() && props.onJump(head()!)) },
                          ...(ref() ? [null, { label: ref()!.hidden ? t("menu.show") : t("menu.hide"), run: () => toggle(ref()!) }] : []),
                          null,
                          { label: t("menu.copyPath"), run: () => copyText(wt.path) },
                          ...(wt.main
                            ? []
                            : [
                                null,
                                wt.locked != null
                                  ? { label: t("worktree.unlock"), run: () => props.worktreeActions.lock(wt.path, false) }
                                  : { label: t("worktree.lock"), run: () => props.worktreeActions.lock(wt.path, true) },
                              ]),
                          ...(wt.main || wt.current
                            ? []
                            : wt.movedTo
                              ? [{ label: t("worktree.repair"), run: () => props.worktreeActions.repair(wt.path) }]
                              : wt.prunable
                                ? [{ label: t("worktree.prune"), run: () => props.worktreeActions.prune() }]
                              : [{ label: t("worktree.remove"), disabled: !props.branches, danger: true, run: () => props.worktreeActions.remove(wt.path) }]),
                        ])
                      }
                    >
                      <Show when={ref()} fallback={<span class="checkbox-space" />}>
                        {(r) => <input type="checkbox" checked={!r().hidden} onChange={() => toggle(r())} title={t("refs.toggle")} />}
                      </Show>
                      <button
                        class="ref-name"
                        title={title()}
                        disabled={wt.bare || wt.prunable}
                        // The one being viewed has nowhere to go; clicking it shows where its HEAD is.
                        onClick={() => (wt.current ? wt.head && props.onJump(wt.head) : props.worktreeActions.open(wt.path))}
                      >
                        <Show when={wt.current}>
                          <span class="head-mark" aria-hidden="true">
                            ●
                          </span>
                        </Show>
                        <RefIcon kind="worktree" />
                        {wt.name}
                        <span class="dim worktree-branch"> {wt.main ? `${wt.branch ?? t("worktree.detached")} · ${t(wt.bare ? "worktree.bare" : "worktree.main")}` : (wt.branch ?? t("worktree.detached"))}</span>
                      </button>
                      <span class="track">
                        <Show when={wt.locked != null}>
                          <span class="dim" title={wt.locked ? t("worktree.lockedWhy", { reason: wt.locked }) : t("worktree.locked")}>
                            <Icon name="auth" size={11} />
                          </span>
                        </Show>
                        <Show when={changes() > 0}>
                          <span class="repo-changes" title={t("worktree.changes", { count: changes() })}>
                            ●{changes()}
                          </span>
                        </Show>
                      </span>
                    </li>
                  );
                }}
              </For>
            </ul>
            </Show>
          </section>
        </Show>
      </div>
    </aside>
  );
}
