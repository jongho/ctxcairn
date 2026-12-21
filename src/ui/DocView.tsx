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

import { createEffect, createSignal, type JSX, on, onCleanup, Show } from "solid-js";
import wasmUrl from "@rhwp/core/rhwp_bg.wasm?url";
import { t } from "../i18n";
import { settings } from "../settings";
import { bytesOf } from "./PdfView";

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
  for (const el of [...root.querySelectorAll("*")]) {
    if (DROP_SVG_TAGS.has(el.localName.toLowerCase())) {
      el.remove();
      continue;
    }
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

async function drawHwp(bytes: Uint8Array, pages: HTMLElement, onDone: (cleanup: () => void) => void) {
  const [rhwp] = await Promise.all([loadRhwp(), loadDocFonts()]);
  const doc = new rhwp.HwpDocument(bytes);
  const count = doc.pageCount();
  if (!count) throw new Error("no pages");
  const holders: HTMLElement[] = [];
  for (let i = 0; i < count; i++) {
    const { w, h } = pageSize(doc.getPageInfo(i));
    const page = document.createElement("div");
    page.className = "doc-page";
    page.style.maxWidth = `${w}px`;
    page.style.aspectRatio = `${w} / ${h}`;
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
          const svg = parseSafeSvg(svgWithDocFonts(scopeSvgIds(doc.renderPageSvg(i), `p${i}-`)));
          if (!svg) throw new Error("invalid svg");
          // Isolate each page's SVG and its own <style> block inside a shadow root so document styles can't leak out.
          const shadow = page.shadowRoot ?? page.attachShadow({ mode: "open" });
          const sheet = document.createElement("style");
          sheet.textContent = ":host { display: block; } svg { display: block; width: 100%; height: 100%; }";
          shadow.replaceChildren(sheet, svg);
        } catch {
          page.shadowRoot?.replaceChildren();
          page.textContent = t("file.docPageFailed", { page: String(i + 1) });
          page.classList.add("failed");
        }
      }
    },
    { root: pages, rootMargin: "150% 0px" },
  );
  holders.forEach((h) => observer.observe(h));
  onDone(() => {
    observer.disconnect();
    doc.free();
  });
}

async function drawDocx(bytes: Uint8Array, pages: HTMLElement) {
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
    experimental: false,
  });
  // docx-preview writes fonts into its own style sheets and into elements' styles.
  for (const style of pages.querySelectorAll("style")) {
    style.textContent = (style.textContent ?? "").replace(/font-family:\s*([^;}]+)/g, (_m, list: string) => `font-family: ${withDocFonts(list)}`);
  }
  for (const el of pages.querySelectorAll<HTMLElement>('[style*="font-family"]')) el.style.fontFamily = withDocFonts(el.style.fontFamily);
}

export default function DocView(props: { src: string; format: DocFormat; fallback?: JSX.Element }) {
  const [state, setState] = createSignal<"loading" | "ready" | "failed">("loading");
  const [reason, setReason] = createSignal("");
  let pages!: HTMLDivElement;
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
      pages.replaceChildren();
      setReason("");
      setState("loading");
      try {
        const bytes = bytesOf(src);
        if (format === "docx") await drawDocx(bytes, pages);
        else
          await drawHwp(bytes, pages, (c) => {
            if (alive && id === run) cleanup = c;
            else c();
          });
        if (alive && id === run) setState("ready");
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
      <div class={`doc-pages ${props.format === "docx" ? "docx-pages" : "hwp-pages"}`} ref={pages} hidden={state() === "failed"} />
    </div>
  );
}
