// Every change in one commit, stacked file by file. Shown when a commit is selected but no single file is.
//
// Large commits stay responsive in three ways: a file's diff is only requested once its section comes near the
// visible area, sections that scroll far away are swapped for an empty box of the same height, and files with many
// changed lines start collapsed. Diffs are requested one at a time because the core keeps only the latest diff for
// the syntax colors that follow it.

import { createEffect, createMemo, createResource, createSignal, For, Match, onCleanup, onMount, Show, Switch } from "solid-js";
import { api, type FileChangeDto, type FileDiffDto, isStale } from "../api";
import { formatNumber, formatTime, type MessageKey, t } from "../i18n";
import { setSettings, settings } from "../settings";
import { build, DiffNotice, DiffSide, hasNotice, type RowItem } from "./DiffView";
import { LINE_H } from "./LineView";
import { ready, stableKey } from "./stableKey";

/// Context lines around each change, the same default as the single-file view.
const CONTEXT = 3;
/// A file with more changed lines than this starts collapsed. Expanding it draws every line at once.
const MANY_LINES = 1000;
/// How far outside the visible area a section is still drawn, so scrolling doesn't show empty boxes.
const NEAR = "1200px 0px";

interface Props {
  session: number;
  commit: string;
  /** Opens one file in the single-file diff view. */
  onOpen: (file: FileChangeDto) => void;
}

export default function CommitDiff(props: Props) {
  let scroller!: HTMLDivElement;
  let observer: IntersectionObserver | undefined;
  const watchers = new Map<Element, (near: boolean) => void>();

  const key = stableKey(() => ({ session: props.session, id: props.commit }));
  const [files] = createResource(key, (k) => api.commitFiles(k.session, k.id));
  const [detail] = createResource(key, (k) => api.commitDetail(k.session, k.id));

  // One request in flight at a time (see the comment at the top).
  let queue: Promise<void> = Promise.resolve();
  const enqueue = (job: () => Promise<void>) => {
    queue = queue.then(job, job);
  };

  function watch(el: Element, onChange: (near: boolean) => void) {
    observer ??= new IntersectionObserver(
      (entries) => {
        for (const entry of entries) watchers.get(entry.target)?.(entry.isIntersecting);
      },
      { root: scroller, rootMargin: NEAR },
    );
    watchers.set(el, onChange);
    observer.observe(el);
    onCleanup(() => {
      watchers.delete(el);
      observer?.unobserve(el);
    });
  }
  onCleanup(() => observer?.disconnect());

  const filesOk = () => ready(files);
  const detailOk = () => ready(detail);
  /// Totals over the listed files. Undefined while any file's counts are still unknown.
  const totals = createMemo(() => {
    const list = filesOk()?.files ?? [];
    if (list.some((f) => f.added == null && !f.binary && !f.submodule)) return undefined;
    return list.reduce((sum, f) => ({ added: sum.added + (f.added ?? 0), removed: sum.removed + (f.removed ?? 0) }), { added: 0, removed: 0 });
  });

  return (
    <div class="viewer">
      <header class="viewer-bar">
        <Show when={filesOk()} fallback={<span class="dim">{t("fh.loading")}</span>}>
          {(f) => (
            <>
              <strong>{t("commit.files", { count: formatNumber(f().total) })}</strong>
              <Show when={totals()}>
                {(sum) => (
                  <span class="stat">
                    <span class="plus">+{sum().added}</span> <span class="minus">−{sum().removed}</span>
                  </span>
                )}
              </Show>
              <Show when={f().total > f().files.length}>
                <span class="dim">{t("commit.filesMore", { total: formatNumber(f().total), shown: formatNumber(f().files.length) })}</span>
              </Show>
            </>
          )}
        </Show>
        <span class="spacer" />
        <Show when={detailOk()}>
          {(d) => (
            <span class="dim cd-times">
              <span title={`${t("commit.author")}: ${d().author.name}`}>{t("diff.authored", { time: formatTime(d().author.time) })}</span>
              {/* Shown apart only when it differs (a rebase, a cherry-pick, an applied patch). */}
              <Show when={d().committer.time !== d().author.time}>
                <span title={`${t("commit.committer")}: ${d().committer.name}`}>{t("diff.committed", { time: formatTime(d().committer.time) })}</span>
              </Show>
            </span>
          )}
        </Show>
        <div class="segmented" role="group">
          <button classList={{ on: settings.diffMode === "unified" }} onClick={() => setSettings("diffMode", "unified")}>
            {t("diff.unified")}
          </button>
          <button classList={{ on: settings.diffMode === "split" }} onClick={() => setSettings("diffMode", "split")}>
            {t("diff.split")}
          </button>
        </div>
      </header>
      <Show when={files.error}>
        <div class="notice error">{String(files.error?.message ?? files.error)}</div>
      </Show>
      <div class="commit-diff" ref={scroller}>
        <Show when={filesOk()?.files.length === 0}>
          <div class="notice">{t("commit.noFiles")}</div>
        </Show>
        <For each={filesOk()?.files ?? []}>
          {(file) => (
            <FileSection session={props.session} commit={props.commit} file={file} watch={watch} enqueue={enqueue} onOpen={() => props.onOpen(file)} />
          )}
        </For>
      </div>
    </div>
  );
}

function FileSection(p: {
  session: number;
  commit: string;
  file: FileChangeDto;
  watch: (el: Element, onChange: (near: boolean) => void) => void;
  enqueue: (job: () => Promise<void>) => void;
  onOpen: () => void;
}) {
  let section!: HTMLElement;
  let body: HTMLDivElement | undefined;
  let alive = true;
  onCleanup(() => (alive = false));

  const listedLines = (p.file.added ?? 0) + (p.file.removed ?? 0);
  const [near, setNear] = createSignal(false);
  const [open, setOpen] = createSignal(true);
  // Set by the expand button. Until then, files known to be large aren't even requested.
  const [expanded, setExpanded] = createSignal(false);
  const [force, setForce] = createSignal(false);
  const [diff, setDiff] = createSignal<FileDiffDto>();
  const [tokens, setTokens] = createSignal<number[][][]>();
  const [error, setError] = createSignal<unknown>();
  // Height of the drawn body, kept for the empty box that stands in for it while far away.
  const [height, setHeight] = createSignal<number>();

  onMount(() =>
    p.watch(section, (isNear) => {
      if (!isNear && body) setHeight(body.offsetHeight);
      setNear(isNear);
    }),
  );

  let requested: boolean | undefined;
  createEffect(() => {
    const f = force();
    if (!near() || !open() || (listedLines > MANY_LINES && !expanded()) || requested === f) return;
    requested = f;
    p.enqueue(async () => {
      if (!alive) return;
      try {
        const d = await api.fileDiff(p.session, p.commit, p.file.path, CONTEXT, f);
        if (!alive) return;
        setTokens(undefined);
        setDiff(d);
        if (d.language) {
          const r = await api.diffTokens(p.session, p.commit, p.file.path, CONTEXT).catch((e) => {
            if (!isStale(e)) console.error("diff_tokens", e);
          });
          if (r && alive) setTokens(r.hunks);
        }
      } catch (e) {
        if (alive && !isStale(e)) setError(e);
      }
    });
  });

  const rows = createMemo<RowItem[]>(() => {
    const d = diff();
    return d && !hasNotice(d) ? build(d, tokens(), settings.diffMode) : [];
  });
  // Rows include context lines, so the loaded diff is held to a looser limit than the listed counts.
  const tooMany = () => !expanded() && (listedLines > MANY_LINES || rows().length > MANY_LINES * 2);
  const added = () => diff()?.added ?? p.file.added;
  const removed = () => diff()?.removed ?? p.file.removed;
  /// Guess for a body not drawn yet: the changed lines plus room for context and hunk headers.
  const guess = () => Math.min(listedLines + 8, MANY_LINES) * LINE_H;

  return (
    <section class="cd-file" ref={section}>
      <header class="cd-file-head">
        <button
          class="quiet cd-toggle"
          title={t("diff.toggleFile")}
          aria-label={t("diff.toggleFile")}
          aria-expanded={open()}
          onClick={() => setOpen((o) => !o)}
        >
          {open() ? "▾" : "▸"}
        </button>
        <span class={`status status-${p.file.status}`} title={t(`status.${p.file.status}` as MessageKey)}>
          {p.file.status}
        </span>
        <button class="link viewer-path" title={t("diff.onlyThis")} onClick={() => p.onOpen()}>
          {p.file.path}
        </button>
        <Show when={p.file.oldPath}>{(old) => <span class="dim">{t("diff.renamedFrom", { path: old() })}</span>}</Show>
        <Show when={added() != null}>
          <span class="stat">
            <span class="plus">+{added()}</span> <span class="minus">−{removed()}</span>
          </span>
        </Show>
      </header>
      <Show when={open()}>
        <Show when={near()} fallback={<div style={{ height: `${height() ?? guess()}px` }} />}>
          <div class="cd-body" ref={body}>
            <Switch fallback={<div class="notice">{t("fh.loading")}</div>}>
              <Match when={error()}>
                {(e) => <div class="notice error">{String((e() as Error)?.message ?? e())}</div>}
              </Match>
              <Match when={tooMany()}>
                <div class="notice">
                  {t("diff.manyLines", { count: formatNumber(diff() ? rows().length : listedLines) })}{" "}
                  <button class="quiet" onClick={() => setExpanded(true)}>
                    {t("diff.expand")}
                  </button>
                </div>
              </Match>
              <Match when={diff()}>
                {(d) => (
                  <Show when={!hasNotice(d())} fallback={<DiffNotice diff={d()} onExpand={() => setForce(true)} images={{ session: p.session, commit: p.commit }} />}>
                    <div class={settings.diffMode === "split" ? "cd-lines diff split" : "cd-lines diff"}>
                      <For each={rows()}>{(row) => <DiffRow row={row} />}</For>
                    </div>
                  </Show>
                )}
              </Match>
            </Switch>
          </div>
        </Show>
      </Show>
    </section>
  );
}

/// One read-only row: a hunk header, a unified line, or a side-by-side pair.
function DiffRow(p: { row: RowItem }) {
  return (
    <div class="cd-line">
      <Switch>
        <Match when={is(p.row, "hunk")}>{(r) => <div class="diff-hunk">{r().text}</div>}</Match>
        <Match when={is(p.row, "line")}>{(r) => <DiffSide cell={r().cell} side="both" />}</Match>
        <Match when={is(p.row, "pair")}>
          {(r) => (
            <>
              <DiffSide cell={r().left} side="old" />
              <DiffSide cell={r().right} side="new" />
            </>
          )}
        </Match>
      </Switch>
    </div>
  );
}

/// The row if it is of the given type, for narrowing inside `Match`.
function is<K extends RowItem["type"]>(row: RowItem, type: K): Extract<RowItem, { type: K }> | undefined {
  return row.type === type ? (row as Extract<RowItem, { type: K }>) : undefined;
}
