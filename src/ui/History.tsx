// Operation history — shows what the app did to this repository, newest first. Non-undoable ones list the reason.
// Undo and redo work only in order (from the topmost undoable operation). One in the middle can't be picked to undo.

import { For, Show } from "solid-js";
import type { OpHistory } from "../api";
import { formatTime, type MessageKey, t } from "../i18n";
import { modal } from "./dialogFocus";

const KINDS: Record<string, MessageKey> = {
  stage: "opkind.stage",
  unstage: "opkind.unstage",
  discard: "opkind.discard",
  "stage-lines": "opkind.stageLines",
  "unstage-lines": "opkind.unstageLines",
  "discard-lines": "opkind.discardLines",
  commit: "opkind.commit",
  "patch-apply": "opkind.patchApply",
  "patch-apply-index": "opkind.patchApplyIndex",
  "patch-commit": "opkind.patchCommit",
  amend: "opkind.amend",
  "branch-create": "opkind.branchCreate",
  "branch-switch": "opkind.branchSwitch",
  "branch-delete": "opkind.branchDelete",
  "branch-rename": "opkind.branchRename",
  fetch: "opkind.fetch",
  "submodule-update": "opkind.submoduleUpdate",
  pull: "opkind.pull",
  push: "opkind.push",
  merge: "opkind.merge",
  rebase: "opkind.rebase",
  "merge-continue": "opkind.mergeContinue",
  "rebase-continue": "opkind.rebaseContinue",
  "rebase-skip": "opkind.rebaseSkip",
  "cherry-pick-continue": "opkind.cherryPickContinue",
  "revert-continue": "opkind.revertContinue",
  "merge-abort": "opkind.abort",
  "rebase-abort": "opkind.abort",
  "cherry-pick-abort": "opkind.abort",
  "revert-abort": "opkind.abort",
  "conflict-resolve": "opkind.conflict",
  "conflict-side": "opkind.conflict",
  "file-create": "opkind.fileCreate",
  "file-rename": "opkind.fileRename",
  "file-delete": "opkind.fileDelete",
  "file-replace": "opkind.fileReplace",
  "worktree-add": "opkind.worktreeAdd",
  "repo-init": "opkind.repoInit",
  "worktree-remove": "opkind.worktreeRemove",
  "worktree-prune": "opkind.worktreePrune",
  "worktree-lock": "opkind.worktreeLock",
  "worktree-unlock": "opkind.worktreeUnlock",
  "worktree-repair": "opkind.worktreeRepair",
  "remote-add": "opkind.remoteAdd",
  "remote-rename": "opkind.remoteRename",
  "remote-set-url": "opkind.remoteSetUrl",
  "remote-remove": "opkind.remoteRemove",
  "remote-set-head": "opkind.remoteSetHead",
  "branch-upstream": "opkind.branchUpstream",
  "push-delete": "opkind.pushDelete",
};

const REASONS: Record<string, MessageKey> = {
  discard: "undo.reason.discard",
  "pushed-out": "undo.reason.pushedOut",
  nothing: "undo.reason.nothing",
  "in-progress": "undo.reason.inProgress",
  conflict: "undo.reason.conflict",
  "old-record": "undo.reason.oldRecord",
  unsupported: "undo.reason.unsupported",
  trash: "undo.reason.trash",
  file: "undo.reason.file",
  worktree: "undo.reason.worktree",
  init: "undo.reason.init",
  patch: "undo.reason.patch",
  remote: "undo.reason.remote",
};

/// Operation kind in human-readable words. Unknown kinds are shown as written.
export const opLabel = (kind: string) => (KINDS[kind] ? t(KINDS[kind]) : kind);

export default function History(props: {
  history: OpHistory;
  busy: boolean;
  onUndo: () => void;
  onRedo: () => void;
  onClose: () => void;
}) {
  return (
    <div class="overlay" onClick={props.onClose}>
      <div ref={modal} class="dialog history" role="dialog" aria-label={t("undo.history")} onClick={(e) => e.stopPropagation()}>
        <h2>{t("undo.history")}</h2>
        <div class="row history-actions">
          <button type="button" class="secondary" disabled={props.busy || !props.history.undo} onClick={props.onUndo}>
            {t("undo.undo")}
            <Show when={props.history.undo}>{(next) => <span class="dim"> — {opLabel(next().kind)}</span>}</Show>
          </button>
          <button type="button" class="secondary" disabled={props.busy || !props.history.redo} onClick={props.onRedo}>
            {t("undo.redo")}
            <Show when={props.history.redo}>{(next) => <span class="dim"> — {opLabel(next().kind)}</span>}</Show>
          </button>
        </div>
        <Show when={props.history.entries.length > 0} fallback={<p class="dim">{t("undo.empty")}</p>}>
          <ul class="history-list">
            <For each={props.history.entries}>
              {(entry) => (
                <li
                  classList={{
                    undone: entry.undone,
                    next: props.history.undo?.id === entry.id,
                    fixed: !!entry.reason,
                  }}
                >
                  <span class="history-time">{formatTime(entry.time)}</span>
                  <span class="history-kind">{opLabel(entry.kind)}</span>
                  <span class="history-summary" title={entry.summary}>
                    {entry.summary}
                  </span>
                  <span class="history-note">
                    {entry.undone
                      ? t("undo.undone")
                      : entry.reason
                        ? REASONS[entry.reason]
                          ? t(REASONS[entry.reason])
                          : entry.reason
                        : props.history.undo?.id === entry.id
                          ? t("undo.nextMark")
                          : ""}
                  </span>
                </li>
              )}
            </For>
          </ul>
        </Show>
        <p class="dim history-foot">{t("undo.foot")}</p>
        <div class="row end">
          <button type="button" onClick={props.onClose}>
            {t("settings.close")}
          </button>
        </div>
      </div>
    </div>
  );
}
