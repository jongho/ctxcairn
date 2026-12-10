// New worktree dialog. Checks out a new branch, an existing branch, or a commit without a branch, in a new folder.
// The folder is suggested from the branch name and follows it until the user edits the folder themselves.

import { createEffect, createSignal, For, on, onCleanup, onMount, Show } from "solid-js";
import { api, type BranchList } from "../api";
import { t } from "../i18n";
import { modal } from "./dialogFocus";

export type WorktreeMode = "new" | "existing" | "detached";

export interface WorktreeCreateRequest {
  mode: WorktreeMode;
  /** The existing branch to check out, for `existing`. */
  branch?: string;
  /** Where a new branch or a detached worktree starts. HEAD when absent. */
  start?: string;
  /** How `start` is shown (a short commit id, or the tag or remote branch). */
  startLabel?: string;
  /** The new branch's name to begin with, for `new`. */
  newName?: string;
  /** The new branch follows `start` (a remote branch) as its upstream. */
  track?: boolean;
}

export default function WorktreeCreate(props: {
  session: number;
  /** Where new worktrees go, from settings. */
  location: "inside" | "sibling";
  /** The folder chosen in settings for new worktrees. Overrides `location`. */
  base?: string;
  /** Opens settings, where the location is chosen. */
  onSettings: () => void;
  branches: BranchList;
  request: WorktreeCreateRequest;
  onCreated: (path: string, open: boolean) => void;
  onError: (e: unknown) => void;
  onClose: () => void;
}) {
  // A branch already checked out somewhere can't be checked out again.
  const free = () => props.branches.branches.filter((b) => !b.current && !b.worktree);
  const [mode, setMode] = createSignal<WorktreeMode>(props.request.mode);
  const [newName, setNewName] = createSignal(props.request.newName ?? "");
  const [existing, setExisting] = createSignal(props.request.branch ?? free()[0]?.name ?? "");
  const [path, setPath] = createSignal("");
  const [edited, setEdited] = createSignal(false);
  const [openAfter, setOpenAfter] = createSignal(true);
  const [busy, setBusy] = createSignal(false);
  let pathBox!: HTMLInputElement;
  // "New branch" focuses its name box. The other modes have none, so the folder box takes the keyboard — otherwise
  // nothing in the dialog has focus and Escape never reaches it.
  onMount(() => props.request.mode !== "new" && pathBox.focus());

  const branchName = () => (mode() === "new" ? newName().trim() : mode() === "existing" ? existing() : "");
  const ready = () => !busy() && !!path().trim() && (mode() !== "new" || !!newName().trim()) && (mode() !== "existing" || !!existing());

  // Suggest a folder for the branch name, unless the user has typed their own. A short pause keeps typing smooth.
  let timer = 0;
  // Answers can come back out of order. Only the latest request's answer is used.
  let asked = 0;
  let disposed = false;
  onCleanup(() => {
    disposed = true;
    window.clearTimeout(timer);
  });
  createEffect(
    on([branchName, mode], ([name]) => {
      if (edited()) return;
      window.clearTimeout(timer);
      timer = window.setTimeout(async () => {
        const ticket = ++asked;
        try {
          const suggested = await api.worktreeSuggest(props.session, name || (mode() === "detached" ? "detached" : ""), props.location, props.base);
          if (disposed || edited() || ticket !== asked) return;
          setPath(suggested);
          // The end of a long path is what tells folders apart, so show that part.
          queueMicrotask(() => (pathBox.scrollLeft = pathBox.scrollWidth));
        } catch (e) {
          // A failure for a request since replaced, or after the dialog closed, says nothing about what is shown.
          if (!disposed && ticket === asked) props.onError(e);
        }
      }, 150);
    }),
  );

  async function create() {
    if (!ready()) return;
    setBusy(true);
    try {
      const target = path().trim();
      const start = props.request.start;
      const created = await api.worktreeAdd(
        props.session,
        mode() === "new"
          ? { path: target, newBranch: newName().trim(), start, track: props.request.track }
          : mode() === "existing"
            ? { path: target, branch: existing() }
            : { path: target, detach: true, start },
      );
      props.onCreated(created, openAfter());
    } catch (e) {
      props.onError(e);
    } finally {
      setBusy(false);
    }
  }

  return (
    <div class="overlay" onClick={() => !busy() && props.onClose()}>
      <form
        ref={modal}
        class="dialog worktree-create"
        role="dialog"
        aria-label={t("worktree.createTitle")}
        onClick={(e) => e.stopPropagation()}
        onSubmit={(e) => {
          e.preventDefault();
          void create();
        }}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.preventDefault();
            e.stopPropagation();
            if (!busy()) props.onClose();
          }
        }}
      >
        <h2>{t("worktree.createTitle")}</h2>
        <div class="segmented" role="group">
          <For each={["new", "existing", "detached"] as WorktreeMode[]}>
            {(m) => (
              <button type="button" classList={{ on: mode() === m }} onClick={() => setMode(m)}>
                {t(m === "new" ? "worktree.modeNew" : m === "existing" ? "worktree.modeExisting" : "worktree.modeDetached")}
              </button>
            )}
          </For>
        </div>
        <Show when={mode() === "new"}>
          <label class="wt-field">
            <span>{t("worktree.branchName")}</span>
            <input
              type="text"
              value={newName()}
              onInput={(e) => setNewName(e.currentTarget.value)}
              ref={(el) => queueMicrotask(() => el.focus())}
              spellcheck={false}
            />
          </label>
        </Show>
        <Show when={mode() === "existing"}>
          <Show
            when={free().length > 0}
            fallback={
              <div class="wt-field">
                <span>{t("worktree.pickBranch")}</span>
                <p class="dim">{t("worktree.noFreeBranch")}</p>
              </div>
            }
          >
            <label class="wt-field">
              <span>{t("worktree.pickBranch")}</span>
              <select value={existing()} onChange={(e) => setExisting(e.currentTarget.value)}>
                <For each={free()}>{(b) => <option value={b.name}>{b.name}</option>}</For>
              </select>
            </label>
          </Show>
        </Show>
        <Show when={mode() !== "existing"}>
          <p class="dim worktree-start">{t("worktree.startAt", { at: props.request.startLabel ?? t("worktree.startHead") })}</p>
        </Show>
        <label class="wt-field">
          <span>{t("worktree.path")}</span>
          <input
            ref={pathBox}
            type="text"
            value={path()}
            onInput={(e) => {
              setEdited(true);
              setPath(e.currentTarget.value);
            }}
            spellcheck={false}
          />
        </label>
        <p class="dim worktree-hint">
          {t("worktree.pathHint")}
          {/* Inside the repository is the default; say what that means for other tools, and where to change it. */}
          <Show when={props.location === "inside" && !props.base}>
            {" "}
            {t("worktree.insideHint")}{" "}
            <button type="button" class="link" disabled={busy()} onClick={props.onSettings}>
              {t("worktree.changeLocation")}
            </button>
          </Show>
        </p>
        <label class="check">
          <input type="checkbox" checked={openAfter()} onChange={(e) => setOpenAfter(e.currentTarget.checked)} />
          {t("worktree.openAfter")}
        </label>
        <div class="row end">
          <button type="button" class="secondary" disabled={!!busy()} onClick={props.onClose}>
            {t("confirm.cancel")}
          </button>
          <button type="submit" disabled={!ready()}>
            {busy() ? t("worktree.creating") : t("worktree.create")}
          </button>
        </div>
      </form>
    </div>
  );
}
