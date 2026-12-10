// Case-insensitive matching on screen, the same rule as the core's searches (crates/ctxcairn-session/src/fold.rs):
// composed and decomposed letters, upper and lower case fully (ß = ss), accents (é = e), and full-width and
// half-width forms (Ａ = A, ｶﾞ = ガ) compare equal. A match covers whole characters: text is folded in clusters (a
// character and the marks — general category M — that follow it), and a match starts and ends on a cluster's edge.

const JOINS = /^[\u1160-\u11ff\ud7b0-\ud7ff\ufe00-\ufe0f\u200d\u{e0100}-\u{e01ef}]$/u;
const MARK = /^\p{M}$/u;

function continues(c: string): boolean {
  if (JOINS.test(c)) return true;
  const first = c.normalize("NFKD").codePointAt(0);
  return first !== undefined && MARK.test(String.fromCodePoint(first));
}

/// Clusters as [start, end) UTF-16 offsets.
export function clusters(text: string): [number, number][] {
  const out: [number, number][] = [];
  let at = 0;
  for (const c of text) {
    if (out.length && continues(c)) out[out.length - 1][1] = at + c.length;
    else out.push([at, at + c.length]);
    at += c.length;
  }
  return out;
}

const ASCII = /^[\x00-\x7f]*$/;

/// One cluster folded.
export function foldCluster(s: string): string {
  if (ASCII.test(s)) return s.toLowerCase();
  return s
    .normalize("NFKD")
    .toLowerCase()
    .replace(/[\u0300-\u036f]/g, "")
    .normalize("NFC")
    .replace(/ß/g, "ss")
    .replace(/ς/g, "σ")
    .replace(/ſ/g, "s");
}

/// `text` folded.
export function fold(text: string): string {
  if (ASCII.test(text)) return text.toLowerCase();
  return clusters(text)
    .map(([a, b]) => foldCluster(text.slice(a, b)))
    .join("");
}

/// Where `query` first occurs in `text`, ignoring case, accents, and width — as UTF-16 offsets into `text`.
export function findFolded(text: string, query: string): [number, number] | undefined {
  const needle = fold(query);
  if (!needle) return undefined;
  if (ASCII.test(text)) {
    const at = text.toLowerCase().indexOf(needle);
    return at >= 0 ? [at, at + needle.length] : undefined;
  }
  // Folded text, with the cluster each of its UTF-16 units came from.
  const spans = clusters(text);
  let hay = "";
  const owner: number[] = [];
  spans.forEach(([a, b], i) => {
    const folded = foldCluster(text.slice(a, b));
    hay += folded;
    for (let k = 0; k < folded.length; k++) owner.push(i);
  });
  for (let at = hay.indexOf(needle); at >= 0; at = hay.indexOf(needle, at + 1)) {
    const end = at + needle.length;
    if ((at === 0 || owner[at - 1] !== owner[at]) && (end === hay.length || owner[end - 1] !== owner[end])) {
      return [spans[owner[at]][0], spans[owner[end - 1]][1]];
    }
  }
  return undefined;
}

/// Whether `text` holds `query`, ignoring case, accents, and width.
export const holdsFolded = (text: string, query: string) => findFolded(text, query) !== undefined;
