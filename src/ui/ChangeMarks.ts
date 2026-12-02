// Marks for uncommitted lines — colors the editor's line-number gutter.
// Old content isn't shown. It only tells which lines were added or modified, and whether something was deleted after a line.
// The core decides the lines by comparing with the last commit (`line_marks`). While editing, marks move with the text,
// and when typing pauses the core decides again.

import { RangeSet, StateEffect, StateField } from "@codemirror/state";
import { GutterMarker, gutterLineClass } from "@codemirror/view";
import type { LineMark } from "../api";

class Mark extends GutterMarker {
  constructor(readonly kind: string) {
    super();
    this.elementClass = `cm-mark-${kind}`;
  }
  eq(other: GutterMarker) {
    return other instanceof Mark && other.kind === this.kind;
  }
}

const marks = { add: new Mark("add"), mod: new Mark("mod"), del: new Mark("del"), delTop: new Mark("del-top") };

/// Effect that replaces the marks. Sent to the editor with `dispatch({ effects: setMarks.of(list) })`.
export const setMarks = StateEffect.define<LineMark[]>();

export const marksField = StateField.define<RangeSet<GutterMarker>>({
  create: () => RangeSet.empty,
  update(value, tr) {
    let next = value.map(tr.changes);
    for (const effect of tr.effects) {
      if (!effect.is(setMarks)) continue;
      const doc = tr.state.doc;
      const ranges = [];
      for (const m of [...effect.value].sort((a, b) => a.line - b.line)) {
        // A deletion at the very top draws a tick above line 1; other deletions draw it below that line.
        const line = Math.max(1, Math.min(doc.lines, m.line));
        const mark = m.kind === "del" ? (m.line === 0 ? marks.delTop : marks.del) : m.kind === "mod" ? marks.mod : marks.add;
        ranges.push(mark.range(doc.line(line).from));
      }
      next = RangeSet.of(ranges, true);
    }
    return next;
  },
  provide: (field) => gutterLineClass.from(field),
});

/// Strips to draw in the scroll area — consecutive lines are grouped. Position and height are fractions (0–1) of all lines.
export function rulerBands(list: LineMark[], total: number): { top: number; height: number; kind: string }[] {
  if (total <= 0) return [];
  const sorted = [...list].sort((a, b) => a.line - b.line);
  const out: { top: number; height: number; kind: string; last: number }[] = [];
  for (const m of sorted) {
    const prev = out[out.length - 1];
    if (prev && prev.kind === m.kind && m.line === prev.last + 1) {
      prev.last = m.line;
      prev.height = (prev.last - Math.round(prev.top * total)) / total;
      continue;
    }
    const start = Math.max(0, m.kind === "del" ? m.line : m.line - 1);
    out.push({ top: start / total, height: m.kind === "del" ? 0 : 1 / total, kind: m.kind, last: m.line });
  }
  return out.map(({ top, height, kind }) => ({ top, height, kind }));
}
