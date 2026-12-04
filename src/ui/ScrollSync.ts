// Markdown side-by-side view — roughly syncs scrolling of the source (editor) and preview.
//
// For each block of the rendered document (paragraph, heading, list item, code, table, quote, rule), the core inserts an empty
// marker carrying the source line number (`span.md-src[data-line]`). Between markers, positions are interpolated by line count.
// Image sizes and folded regions keep it from being exact; approximate sync is intended.
// The same reckoning carries the place across when switching between viewing and editing (`EditMode`).

import { EditorView } from "@codemirror/view";

interface Anchor {
  /** Source line (0-based). */
  line: number;
  /** Vertical position within the preview (px, from the top). */
  y: number;
}

/** Source-line markers in a rendered document and where they sit, in order. */
export function readAnchors(box: HTMLElement): Anchor[] {
  const top = box.getBoundingClientRect().top - box.scrollTop;
  const list: Anchor[] = [];
  for (const el of box.querySelectorAll<HTMLElement>(".md-src")) {
    const line = Number(el.dataset.line);
    const y = el.getBoundingClientRect().top - top;
    // Line numbers and positions only move forward. Ones going backward (inside tables, etc.) are dropped so the interpolation doesn't break.
    const last = list[list.length - 1];
    if (Number.isFinite(line) && (!last || (line > last.line && y >= last.y))) list.push({ line, y });
  }
  return list;
}

/** Position (px from the top) of a source line (0-based, may be fractional) in a rendered document. */
export function lineToY(list: Anchor[], line: number, lastLine: number, height: number) {
  let i = 0;
  while (i < list.length && list[i].line <= line) i++;
  const a = list[i - 1] ?? { line: 0, y: 0 };
  const b = list[i] ?? { line: lastLine + 1, y: height };
  const span = b.line - a.line;
  return a.y + (span > 0 ? ((b.y - a.y) * (line - a.line)) / span : 0);
}

/** Source line (0-based, may be fractional) at a position (px from the top) in a rendered document. */
export function yToLine(list: Anchor[], y: number, lastLine: number, height: number) {
  let i = 0;
  while (i < list.length && list[i].y <= y) i++;
  const a = list[i - 1] ?? { line: 0, y: 0 };
  const b = list[i] ?? { line: lastLine + 1, y: height };
  const span = b.y - a.y;
  return a.line + (span > 0 ? ((b.line - a.line) * (y - a.y)) / span : 0);
}

// Where the document starts within the scroll area (top padding). `view.documentTop` holds the old value until the next measure,
// so it's off inside scroll events — measure the current position directly.
function padding(view: EditorView) {
  const scroller = view.scrollDOM;
  const content = view.contentDOM;
  return (
    content.getBoundingClientRect().top -
    scroller.getBoundingClientRect().top +
    scroller.scrollTop +
    (Number.parseFloat(getComputedStyle(content).paddingTop) || 0)
  );
}

/** Line (0-based, fractional within the line) at the top of an editor's screen. */
export function topLine(view: EditorView): number {
  const top = view.scrollDOM.scrollTop - padding(view);
  const block = view.lineBlockAtHeight(Math.max(0, top));
  return view.state.doc.lineAt(block.from).number - 1 + (block.height > 0 ? Math.min(1, Math.max(0, (top - block.top) / block.height)) : 0);
}

/** Scrolls an editor so the line (0-based) is at the top of its screen. Through the editor itself, which measures lines
 * not drawn yet — right after being shown, its own heights are still estimates. */
export function scrollToLine(view: EditorView, line: number) {
  const doc = view.state.doc;
  const whole = Math.max(0, Math.min(doc.lines - 1, Math.floor(line + 0.05)));
  view.dispatch({ effects: EditorView.scrollIntoView(doc.line(whole + 1).from, { y: "start", yMargin: 0 }) });
}

export function createScrollSync(editor: () => EditorView | undefined, preview: () => HTMLElement | undefined) {
  let anchors: Anchor[] | undefined;
  // Syncing one side fires a scroll event on that side too. Treating it as a user scroll and syncing back makes them drag each other around.
  // Events from the side just synced are briefly ignored (when the value is unchanged no event fires at all, so a flag approach goes wrong).
  let quiet: { side: "editor" | "preview"; until: number } | undefined;


  // When window or pane sizes change, lines rewrap and positions change. Remeasure if width or total height changed.
  let measured = "";
  function anchorsOf(box: HTMLElement) {
    const size = `${box.clientWidth}x${box.scrollHeight}`;
    if (!anchors || size !== measured) {
      anchors = readAnchors(box);
      measured = size;
    }
    return anchors;
  }

  /** The preview's text or size changed. Positions are remeasured next time. */
  function invalidate() {
    anchors = undefined;
  }



  function set(el: HTMLElement, side: "editor" | "preview", top: number) {
    const value = Math.max(0, Math.min(el.scrollHeight - el.clientHeight, Math.round(top)));
    if (Math.abs(el.scrollTop - value) < 1) return;
    quiet = { side, until: performance.now() + 120 };
    el.scrollTop = value;
  }

  const muted = (side: "editor" | "preview") => quiet?.side === side && performance.now() < quiet.until;


  function fromEditor() {
    const view = editor();
    const box = preview();
    if (!view || !box || muted("editor")) return;
    const scroller = view.scrollDOM;
    // If scrolled to the bottom, take the other side to the bottom too. Interpolation falls short or overshoots near the end.
    if (scroller.scrollTop + scroller.clientHeight >= scroller.scrollHeight - 2) return set(box, "preview", box.scrollHeight);
    if (scroller.scrollTop <= 0) return set(box, "preview", 0);
    // Top of the current screen in editor document coordinates.
    const top = scroller.scrollTop - padding(view);
    const block = view.lineBlockAtHeight(Math.max(0, top));
    const line = view.state.doc.lineAt(block.from).number - 1 + (block.height > 0 ? (top - block.top) / block.height : 0);
    set(box, "preview", lineToY(anchorsOf(box), line, view.state.doc.lines - 1, box.scrollHeight));
  }

  function fromPreview() {
    const view = editor();
    const box = preview();
    if (!view || !box || muted("preview")) return;
    const scroller = view.scrollDOM;
    if (box.scrollTop + box.clientHeight >= box.scrollHeight - 2) return set(scroller, "editor", scroller.scrollHeight);
    if (box.scrollTop <= 0) return set(scroller, "editor", 0);
    const line = yToLine(anchorsOf(box), box.scrollTop, view.state.doc.lines - 1, box.scrollHeight);
    const whole = Math.min(view.state.doc.lines - 1, Math.floor(line));
    const block = view.lineBlockAt(view.state.doc.line(whole + 1).from);
    set(scroller, "editor", padding(view) + block.top + block.height * (line - whole));
  }

  return { fromEditor, fromPreview, invalidate };
}
