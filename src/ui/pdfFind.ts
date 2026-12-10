// Find in a PDF: matching over a page's text items, and marking the matches in that page's text layer.
//
// A page's text comes as items (runs of text), and the text layer draws one element per item. A match is kept as
// positions in those items, so it can be marked in the elements without searching the page again.

/// A spot in a page's text: item number and offset (UTF-16 units) in that item's string.
export type TextAt = { item: number; at: number };

export interface PdfMatch {
  /** 1-based page number. */
  page: number;
  start: TextAt;
  /** Just past the last character. */
  end: TextAt;
}

import { clusters, foldCluster } from "../fold";

const SPACE = /\s/;

/// The matches of `query` in one page's text items. Whitespace is ignored, so a phrase broken across lines, or spaced
/// differently in the PDF (common in Korean documents), still matches. Case is ignored unless `matchCase`.
export function findInPage(strs: string[], query: string, page: number, matchCase = false): PdfMatch[] {
  // Unless matching case, folded as every other search is (case, accents, width, `ß`), a whole character with its
  // marks at a time (a decomposed `한`, `ｶﾞ`, `e` + accent, a surrogate pair), as `fold.ts` does.
  const fold = (s: string) => (matchCase ? s : foldCluster(s));
  const bare = query.replace(/\s+/g, "");
  const needle = clusters(bare)
    .map(([a, b]) => fold(bare.slice(a, b)))
    .join("");
  if (!needle) return [];
  let hay = "";
  // For each folded unit: the character (cluster) it came from, numbered across the page, and where that is.
  const owner: number[] = [];
  const spans: { item: number; from: number; to: number }[] = [];
  strs.forEach((str, item) => {
    for (const [from, to] of clusters(str)) {
      const ch = str.slice(from, to);
      if (SPACE.test(ch)) continue;
      const folded = fold(ch);
      for (let k = 0; k < folded.length; k++) owner.push(spans.length);
      spans.push({ item, from, to });
      hay += folded;
    }
  });
  const out: PdfMatch[] = [];
  for (let i = hay.indexOf(needle); i >= 0; i = hay.indexOf(needle, i + 1)) {
    const end = i + needle.length;
    // Whole characters only: not the second `s` of a `ß`, not the `f` of an `ﬀ` ligature.
    if ((i > 0 && owner[i - 1] === owner[i]) || (end < hay.length && owner[end - 1] === owner[end])) continue;
    const first = spans[owner[i]];
    const last = spans[owner[end - 1]];
    out.push({ page, start: { item: first.item, at: first.from }, end: { item: last.item, at: last.to } });
    i = end - 1;
  }
  return out;
}

/// Marks `matches` (all on one page) in the page's text layer elements, the `selected` one (an index into `matches`)
/// differently, and returns that element. Elements marked before are restored first.
export function markMatches(divs: HTMLElement[], strs: string[], matches: PdfMatch[], selected: number): HTMLElement | undefined {
  divs.forEach((div, item) => {
    if (div.dataset.marked) {
      div.textContent = strs[item] ?? div.textContent;
      delete div.dataset.marked;
    }
  });
  // Item → ranges in it to mark.
  const ranges = new Map<number, { from: number; to: number; selected: boolean }[]>();
  matches.forEach((m, n) => {
    for (let item = m.start.item; item <= m.end.item; item++) {
      const from = item === m.start.item ? m.start.at : 0;
      const to = item === m.end.item ? m.end.at : (strs[item] ?? "").length;
      if (to > from) ranges.set(item, [...(ranges.get(item) ?? []), { from, to, selected: n === selected }]);
    }
  });
  let found: HTMLElement | undefined;
  for (const [item, unsorted] of ranges) {
    // In order and without overlaps, so no text is written twice.
    const list: { from: number; to: number; selected: boolean }[] = [];
    for (const r of [...unsorted].sort((a, b) => a.from - b.from)) {
      const prev = list[list.length - 1];
      if (prev && r.from < prev.to) {
        prev.to = Math.max(prev.to, r.to);
        prev.selected ||= r.selected;
      } else list.push({ ...r });
    }
    const div = divs[item];
    const str = strs[item];
    if (!div || str === undefined) continue;
    div.dataset.marked = "1";
    div.textContent = "";
    let at = 0;
    for (const r of list) {
      if (r.from > at) div.append(str.slice(at, r.from));
      const mark = document.createElement("span");
      mark.className = r.selected ? "highlight selected" : "highlight";
      mark.textContent = str.slice(r.from, r.to);
      div.append(mark);
      if (r.selected) found ??= mark;
      at = r.to;
    }
    if (at < str.length) div.append(str.slice(at));
  }
  return found;
}
