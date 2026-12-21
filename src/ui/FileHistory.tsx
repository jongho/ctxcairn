// File change history — lists commits that changed one file, newest first, and shows how the file changed in the selected commit.
// For a renamed file, commits under its old name are followed too (the core reads them with `git log --follow`).
// Shown as a window — for a quick look while leaving the tab being edited as is.

import { createEffect, createSignal, For, on, onMount, Show } from "solid-js";
import { api, type FileCommit } from "../api";
import { formatTime, t, type MessageKey } from "../i18n";
import type { ConfirmRequest } from "./Confirm";
import { copyText } from "./ContextMenu";
import DiffView from "./DiffView";
import FileView from "./FileView";
import { modal } from "./dialogFocus";

interface Props {
  session: number;
  path: string;
  onClose: () => void;
  /** Shows this commit in Git mode's graph. */
  onShowCommit: (id: string) => void;
  onError: (e: unknown) => void;
  /** Asks before a link in a document opens in the browser. */
  confirm?: (request: ConfirmRequest) => void;
}

export default function FileHistory(props: Props) {
  const [commits, setCommits] = createSignal<FileCommit[]>([]);
  const [more, setMore] = createSignal(false);
  const [loading, setLoading] = createSignal(true);
  const [at, setAt] = createSignal(0);
  // View the whole file as of the selected commit (instead of the diff).
  const [whole, setWhole] = createSignal(false);
  let list!: HTMLDivElement;
  const picked = () => commits()[at()];

  async function load(skip: number) {
    const { session, path } = props;
    // An answer for another file or repository than the one shown now is dropped.
    const current = () => session === props.session && path === props.path;
    setLoading(true);
    try {
      const page = await api.fileHistory(session, path, skip);
      if (!current()) return;
      setCommits((now) => (skip === 0 ? page.commits : [...now, ...page.commits]));
      setMore(page.more);
    } catch (e) {
      if (current()) props.onError(e);
    } finally {
      if (current()) setLoading(false);
    }
  }

  createEffect(
    on(
      () => [props.session, props.path] as const,
      (now, before) => {
        // Set again to the same values (a new summary object upstream) is not a new history.
        if (before && now[0] === before[0] && now[1] === before[1]) return;
        setCommits([]);
        setAt(0);
        setWhole(false);
        void load(0);
      },
    ),
  );
  onMount(() => list.focus());

  function move(delta: number) {
    const next = Math.max(0, Math.min(commits().length - 1, at() + delta));
    setAt(next);
    // Keys keep the file view while stepping through, except onto the commit that deleted it: there is no file then.
    if (commits()[next]?.status === "D") setWhole(false);
    list.querySelector(`[data-index="${next}"]`)?.scrollIntoView({ block: "nearest" });
  }

  function onKey(e: KeyboardEvent) {
    if (e.key === "ArrowDown") move(1);
    else if (e.key === "ArrowUp") move(-1);
    else if (e.key === "PageDown") move(10);
    else if (e.key === "PageUp") move(-10);
    else if (e.key === "Home") move(-commits().length);
    else if (e.key === "End") move(commits().length);
    else return;
    e.preventDefault();
    e.stopPropagation();
  }

  return (
    <div class="overlay" onClick={props.onClose}>
      <div
        ref={modal}
        class="dialog file-history"
        role="dialog"
        aria-label={t("fh.title")}
        onClick={(e) => e.stopPropagation()}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.preventDefault();
            e.stopPropagation();
            props.onClose();
          }
        }}
      >
        <header class="fh-head">
          <h2>{t("fh.title")}</h2>
          <span class="fh-path" title={props.path}>
            {props.path}
          </span>
          <span class="dim">
            {loading() && commits().length === 0 ? t("fh.loading") : t(more() ? "fh.countMore" : "fh.count", { count: commits().length })}
          </span>
          <span class="spacer" />
          <button type="button" class="secondary small-button" onClick={props.onClose}>
            {t("settings.close")}
          </button>
        </header>
        <div class="fh-body">
          <div class="fh-list" ref={list} tabIndex={0} onKeyDown={onKey}>
            <Show when={!loading() || commits().length > 0} fallback={<p class="dim fh-empty">{t("fh.loading")}</p>}>
              <Show when={commits().length > 0} fallback={<p class="dim fh-empty">{t("fh.none")}</p>}>
                <For each={commits()}>
                  {(commit, i) => (
                    <div class="fh-row" classList={{ on: at() === i() }} data-index={i()} onClick={() => (setAt(i()), setWhole(false))}>
                      <div class="fh-subject" title={commit.subject}>
                        <span class={`fh-status s-${commit.status}`} title={t(`status.${commit.status}` as MessageKey)}>
                          {commit.status}
                        </span>
                        {commit.subject}
                      </div>
                      <div class="fh-meta dim">
                        <span>{commit.author}</span>
                        <span>{formatTime(commit.time)}</span>
                        <span class="fh-id">{commit.id.slice(0, 8)}</span>
                      </div>
                      {/* For a commit from when the name was different, show the name at that time. */}
                      <Show when={commit.oldPath || commit.path !== props.path}>
                        <div class="fh-renamed dim" title={commit.oldPath ? `${commit.oldPath} → ${commit.path}` : commit.path}>
                          {commit.oldPath ? `${commit.oldPath} → ${commit.path}` : commit.path}
                        </div>
                      </Show>
                    </div>
                  )}
                </For>
                <Show when={more()}>
                  <button type="button" class="quiet fh-more" disabled={loading()} onClick={() => void load(commits().length)}>
                    {loading() ? t("fh.loading") : t("fh.more")}
                  </button>
                </Show>
              </Show>
            </Show>
          </div>
          <div class="fh-detail">
            <Show when={picked()} fallback={<div class="empty dim" />}>
              {(commit) => (
                <>
                  <div class="fh-bar">
                    <div class="segmented" role="group">
                      <button type="button" classList={{ on: !whole() }} onClick={() => setWhole(false)}>
                        {t("fh.diff")}
                      </button>
                      <button type="button" classList={{ on: whole() }} disabled={commit().status === "D"} onClick={() => setWhole(true)}>
                        {t("fh.fileAt")}
                      </button>
                    </div>
                    <span class="spacer" />
                    <button type="button" class="secondary small-button" onClick={() => copyText(commit().id)}>
                      {t("fh.copyId")}
                    </button>
                    <button type="button" class="secondary small-button" onClick={() => props.onShowCommit(commit().id)}>
                      {t("fh.showInGraph")}
                    </button>
                  </div>
                  <div class="fh-view">
                    <Show
                      when={whole()}
                      fallback={
                        <DiffView
                          session={props.session}
                          source={{ kind: "commit", id: commit().id }}
                          path={commit().path}
                          status={commit().status}
                          oldPath={commit().oldPath}
                          onError={props.onError}
                        />
                      }
                    >
                      <FileView session={props.session} commit={commit().id} path={commit().path} confirm={props.confirm} />
                    </Show>
                  </div>
                </>
              )}
            </Show>
          </div>
        </div>
      </div>
    </div>
  );
}
