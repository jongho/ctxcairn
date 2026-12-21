// Word-processor document viewer: HWP and HWPX through rhwp (WebAssembly), DOCX through docx-preview.
//
// Both libraries are loaded the first time such a document opens, so they cost nothing at startup. The document is
// only shown. rhwp draws each page as an SVG; only pages near the visible part are drawn. docx-preview lays out the
// whole document as HTML pages at once.

import { createSignal, type JSX, onCleanup, onMount, Show } from "solid-js";
import wasmUrl from "@rhwp/core/rhwp_bg.wasm?url";
import { t } from "../i18n";
import { bytesOf } from "./PdfView";

export type DocFormat = "docx" | "hwp" | "hwpx";

type Rhwp = typeof import("@rhwp/core");
let rhwpLoading: Promise<Rhwp> | undefined;
function loadRhwp(): Promise<Rhwp> {
  rhwpLoading ??= import("@rhwp/core").then(
    async (rhwp) => {
      // rhwp measures text with a canvas. It looks for this function before it lays out a page.
      let ctx: CanvasRenderingContext2D | null = null;
      let last = "";
      (globalThis as { measureTextWidth?: (font: string, text: string) => number }).measureTextWidth = (font, text) => {
        ctx ??= document.createElement("canvas").getContext("2d");
        if (!ctx) return text.length * 8;
        if (font !== last) {
          ctx.font = font;
          last = font;
        }
        return ctx.measureText(text).width;
      };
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
  const rhwp = await loadRhwp();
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
          page.innerHTML = scopeSvgIds(doc.renderPageSvg(i), `p${i}-`);
          const svg = page.querySelector("svg");
          if (svg) {
            // Scales with the page box instead of keeping its own size.
            if (!svg.getAttribute("viewBox")) {
              const w = parseFloat(svg.getAttribute("width") ?? "");
              const h = parseFloat(svg.getAttribute("height") ?? "");
              if (w > 0 && h > 0) svg.setAttribute("viewBox", `0 0 ${w} ${h}`);
            }
            svg.removeAttribute("width");
            svg.removeAttribute("height");
          }
        } catch {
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
  const [{ renderAsync }] = await Promise.all([import("docx-preview"), import("jszip")]);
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
}

export default function DocView(props: { src: string; format: DocFormat; fallback?: JSX.Element }) {
  const [state, setState] = createSignal<"loading" | "ready" | "failed">("loading");
  const [reason, setReason] = createSignal("");
  let pages!: HTMLDivElement;
  let cleanup: (() => void) | undefined;
  let alive = true;
  onCleanup(() => {
    alive = false;
    cleanup?.();
  });
  onMount(async () => {
    try {
      const bytes = bytesOf(props.src);
      if (props.format === "docx") await drawDocx(bytes, pages);
      else await drawHwp(bytes, pages, (c) => (alive ? (cleanup = c) : c()));
      if (alive) setState("ready");
    } catch (e) {
      if (!alive) return;
      setReason(e instanceof Error ? e.message : String(e));
      setState("failed");
    }
  });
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
