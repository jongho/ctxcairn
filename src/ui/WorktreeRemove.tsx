// Remove worktree dialog. Says what would be lost before removing: changed files, and commits nothing else reaches.
// With changes, the remove button discards them (`--force`). The branch is deleted only on request, and only when
// it has no commits of its own.

import { createResource, createSignal, For, Show } from "solid-js";
import { api, type WorktreeInfo } from "../api";
import { t } from "../i18n";
import { modal } from "./dialogFocus";

export default function WorktreeRemove(props: {
  session: number;
  path: string;
  onRemoved: (list: WorktreeInfo[]) => void;
  /** The worktree list after unlocking from here, so the sidebar's lock icon follows at once. */
  onUnlocked: (list: WorktreeInfo[]) => void;
  onError: (e: unknown) => void;
  onClose: () => void;
}) {
  // Whether the last preview failed. The error itself goes to `onError`; the dialog says it couldn't check.
  const [failed, setFailed] = createSignal(false);
  const [preview, { refetch }] = createResource(
    () => props.path,
    (path) =>
      api.worktreeRemovePreview(props.session, path).then(
        (p) => (setFailed(false), p),
        (e) => (setFailed(true), props.onError(e), undefined),
      ),
  );
  const [deleteBranch, setDeleteBranch] = createSignal(false);
  const [busy, setBusy] = createSignal(false);
  // Not while removing: the result still has to come back to whoever opened the dialog.
  const close = () => !busy() && props.onClose();
  const canDeleteBranch = () => !!preview()?.branch && preview()!.unique === 0;
  const force = () => (preview()?.changesTotal ?? 0) > 0;

  async function remove() {
    setBusy(true);
    try {
      props.onRemoved(await api.worktreeRemove(props.session, props.path, force(), deleteBranch() && canDeleteBranch(), preview()!.token));
    } catch (e) {
      setDeleteBranch(false);
      void refetch();
      props.onError(e);
    } finally {
      setBusy(false);
    }
  }

  return (
    <div class="overlay" onClick={close}>
      <div
        ref={modal}
        class="dialog worktree-remove"
        role="alertdialog"
        aria-label={t("worktree.removeTitle")}
        onClick={(e) => e.stopPropagation()}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.preventDefault();
            e.stopPropagation();
            close();
          }
        }}
      >
        <h2>{t("worktree.removeTitle")}</h2>
        <p class="confirm-body">{t("worktree.removeBody", { path: props.path })}</p>
        <Show when={preview()} fallback={<p class="dim">{t(failed() ? "worktree.previewFailed" : "worktree.loading")}</p>}>
          {(p) => (
            <>
              <Show when={p().changesTotal > 0}>
                <p class="notice warn">{t("worktree.removeChanges", { count: p().changesTotal })}</p>
                <ul class="confirm-list">
                  <For each={p().changes.slice(0, 12)}>{(path) => <li>{path}</li>}</For>
                  <Show when={p().changesTotal > 12}>
                    <li class="dim">… +{p().changesTotal - 12}</li>
                  </Show>
                </ul>
              </Show>
              <Show when={p().ignoredTotal > 0}>
                <p class="notice warn">{t("worktree.removeIgnored", { count: p().ignoredTotal })}</p>
                <ul class="confirm-list">
                  <For each={p().ignored.slice(0, 12)}>{(path) => <li>{path}</li>}</For>
                  <Show when={p().ignoredTotal > 12}>
                    <li class="dim">… +{p().ignoredTotal - 12}</li>
                  </Show>
                </ul>
              </Show>
              {/* Commits counted as unique are on the branch, so they stay reachable while the branch does. Only a
                  detached worktree's own commits are left behind. */}
              <Show
                when={p().branch}
                fallback={
                  <Show when={p().unique > 0}>
                    <p class="notice warn">{t("worktree.removeUnique", { count: p().unique })}</p>
                  </Show>
                }
              >
                {(name) => (
                  <Show when={!(deleteBranch() && canDeleteBranch())}>
                    <p class="dim">
                      {p().unique > 0
                        ? t("worktree.removeKeepsUnique", { name: name(), count: p().unique })
                        : t("worktree.removeKeepsBranch", { name: name() })}
                    </p>
                  </Show>
                )}
              </Show>
              <Show when={p().locked != null}>
                <p class="notice warn">
                  {p().locked ? t("worktree.removeLockedWhy", { reason: p().locked! }) : t("worktree.removeLocked")}{" "}
                  <button
                    type="button"
                    class="quiet"
                    disabled={busy()}
                    onClick={async () => {
                      // Busy while it runs, so it isn't sent twice and the dialog isn't closed halfway.
                      setBusy(true);
                      try {
                        props.onUnlocked(await api.worktreeLock(props.session, props.path, false));
                        await refetch();
                      } catch (e) {
                        props.onError(e);
                      } finally {
                        setBusy(false);
                      }
                    }}
                  >
                    {t("worktree.unlock")}
                  </button>
                </p>
              </Show>
              <Show when={canDeleteBranch()}>
                <label class="check">
                  <input type="checkbox" checked={deleteBranch()} onChange={(e) => setDeleteBranch(e.currentTarget.checked)} />
                  {t("worktree.deleteBranch", { name: p().branch! })}
                </label>
              </Show>
            </>
          )}
        </Show>
        <div class="row end">
          <button class="secondary" data-autofocus disabled={busy()} onClick={close}>
            {t("confirm.cancel")}
          </button>
          <button class="danger" disabled={busy() || preview.loading || !preview() || preview()!.locked != null} onClick={() => void remove()}>
            {force() ? t("worktree.removeForce") : t("worktree.removeOk")}
          </button>
        </div>
      </div>
    </div>
  );
}
