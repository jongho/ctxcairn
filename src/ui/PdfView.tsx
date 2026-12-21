// PDF viewer. pdf.js draws each page onto a canvas, with a transparent text layer over it for selecting, copying, and
// marking search results. Only pages near the visible part of the document are drawn.
//
// pdf.js is loaded the first time a PDF opens, so it costs nothing at startup. The document is only shown: there is no
// scripting, form filling, link layer, or WebAssembly (pdf.js's WebAssembly decoders aren't shipped, so it uses
// its plain JavaScript ones). The files pdf.js reads at run time are served under `/pdfjs/` (see vite.config.ts).

import { composing } from "../ime";
import { batch, createEffect, createSignal, For, type JSX, on, onCleanup, onMount, Show } from "solid-js";
import type { PDFDocumentLoadingTask, PDFDocumentProxy, PDFPageProxy, RenderTask } from "pdfjs-dist/legacy/build/pdf.mjs";
import workerUrl from "pdfjs-dist/legacy/build/pdf.worker.min.mjs?url";
import { t } from "../i18n";
import { shortcutAttrs, withKey } from "../shortcuts";
import Icon from "./Icon";
import PdfSide from "./PdfSide";
import { findInPage, markMatches, type PdfMatch } from "./pdfFind";
import { fitWidthScale, nextZoomStep, ZOOM_STEPS } from "./zoom";

type PdfJs = typeof import("pdfjs-dist/legacy/build/pdf.mjs");
// Not exported by name from the package entry.
type TextContent = Awaited<ReturnType<PDFPageProxy["getTextContent"]>>;

// The legacy build, because the webview's age follows the operating system's, and the default build needs newer ones.
let pdfjsLoading: Promise<PdfJs> | undefined;
export function loadPdfJs(): Promise<PdfJs> {
  pdfjsLoading ??= import("pdfjs-dist/legacy/build/pdf.mjs").then(
    (pdfjs) => {
      pdfjs.GlobalWorkerOptions.workerSrc = workerUrl;
      return pdfjs;
    },
    (e) => {
      pdfjsLoading = undefined;
      throw e;
    },
  );
  return pdfjsLoading;
}

/// The bytes of a base64 `data:` URL. Decoded here, since the CSP doesn't let `fetch` read `data:` URLs.
export function bytesOf(dataUrl: string): Uint8Array {
  const text = atob(dataUrl.slice(dataUrl.indexOf(",") + 1));
  const out = new Uint8Array(text.length);
  for (let i = 0; i < text.length; i++) out[i] = text.charCodeAt(i);
  return out;
}

/// The strings of a page's text items, in the order the text layer draws them (one element per item).
export const itemStrings = (content: TextContent) => content.items.flatMap((item) => ("str" in item ? [item.str] : []));

/// A canvas larger than this (in device pixels) is drawn at a lower resolution. Webviews refuse or crawl on very large
/// canvases, which deep zoom on a large page would otherwise ask for.
const MAX_CANVAS_PIXELS = 16 * 1024 * 1024;

export type Size = { w: number; h: number };

export interface PdfHandle {
  /** Opens the find box (⌘F, or the file viewer's own find command). */
  openFind(): void;
}

interface Props {
  /** The PDF as a `data:` URL. */
  src: string;
  /** Shown under the message when the document can't be drawn (the binary info card). */
  fallback?: JSX.Element;
  handle?: (handle: PdfHandle) => void;
}

/// Pages one under another, fitted to the width at first (but no larger than 125%). The bar below shows the page in
/// view and steps the zoom through `ZOOM_STEPS`; Ctrl/⌘ + wheel over the pages does the same. A side panel lists page
/// thumbnails and the document's outline.
export default function PdfView(props: Props) {
  const [doc, setDoc] = createSignal<PDFDocumentProxy>();
  // Page sizes in PDF points (scale 1). Pages take the first page's size until their own is known.
  const [sizes, setSizes] = createSignal<Size[]>([]);
  const [error, setError] = createSignal<string>();
  const [zoom, setZoom] = createSignal<number | "fit">("fit");
  const [room, setRoom] = createSignal(0);
  const [current, setCurrent] = createSignal(1);
  const [side, setSide] = createSignal(false);
  const [matches, setMatches] = createSignal<PdfMatch[]>([]);
  const [selected, setSelected] = createSignal(0);
  const [findOpen, setFindOpen] = createSignal(false);
  const [query, setQuery] = createSignal("");
  const [matchCase, setMatchCase] = createSignal(false);
  // Pages are still being read for the current search, so the count may grow.
  const [searching, setSearching] = createSignal(false);
  let box!: HTMLDivElement;
  let findBox: HTMLInputElement | undefined;
  // Each page's text, read once per document and shared by search and the text layer.
  let texts = new Map<number, Promise<TextContent>>();
  // Text layers on the pages drawn now, so search results can be marked in them.
  const layers = new Map<number, { divs: HTMLElement[]; strs: string[] }>();
  // Set when stepping to a match on a page not drawn yet: the match is scrolled to once its text layer appears.
  let reveal = false;
  let searchRun = 0;

  createEffect(
    on(
      () => props.src,
      (src) => {
        let cancelled = false;
        let task: PDFDocumentLoadingTask | undefined;
        texts = new Map();
        searchRun++;
        batch(() => {
          setDoc(undefined);
          setSizes([]);
          setError(undefined);
          setZoom("fit");
          setCurrent(1);
          setMatches([]);
          setSelected(0);
        });
        (async () => {
          const pdfjs = await loadPdfJs();
          if (cancelled) return;
          const base = new URL("/pdfjs/", location.href).href;
          task = pdfjs.getDocument({
            data: bytesOf(src),
            cMapUrl: `${base}cmaps/`,
            standardFontDataUrl: `${base}standard_fonts/`,
            wasmUrl: `${base}wasm/`,
            useWasm: false,
            // The page fetches these files itself; a worker can't always reach the app's own scheme.
            useWorkerFetch: false,
            enableXfa: false,
          });
          const loaded = await task.promise;
          if (cancelled) return;
          const first = (await loaded.getPage(1)).getViewport({ scale: 1 });
          if (cancelled) return;
          batch(() => {
            setSizes(Array.from({ length: loaded.numPages }, () => ({ w: first.width, h: first.height })));
            setDoc(loaded);
          });
          // A document may mix page sizes (a landscape page among portrait ones). Fix those up in the background.
          for (let n = 2; n <= loaded.numPages && !cancelled; n++) {
            const v = (await loaded.getPage(n)).getViewport({ scale: 1 });
            if (cancelled || (v.width === first.width && v.height === first.height)) continue;
            setSizes((all) => all.map((s, i) => (i === n - 1 ? { w: v.width, h: v.height } : s)));
          }
        })().catch((e: unknown) => {
          if (cancelled) return;
          const name = (e as { name?: string })?.name;
          setError(
            name === "PasswordException"
              ? t("file.pdfPassword")
              : t("file.pdfFailed", { reason: String((e as { message?: string })?.message ?? e) }),
          );
        });
        onCleanup(() => {
          cancelled = true;
          // Also frees the document and its worker.
          void task?.destroy();
        });
      },
    ),
  );

  const textOf = (n: number): Promise<TextContent> => {
    const d = doc();
    if (!d) return Promise.reject(new Error("no document"));
    let text = texts.get(n);
    if (!text) {
      text = d.getPage(n).then((page) => page.getTextContent());
      texts.set(n, text);
    }
    return text;
  };

  const widest = () => sizes().reduce((w, s) => Math.max(w, s.w), 0);
  const fitScale = () => fitWidthScale(room(), widest());
  const scale = () => {
    const z = zoom();
    return z === "fit" ? fitScale() : z / 100;
  };
  const percent = () => Math.round(scale() * 100);

  // Keeps the spot in the middle of the view where it was, rather than letting the pages grow from the top-left corner.
  function zoomTo(z: number | "fit") {
    const at = (offset: number, view: number, whole: number) => (offset + view / 2) / whole;
    const x = at(box.scrollLeft, box.clientWidth, box.scrollWidth);
    const y = at(box.scrollTop, box.clientHeight, box.scrollHeight);
    setZoom(z);
    box.scrollLeft = x * box.scrollWidth - box.clientWidth / 2;
    box.scrollTop = y * box.scrollHeight - box.clientHeight / 2;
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
  // The page in view is the last one whose top has passed a third of the way down the box.
  function onScroll() {
    const line = box.scrollTop + box.clientHeight / 3;
    let n = 1;
    for (const [i, page] of Array.from(box.children as HTMLCollectionOf<HTMLElement>).entries()) {
      if (page.offsetTop > line) break;
      n = i + 1;
    }
    setCurrent(n);
  }
  /// Scrolls page `n` into view; `top` (PDF points from the page's bottom, as outline entries give it) picks a spot on it.
  function goTo(n: number, top?: number) {
    const page = box.children[n - 1] as HTMLElement | undefined;
    if (!page) return;
    const size = sizes()[n - 1];
    const into = top !== undefined && size ? Math.max(0, (size.h - top) * scale()) : 0;
    box.scrollTop = page.offsetTop - parseFloat(getComputedStyle(box).paddingTop) + into;
    onScroll();
  }

  // ── Find ──────────────────────────────────────────
  // A box at the top, opened on request (⌘F or the bar's button) and closed with Escape, like the rendered Markdown
  // view's find. Pages are read in order; the first match shows at once while the count keeps growing.

  async function search() {
    const run = ++searchRun;
    const text = query();
    batch(() => {
      setMatches([]);
      setSelected(0);
      setSearching(false);
    });
    const d = doc();
    if (!text.trim() || !d) return;
    setSearching(true);
    const found: PdfMatch[] = [];
    let shown = false;
    for (let n = 1; n <= d.numPages; n++) {
      const strs = itemStrings(await textOf(n).catch(() => ({ items: [], styles: {} }) as unknown as TextContent));
      if (run !== searchRun) return;
      found.push(...findInPage(strs, text, n, matchCase()));
      if (found.length && !shown) {
        shown = true;
        setMatches([...found]);
        reveal = true;
        if (!layers.has(found[0].page)) goTo(found[0].page);
        paint();
      }
      if (n % 20 === 0 || n === d.numPages) setMatches([...found]);
    }
    setSearching(false);
  }
  let searchTimer: number | undefined;
  // Waits briefly so a long document isn't read again on every keystroke.
  function searchSoon() {
    window.clearTimeout(searchTimer);
    searchTimer = window.setTimeout(() => void search(), 150);
  }
  onCleanup(() => window.clearTimeout(searchTimer));
  function openFind() {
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
    box.focus();
  }
  function stepMatch(by: 1 | -1) {
    const all = matches();
    if (!all.length) return;
    setSelected((selected() + by + all.length) % all.length);
    reveal = true;
    const page = all[selected()].page;
    if (!layers.has(page)) goTo(page);
    paint();
  }
  /// Marks the matches in every drawn text layer, and scrolls to the selected one if asked to.
  function paint() {
    const all = matches();
    const chosen = all[selected()];
    for (const [n, layer] of layers) {
      const here = all.filter((m) => m.page === n);
      const el = markMatches(layer.divs, layer.strs, here, chosen?.page === n ? here.indexOf(chosen) : -1);
      if (el && reveal) {
        reveal = false;
        el.scrollIntoView({ block: "center", inline: "nearest" });
      }
    }
  }
  createEffect(on([matches, selected], paint));
  props.handle?.({ openFind });

  // One observer for every page: a page is drawn while it is within a screenful of the view, and let go after.
  const watchers = new Map<Element, (near: boolean) => void>();
  let observer: IntersectionObserver | undefined;
  onMount(() => {
    observer = new IntersectionObserver(
      (entries) => {
        for (const e of entries) watchers.get(e.target)?.(e.isIntersecting);
      },
      { root: box, rootMargin: "100% 0px" },
    );
    for (const el of watchers.keys()) observer.observe(el);
    // Fitted to the width, a narrower box (the side panel opening, the window shrinking) shrinks every page. Keep the
    // same spot of the document in view rather than whatever now lands at the old scroll offset.
    const measure = () => {
      const style = getComputedStyle(box);
      const spot = box.scrollHeight > 0 ? (box.scrollTop + box.clientHeight / 3) / box.scrollHeight : 0;
      setRoom(box.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight));
      if (zoom() === "fit" && spot > 0) box.scrollTop = spot * box.scrollHeight - box.clientHeight / 3;
    };
    const resize = new ResizeObserver(measure);
    resize.observe(box);
    onCleanup(() => {
      resize.disconnect();
      observer?.disconnect();
    });
  });
  function watch(el: Element, onNear: (near: boolean) => void) {
    watchers.set(el, onNear);
    observer?.observe(el);
    return () => {
      watchers.delete(el);
      observer?.unobserve(el);
    };
  }

  return (
    <div class="pdf-view">
      <Show when={error()}>
        {(message) => (
          <>
            <div class="notice warn">{message()}</div>
            {props.fallback}
          </>
        )}
      </Show>
      <Show when={!error() && !doc()}>
        <div class="notice">{t("file.pdfLoading")}</div>
      </Show>
      <Show when={findOpen() && doc()}>
        <div class="view-find" role="search" onKeyDown={(e) => {
            // The text box handles its own Esc; any other control here (buttons, the case box) closes the bar, and
            // the key goes no further — in Git mode it would close the viewer too.
            if (e.key !== "Escape" || e.isComposing || e.target === findBox) return;
            e.preventDefault();
            e.stopPropagation();
            closeFind();
          }}>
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
      <div class="pdf-main" hidden={!!error() || !doc()}>
        <Show when={side() && doc()}>
          {(d) => <PdfSide doc={d()} sizes={sizes()} current={current()} onGo={goTo} />}
        </Show>
        {/* Focusable, so a click on a page keeps keys (find, scrolling) within the viewer. */}
        <div
          class="pdf-box"
          ref={box}
          tabIndex={0}
          onWheel={onWheel}
          onScroll={onScroll}
          onKeyDown={(e) => {
            // Only the find bar closes: in a dialog (file history) the key would close that too.
            if (e.key !== "Escape" || !findOpen() || e.isComposing) return;
            closeFind();
            e.preventDefault();
            e.stopPropagation();
          }}
        >
          <Show when={doc()}>
            {(d) => (
              <For each={sizes()}>
                {(size, i) => (
                  <PdfPage
                    doc={d()}
                    number={i() + 1}
                    size={size}
                    scale={scale()}
                    watch={watch}
                    text={(n) => textOf(n)}
                    onLayer={(n, layer) => {
                      if (layer) {
                        layers.set(n, layer);
                        paint();
                      } else layers.delete(n);
                    }}
                  />
                )}
              </For>
            )}
          </Show>
        </div>
      </div>
      <Show when={doc()}>
        <div class="image-zoom pdf-bar" role="group" aria-label={t("file.pdfZoom")}>
          <button
            type="button"
            class="secondary small-button"
            classList={{ on: side() }}
            aria-pressed={side()}
            title={t("file.pdfSide")}
            aria-label={t("file.pdfSide")}
            onClick={() => setSide(!side())}
          >
            ☰
          </button>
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
          <span class="pdf-page-at">{t("file.pdfPage", { page: current(), count: sizes().length })}</span>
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

/// One page: a white sheet of the page's size, with its drawing once it comes near the view. With `text`, a text layer
/// goes over the drawing so the page's text can be selected, copied, and marked.
export function PdfPage(props: {
  doc: PDFDocumentProxy;
  number: number;
  size: Size;
  scale: number;
  watch: (el: Element, onNear: (near: boolean) => void) => () => void;
  text?: (n: number) => Promise<TextContent>;
  onLayer?: (n: number, layer: { divs: HTMLElement[]; strs: string[] } | undefined) => void;
}) {
  const [near, setNear] = createSignal(false);
  let sheet!: HTMLDivElement;
  onMount(() => onCleanup(props.watch(sheet, setNear)));
  onCleanup(() => props.onLayer?.(props.number, undefined));

  createEffect(() => {
    if (!near()) {
      // Far from the view: let the drawing go so a long document doesn't hold every page in memory.
      sheet.replaceChildren();
      props.onLayer?.(props.number, undefined);
      return;
    }
    const scale = props.scale;
    const n = props.number;
    let cancelled = false;
    let task: RenderTask | undefined;
    let textLayer: { cancel(): void } | undefined;
    (async () => {
      const page = await props.doc.getPage(n);
      if (cancelled) return;
      const viewport = page.getViewport({ scale });
      let ratio = window.devicePixelRatio || 1;
      const pixels = viewport.width * viewport.height * ratio * ratio;
      if (pixels > MAX_CANVAS_PIXELS) ratio *= Math.sqrt(MAX_CANVAS_PIXELS / pixels);
      // Drawn off to the side and swapped in when done, so zooming doesn't flash an empty page.
      const canvas = document.createElement("canvas");
      canvas.width = Math.max(1, Math.floor(viewport.width * ratio));
      canvas.height = Math.max(1, Math.floor(viewport.height * ratio));
      task = page.render({ canvas, viewport, transform: ratio === 1 ? undefined : [ratio, 0, 0, ratio, 0, 0] });
      await task.promise;
      if (cancelled) return;
      if (!props.text) return sheet.replaceChildren(canvas);
      const [{ TextLayer }, content] = await Promise.all([loadPdfJs(), props.text(n)]);
      if (cancelled) return;
      const container = document.createElement("div");
      container.className = "pdf-text";
      // pdf.js sizes and places the text runs from this.
      container.style.setProperty("--total-scale-factor", String(viewport.scale));
      const layer = new TextLayer({ textContentSource: content, container, viewport });
      textLayer = layer;
      await layer.render();
      if (cancelled) return;
      sheet.replaceChildren(canvas, container);
      props.onLayer?.(n, { divs: layer.textDivs, strs: layer.textContentItemsStr });
    })().catch((e: unknown) => {
      if ((e as { name?: string })?.name !== "RenderingCancelledException") console.error("pdf page", n, e);
    });
    onCleanup(() => {
      cancelled = true;
      task?.cancel();
      textLayer?.cancel();
    });
  });

  return (
    <div
      class="pdf-page"
      ref={sheet}
      aria-label={t("file.pdfPageLabel", { page: props.number })}
      style={{ width: `${Math.round(props.size.w * props.scale)}px`, height: `${Math.round(props.size.h * props.scale)}px` }}
    />
  );
}
