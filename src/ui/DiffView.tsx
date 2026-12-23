// diff viewer. Unified and side-by-side views are different layouts of the same data.
//
// Draws both commit diffs and working-change diffs. For working changes, buttons to stage, unstage, and discard
// a hunk or selected lines are attached.

import { shortcutKey } from "../shortcuts";
import { findFolded, holdsFolded } from "../fold";
import { createEffect, createMemo, createResource, createSignal, For, Match, on, Show, Switch, untrack } from "solid-js";
import { api, type DiffLine, type FileDiffDto, isStale, workOwner, type WorkStatus } from "../api";
import { formatBytes, type MessageKey, t } from "../i18n";
import { setSettings, settings } from "../settings";
import type { ConfirmRequest } from "./Confirm";
import LineView, { LineText, type LineViewHandle } from "./LineView";
import { heifToPng, isHeif } from "./heic";
import { ready, stableKey } from "./stableKey";

/// Steps for widening the context. The last value is "whole file".
const CONTEXTS = [3, 10, 30, 1_000_000];

export type DiffSource =
  | { kind: "commit"; id: string }
  /** `rev` is a number bumped on every state change. When it rises, the diff is reread. */
  | { kind: "work"; staged: boolean; rev: number }
  /** The editor's text (unsaved edits included) against the last commit. `rev` rises when it should be reread. */
  | { kind: "text"; text: () => string; encoding: string; rev: number };

export interface Cell {
  line: DiffLine;
  hunk: number;
  index: number;
  tokens?: number[];
  mark?: [number, number];
}

export type RowItem =
  | { type: "hunk"; text: string; hunk: number }
  | { type: "line"; cell: Cell }
  | { type: "pair"; left?: Cell; right?: Cell };

/// When deleted and added lines pair up one to one, strip the common prefix and suffix and highlight only the middle.
function wordMark(a: string, b: string): [[number, number], [number, number]] | undefined {
  let head = 0;
  while (head < a.length && head < b.length && a[head] === b[head]) head++;
  let tail = 0;
  while (tail < a.length - head && tail < b.length - head && a[a.length - 1 - tail] === b[b.length - 1 - tail]) tail++;
  // Highlighting a line that changed almost entirely is meaningless.
  if (head + tail < Math.min(a.length, b.length) * 0.3) return undefined;
  return [
    [head, a.length - tail],
    [head, b.length - tail],
  ];
}

export function build(diff: FileDiffDto, tokens: number[][][] | undefined, mode: "unified" | "split"): RowItem[] {
  const rows: RowItem[] = [];
  diff.hunks.forEach((hunk, h) => {
    rows.push({ type: "hunk", hunk: h, text: `@@ -${hunk.oldStart},${hunk.oldLen} +${hunk.newStart},${hunk.newLen} @@` });
    const cells: Cell[] = hunk.lines.map((line, i) => ({ line, hunk: h, index: i, tokens: tokens?.[h]?.[i] }));
    let i = 0;
    while (i < cells.length) {
      if (cells[i].line.k === " ") {
        rows.push(mode === "split" ? { type: "pair", left: cells[i], right: cells[i] } : { type: "line", cell: cells[i] });
        i++;
        continue;
      }
      // Treat a run of deleted lines and a run of added lines as one block.
      let d = i;
      while (d < cells.length && cells[d].line.k === "-") d++;
      let a = d;
      while (a < cells.length && cells[a].line.k === "+") a++;
      const dels = cells.slice(i, d);
      const adds = cells.slice(d, a);
      if (dels.length === adds.length) {
        dels.forEach((del, k) => {
          const marks = wordMark(del.line.t, adds[k].line.t);
          if (marks) [del.mark, adds[k].mark] = marks;
        });
      }
      if (mode === "split") {
        for (let k = 0; k < Math.max(dels.length, adds.length); k++) rows.push({ type: "pair", left: dels[k], right: adds[k] });
      } else {
        for (const cell of [...dels, ...adds]) rows.push({ type: "line", cell });
      }
      i = a;
    }
  });
  return rows;
}

interface Props {
  session: number;
  source: DiffSource;
  path: string;
  /** Status letter and old path for the header. Passed in so they show even before the diff arrives. */
  status: string;
  oldPath?: string | null;
  onOpenFile?: () => void;
  /** Goes back to the whole-commit view. Only given for commit diffs. */
  onBack?: () => void;
  /** New status after changing working changes. */
  onStatus?: (status: WorkStatus) => void;
  onError?: (e: unknown) => void;
  confirm?: (request: ConfirmRequest) => void;
  /** The commit the working folder is on, for showing a changed picture's earlier side. */
  head?: string | null;
}

export default function DiffView(props: Props) {
  /// Pictures are compared for a commit, and for changes not staged yet (what is staged can't be read as a file).
  const images = (): ImageSides | undefined => {
    const source = props.source;
    if (source.kind === "commit") return { session: props.session, commit: source.id };
    return source.kind === "work" && !source.staged ? { session: props.session, head: props.head } : undefined;
  };
  const [contextStep, setContextStep] = createSignal(0);
  const [force, setForce] = createSignal(false);
  const [tokens, setTokens] = createSignal<number[][][]>();
  const [picked, setPicked] = createSignal<ReadonlySet<string>>(new Set());
  const [busy, setBusy] = createSignal(false);
  // Find within the diff. Searches only the received lines, so the core isn't called.
  const [query, setQuery] = createSignal("");
  const [hitAt, setHitAt] = createSignal(0);
  let view: LineViewHandle | undefined;
  let findBox: HTMLInputElement | undefined;
  const context = () => CONTEXTS[contextStep()];
  const owner = () => (props.source.kind === "commit" ? props.source.id : props.source.kind === "work" ? workOwner(props.source.staged) : "edit:text");
  const edited = () => (props.source.kind === "text" ? props.source : undefined);
  const work = () => (props.source.kind === "work" ? props.source : undefined);

  // Picking another file resets to the initial state.
  createEffect(
    on(
      () => [owner(), props.path],
      () => {
        setContextStep(0);
        setForce(false);
        // A count like "6 / 2" would be left from the last file's search.
        setHitAt(0);
        setAtLine(undefined);
        setGoTo(undefined);
      },
    ),
  );

  const diffKey = stableKey(() => ({
    session: props.session,
    owner: owner(),
    path: props.path,
    context: context(),
    force: force(),
    staged: work()?.staged,
    rev: work()?.rev ?? edited()?.rev,
  }));
  const [diff] = createResource(
    diffKey,
    async (key) => {
      setTokens(undefined);
      // Line numbers differ per diff. Clear the selection when rereading.
      setPicked(new Set<string>());
      const text = edited();
      const result = text
        ? await api.textDiff(key.session, { path: key.path, text: text.text(), encoding: text.encoding, context: key.context, force: key.force })
        : key.staged === undefined
          ? await api.fileDiff(key.session, key.owner, key.path, key.context, key.force)
          : await api.workDiff(key.session, key.path, key.staged, key.context, key.force);
      // Show the body first and apply colors after.
      if (result.language) {
        const asked = key;
        api
          .diffTokens(key.session, key.owner, key.path, key.context)
          // Colors for a diff since replaced (another file, more context) would land on the wrong lines.
          .then((r) => asked === untrack(diffKey) && setTokens(r.hunks))
          .catch((e) => {
            if (!isStale(e)) console.error("diff_tokens", e);
          });
      }
      return result;
    },
  );

  const diffOk = () => ready(diff);
  const rows = createMemo(() => {
    const d = diffOk();
    return d ? build(d, tokens(), settings.diffMode) : [];
  });
  const needle = () => query().trim();
  const holds = (cell: Cell | undefined) => !!cell && holdsFolded(cell.line.t, needle());
  /// Row indices (screen order) containing the search text.
  const found = createMemo(() => {
    if (!needle()) return [];
    return rows().flatMap((row, i) => {
      const hit = row.type === "line" ? holds(row.cell) : row.type === "pair" ? holds(row.left) || holds(row.right) : false;
      return hit ? [i] : [];
    });
  });
  // The same file reread with fewer matches: the current one stays within them.
  createEffect(() => {
    const total = found().length;
    if (hitAt() >= total) setHitAt(Math.max(0, total - 1));
  });
  function step(by: number) {
    const all = found();
    if (!all.length) return;
    const next = (hitAt() + by + all.length) % all.length;
    setHitAt(next);
    view?.scrollToLine(all[next]);
  }
  function find(text: string) {
    setQuery(text);
    setHitAt(0);
    queueMicrotask(() => found().length && view?.scrollToLine(found()[0]));
  }
  /// Position of the found text. Only the first one in a line is highlighted.
  const foundMark = (cell: Cell): [number, number] | undefined => findFolded(cell.line.t, needle());

  const keyOf = (cell: Cell) => `${cell.hunk}:${cell.index}`;
  function toggle(cell: Cell | undefined) {
    if (!work() || !cell || cell.line.k === " ") return;
    const next = new Set(picked());
    if (!next.delete(keyOf(cell))) next.add(keyOf(cell));
    setPicked(next);
  }

  /// Stages, unstages, or discards the selected lines (or a whole hunk).
  async function apply(action: "stage" | "unstage" | "discard", lines: [number, number][]) {
    const d = diffOk();
    if (!d || busy() || lines.length === 0) return;
    const run = async () => {
      setBusy(true);
      try {
        props.onStatus?.(await api.applyLines(props.session, props.path, action, context(), d.token, lines));
      } catch (e) {
        props.onError?.(e);
      } finally {
        setBusy(false);
      }
    };
    if (action !== "discard") return run();
    // Discarding can't be undone. Confirm first.
    props.confirm?.({
      title: t("confirm.discardTitle"),
      body: t("confirm.discardLines", { path: props.path, count: lines.length }),
      run: () => void run(),
    });
  }

  const hunkLines = (h: number): [number, number][] =>
    (diffOk()?.hunks[h]?.lines ?? []).flatMap((line, i) => (line.k === " " ? [] : [[h, i] as [number, number]]));
  const pickedLines = (): [number, number][] => [...picked()].map((k) => k.split(":").map(Number) as [number, number]);
  /// Handling a deleted file line by line leaves an empty file. Only whole-file operations are allowed.
  const lineActions = () => !!work() && props.status !== "D" && !diffOk()?.binary;
  /// Lines of an untracked file can be staged but not discarded. The diff says so itself: the status passed in may be
  /// a guess when the file isn't in the loaded list.
  const untracked = () => props.status === "?" || !!diffOk()?.untracked;

  // The line numbers to select are one Tab stop, however many lines changed: the arrow keys move between them.
  type Side = "old" | "new" | "both";
  interface LineAt {
    row: number;
    side: Side;
  }
  const sameLine = (a: LineAt | undefined, b: LineAt | undefined) => a?.row === b?.row && a?.side === b?.side;
  /// The line number last focused.
  const [atLine, setAtLine] = createSignal<LineAt | undefined>(undefined, { equals: sameLine });
  /// The line number to focus as soon as it is drawn.
  const [goTo, setGoTo] = createSignal<LineAt>();
  const [drawn, setDrawn] = createSignal<[number, number]>([0, 0]);
  const selectableCell = (cell: Cell | undefined) => lineActions() && !!cell && cell.line.k !== " ";
  /// The sides of a row whose line can be selected, left to right.
  const selectableSides = (row: RowItem | undefined): Side[] => {
    if (row?.type === "line") return selectableCell(row.cell) ? ["both"] : [];
    if (row?.type !== "pair") return [];
    return [...(selectableCell(row.left) ? (["old"] as const) : []), ...(selectableCell(row.right) ? (["new"] as const) : [])];
  };
  /// The one Tab reaches: the last focused while it is drawn, otherwise the first drawn.
  const tabStop = createMemo<LineAt | undefined>(
    () => {
      const [first, last] = drawn();
      const at = atLine();
      if (at && at.row >= first && at.row < last && selectableSides(rows()[at.row]).includes(at.side)) return at;
      for (let row = first; row < last; row++) {
        const side = selectableSides(rows()[row])[0];
        if (side) return { row, side };
      }
      return undefined;
    },
    undefined,
    { equals: sameLine },
  );
  /// Up and down go to the nearest changed line, on the same side if that row has it; left and right, across a row.
  function moveLine(from: LineAt, key: string): boolean {
    const by = key === "ArrowDown" ? 1 : key === "ArrowUp" ? -1 : 0;
    if (by === 0) {
      const side = key === "ArrowLeft" ? "old" : key === "ArrowRight" ? "new" : undefined;
      if (!side || from.side === "both") return false;
      if (selectableSides(rows()[from.row]).includes(side)) setGoTo({ row: from.row, side });
      return true;
    }
    for (let row = from.row + by; row >= 0 && row < rows().length; row += by) {
      const sides = selectableSides(rows()[row]);
      if (!sides.length) continue;
      const [first, last] = drawn();
      setGoTo({ row, side: sides.includes(from.side) ? from.side : sides[0] });
      if (row < first || row >= last) view?.scrollToLine(row);
      break;
    }
    return true;
  }
  let body: HTMLDivElement | undefined;
  function onDrawn(first: number, last: number) {
    // A focused line number about to go with its row would take the focus with it: the list keeps it instead.
    const at = untrack(atLine);
    if (at && (at.row < first || at.row >= last) && document.activeElement?.matches(".gutter") && body?.contains(document.activeElement)) {
      body.querySelector<HTMLElement>(".lines")?.focus({ preventScroll: true });
    }
    setDrawn([first, last]);
  }

  const Side = (p: { cell?: Cell; side: Side; row: number; current?: boolean }) => {
    const selectable = () => selectableCell(p.cell);
    const here = (): LineAt => ({ row: p.row, side: p.side });
    let gutter: HTMLSpanElement | undefined;
    createEffect(() => {
      if (!goTo() || !sameLine(goTo(), here())) return;
      setGoTo(undefined);
      gutter?.focus();
    });
    return (
      <DiffSide
        gutterRef={(el) => (gutter = el)}
        tabStop={sameLine(tabStop(), here())}
        onGutterFocus={() => setAtLine(here())}
        onGutterMove={(key) => moveLine(here(), key)}
        cell={p.cell}
        side={p.side}
        picked={!!p.cell && picked().has(keyOf(p.cell))}
        current={!!p.current && holds(p.cell)}
        selectable={selectable()}
        onGutter={() => selectable() && toggle(p.cell)}
        mark={p.cell && foundMark(p.cell)}
        markClass={p.cell && foundMark(p.cell) ? "found" : undefined}
      />
    );
  };

  const HunkHead = (p: { text: string; hunk: number }) => (
    <div class="diff-hunk">
      <span>{p.text}</span>
      <Show when={lineActions() && work()}>
        {(w) => (
          <span class="hunk-actions">
            <Show
              when={w().staged}
              fallback={
                <>
                  <button class="quiet" disabled={busy()} onClick={() => apply("stage", hunkLines(p.hunk))}>
                    {t("work.stageHunk")}
                  </button>
                  <button
                    class="quiet danger-text"
                    disabled={busy() || untracked()}
                    title={untracked() ? t("work.discardUntrackedLines") : undefined}
                    onClick={() => apply("discard", hunkLines(p.hunk))}
                  >
                    {t("work.discardHunk")}
                  </button>
                </>
              }
            >
              <button class="quiet" disabled={busy()} onClick={() => apply("unstage", hunkLines(p.hunk))}>
                {t("work.unstageHunk")}
              </button>
            </Show>
          </span>
        )}
      </Show>
    </div>
  );

  return (
    <div
      class="viewer"
      ref={body}
      onKeyDown={(e) => {
        if ((e.metaKey || e.ctrlKey) && !e.shiftKey && !e.altKey && shortcutKey(e) === "f") {
          findBox?.focus();
          findBox?.select();
          e.preventDefault();
          e.stopPropagation();
        }
      }}
    >
      <header class="viewer-bar">
        <Show when={props.onBack}>
          <button class="quiet" title={t("diff.allFilesHint")} onClick={() => props.onBack?.()}>
            {t("diff.allFiles")}
          </button>
        </Show>
        <span class={`status status-${props.status === "?" ? "A" : props.status}`} title={t(`status.${props.status}` as MessageKey)}>
          {props.status}
        </span>
        <span class="viewer-path" title={props.path}>
          {props.path}
        </span>
        <Show when={props.oldPath}>{(old) => <span class="dim">{t("diff.renamedFrom", { path: old() })}</span>}</Show>
        <Show when={diffOk()}>
          {(d) => (
            <span class="stat">
              <span class="plus">+{d().added}</span> <span class="minus">−{d().removed}</span>
            </span>
          )}
        </Show>
        <span class="spacer" />
        <Show when={lineActions() && work()}>
          {(w) => (
            <Show when={picked().size > 0} fallback={<span class="dim">{t("work.pickHint")}</span>}>
              <Show
                when={w().staged}
                fallback={
                  <>
                    <button class="small-button" disabled={busy()} onClick={() => apply("stage", pickedLines())}>
                      {t("work.stageLines", { count: picked().size })}
                    </button>
                    <button
                      class="secondary small-button danger-text"
                      disabled={busy() || untracked()}
                      title={untracked() ? t("work.discardUntrackedLines") : undefined}
                      onClick={() => apply("discard", pickedLines())}
                    >
                      {t("work.discardLines", { count: picked().size })}
                    </button>
                  </>
                }
              >
                <button class="small-button" disabled={busy()} onClick={() => apply("unstage", pickedLines())}>
                  {t("work.unstageLines", { count: picked().size })}
                </button>
              </Show>
            </Show>
          )}
        </Show>
        <Show when={(diffOk()?.hunks.length ?? 0) > 0}>
          <input
            ref={findBox}
            class="small"
            type="search"
            placeholder={t("find.placeholder")}
            value={query()}
            onInput={(e) => find(e.currentTarget.value)}
            onKeyDown={(e) => e.key === "Enter" && step(e.shiftKey ? -1 : 1)}
          />
          <Show when={needle()}>
            <span class="dim">{found().length ? t("search.count", { current: hitAt() + 1, total: found().length }) : t("search.none")}</span>
            <span class="find">
              <button class="quiet" title={t("search.prev")} aria-label={t("search.prev")} disabled={found().length === 0} onClick={() => step(-1)}>
                ↑
              </button>
              <button class="quiet" title={t("search.next")} aria-label={t("search.next")} disabled={found().length === 0} onClick={() => step(1)}>
                ↓
              </button>
            </span>
          </Show>
        </Show>
        <button
          class="quiet"
          disabled={(diffOk()?.hunks.length ?? 0) === 0 || contextStep() >= CONTEXTS.length - 1}
          title={(diffOk()?.hunks.length ?? 0) === 0 || contextStep() >= CONTEXTS.length - 1 ? t("diff.noMoreContext") : undefined}
          onClick={() => setContextStep((s) => s + 1)}
        >
          {t("diff.moreContext")}
        </button>
        <div class="segmented" role="group">
          <button classList={{ on: settings.diffMode === "unified" }} onClick={() => setSettings("diffMode", "unified")}>
            {t("diff.unified")}
          </button>
          <button classList={{ on: settings.diffMode === "split" }} onClick={() => setSettings("diffMode", "split")}>
            {t("diff.split")}
          </button>
        </div>
        <Show when={props.onOpenFile}>
          <button
            class="quiet"
            disabled={props.status === "D"}
            title={props.status === "D" ? t("diff.deletedFile") : undefined}
            onClick={() => props.onOpenFile?.()}
          >
            {t("diff.wholeFile")}
          </button>
        </Show>
      </header>
      <Show when={diff.error}>
        <div class="notice error">{String(diff.error?.message ?? diff.error)}</div>
      </Show>
      <Show when={diffOk()}>
        {(d) => (
          <Switch
            fallback={
              <LineView count={rows().length} class={settings.diffMode === "split" ? "diff split" : "diff"} handle={(h) => (view = h)} onRange={onDrawn}>
                {(i) => {
                  const row = () => rows()[i];
                  const current = () => found()[hitAt()] === i;
                  return (
                    <Switch>
                      <Match when={row()?.type === "hunk"}>
                        <HunkHead text={(row() as { text: string }).text} hunk={(row() as { hunk: number }).hunk} />
                      </Match>
                      <Match when={row()?.type === "line"}>
                        <Side cell={(row() as { cell: Cell }).cell} side="both" row={i} current={current()} />
                      </Match>
                      <Match when={row()?.type === "pair"}>
                        <Side cell={(row() as { left?: Cell }).left} side="old" row={i} current={current()} />
                        <Side cell={(row() as { right?: Cell }).right} side="new" row={i} current={current()} />
                      </Match>
                    </Switch>
                  );
                }}
              </LineView>
            }
          >
            <Match when={hasNotice(d())}>
              <DiffNotice diff={d()} onExpand={() => setForce(true)} images={images()} />
            </Match>
          </Switch>
        )}
      </Show>
    </div>
  );
}

/// One side of a diff line: line numbers, sign, and text. `mark` overrides the changed-part highlight
/// (for example with a search hit); without it, the changed part of the line is highlighted.
export function DiffSide(p: {
  cell?: Cell;
  side: "old" | "new" | "both";
  picked?: boolean;
  current?: boolean;
  selectable?: boolean;
  onGutter?: () => void;
  gutterRef?: (el: HTMLSpanElement) => void;
  /** Whether Tab reaches this line number. The others are reached from it with the arrow keys. */
  tabStop?: boolean;
  onGutterFocus?: () => void;
  /** An arrow key on the line number. Returns whether it was used. */
  onGutterMove?: (key: string) => boolean;
  mark?: [number, number];
  markClass?: string;
}) {
  const kind = () => p.cell?.line.k ?? "";
  return (
    <div
      class="diff-side"
      classList={{
        add: kind() === "+",
        del: kind() === "-",
        blank: !p.cell,
        picked: !!p.picked,
        current: !!p.current,
      }}
    >
      <span
        ref={(el) => p.gutterRef?.(el)}
        class="gutter"
        classList={{ selectable: !!p.selectable }}
        role={p.selectable ? "button" : undefined}
        tabIndex={p.selectable ? (p.tabStop ? 0 : -1) : undefined}
        aria-pressed={p.selectable ? !!p.picked : undefined}
        aria-label={p.selectable ? t("diff.pickLine", { line: (p.side === "old" ? p.cell?.line.o : p.cell?.line.n) || p.cell?.line.o || "" }) : undefined}
        onClick={() => p.onGutter?.()}
        onFocus={() => p.onGutterFocus?.()}
        onKeyDown={(e) => {
          if (!p.selectable || e.ctrlKey || e.metaKey || e.altKey) return;
          if (e.key === "Enter" || e.key === " ") {
            e.preventDefault();
            p.onGutter?.();
          } else if (p.onGutterMove?.(e.key)) {
            e.preventDefault();
          }
        }}
      >
        <Show when={p.side === "both"}>
          <span class="ln">{p.cell?.line.o || ""}</span>
        </Show>
        <span class="ln">{p.side === "old" ? p.cell?.line.o || "" : p.cell?.line.n || ""}</span>
        <span class="sign">{kind().trim()}</span>
      </span>
      <span class="code">
        <Show when={p.cell}>
          {(cell) => (
            <>
              <LineText text={cell().line.t} tokens={cell().tokens} mark={p.mark ?? cell().mark} markClass={p.mark ? p.markClass : undefined} />
              <Show when={cell().line.noEol}>
                <span class="no-eol" title={t("diff.noEol")}>
                  ⏎̸
                </span>
              </Show>
            </>
          )}
        </Show>
      </span>
    </div>
  );
}

/// What changed in a submodule, in words. For working changes the state flags say more than the commit ids alone.
function submoduleSummary(d: FileDiffDto): string {
  const state = d.submoduleState;
  if (!state) return t("diff.submodule");
  const parts: string[] = [];
  if (state[1] === "C") parts.push(t("diff.submoduleCommit"));
  if (state[2] === "M") parts.push(t("diff.submoduleModified"));
  if (state[3] === "U") parts.push(t("diff.submoduleUntracked"));
  return parts.length > 0 ? `${t("diff.submoduleWork")} ${parts.join(" · ")}` : t("diff.submodule");
}

/// The diff has no lines to draw, only a message (submodule, binary, collapsed, or no content change).
export const hasNotice = (d: FileDiffDto) => d.submodule || d.binary || d.tooLarge || d.hunks.length === 0;

/// Where the two sides of a changed picture are read from: a commit and its first parent, or the working folder and
/// the commit it is on (`head`, which may be none before the first commit).
export type ImageSides = { session: number } & ({ commit: string } | { head: string | null | undefined });

const IMAGE = /\.(png|jpe?g|gif|webp|bmp|ico|avif|heic|heif|icns)$/i;

/// A changed picture, before and after, side by side. A side that isn't there (added, deleted, too large to show)
/// is left out.
function ImagePair(p: { diff: FileDiffDto; sides: ImageSides }) {
  const [pair] = createResource(
    () => ({ sides: p.sides, path: p.diff.path, oldPath: p.diff.oldPath ?? p.diff.path, status: p.diff.status }),
    async ({ sides, path, oldPath, status }) => {
      const before = "commit" in sides ? (await api.commitDetail(sides.session, sides.commit)).parents[0] : sides.head;
      const after = "commit" in sides ? sides.commit : null;
      const load = async (commit: string | null, at: string) => {
        const src = (await api.fileOpen(sides.session, { commit, path: at, encoding: null }).catch(() => undefined))?.image;
        return src ? (isHeif(src) ? await heifToPng(src).catch(() => undefined) : src) : undefined;
      };
      // One after the other: the core holds one open file at a time.
      const old = before && !"A?".includes(status) ? await load(before, oldPath) : undefined;
      return { old, now: status === "D" ? undefined : await load(after, path) };
    },
  );
  const sides = () => {
    const loaded = ready(pair);
    return [
      { label: t("diff.imageBefore"), src: loaded?.old, size: p.diff.oldSize },
      { label: t("diff.imageAfter"), src: loaded?.now, size: p.diff.newSize },
    ].filter((side) => side.src);
  };
  return (
    <Show when={sides().length > 0}>
      <div class="image-diff">
        <For each={sides()}>
          {(side) => {
            const [pixels, setPixels] = createSignal("");
            return (
              <figure>
                <figcaption>
                  {side.label} · {formatBytes(side.size)}
                  {pixels() && ` · ${pixels()}`}
                </figcaption>
                <img src={side.src} alt={`${side.label}: ${p.diff.path}`} onLoad={(e) => setPixels(`${e.currentTarget.naturalWidth}×${e.currentTarget.naturalHeight}`)} />
              </figure>
            );
          }}
        </For>
      </div>
    </Show>
  );
}

export function DiffNotice(p: { diff: FileDiffDto; onExpand: () => void; images?: ImageSides }) {
  const sizes = () => ({ old: formatBytes(p.diff.oldSize), new: formatBytes(p.diff.newSize) });
  return (
    <Switch>
      <Match when={p.diff.submodule}>
        <div class="notice">
          <div>{submoduleSummary(p.diff)}</div>
          <Show when={p.diff.submoduleOld || p.diff.submoduleNew}>
            <div class="submodule-ids">
              {/* Removed: no commit after. Otherwise none after means the working folder has nothing checked out. */}
              {p.diff.submoduleOld?.slice(0, 10) ?? "—"} → {p.diff.submoduleNew?.slice(0, 10) ?? (p.diff.status === "D" ? "—" : t("diff.submoduleNotCheckedOut"))}
            </div>
          </Show>
        </div>
      </Match>
      <Match when={p.diff.binary}>
        <div class="notice">{t("diff.binary", sizes())}</div>
        <Show when={p.images && IMAGE.test(p.diff.path) ? p.images : undefined}>{(images) => <ImagePair diff={p.diff} sides={images()} />}</Show>
      </Match>
      <Match when={p.diff.tooLarge}>
        <div class="notice">
          {t("diff.tooLarge", sizes())}{" "}
          <button class="quiet" onClick={() => p.onExpand()}>
            {t("diff.expand")}
          </button>
        </div>
      </Match>
      <Match when={p.diff.hunks.length === 0}>
        <div class="notice">{t("diff.noChanges")}</div>
      </Match>
    </Switch>
  );
}
