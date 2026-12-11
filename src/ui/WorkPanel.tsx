// Working changes — unstaged, staged, and the commit message.

import { createEffect, createSignal, For, on, Show } from "solid-js";
import { api, type PatchOf, type WorkEntry, type WorkStatus } from "../api";
import { formatNumber, type MessageKey, t } from "../i18n";
import type { ConfirmRequest } from "./Confirm";
import { copyText, type MenuItem } from "./ContextMenu";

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

export default function WorkPanel(props: Props) {
  const [message, setMessage] = createSignal("");
  const [amend, setAmend] = createSignal(false);
  const [busy, setBusy] = createSignal(false);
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

  const pending = () => [...props.status.conflicted, ...props.status.unstaged, ...props.status.untracked];
  /// Staging a conflicted file means "resolved". It must be resolved in the conflict screen, so it isn't touched here.
  /// A repository of its own inside this one is never staged (it would go in as an embedded repository).
  const stageable = () => [...props.status.unstaged, ...props.status.untracked.filter((e) => !e.nestedRepo)];
  const nestedCount = () => props.status.untracked.filter((e) => e.nestedRepo).length;
  const pendingTotal = () => props.status.conflicted.length + props.status.unstagedTotal + props.status.untrackedTotal;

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

  function discard(entries: WorkEntry[]) {
    const untracked = entries.filter((e) => e.code === "?").length;
    props.confirm({
      title: t("confirm.discardTitle"),
      body: t("confirm.discardBody"),
      items: entries.map((e) => e.path),
      note: untracked > 0 ? `${t("confirm.discardUntracked")} (${untracked})` : undefined,
      run: () => void change(() => api.discard(props.session, entries.map((e) => e.path))),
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
      setBusy(false);
    }
  }

  const canCommit = () => !busy() && message().trim().length > 0 && (props.status.stagedTotal > 0 || amend());

  /// Context menu for an entry. Conflicted files must be resolved in the conflict screen, so stage and discard aren't offered.
  function entryMenu(event: MouseEvent, entry: WorkEntry, staged: boolean) {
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

  const Entry = (p: { entry: WorkEntry; staged: boolean }) => (
    <div
      class="file-row work-row"
      classList={{ on: props.selected?.path === p.entry.path && props.selected?.staged === p.staged }}
      onContextMenu={(e) => entryMenu(e, p.entry, p.staged)}
    >
      <button
        class="work-open"
        title={p.entry.oldPath ? `${p.entry.oldPath} → ${p.entry.path}` : p.entry.path}
        onClick={() => props.onSelect({ path: p.entry.path, staged: p.staged })}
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
              title={p.entry.nestedRepo ? t("work.nestedRepoLocked") : lockedSubmodule(p.entry) ? t("work.submoduleLocked") : t("work.discard")}
              aria-label={t("work.discard")}
              disabled={busy() || p.entry.nestedRepo || lockedSubmodule(p.entry)}
              onClick={() => discard([p.entry])}
            >
              ↺
            </button>
            <button
              class="icon"
              title={p.entry.nestedRepo ? t("work.nestedRepoLocked") : t("work.stage")}
              aria-label={t("work.stage")}
              disabled={busy() || p.entry.nestedRepo}
              onClick={() => stage([p.entry.path])}
            >
              +
            </button>
          </>
        }
      >
        <Show when={p.staged}>
          <button class="icon" title={t("work.unstage")} aria-label={t("work.unstage")} disabled={busy()} onClick={() => unstage([p.entry.path])}>
            −
          </button>
        </Show>
      </Show>
    </div>
  );

  return (
    <aside class="detail work">
      <section class="files" onContextMenu={(e) => listMenu(e, false)}>
        <header>
          <h3>{t("work.unstaged", { count: formatNumber(pendingTotal()) })}</h3>
          <button class="quiet" disabled={busy() || stageable().length === 0} onClick={() => void stageAll()}>
            {t("work.stageAll")}
          </button>
        </header>
        <div class="file-list">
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
        <div class="file-list">
          <For each={props.status.staged}>{(entry) => <Entry entry={entry} staged={true} />}</For>
        </div>
      </section>
      <section class="commit-box">
        <textarea
          ref={props.messageRef}
          rows="4"
          placeholder={t("work.message")}
          value={message()}
          onInput={(e) => setMessage(e.currentTarget.value)}
          onKeyDown={(e) => {
            if ((e.metaKey || e.ctrlKey) && e.key === "Enter" && canCommit()) void commit();
          }}
          spellcheck={false}
        />
        <label class="check">
          <input type="checkbox" checked={amend()} disabled={!props.status.head} onChange={(e) => void toggleAmend(e.currentTarget.checked)} />
          {t("work.amend")}
        </label>
        <div class="row end">
          <span class="dim grow-text">
            {done() || (props.status.branch ? t("work.onBranch", { branch: props.status.branch }) : t("work.detached"))}
          </span>
          <button disabled={!canCommit()} onClick={commit} title="Ctrl/⌘ Enter">
            {busy() ? t("work.committing") : t("work.commit")}
          </button>
        </div>
      </section>
    </aside>
  );
}
