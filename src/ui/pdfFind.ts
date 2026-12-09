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

import { fold as foldText } from "../fold";

const SPACE = /\s/;

/// The matches of `query` in one page's text items. Whitespace is ignored, so a phrase broken across lines, or spaced
/// differently in the PDF (common in Korean documents), still matches. Case is ignored unless `matchCase`.
export function findInPage(strs: string[], query: string, page: number, matchCase = false): PdfMatch[] {
  // Unless matching case, folded as every other search is (case, accents, width, `ß`).
  const fold = (s: string) => (matchCase ? s : foldText(s));
  const needle = fold(query.replace(/\s+/g, ""));
  if (!needle) return [];
  let hay = "";
  const where: TextAt[] = [];
  strs.forEach((str, item) => {
    for (let at = 0; at < str.length; at++) {
      const ch = str[at];
      if (SPACE.test(ch)) continue;
      // Each folded unit keeps the position of the character it came from: `ß` → `ss` is two units at one spot, and a
      // combining accent folds to nothing and is passed over like a space.
      const folded = fold(ch);
      for (let k = 0; k < folded.length; k++) where.push({ item, at });
      hay += folded;
    }
  });
  const out: PdfMatch[] = [];
  for (let i = hay.indexOf(needle); i >= 0; i = hay.indexOf(needle, i + needle.length)) {
    const last = where[i + needle.length - 1];
    out.push({ page, start: where[i], end: { item: last.item, at: last.at + 1 } });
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
  for (const [item, list] of ranges) {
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
