// Working changes — unstaged, staged, and the commit message.

import { createEffect, createMemo, createSignal, For, on, Show, untrack } from "solid-js";
import { api, type PatchOf, type WorkEntry, type WorkStatus } from "../api";
import { formatNumber, type MessageKey, t } from "../i18n";
import type { ConfirmRequest } from "./Confirm";
import { copyText, type MenuItem } from "./ContextMenu";
import { mac, shortcutAttrs, withKey } from "../shortcuts";
import Icon from "./Icon";

export interface WorkSelection {
  path: string;
  staged: boolean;
}

interface Props {
  session: number;
  status: WorkStatus;
  selected: WorkSelection | undefined;
  onSelect: (selection: WorkSelection) => void;
  /** New status after changing the repository. */
  onStatus: (status: WorkStatus) => void;
  /** A commit changed the graph. */
  onCommitted: (id: string) => void;
  onError: (e: unknown) => void;
  confirm: (request: ConfirmRequest) => void;
  messageRef: (el: HTMLTextAreaElement) => void;
  menu: (event: MouseEvent, items: (MenuItem | null)[]) => void;
  /** Opens this file in edit mode. */
  onOpenInEdit?: (path: string) => void;
  /** Opens a repository inside this one (a submodule or one of its own), by its path relative to the top. */
  onOpenNested?: (path: string) => void;
  /// A repository inside was added to `.gitignore`: lists of them show it as ignored now.
  onNestedIgnored?: () => void;
  /// Context menu items making a patch, for an entry or a whole list.
  patchItems?: (of: PatchOf) => MenuItem[];
  /// Opens the dialog applying a patch to the working folder.
  onApplyPatch?: () => void;
}

/// A submodule with changes in the working folder: discarding them would change the submodule's own repository.
const lockedSubmodule = (e: WorkEntry) => !!e.submodule;
/// Conflicts are resolved in the conflict screen, and a repository of its own inside is never staged.
const canStage = (e: WorkEntry) => e.code !== "U" && !e.nestedRepo;
const canDiscard = (e: WorkEntry) => canStage(e) && !lockedSubmodule(e);

/// `list` with each entry equal to one in `seen` (by path) swapped for that object, so a keyed `For` keeps its row.
/// `seen` is left holding this list's entries for next time.
function reuse(seen: Map<string, WorkEntry>, list: WorkEntry[]): WorkEntry[] {
  const out = list.map((e) => {
    const old = seen.get(e.path);
    return old && JSON.stringify(old) === JSON.stringify(e) ? old : e;
  });
  seen.clear();
  for (const e of out) seen.set(e.path, e);
  return out;
}

/// The two lists rows are picked in. A pick never spans both.
type ListId = "pending" | "staged";
const listOf = (staged: boolean): ListId => (staged ? "staged" : "pending");

/// Ctrl/⌘ Backspace on a Mac (its Delete key is Backspace), Delete everywhere: discards the picked rows.
const discardKey = (e: KeyboardEvent) =>
  !e.altKey && !e.shiftKey && ((e.key === "Delete" && !e.ctrlKey && !e.metaKey) || (mac && e.metaKey && e.key === "Backspace"));

export default function WorkPanel(props: Props) {
  const [message, setMessage] = createSignal("");
  const [amend, setAmend] = createSignal(false);
  const [busy, setBusy] = createSignal(false);
  // Set only while a commit runs, so staging and other changes don't label the button "Committing…".
  const [committing, setCommitting] = createSignal(false);
  const [done, setDone] = createSignal("");

  // "Committed abc123" is about the moment just after: a new message, another branch, or another repository ends it.
  // Amending needs a commit to amend; once there is none (an orphan branch), the box can't stay on.
  createEffect(
    on([() => props.session, () => props.status.branch, () => message() !== ""], ([, , typing], before) => {
      // Not on the commit's own changes (the message cleared, HEAD moved): only typing again or going elsewhere.
      if (before && (typing || before[0] !== props.session || before[1] !== props.status.branch)) setDone("");
    }),
  );
  createEffect(() => {
    if (!props.status.head) setAmend(false);
  });

  // Every status brings fresh objects, even for rows that didn't change, and `For` would rebuild all the rows — taking
  // the keyboard focus with them, as a status that lands just after a key would. Rows equal to before keep their object.
  const pendingRows = new Map<string, WorkEntry>();
  const stagedRows = new Map<string, WorkEntry>();
  const pending = createMemo(() => reuse(pendingRows, [...props.status.conflicted, ...props.status.unstaged, ...props.status.untracked]));
  const stagedList = createMemo(() => reuse(stagedRows, props.status.staged));
  /// Staging a conflicted file means "resolved". It must be resolved in the conflict screen, so it isn't touched here.
  /// A repository of its own inside this one is never staged (it would go in as an embedded repository).
  const stageable = () => [...props.status.unstaged, ...props.status.untracked.filter((e) => !e.nestedRepo)];
  const nestedCount = () => props.status.untracked.filter((e) => e.nestedRepo).length;
  const pendingTotal = () => props.status.conflicted.length + props.status.unstagedTotal + props.status.untrackedTotal;

  // Picked rows: several can be staged, unstaged or discarded at once. Always holds the row whose diff is shown
  // (`props.selected`) when that is in the same list. The anchor is where a Shift range starts.
  const [picked, setPicked] = createSignal<{ list: ListId; paths: Set<string>; anchor: string }>();
  const entriesOf = (list: ListId) => (list === "staged" ? stagedList() : pending());
  /// Picked entries of a list, in list order. Those gone since (staged, discarded, committed) drop out by themselves.
  const pickedIn = (list: ListId) => {
    const p = picked();
    return p && p.list === list ? entriesOf(list).filter((e) => p.paths.has(e.path)) : [];
  };
  const isPicked = (path: string, staged: boolean) => {
    const p = picked();
    return !!p && p.list === listOf(staged) && p.paths.has(path);
  };
  const pickOne = (path: string, staged: boolean) => setPicked({ list: listOf(staged), paths: new Set([path]), anchor: path });
  /// Rows from `from` to `to`, in list order. A missing anchor starts at `to`.
  function pickRange(list: ListId, from: string, to: string) {
    const entries = entriesOf(list);
    const j = entries.findIndex((e) => e.path === to);
    const found = entries.findIndex((e) => e.path === from);
    const i = found < 0 ? j : found;
    const paths = new Set(entries.slice(Math.min(i, j), Math.max(i, j) + 1).map((e) => e.path));
    setPicked({ list, paths, anchor: found < 0 ? to : from });
  }
  /// The one row of a list that Tab stops at; ↑↓ move within the list. The row shown in the diff, else the first
  /// picked, else the first row. Worked out once per list, not per row: lists run to thousands of rows.
  function tabStopOf(list: ListId) {
    return createMemo(() => {
      const entries = entriesOf(list);
      const sel = props.selected;
      if (sel && listOf(sel.staged) === list && entries.some((e) => e.path === sel.path)) return sel.path;
      const p = picked();
      const first = p?.list === list ? entries.find((e) => p.paths.has(e.path)) : undefined;
      return (first ?? entries[0])?.path;
    });
  }
  const tabStops = { pending: tabStopOf("pending"), staged: tabStopOf("staged") };

  /// What a row's action applies to: the whole pick if the row is in it, else that row alone.
  const targets = (entry: WorkEntry, staged: boolean) => (isPicked(entry.path, staged) ? pickedIn(listOf(staged)) : [entry]);

  // A new status: rows gone from a list (staged, discarded, committed, changed back) leave the pick, so one coming
  // back later doesn't come back picked.
  createEffect(
    on(
      () => props.status,
      () => {
        const p = untrack(picked);
        if (!p) return;
        const here = new Set(entriesOf(p.list).map((e) => e.path));
        const paths = new Set([...p.paths].filter((path) => here.has(path)));
        if (paths.size === p.paths.size) return;
        setPicked(paths.size > 0 ? { ...p, paths } : undefined);
      },
      { defer: true },
    ),
  );

  // The diff moved to a row outside the pick (another list, a click elsewhere, a status change): the pick follows it.
  createEffect(
    on(
      () => props.selected,
      (sel) => {
        if (!sel) return setPicked(undefined);
        if (!untrack(() => isPicked(sel.path, sel.staged))) pickOne(sel.path, sel.staged);
      },
    ),
  );

  function clickRow(e: MouseEvent, entry: WorkEntry, staged: boolean) {
    const list = listOf(staged);
    const p = picked();
    const same = p?.list === list;
    if ((e.ctrlKey || e.metaKey) && same) {
      const paths = new Set(p.paths);
      if (paths.has(entry.path)) {
        if (paths.size === 1) return;
        paths.delete(entry.path);
        setPicked({ list, paths, anchor: entry.path });
        // The diff shows a picked file: move it off the one just left out.
        if (props.selected?.path === entry.path && props.selected.staged === staged) {
          const next = entriesOf(list).find((x) => paths.has(x.path));
          if (next) props.onSelect({ path: next.path, staged });
        }
        return;
      }
      paths.add(entry.path);
      setPicked({ list, paths, anchor: entry.path });
    } else if (e.shiftKey && same) {
      pickRange(list, p.anchor, entry.path);
    } else {
      pickOne(entry.path, staged);
    }
    props.onSelect({ path: entry.path, staged });
  }

  const focusRow = (list: HTMLElement, path: string) =>
    [...list.querySelectorAll<HTMLElement>(".work-open")].find((b) => b.dataset.path === path)?.focus();

  /// After a key staged, unstaged or discarded rows, they have left the list and the keyboard with them. Puts it on the
  /// row now where the first of them was (or the last row), and shows that one, so the keys can go on down the list.
  /// Not if focus went somewhere on purpose meanwhile.
  function refocus(list: HTMLElement, staged: boolean, index: number) {
    requestAnimationFrame(() => {
      const now = document.activeElement;
      if (now && now !== document.body && !list.contains(now)) return;
      if (now instanceof HTMLElement && list.contains(now) && now.isConnected) return;
      const entries = entriesOf(listOf(staged));
      const to = entries[Math.min(index, entries.length - 1)];
      if (!to) return;
      pickOne(to.path, staged);
      props.onSelect({ path: to.path, staged });
      focusRow(list, to.path);
    });
  }

  /// Keys on a list's rows: ↑↓ move, Shift extends, Ctrl/⌘ A picks all, Space/Enter stage or unstage, Delete discards.
  function listKey(e: KeyboardEvent, staged: boolean) {
    const target = e.target as HTMLElement;
    const path = target.closest<HTMLElement>(".work-open")?.dataset.path;
    if (path === undefined) return;
    const list = listOf(staged);
    const entries = entriesOf(list);
    const entry = entries.find((x) => x.path === path);
    if (!entry) return;
    const mod = e.ctrlKey || e.metaKey;
    if ((e.key === "ArrowDown" || e.key === "ArrowUp") && !mod && !e.altKey) {
      e.preventDefault();
      const to = entries[entries.indexOf(entry) + (e.key === "ArrowDown" ? 1 : -1)];
      if (!to) return;
      const p = picked();
      if (e.shiftKey) pickRange(list, p?.list === list ? p.anchor : path, to.path);
      else pickOne(to.path, staged);
      props.onSelect({ path: to.path, staged });
      focusRow(e.currentTarget as HTMLElement, to.path);
    } else if (mod && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "a") {
      e.preventDefault();
      setPicked({ list, paths: new Set(entries.map((x) => x.path)), anchor: entries[0].path });
      if (!props.selected || props.selected.staged !== staged) props.onSelect({ path, staged });
    } else if ((e.key === " " || e.key === "Enter") && !mod && !e.altKey && !e.shiftKey) {
      const rows = targets(entry, staged);
      // Nothing here can be staged (a conflict, a repository inside): the key opens the row, as a click does.
      if (!staged && !rows.some(canStage)) return;
      e.preventDefault();
      const el = e.currentTarget as HTMLElement;
      const index = entries.indexOf(rows[0] ?? entry);
      void (staged ? unstageEntries(rows) : stageEntries(rows)).then((ok) => ok && refocus(el, staged, index));
    } else if (!staged && discardKey(e)) {
      e.preventDefault();
      const rows = targets(entry, false);
      const el = e.currentTarget as HTMLElement;
      const index = entries.indexOf(rows[0] ?? entry);
      discard(rows, () => refocus(el, false, index));
    } else if (e.key === "Escape" && pickedIn(list).length > 1) {
      e.preventDefault();
      e.stopPropagation();
      pickOne(props.selected?.staged === staged ? props.selected.path : path, staged);
    }
  }

  /// Wraps calls that change the repository — one at a time, sending up the new status when done. A status for a
  /// repository left meanwhile isn't sent: it would show on the one now open. Whether it went through.
  async function change(run: () => Promise<WorkStatus>): Promise<boolean> {
    if (busy()) return false;
    const session = props.session;
    setBusy(true);
    try {
      const status = await run();
      if (session !== props.session) return false;
      props.onStatus(status);
      return true;
    } catch (e) {
      if (session === props.session) props.onError(e);
      return false;
    } finally {
      setBusy(false);
    }
  }

  const stage = (paths: string[]) => change(() => api.stage(props.session, paths));
  async function stageAll() {
    const skipped = nestedCount();
    if ((await change(() => api.stageAll(props.session))) && skipped > 0) setDone(t("work.stageAllSkipped", { count: skipped }));
  }
  const unstage = (paths: string[]) => change(() => api.unstage(props.session, paths));
  /// Stages what can be. Says how many were left out (conflicts, repositories inside).
  async function stageEntries(entries: WorkEntry[]): Promise<boolean> {
    const ok = entries.filter(canStage);
    if (ok.length === 0) return false;
    const staged = await stage(ok.map((e) => e.path));
    if (staged && ok.length < entries.length) setDone(t("work.pickedSkipped", { count: entries.length - ok.length }));
    return staged;
  }
  const unstageEntries = (entries: WorkEntry[]) => (entries.length > 0 ? unstage(entries.map((e) => e.path)) : Promise.resolve(false));

  /// `done` runs once the changes are gone, not when the dialog is cancelled.
  async function discard(all: WorkEntry[], done?: () => void) {
    const entries = all.filter(canDiscard);
    if (entries.length === 0) return;
    const session = props.session;
    const paths = entries.map((e) => e.path);
    let token: string;
    try {
      token = await api.discardPreview(session, paths);
    } catch (e) {
      if (session === props.session) props.onError(e);
      return;
    }
    if (session !== props.session) return;
    const untracked = entries.filter((e) => e.code === "?").length;
    const skipped = all.length - entries.length;
    const notes = [
      untracked > 0 ? `${t("confirm.discardUntracked")} (${untracked})` : "",
      skipped > 0 ? t("work.pickedSkipped", { count: skipped }) : "",
    ].filter(Boolean);
    props.confirm({
      title: t("confirm.discardTitle"),
      body: t("confirm.discardBody"),
      items: entries.map((e) => e.path),
      note: notes.length > 0 ? notes.join(" ") : undefined,
      run: () => session === props.session && void change(() => api.discard(session, paths, token)).then((ok) => ok && done?.()),
    });
  }

  async function ignoreNested(path: string) {
    if (await change(() => api.ignoreNested(props.session, path))) props.onNestedIgnored?.();
  }

  async function toggleAmend(on: boolean) {
    setAmend(on);
    // When amending, start from the previous commit's message. Don't overwrite anything already typed.
    if (on && !message().trim() && props.status.head) {
      const session = props.session;
      const last = await api.commitDetail(session, props.status.head).catch(() => undefined);
      if (last && session === props.session && amend() && !message().trim()) setMessage(last.message.trimEnd());
    }
  }

  async function commit() {
    if (busy()) return;
    setBusy(true);
    setCommitting(true);
    setDone("");
    const session = props.session;
    try {
      const result = await api.commit(session, message(), amend());
      // Committed in a repository left meanwhile: done there, but nothing here to update.
      if (session !== props.session) return;
      setMessage("");
      setAmend(false);
      setDone(t("work.committed", { id: result.id.slice(0, 8) }));
      props.onStatus(result.status);
      props.onCommitted(result.id);
    } catch (e) {
      if (session === props.session) props.onError(e);
    } finally {
      setCommitting(false);
      setBusy(false);
    }
  }

  const canCommit = () => !busy() && message().trim().length > 0 && (props.status.stagedTotal > 0 || amend());

  /// Context menu for an entry. Conflicted files must be resolved in the conflict screen, so stage and discard aren't offered.
  function entryMenu(event: MouseEvent, entry: WorkEntry, staged: boolean) {
    const several = targets(entry, staged);
    if (several.length > 1) return pickedMenu(event, several, staged);
    // A right click outside the pick works on that row alone, so the pick shouldn't stay lit as if it applied.
    if (!isPicked(entry.path, staged) && pickedIn(listOf(staged)).length > 1) pickOne(entry.path, staged);
    const items: (MenuItem | null)[] = [{ label: t("menu.viewDiff"), run: () => props.onSelect({ path: entry.path, staged }) }];
    const nested = entry.nestedRepo || !!entry.submodule;
    // A deleted file isn't in the working folder, so there's nothing to open. A repository isn't a file to edit.
    if (props.onOpenInEdit) {
      items.push({ label: t("menu.openInEdit"), disabled: entry.code[0] === "D" || nested, run: () => props.onOpenInEdit?.(entry.path) });
    }
    if (nested && props.onOpenNested) items.push({ label: t("folder.openNested"), run: () => props.onOpenNested?.(entry.path.replace(/\/$/, "")) });
    if (entry.nestedRepo) items.push({ label: t("work.ignoreNested"), disabled: busy(), run: () => void ignoreNested(entry.path) });
    if (entry.code !== "U") {
      items.push(null);
      if (staged) items.push({ label: t("work.unstage"), disabled: busy(), run: () => void unstage([entry.path]) });
      else {
        items.push({ label: t("work.stage"), disabled: busy() || entry.nestedRepo, run: () => void stage([entry.path]) });
        items.push({
          label: t("work.discard"),
          disabled: busy() || entry.nestedRepo || lockedSubmodule(entry),
          danger: true,
          run: () => discard([entry]),
        });
      }
    }
    // A conflict has its own screen, and a repository inside has no patch.
    if (props.patchItems && entry.code !== "U" && !entry.nestedRepo) items.push(null, ...props.patchItems({ kind: "work", staged, paths: [entry.path] }));
    items.push(null, { label: t("menu.copyPath"), run: () => copyText(entry.path) });
    props.menu(event, items);
  }

  /// Context menu for several picked rows.
  function pickedMenu(event: MouseEvent, entries: WorkEntry[], staged: boolean) {
    const paths = entries.map((e) => e.path);
    const items: (MenuItem | null)[] = [];
    if (staged) items.push({ label: t("work.unstagePicked", { count: entries.length }), disabled: busy(), run: () => void unstageEntries(entries) });
    else {
      const stageable = entries.filter(canStage).length;
      const discardable = entries.filter(canDiscard).length;
      items.push({ label: t("work.stagePicked", { count: stageable }), disabled: busy() || stageable === 0, run: () => void stageEntries(entries) });
      items.push({ label: t("work.discardPicked", { count: discardable }), disabled: busy() || discardable === 0, danger: true, run: () => discard(entries) });
    }
    const patchable = entries.filter((e) => e.code !== "U" && !e.nestedRepo).map((e) => e.path);
    if (props.patchItems && patchable.length > 0) items.push(null, ...props.patchItems({ kind: "work", staged, paths: patchable }));
    items.push(null, { label: t("work.copyPaths", { count: paths.length }), run: () => copyText(paths.join("\n")) });
    props.menu(event, items);
  }

  /// Context menu for a list's header or empty space: a patch of all of it, and applying one.
  function listMenu(event: MouseEvent, staged: boolean) {
    if ((event.target as HTMLElement).closest(".work-row")) return;
    const items: (MenuItem | null)[] = [];
    const any = staged ? props.status.staged.length > 0 : props.status.unstaged.length + props.status.untracked.length > 0;
    if (props.patchItems) items.push(...props.patchItems({ kind: "work", staged }).map((i) => ({ ...i, disabled: !any })));
    if (props.onApplyPatch) items.push(null, { label: t("patch.applyCmd"), disabled: busy(), run: () => props.onApplyPatch?.() });
    if (items.length === 0) return;
    event.preventDefault();
    props.menu(event, items);
  }

  // A list is a listbox of options, one Tab stop each. The row buttons are for the mouse: the keyboard has Space, Enter,
  // Delete and the context menu key on the option, so they are left out of Tab and of what assistive technology reads.
  const Entry = (p: { entry: WorkEntry; staged: boolean }) => {
    const lit = () => isPicked(p.entry.path, p.staged) || (props.selected?.path === p.entry.path && props.selected?.staged === p.staged);
    return (
      <div
        class="file-row work-row"
        classList={{ on: lit() }}
        onContextMenu={(e) => entryMenu(e, p.entry, p.staged)}
      >
        <button
          class="work-open"
          role="option"
          data-path={p.entry.path}
          aria-selected={lit()}
          tabIndex={tabStops[listOf(p.staged)]() === p.entry.path ? 0 : -1}
          title={p.entry.oldPath ? `${p.entry.oldPath} → ${p.entry.path}` : p.entry.path}
          onClick={(e) => clickRow(e, p.entry, p.staged)}
        >
          <span class={`status status-${p.entry.code === "?" ? "A" : p.entry.code}`} title={t(`status.${p.entry.code}` as MessageKey)}>
            {p.entry.code}
          </span>
          <span class="file-name">{p.entry.path}</span>
          <Show when={p.entry.nestedRepo || p.entry.submodule}>
            <span class="tree-worktree">{p.entry.nestedRepo ? t("work.nestedRepo") : t("work.submodule")}</span>
          </Show>
        </button>
        <Show
          when={p.staged || p.entry.code === "U"}
          fallback={
            <>
              <button
                class="icon"
                tabIndex={-1}
                aria-hidden="true"
                title={p.entry.nestedRepo ? t("work.nestedRepoLocked") : lockedSubmodule(p.entry) ? t("work.submoduleLocked") : t("work.discard")}
                aria-label={t("work.discard")}
                disabled={busy() || p.entry.nestedRepo || lockedSubmodule(p.entry)}
                onClick={() => discard(targets(p.entry, false))}
              >
                <Icon name="undo" size={13} />
              </button>
              <button
                class="icon"
                tabIndex={-1}
                aria-hidden="true"
                title={p.entry.nestedRepo ? t("work.nestedRepoLocked") : t("work.stage")}
                aria-label={t("work.stage")}
                disabled={busy() || p.entry.nestedRepo}
                onClick={() => void stageEntries(targets(p.entry, false))}
              >
                +
              </button>
            </>
          }
        >
          <Show when={p.staged}>
            <button class="icon" tabIndex={-1} aria-hidden="true" title={t("work.unstage")} aria-label={t("work.unstage")} disabled={busy()} onClick={() => void unstageEntries(targets(p.entry, true))}>
              −
            </button>
          </Show>
        </Show>
      </div>
    );
  };

  /// Shown over a list while several of its rows are picked: how many, and what can be done to them all.
  const PickedBar = (p: { staged: boolean }) => {
    const entries = () => pickedIn(listOf(p.staged));
    const stageable = () => entries().filter(canStage).length;
    const discardable = () => entries().filter(canDiscard).length;
    // On the changes list only: conflicts and repositories inside can't be staged, and submodules can't be discarded
    // on top of those. Said apart, so each matches its button's count.
    const noStage = () => (p.staged ? 0 : entries().length - stageable());
    const noDiscard = () => (p.staged ? 0 : stageable() - discardable());
    // Only when the list is cut — more changes than the core sends (2,000 of each kind) — and every row listed is
    // picked: the rest beyond the list isn't in the pick. Rows scrolled out of view are listed, so they are.
    const listed = () => entriesOf(listOf(p.staged)).length;
    const total = () => (p.staged ? props.status.stagedTotal : pendingTotal());
    const shownOnly = () => total() > listed() && entries().length === listed();
    return (
      <Show when={entries().length > 1}>
        <div class="work-picked">
          <span class="dim grow-text">
            {t("work.picked", { count: entries().length })}
            <Show when={noStage() > 0}> · {t("work.pickedNoStage", { count: noStage() })}</Show>
            <Show when={noDiscard() > 0}> · {t("work.pickedNoDiscard", { count: noDiscard() })}</Show>
            <Show when={shownOnly()}> · {t("work.pickedShownOnly", { shown: formatNumber(listed()), total: formatNumber(total()) })}</Show>
          </span>
          <Show
            when={!p.staged}
            fallback={
              <button class="quiet" disabled={busy()} onClick={() => void unstageEntries(entries())}>
                {t("work.unstagePicked", { count: entries().length })}
              </button>
            }
          >
            <button class="quiet danger-text" disabled={busy() || discardable() === 0} onClick={() => discard(entries())}>
              {t("work.discardPicked", { count: discardable() })}
            </button>
            <button class="quiet" disabled={busy() || stageable() === 0} onClick={() => void stageEntries(entries())}>
              {t("work.stagePicked", { count: stageable() })}
            </button>
          </Show>
        </div>
      </Show>
    );
  };

  return (
    <aside class="detail work">
      <section class="files" onContextMenu={(e) => listMenu(e, false)}>
        <header>
          <h3>{t("work.unstaged", { count: formatNumber(pendingTotal()) })}</h3>
          <button class="quiet" disabled={busy() || stageable().length === 0} onClick={() => void stageAll()}>
            {t("work.stageAll")}
          </button>
        </header>
        <PickedBar staged={false} />
        <div class="file-list" role="listbox" aria-multiselectable="true" aria-label={t("work.unstaged", { count: formatNumber(pendingTotal()) })} onKeyDown={(e) => listKey(e, false)}>
          <For each={pending()}>{(entry) => <Entry entry={entry} staged={false} />}</For>
        </div>
        <Show when={pendingTotal() > pending().length}>
          <div class="notice">{t("work.more", { total: formatNumber(pendingTotal()), shown: formatNumber(pending().length) })}</div>
        </Show>
      </section>
      <section class="files" onContextMenu={(e) => listMenu(e, true)}>
        <header>
          <h3>{t("work.staged", { count: formatNumber(props.status.stagedTotal) })}</h3>
          <button
            class="quiet"
            disabled={busy() || props.status.staged.length === 0}
            onClick={() => change(() => api.unstageAll(props.session))}
          >
            {t("work.unstageAll")}
          </button>
        </header>
        <PickedBar staged={true} />
        <div class="file-list" role="listbox" aria-multiselectable="true" aria-label={t("work.staged", { count: formatNumber(props.status.stagedTotal) })} onKeyDown={(e) => listKey(e, true)}>
          <For each={stagedList()}>{(entry) => <Entry entry={entry} staged={true} />}</For>
        </div>
      </section>
      <section class="commit-box">
        <textarea
          ref={props.messageRef}
          rows="4"
          aria-label={t("work.message")}
          placeholder={t("work.message")}
          value={message()}
          onInput={(e) => setMessage(e.currentTarget.value)}
          onKeyDown={(e) => {
            if ((e.metaKey || e.ctrlKey) && e.key === "Enter" && canCommit()) void commit();
          }}
          spellcheck={false}
        />
        <label class="check" title={t("work.amendHint")}>
          <input type="checkbox" checked={amend()} disabled={!props.status.head} onChange={(e) => void toggleAmend(e.currentTarget.checked)} />
          {t("work.amend")}
        </label>
        <div class="row end">
          <span class="dim grow-text">
            {done() || (props.status.branch ? t("work.onBranch", { branch: props.status.branch }) : t("work.detached"))}
          </span>
          <button disabled={!canCommit()} onClick={commit} title={withKey(t("work.commit"), "commit")} {...shortcutAttrs("commit")}>
            {committing() ? t("work.committing") : t("work.commit")}
          </button>
        </div>
      </section>
    </aside>
  );
}
