// Draws a list of lines in the DOM, only as many as are visible. Shared by the diff viewer and the file viewer.
//
// Unlike the graph, this isn't a Canvas — text must be drag-selectable and copyable, and browser search and input methods
// must work. Instead, off-screen lines aren't created.

import { contentLang } from "../i18n";
import { createMemo, createSignal, For, type JSX, onCleanup, onMount } from "solid-js";

export const LINE_H = 20;
const OVERSCAN = 8;

export interface LineViewHandle {
  scrollToLine: (line: number) => void;
}

interface Props {
  count: number;
  /** Content of one line. Line numbers are 0-based. */
  children: (line: number) => JSX.Element;
  /** When the visible range changes. Used to request needed lines ahead of time. */
  onRange?: (first: number, last: number) => void;
  handle?: (h: LineViewHandle) => void;
  class?: string;
}

export default function LineView(props: Props) {
  let scroller!: HTMLDivElement;
  const [top, setTop] = createSignal(0);
  const [height, setHeight] = createSignal(0);

  const range = createMemo(() => {
    const first = Math.max(0, Math.floor(top() / LINE_H) - OVERSCAN);
    const last = Math.min(props.count, Math.ceil((top() + height()) / LINE_H) + OVERSCAN);
    props.onRange?.(first, last);
    return Array.from({ length: Math.max(0, last - first) }, (_, k) => first + k);
  });

  onMount(() => {
    // Defer to the next frame — the browser warns if the size changes during observation.
    const observer = new ResizeObserver(() => requestAnimationFrame(() => scroller && setHeight(scroller.clientHeight)));
    observer.observe(scroller);
    onCleanup(() => observer.disconnect());
    props.handle?.({
      scrollToLine: (line) => {
        scroller.scrollTop = Math.max(0, line * LINE_H - scroller.clientHeight / 2);
      },
    });
  });

  return (
    <div class={`lines ${props.class ?? ""}`} lang={contentLang()} ref={scroller} onScroll={() => setTop(scroller.scrollTop)} tabIndex={0}>
      <div class="lines-inner" style={{ height: `${props.count * LINE_H}px` }}>
        <For each={range()}>
          {(line) => (
            <div class="line" style={{ top: `${line * LINE_H}px` }}>
              {props.children(line)}
            </div>
          )}
        </For>
      </div>
    </div>
  );
}

/// Draws line content cut into syntax highlighting tokens and highlight ranges.
/// `tokens` is `[length, kind, …]` (UTF-16 units); `mark` is `[start, end)`.
export function LineText(props: { text: string; tokens?: number[]; mark?: [number, number]; markClass?: string }) {
  const pieces = createMemo(() => {
    const text = props.text;
    const cuts: { end: number; kind: number }[] = [];
    let at = 0;
    const tokens = props.tokens ?? [];
    for (let i = 0; i + 1 < tokens.length && at < text.length; i += 2) {
      at = Math.min(text.length, at + tokens[i]);
      cuts.push({ end: at, kind: tokens[i + 1] });
    }
    // If there are no tokens or they don't reach the end of the line, the rest is plain text.
    if (at < text.length) cuts.push({ end: text.length, kind: 0 });
    const [markFrom, markTo] = props.mark ?? [0, 0];
    const out: { text: string; kind: number; marked: boolean }[] = [];
    let start = 0;
    for (const cut of cuts) {
      // Cut once more at highlight range boundaries.
      const edges = [start, ...[markFrom, markTo].filter((e) => e > start && e < cut.end), cut.end];
      for (let k = 0; k + 1 < edges.length; k++) {
        out.push({ text: text.slice(edges[k], edges[k + 1]), kind: cut.kind, marked: edges[k] >= markFrom && edges[k] < markTo });
      }
      start = cut.end;
    }
    return out;
  });
  return (
    <For each={pieces()}>
      {(p) => <span class={`${p.kind ? `tok-${p.kind}` : ""} ${p.marked ? (props.markClass ?? "mark") : ""}`}>{p.text}</span>}
    </For>
  );
}
