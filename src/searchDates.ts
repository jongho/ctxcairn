/**
 * The `after:` and `before:` dates in search text that apply to every result, read the way the search itself reads
 * them (`crates/ctxcairn-session/src/query.rs`). The date fields show these, locked, while the text has them.
 *
 * Only a date that stands on its own counts: not left out (`-after:`), not one side of an `OR`, and not inside quotes.
 * Several of one kind all apply, so the latest `after:` and the earliest `before:` are the ones that matter.
 */

interface Token {
  text: string;
  start: number;
  end: number;
}

export interface TextDates {
  /** `YYYY-MM-DD`, the first day included. */
  after?: string;
  /** `YYYY-MM-DD`, the first day left out. */
  before?: string;
  /** The `after:` words as typed, to name them and take them out. */
  afterTokens: Token[];
  beforeTokens: Token[];
}

/** Words split at spaces, a quoted part kept whole (a quote never closed runs to the end). */
function tokens(text: string): Token[] {
  const out: Token[] = [];
  let k = 0;
  while (k < text.length) {
    if (/\s/.test(text[k])) {
      k++;
      continue;
    }
    const start = k;
    let quoted = false;
    while (k < text.length && (quoted || !/\s/.test(text[k]))) {
      if (text[k] === '"') quoted = !quoted;
      k++;
    }
    out.push({ text: text.slice(start, k), start, end: k });
  }
  return out;
}

/** `2026-12-01`, `2026-12`, or `2026` as `YYYY-MM-DD`, or undefined if it isn't a real date. */
function day(value: string): string | undefined {
  const m = /^(\d{4})(?:-(\d{1,2})(?:-(\d{1,2}))?)?$/.exec(value);
  if (!m) return undefined;
  const y = Number(m[1]);
  const mo = Number(m[2] ?? 1);
  const d = Number(m[3] ?? 1);
  if (y < 1970 || mo < 1 || mo > 12 || d < 1 || d > new Date(y, mo, 0).getDate()) return undefined;
  return `${m[1]}-${String(mo).padStart(2, "0")}-${String(d).padStart(2, "0")}`;
}

const isOr = (t: Token | undefined) => t?.text === "OR" || t?.text === "|";

export function textDates(text: string): TextDates {
  const list = tokens(text);
  const found: TextDates = { afterTokens: [], beforeTokens: [] };
  list.forEach((t, i) => {
    const m = /^(after|before):(.+)$/i.exec(t.text);
    const date = m && day(m[2]);
    if (!m || !date || isOr(list[i - 1]) || isOr(list[i + 1])) return;
    if (m[1].toLowerCase() === "after") {
      found.afterTokens.push(t);
      if (!found.after || date > found.after) found.after = date;
    } else {
      found.beforeTokens.push(t);
      if (!found.before || date < found.before) found.before = date;
    }
  });
  return found;
}

/** The text without these words, spaces tidied. */
export function withoutTokens(text: string, remove: Token[]): string {
  let out = text;
  for (const t of [...remove].sort((a, b) => b.start - a.start)) {
    const left = out.slice(0, t.start).trimEnd();
    const right = out.slice(t.end).trimStart();
    out = left && right ? left + " " + right : left + right;
  }
  return out;
}

/** The day before `YYYY-MM-DD`: `before:` leaves its day out, while the end date field includes its day. */
export function dayBefore(date: string): string {
  const [y, m, d] = date.split("-").map(Number);
  const prev = new Date(y, m - 1, d - 1);
  return `${prev.getFullYear()}-${String(prev.getMonth() + 1).padStart(2, "0")}-${String(prev.getDate()).padStart(2, "0")}`;
}
