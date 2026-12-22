// Word-processor document viewer: HWP and HWPX through rhwp (WebAssembly), DOCX through docx-preview.
//
// Both libraries are loaded the first time such a document opens, so they cost nothing at startup. The document is
// only shown. rhwp draws each page as an SVG; only pages near the visible part are drawn. docx-preview lays out the
// whole document as HTML pages at once.
//
// Documents name fonts that are often not installed. Each font list in a document gets the app's own serif or sans
// font (`docFonts.css`): right after the document's first font by default, so an installed font still wins and a
// missing one falls back to a font with Hangul in it rather than to whatever the system picks; or first of all, when
// the Document fonts setting asks for the same look everywhere. They go by new names, not the document's, so the
// app's own UI fonts are never replaced.

import { batch, createEffect, createSignal, For, type JSX, on, onCleanup, onMount, Show } from "solid-js";
import wasmUrl from "@rhwp/core/rhwp_bg.wasm?url";
import { api } from "../api";
import { composing } from "../ime";
import { t } from "../i18n";
import { settings } from "../settings";
import type { ConfirmRequest } from "./Confirm";
import { bytesOf } from "./PdfView";
import { findInPage, type PdfMatch } from "./pdfFind";
import { shortcutAttrs, withKey } from "../shortcuts";
import Icon from "./Icon";
import { fitWidthScale, nextZoomStep, ZOOM_STEPS } from "./zoom";

export type DocFormat = "docx" | "hwp" | "hwpx";

const DOC_SERIF = '"CtxCairn Doc Serif"';
const DOC_SANS = '"CtxCairn Doc Sans"';
/// Font names treated as serif (Myeongjo) when a list doesn't end in a generic family. Lowercase.
const SERIF_NAMES = new Set(
  [
    "Times New Roman", "Times", "Cambria", "Georgia", "Garamond", "Book Antiqua", "Palatino Linotype",
    "바탕", "Batang", "바탕체", "BatangChe", "바탕글", "새바탕", "궁서", "Gungsuh", "궁서체", "GungsuhChe",
    "함초롬바탕", "HCR Batang", "한컴바탕", "Haansoft Batang", "신명조", "명조", "휴먼명조", "신명 세명조",
    "HY신명조", "HYSinMyeongJo", "HYSinMyeongJo-Medium", "한양신명조", "HY Sinmyeongjo",
    "HY견명조", "HYMyeongJo-Extra", "한양견명조", "HY Gyeonmyeongjo",
    "나눔명조", "Nanum Myeongjo", "NanumMyeongjo", "AppleMyungjo", "Noto Serif KR", "Noto Serif CJK KR",
    "본명조", "Source Han Serif K",
  ].map((n) => n.toLowerCase()),
);

/// Other names that read as serif: "Liberation Serif", "Source Serif", "MS Mincho", "SimSun", "…명조".
const SERIF_LIKE = /serif|명조|바탕|궁서|myeongjo|myungjo|batang|gungsuh|mincho|song|times|roman|garamond|georgia|cambria|palatino|antiqua/;
/// Monospace names that aren't always paired with the generic `monospace` keyword.
const MONO_LIKE = /\b(mono|consolas|courier|menlo|monaco|d2coding|inconsolata|fira\s*code|jetbrains|cascadia|source\s*code|dejavu\s*sans\s*mono|liberation\s*mono|sf\s*mono|ubuntu\s*mono|nanumgothiccoding)\b/;

/// A CSS font-family list with the app's font put right after the document's first font (`system`), or first
/// (`bundled`). Monospace lists are left as they are.
export function withDocFonts(list: string, mode: "system" | "bundled" = settings.docFonts): string {
  if (list.includes("CtxCairn Doc")) return list;
  const names = list.split(",").map((n) => n.trim()).filter(Boolean);
  if (!names.length) return list;
  const bare = names.map((n) => n.replace(/^['"]|['"]$/g, "").toLowerCase());
  if (bare.includes("monospace") || MONO_LIKE.test(bare[0])) return list;
  const generic = [...bare].reverse().find((n) => n === "serif" || n === "sans-serif");
  const serif = generic ? generic === "serif" : SERIF_NAMES.has(bare[0]) || (SERIF_LIKE.test(bare[0]) && !/sans|gothic|고딕|돋움|굴림/.test(bare[0]));
  names.splice(mode === "bundled" ? 0 : 1, 0, serif ? DOC_SERIF : DOC_SANS);
  return names.join(",");
}

/// Font lists in SVG attributes and in CSS text.
function svgWithDocFonts(svg: string): string {
  return svg
    .replace(/font-family="([^"]*)"/g, (_m, list: string) => `font-family="${withDocFonts(list).replace(/"/g, "'")}"`)
    .replace(/font-family:\s*([^;"}]+)/g, (_m, list: string) => `font-family: ${withDocFonts(list).replace(/"/g, "'")}`);
}

/// The fallback fonts' rules. Only the rules; the browser loads a font file when text drawn in it needs one. rhwp lays
/// pages out from its own font data and never measures text in the page, so nothing has to load before it runs.
let fontsLoading: Promise<unknown> | undefined;
function loadDocFonts(): Promise<unknown> {
  fontsLoading ??= import("./docFonts.css");
  return fontsLoading;
}

type Rhwp = typeof import("@rhwp/core");
let rhwpLoading: Promise<Rhwp> | undefined;
function loadRhwp(): Promise<Rhwp> {
  rhwpLoading ??= import("@rhwp/core").then(
    async (rhwp) => {
      await rhwp.default({ module_or_path: wasmUrl });
      return rhwp;
    },
    (e) => {
      rhwpLoading = undefined;
      throw e;
    },
  );
  return rhwpLoading;
}

const DROP_SVG_TAGS = new Set(["script", "foreignobject", "iframe", "object", "embed", "link", "meta", "base"]);

/// Parses an SVG string into a sanitized DOM element so untrusted documents can't inject active content or external
/// links. Also normalizes dimensions to a viewBox so it scales with its page box.
function parseSafeSvg(raw: string): SVGSVGElement | null {
  const parsed = new DOMParser().parseFromString(raw, "image/svg+xml");
  const root = parsed.documentElement;
  if (!root || root.localName.toLowerCase() !== "svg") return null;
  const stripAttrs = (el: Element) => {
    for (const attr of [...el.attributes]) {
      const name = attr.name.toLowerCase();
      if (name.startsWith("on")) {
        el.removeAttribute(attr.name);
      } else if (name === "href" || name === "xlink:href") {
        const val = attr.value.trim().toLowerCase();
        if (!val.startsWith("#") && !val.startsWith("data:image/")) {
          el.removeAttribute(attr.name);
        }
      }
    }
  };
  stripAttrs(root);
  for (const el of [...root.querySelectorAll("*")]) {
    if (DROP_SVG_TAGS.has(el.localName.toLowerCase())) {
      el.remove();
      continue;
    }
    stripAttrs(el);
  }
  const svg = document.importNode(root, true) as unknown as SVGSVGElement;
  if (!svg.getAttribute("viewBox")) {
    const w = parseFloat(svg.getAttribute("width") ?? "");
    const h = parseFloat(svg.getAttribute("height") ?? "");
    if (w > 0 && h > 0) svg.setAttribute("viewBox", `0 0 ${w} ${h}`);
  }
  svg.removeAttribute("width");
  svg.removeAttribute("height");
  return svg;
}

/// Takes the stretch off single characters and centers each in the box rhwp gave it. rhwp fits each digit and Latin
/// letter to the width it has in the document's own font (`textLength` with `lengthAdjust="spacingAndGlyphs"`); in a
/// fallback font of another width that squashes or widens the glyph, a narrow "1" drawn wide. Digits are drawn with
/// tabular figures (see the page style in `drawHwp`), so they keep to their boxes.
export function unstretchGlyphs(svg: string): string {
  return svg.replace(/<text\b([^>]*)>([^<]{1,8})<\/text>/g, (m, attrs: string, body: string) => {
    if (!/lengthAdjust="spacingAndGlyphs"/.test(attrs)) return m;
    if ([...body.replace(/&[a-z]+;|&#x?[0-9a-f]+;/gi, "_")].length !== 1) return m;
    const len = /\btextLength="([-\d.]+)"/.exec(attrs);
    if (!len) return m;
    const half = parseFloat(len[1]) / 2;
    let a = attrs.replace(/\s(?:textLength|lengthAdjust|text-anchor)="[^"]*"/g, "");
    const x = /\bx="([-\d.]+)"/.exec(a);
    a = x ? a.replace(/\bx="[-\d.]+"/, `x="${parseFloat(x[1]) + half}"`) : `${a} x="${half}"`;
    return `<text${a} text-anchor="middle">${body}</text>`;
  });
}

/// Rare characters some documents hold in place of common ones. U+10A50 (Kharoshthi punctuation dot) stands where a
/// middle dot belongs in some HWP files; it looks like one in Hancom Office but is missing from nearly every font.
const LOOKALIKES: [RegExp, string][] = [[/\u{10A50}/gu, "\u00B7"]];
export function replaceLookalikes(svg: string): string {
  for (const [re, to] of LOOKALIKES) svg = svg.replace(re, to);
  return svg;
}

/// Gives every `id` in a page's SVG, and every reference to one, a prefix of its own. rhwp numbers the clip paths of
/// each page from the start (`cell-clip-12`), so pages put into one document would share ids, and a later page would
/// be clipped by an earlier page's paths: its table cells would come out blank.
export function scopeSvgIds(svg: string, prefix: string): string {
  return svg
    .replace(/(^|\s)id="([^"]+)"/g, (_m, sp: string, id: string) => `${sp}id="${prefix}${id}"`)
    .replace(/url\(\s*(['"]?)#([^'")\s]+)\1\s*\)/g, (_m, _q, id: string) => `url(#${prefix}${id})`)
    .replace(/(\bxlink:href|\bhref)="#([^"]+)"/g, (_m, attr: string, id: string) => `${attr}="#${prefix}${id}"`);
}

/// The page size rhwp reports, in CSS pixels, or an A4 page when it gives none.
function pageSize(info: string): { w: number; h: number } {
  try {
    const p = JSON.parse(info) as { width?: number; height?: number };
    if (p.width && p.height && p.width > 0 && p.height > 0) return { w: p.width, h: p.height };
  } catch {
    // Falls back to A4 below.
  }
  return { w: 794, h: 1123 };
}

/// Draws an HWP or HWPX document into `pages`. Each page holder gets `--w`, its width at 100%; the zoom sets each
/// holder's width from it (see `.doc-page` in app.css). Returns the widest page's width at 100%.
/// One run of text on an HWP page, as rhwp lays it out: its box in page pixels, and where each character starts
/// (`charX`, one more than the characters, counted in Unicode scalars from the run's left edge).
interface HwpRun {
  text: string;
  x: number;
  y: number;
  w: number;
  h: number;
  charX: number[];
}

/// A drawn HWP document, for finding text in it.
interface HwpDoc {
  sizes: { w: number; h: number }[];
  holders: HTMLElement[];
  /// The text runs of page `i` (0-based), read from rhwp the first time they're asked for. Empty once the document is
  /// let go.
  runs(i: number): HwpRun[];
}

/// The page style inside each HWP page's shadow root. `.marks` holds the boxes over found text.
const HWP_PAGE_STYLE = `:host { display: block; position: relative; }
svg { display: block; width: 100%; height: 100%; }
text { font-variant-numeric: tabular-nums; }
.marks { position: absolute; inset: 0; pointer-events: none; }
.marks span { position: absolute; background: rgb(255 213 74 / 45%); border-radius: 1px; }
.marks span.current { background: rgb(255 140 0 / 55%); outline: 1px solid rgb(230 110 0); }`;

/// Draws an HWP or HWPX document into `pages`. `afterDraw` gets each page's layer for marking found text once the page
/// is drawn.
async function drawHwp(
  bytes: Uint8Array,
  pages: HTMLElement,
  scroller: HTMLElement,
  afterDraw: (i: number, layer: HTMLElement) => void,
  onDone: (cleanup: () => void) => void,
): Promise<{ widest: number; doc: HwpDoc }> {
  const [rhwp] = await Promise.all([loadRhwp(), loadDocFonts()]);
  const doc = new rhwp.HwpDocument(bytes);
  const count = doc.pageCount();
  if (!count) throw new Error("no pages");
  const holders: HTMLElement[] = [];
  const sizes: { w: number; h: number }[] = [];
  let widest = 0;
  for (let i = 0; i < count; i++) {
    const { w, h } = pageSize(doc.getPageInfo(i));
    sizes.push({ w, h });
    const page = document.createElement("div");
    page.className = "doc-page";
    page.style.setProperty("--w", `${w}px`);
    page.style.aspectRatio = `${w} / ${h}`;
    widest = Math.max(widest, w);
    page.dataset.page = String(i);
    page.setAttribute("aria-label", t("file.pdfPageLabel", { page: String(i + 1) }));
    pages.appendChild(page);
    holders.push(page);
  }
  const drawn = new Set<number>();
  const observer = new IntersectionObserver(
    (entries) => {
      for (const entry of entries) {
        if (!entry.isIntersecting) continue;
        const page = entry.target as HTMLElement;
        const i = Number(page.dataset.page);
        if (drawn.has(i)) continue;
        drawn.add(i);
        try {
          const svg = parseSafeSvg(svgWithDocFonts(scopeSvgIds(unstretchGlyphs(replaceLookalikes(doc.renderPageSvg(i))), `p${i}-`)));
          if (!svg) throw new Error("invalid svg");
          // Isolate each page's SVG and its own <style> block inside a shadow root so document styles can't leak out.
          const shadow = page.shadowRoot ?? page.attachShadow({ mode: "open" });
          const sheet = document.createElement("style");
          sheet.textContent = HWP_PAGE_STYLE;
          const layer = document.createElement("div");
          layer.className = "marks";
          shadow.replaceChildren(sheet, svg, layer);
          afterDraw(i, layer);
        } catch {
          page.shadowRoot?.replaceChildren();
          page.textContent = t("file.docPageFailed", { page: String(i + 1) });
          page.classList.add("failed");
        }
      }
    },
    { root: scroller, rootMargin: "150% 0px" },
  );
  holders.forEach((h) => observer.observe(h));
  let freed = false;
  const runCache = new Map<number, HwpRun[]>();
  onDone(() => {
    observer.disconnect();
    freed = true;
    runCache.clear();
    doc.free();
  });
  const runs = (i: number): HwpRun[] => {
    if (freed) return [];
    let list = runCache.get(i);
    if (!list) {
      try {
        list = (JSON.parse(doc.getPageTextLayout(i)) as { runs?: HwpRun[] }).runs ?? [];
      } catch {
        list = [];
      }
      list = list.map((r) => ({ ...r, text: replaceLookalikes(r.text) }));
      runCache.set(i, list);
    }
    return list;
  };
  return { widest, doc: { sizes, holders, runs } };
}

/// Draws a DOCX document into `pages`. The zoom scales docx-preview's wrapper as a whole (`zoom`), since its pages are
/// laid out at their own sizes in CSS pixels. Returns the widest page's width at 100%.
async function drawDocx(bytes: Uint8Array, pages: HTMLElement): Promise<number> {
  const [{ renderAsync }] = await Promise.all([import("docx-preview"), import("jszip"), loadDocFonts()]);
  await renderAsync(bytes, pages, undefined, {
    className: "docx",
    inWrapper: true,
    breakPages: true,
    ignoreLastRenderedPageBreak: false,
    renderHeaders: true,
    renderFooters: true,
    renderFootnotes: true,
    renderEndnotes: true,
    // `blob:` URLs aren't allowed for images by the CSP; `data:` URLs are.
    useBase64URL: true,
    // HTML pasted into a document whole, which docx-preview would show in an iframe of the app's own origin.
    renderAltChunks: false,
    experimental: false,
  });
  // docx-preview writes fonts into its own style sheets and into elements' styles.
  for (const style of pages.querySelectorAll("style")) {
    style.textContent = (style.textContent ?? "").replace(/font-family:\s*([^;}]+)/g, (_m, list: string) => `font-family: ${withDocFonts(list)}`);
  }
  for (const el of pages.querySelectorAll<HTMLElement>('[style*="font-family"]')) el.style.fontFamily = withDocFonts(el.style.fontFamily);
  return docxWidest(pages);
}

/// The widest DOCX page at 100%, or 0 while the pages aren't laid out (the view hidden). docx-preview gives each page
/// its width in its style, in points or pixels; that holds while hidden too.
function docxWidest(pages: HTMLElement): number {
  let widest = 0;
  for (const section of pages.querySelectorAll<HTMLElement>("section.docx")) {
    const zoom = parseFloat(section.closest<HTMLElement>(".docx-wrapper")?.style.zoom || "1") || 1;
    widest = Math.max(widest, section.offsetWidth / zoom || cssLength(section.style.width));
  }
  return widest;
}

/// A CSS length in `pt` or `px` as pixels; 0 for anything else.
function cssLength(value: string): number {
  const m = /^([\d.]+)(pt|px)$/.exec(value.trim());
  if (!m) return 0;
  return m[2] === "pt" ? (parseFloat(m[1]) * 96) / 72 : parseFloat(m[1]);
}

export interface DocHandle {
  openFind(): void;
}

/// Pages one under another, fitted to the width at first (but no larger than 125%). The bar below steps the zoom
/// through `ZOOM_STEPS`; Ctrl/⌘ + wheel over the pages does the same.
export default function DocView(props: {
  src: string;
  format: DocFormat;
  fallback?: JSX.Element;
  /** Asks before a link in the document opens in the browser. Without it, outside links don't open. */
  confirm?: (request: ConfirmRequest) => void;
  /** Receives the find command (⌘F in the file viewer). */
  handle?: (h: DocHandle) => void;
}) {
  const [state, setState] = createSignal<"loading" | "ready" | "failed">("loading");
  const [reason, setReason] = createSignal("");
  const [zoom, setZoom] = createSignal<number | "fit">("fit");
  // The widest page at 100%, and the width the pages have to fit in.
  const [widest, setWidest] = createSignal(0);
  const [room, setRoom] = createSignal(0);
  let pages!: HTMLDivElement;
  const scale = () => {
    const z = zoom();
    return z === "fit" ? fitWidthScale(room(), widest()) : z / 100;
  };
  const percent = () => Math.round(scale() * 100);
  createEffect(() => {
    const s = scale();
    pages.style.setProperty("--doc-scale", String(s));
    const wrapper = pages.querySelector<HTMLElement>(".docx-wrapper");
    if (wrapper) wrapper.style.zoom = String(s);
  });
  // Keeps the spot in the middle of the view where it was, rather than letting the pages grow from the top-left corner.
  function zoomTo(z: number | "fit") {
    const at = (offset: number, view: number, whole: number) => (offset + view / 2) / whole;
    const x = at(pages.scrollLeft, pages.clientWidth, pages.scrollWidth);
    const y = at(pages.scrollTop, pages.clientHeight, pages.scrollHeight);
    setZoom(z);
    pages.scrollLeft = x * pages.scrollWidth - pages.clientWidth / 2;
    pages.scrollTop = y * pages.scrollHeight - pages.clientHeight / 2;
  }
  function step(dir: 1 | -1) {
    const next = nextZoomStep(percent(), dir);
    if (next) zoomTo(next);
  }
  function onWheel(e: WheelEvent) {
    if (!(e.ctrlKey || e.metaKey) || e.deltaY === 0) return;
    e.preventDefault();
    e.stopPropagation();
    step(e.deltaY < 0 ? 1 : -1);
  }
  // ── Find ──────────────────────────────────────────
  // A box at the top, opened with ⌘F or the bar's button and closed with Escape, as in the PDF view. Matching is the
  // PDF view's (`findInPage`): case, accents, and width folded unless matching case; spaces ignored.
  // HWP: page by page from rhwp's text layout, which also gives each character's box for marking, so pages need not
  // be drawn to be searched. DOCX: over the text of the drawn pages, marked in place.
  const [findOpen, setFindOpen] = createSignal(false);
  const [query, setQuery] = createSignal("");
  const [matchCase, setMatchCase] = createSignal(false);
  const [matches, setMatches] = createSignal<PdfMatch[]>([]);
  const [selected, setSelected] = createSignal(0);
  const [searching, setSearching] = createSignal(false);
  let findBox: HTMLInputElement | undefined;
  let searchRun = 0;
  let reveal = false;
  let hwp: HwpDoc | undefined;
  const layers = new Map<number, HTMLElement>();
  // DOCX: the text nodes searched, and the marks put in for them (to take out again).
  let textNodes: Text[] = [];
  let marked: { node: Text; parts: Node[] }[] = [];

  function docxText(): Text[] {
    const host = pages.querySelector(".doc-host");
    if (!host) return [];
    const out: Text[] = [];
    const walker = document.createTreeWalker(host, NodeFilter.SHOW_TEXT, {
      acceptNode: (n) => (n.parentElement?.closest("style, script") ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_ACCEPT),
    });
    for (let n = walker.nextNode(); n; n = walker.nextNode()) out.push(n as Text);
    return out;
  }
  function unmarkDocx() {
    for (const { node, parts } of marked) {
      const first = parts[0];
      if (first?.parentNode) first.parentNode.insertBefore(node, first);
      for (const p of parts) p.parentNode?.removeChild(p);
    }
    marked = [];
  }
  /// Puts the DOCX matches in as `<mark>`s; returns the selected one's first mark.
  function markDocx(all: PdfMatch[], chosen: PdfMatch | undefined): HTMLElement | undefined {
    unmarkDocx();
    const ranges = new Map<number, { from: number; to: number; current: boolean }[]>();
    for (const m of all) {
      for (let item = m.start.item; item <= m.end.item; item++) {
        const len = textNodes[item]?.data.length ?? 0;
        const from = item === m.start.item ? m.start.at : 0;
        const to = item === m.end.item ? m.end.at : len;
        if (to > from) ranges.set(item, [...(ranges.get(item) ?? []), { from, to, current: m === chosen }]);
      }
    }
    let found: HTMLElement | undefined;
    for (const [item, list] of ranges) {
      const node = textNodes[item];
      if (!node?.parentNode) continue;
      const str = node.data;
      const parts: Node[] = [];
      let at = 0;
      for (const r of list.sort((a, b) => a.from - b.from)) {
        if (r.from < at) continue;
        if (r.from > at) parts.push(document.createTextNode(str.slice(at, r.from)));
        const mark = document.createElement("mark");
        mark.className = r.current ? "doc-hit current" : "doc-hit";
        mark.textContent = str.slice(r.from, r.to);
        parts.push(mark);
        if (r.current) found ??= mark;
        at = r.to;
      }
      if (at < str.length) parts.push(document.createTextNode(str.slice(at)));
      const parent = node.parentNode;
      for (const p of parts) parent.insertBefore(p, node);
      parent.removeChild(node);
      marked.push({ node, parts });
    }
    return found;
  }
  /// Draws the boxes over the matches on HWP page `i` (0-based), if it is drawn. Returns the selected match's box.
  function markHwpPage(i: number): { top: number } | undefined {
    const layer = layers.get(i);
    const doc = hwp;
    if (!layer || !doc) return undefined;
    layer.replaceChildren();
    const { w: W, h: H } = doc.sizes[i];
    const runs = doc.runs(i);
    const chosen = matches()[selected()];
    let found: { top: number } | undefined;
    for (const m of matches()) {
      if (m.page !== i + 1) continue;
      for (let item = m.start.item; item <= m.end.item; item++) {
        const run = runs[item];
        if (!run) continue;
        // Offsets are UTF-16 units; `charX` counts Unicode scalars.
        const scalar = (at: number) => [...run.text.slice(0, at)].length;
        const a = scalar(item === m.start.item ? m.start.at : 0);
        const b = scalar(item === m.end.item ? m.end.at : run.text.length);
        const x1 = run.x + (run.charX[a] ?? 0);
        const x2 = run.x + (run.charX[b] ?? run.w);
        if (x2 <= x1) continue;
        const box = document.createElement("span");
        if (m === chosen) box.className = "current";
        box.style.left = `${(x1 / W) * 100}%`;
        box.style.width = `${((x2 - x1) / W) * 100}%`;
        box.style.top = `${(run.y / H) * 100}%`;
        box.style.height = `${(run.h / H) * 100}%`;
        layer.appendChild(box);
        if (m === chosen) found ??= { top: run.y / H };
      }
    }
    return found;
  }
  /// Marks the matches, and scrolls to the selected one if asked to.
  function paint() {
    const all = matches();
    const chosen = all[selected()];
    if (props.format === "docx") {
      const el = markDocx(all, chosen);
      if (el && reveal) {
        reveal = false;
        el.scrollIntoView({ block: "center", inline: "nearest" });
      }
      return;
    }
    for (const i of layers.keys()) markHwpPage(i);
    if (reveal && chosen && hwp) {
      reveal = false;
      const holder = hwp.holders[chosen.page - 1];
      const runs = hwp.runs(chosen.page - 1);
      const run = runs[chosen.start.item];
      const into = run ? run.y / hwp.sizes[chosen.page - 1].h : 0;
      const top = holder.getBoundingClientRect().top - pages.getBoundingClientRect().top + pages.scrollTop;
      pages.scrollTop = top + into * holder.clientHeight - pages.clientHeight / 2;
    }
  }
  function afterDraw(i: number, layer: HTMLElement) {
    layers.set(i, layer);
    if (matches().some((m) => m.page === i + 1)) markHwpPage(i);
  }

  async function search() {
    const run = ++searchRun;
    const text = query();
    batch(() => {
      setMatches([]);
      setSelected(0);
      setSearching(false);
    });
    if (props.format === "docx") unmarkDocx();
    else for (const layer of layers.values()) layer.replaceChildren();
    if (!text.trim() || state() !== "ready") return;
    if (props.format === "docx") {
      textNodes = docxText();
      const found = findInPage(
        textNodes.map((n) => n.data),
        text,
        1,
        matchCase(),
      );
      reveal = true;
      setMatches(found);
      return;
    }
    const doc = hwp;
    if (!doc) return;
    setSearching(true);
    const found: PdfMatch[] = [];
    let shown = false;
    const count = doc.sizes.length;
    for (let i = 0; i < count; i++) {
      // A few pages at a time: rhwp lays out a page's text in a few milliseconds, and a long document has hundreds.
      if (i % 4 === 3) await new Promise((r) => setTimeout(r, 0));
      if (run !== searchRun) return;
      found.push(...findInPage(doc.runs(i).map((r) => r.text), text, i + 1, matchCase()));
      if (found.length && !shown) {
        shown = true;
        reveal = true;
        setMatches([...found]);
      } else if (i % 20 === 19) setMatches([...found]);
    }
    setMatches([...found]);
    setSearching(false);
  }
  createEffect(on([matches, selected], paint, { defer: true }));
  let searchTimer: number | undefined;
  // Waits briefly so a long document isn't read again on every keystroke.
  function searchSoon() {
    window.clearTimeout(searchTimer);
    searchTimer = window.setTimeout(() => void search(), 150);
  }
  onCleanup(() => {
    window.clearTimeout(searchTimer);
    searchRun++;
  });
  function openFind() {
    if (state() !== "ready") return;
    setFindOpen(true);
    queueMicrotask(() => {
      findBox?.focus();
      findBox?.select();
      if (query() && !matches().length) void search();
    });
  }
  function closeFind() {
    searchRun++;
    batch(() => {
      setFindOpen(false);
      setMatches([]);
      setSearching(false);
    });
    if (props.format === "docx") unmarkDocx();
    else for (const layer of layers.values()) layer.replaceChildren();
    pages.focus();
  }
  function stepMatch(by: 1 | -1) {
    const all = matches();
    if (!all.length) return;
    reveal = true;
    setSelected((selected() + by + all.length) % all.length);
  }
  props.handle?.({ openFind });

  // A link in a document never takes the app's window with it. One to a bookmark scrolls there; one to an outside
  // address opens in the browser after asking, showing where it goes.
  function onClick(e: MouseEvent) {
    const anchor = (e.target as Element).closest?.("a");
    if (!anchor) return;
    e.preventDefault();
    const href = anchor.getAttribute("href")?.trim() ?? "";
    if (href.startsWith("#")) {
      const name = href.slice(1);
      if (!name) return;
      const target = pages.querySelector(`[id="${CSS.escape(name)}"], [name="${CSS.escape(name)}"]`);
      target?.scrollIntoView({ block: "start" });
      return;
    }
    if (!/^(https?:|mailto:)/i.test(href)) return;
    props.confirm?.({
      title: t("edit.openOutsideTitle"),
      body: href,
      safe: true,
      ok: t("edit.openOutside"),
      run: () => void api.openUrl(href).catch(() => undefined),
    });
  }
  onMount(() => {
    const measure = () => {
      const style = getComputedStyle(pages);
      setRoom(pages.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight));
      // A DOCX drawn while the view was hidden had no width to measure; it has one now.
      if (!widest() && state() === "ready" && props.format === "docx") setWidest(docxWidest(pages));
    };
    const observer = new ResizeObserver(measure);
    observer.observe(pages);
    onCleanup(() => observer.disconnect());
  });
  let cleanup: (() => void) | undefined;
  let alive = true;
  let run = 0;
  onCleanup(() => {
    alive = false;
    run++;
    cleanup?.();
    cleanup = undefined;
  });
  createEffect(
    on([() => props.src, () => props.format], async ([src, format]) => {
      const id = ++run;
      cleanup?.();
      cleanup = undefined;
      // Each run draws into a box of its own. A run overtaken by a newer one (another file picked while this one was
      // still loading) goes on drawing into a box that is no longer on the page, so its pages never show.
      const host = document.createElement("div");
      host.className = "doc-host";
      pages.replaceChildren(host);
      setReason("");
      setState("loading");
      setZoom("fit");
      setWidest(0);
      searchRun++;
      hwp = undefined;
      layers.clear();
      textNodes = [];
      marked = [];
      batch(() => {
        setMatches([]);
        setSelected(0);
        setSearching(false);
      });
      try {
        const bytes = bytesOf(src);
        let wide: number;
        if (format === "docx") wide = await drawDocx(bytes, host);
        else {
          const drawn = await drawHwp(bytes, host, pages, afterDraw, (c) => {
            if (alive && id === run) cleanup = c;
            else c();
          });
          wide = drawn.widest;
          if (alive && id === run) hwp = drawn.doc;
        }
        if (alive && id === run) {
          setWidest(wide);
          const wrapper = pages.querySelector<HTMLElement>(".docx-wrapper");
          if (wrapper) wrapper.style.zoom = String(scale());
          setState("ready");
          if (findOpen() && query()) void search();
        }
      } catch (e) {
        if (!alive || id !== run) return;
        setReason(e instanceof Error ? e.message : String(e));
        setState("failed");
      }
    }),
  );
  return (
    <div class="doc-view">
      <Show when={state() === "loading"}>
        <div class="notice">{t("file.docLoading")}</div>
      </Show>
      <Show when={state() === "failed"}>
        <div class="notice">{t("file.docFailed", { reason: reason() })}</div>
        {props.fallback}
      </Show>
      <Show when={findOpen() && state() === "ready"}>
        <div
          class="view-find"
          role="search"
          onKeyDown={(e) => {
            // The text box handles its own Esc; any other control here closes the bar, and the key goes no further.
            if (e.key !== "Escape" || e.isComposing || e.target === findBox) return;
            e.preventDefault();
            e.stopPropagation();
            closeFind();
          }}
        >
          <input
            ref={findBox}
            type="text"
            placeholder={t("viewFind.placeholder")}
            value={query()}
            onInput={(e) => (setQuery(e.currentTarget.value), searchSoon())}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !composing(e)) stepMatch(e.shiftKey ? -1 : 1);
              else if (e.key === "Escape") closeFind();
              else return;
              e.preventDefault();
              e.stopPropagation();
            }}
            spellcheck={false}
          />
          <span class="dim view-find-count">
            {query()
              ? matches().length
                ? `${selected() + 1} / ${matches().length}${searching() ? "+" : ""}`
                : searching()
                  ? t("file.pdfSearching")
                  : t("search.none")
              : ""}
          </span>
          <button type="button" disabled={matches().length === 0} onClick={() => stepMatch(1)}>
            {t("viewFind.next")}
          </button>
          <button type="button" disabled={matches().length === 0} onClick={() => stepMatch(-1)}>
            {t("viewFind.prev")}
          </button>
          <label>
            <input type="checkbox" checked={matchCase()} onChange={(e) => (setMatchCase(e.currentTarget.checked), void search())} />
            {t("viewFind.case")}
          </label>
          <button type="button" class="view-find-close" title={t("settings.close")} aria-label={t("settings.close")} onClick={closeFind}>
            ×
          </button>
        </div>
      </Show>
      {/* Focusable, so a click on a page keeps keys (find, scrolling) within the viewer. */}
      <div
        class={`doc-pages ${props.format === "docx" ? "docx-pages" : "hwp-pages"}`}
        ref={pages}
        tabIndex={0}
        hidden={state() === "failed"}
        onWheel={onWheel}
        onKeyDown={(e) => {
          if (e.key !== "Escape" || !findOpen() || e.isComposing) return;
          closeFind();
          e.preventDefault();
          e.stopPropagation();
        }}
        onClick={onClick}
        // A middle click would otherwise open a link inside the app's own window.
        onAuxClick={(e) => (e.target as Element).closest?.("a") && e.preventDefault()}
      />
      <Show when={state() === "ready"}>
        <div class="image-zoom pdf-bar" role="group" aria-label={t("file.pdfZoom")}>
          <button
            type="button"
            class="secondary small-button"
            classList={{ on: findOpen() }}
            aria-pressed={findOpen()}
            title={withKey(t("file.pdfFind"), "findInEditor")}
            aria-label={t("file.pdfFind")}
            {...shortcutAttrs("findInEditor")}
            onClick={() => (findOpen() ? closeFind() : openFind())}
          >
            <Icon name="search" />
          </button>
          <span class="spacer" />
          <button
            type="button"
            class="secondary small-button"
            title={t("file.zoomOut")}
            aria-label={t("file.zoomOut")}
            disabled={percent() <= ZOOM_STEPS[0]}
            onClick={() => step(-1)}
          >
            −
          </button>
          <select
            title={t("file.pdfZoom")}
            value={zoom() === "fit" ? "fit" : String(zoom())}
            onChange={(e) => zoomTo(e.currentTarget.value === "fit" ? "fit" : Number(e.currentTarget.value))}
          >
            <option value="fit">{zoom() === "fit" ? t("file.pdfFitAt", { percent: percent() }) : t("file.pdfFit")}</option>
            <For each={ZOOM_STEPS}>{(s) => <option value={String(s)}>{s}%</option>}</For>
          </select>
          <button
            type="button"
            class="secondary small-button"
            title={t("file.zoomIn")}
            aria-label={t("file.zoomIn")}
            disabled={percent() >= ZOOM_STEPS[ZOOM_STEPS.length - 1]}
            onClick={() => step(1)}
          >
            +
          </button>
          <span class="spacer" />
        </div>
      </Show>
    </div>
  );
}
