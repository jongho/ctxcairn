// Side panel of the PDF viewer: page thumbnails, and the document's outline (bookmarks) when it has one.

import { createEffect, createResource, createSignal, For, onCleanup, onMount, Show } from "solid-js";
import type { PDFDocumentProxy } from "pdfjs-dist/legacy/build/pdf.mjs";
import { t } from "../i18n";
import { PdfPage, type Size } from "./PdfView";
import { ready } from "./stableKey";

/// Thumbnail width in CSS pixels.
const THUMB_WIDTH = 120;

/// An outline entry, with where it points resolved lazily on click.
interface Entry {
  title: string;
  dest: string | unknown[] | null;
  items: Entry[];
}

/// The page (1-based) and spot on it (PDF points from the page's bottom) an outline destination points at. Named
/// destinations are looked up first. Undefined when it points nowhere in this document (a web link, a broken entry).
async function resolve(doc: PDFDocumentProxy, dest: Entry["dest"]): Promise<{ page: number; top?: number } | undefined> {
  const explicit = typeof dest === "string" ? await doc.getDestination(dest) : dest;
  if (!Array.isArray(explicit) || explicit.length === 0) return undefined;
  const ref = explicit[0];
  const index =
    typeof ref === "number" ? ref : ref && typeof ref === "object" ? await doc.getPageIndex(ref as Parameters<PDFDocumentProxy["getPageIndex"]>[0]) : undefined;
  if (index === undefined) return undefined;
  // `[page, /XYZ, left, top, zoom]` and `[page, /FitH, top]` carry a height on the page; other kinds show the whole page.
  const kind = (explicit[1] as { name?: string } | undefined)?.name;
  const top = kind === "XYZ" ? explicit[3] : kind === "FitH" || kind === "FitBH" ? explicit[2] : undefined;
  return { page: index + 1, top: typeof top === "number" ? top : undefined };
}

export default function PdfSide(props: {
  doc: PDFDocumentProxy;
  sizes: Size[];
  current: number;
  onGo: (page: number, top?: number) => void;
}) {
  const [outline] = createResource(
    () => props.doc,
    async (doc) => ((await doc.getOutline()) ?? []) as Entry[],
  );
  const [tab, setTab] = createSignal<"pages" | "outline">("pages");
  let list!: HTMLDivElement;

  // Thumbnails are drawn as they scroll near, like the pages themselves.
  const watchers = new Map<Element, (near: boolean) => void>();
  let observer: IntersectionObserver | undefined;
  onMount(() => {
    observer = new IntersectionObserver(
      (entries) => {
        for (const e of entries) watchers.get(e.target)?.(e.isIntersecting);
      },
      { root: list, rootMargin: "100% 0px" },
    );
    for (const el of watchers.keys()) observer.observe(el);
    onCleanup(() => observer?.disconnect());
  });
  function watch(el: Element, onNear: (near: boolean) => void) {
    watchers.set(el, onNear);
    observer?.observe(el);
    return () => {
      watchers.delete(el);
      observer?.unobserve(el);
    };
  }

  // Keeps the page in view visible among the thumbnails.
  createEffect(() => {
    const n = props.current;
    if (tab() !== "pages") return;
    list.querySelector(`[data-page="${n}"]`)?.scrollIntoView({ block: "nearest" });
  });

  async function open(entry: Entry) {
    const to = await resolve(props.doc, entry.dest).catch(() => undefined);
    if (to) props.onGo(to.page, to.top);
  }

  function Entries(p: { entries: Entry[] }) {
    return (
      <ul>
        <For each={p.entries}>
          {(entry) => (
            <li>
              <button type="button" class="pdf-outline-item" title={entry.title} disabled={!entry.dest} onClick={() => void open(entry)}>
                {entry.title}
              </button>
              <Show when={entry.items.length}>
                <Entries entries={entry.items} />
              </Show>
            </li>
          )}
        </For>
      </ul>
    );
  }

  return (
    <div class="pdf-side">
      <div class="pdf-side-head">
        <div class="segmented" role="group">
          <button type="button" classList={{ on: tab() === "pages" }} aria-pressed={tab() === "pages"} onClick={() => setTab("pages")}>
            {t("file.pdfThumbs")}
          </button>
          {/* Off rather than hidden when the document has no outline, so the panel looks the same for every PDF. */}
          <button
            type="button"
            classList={{ on: tab() === "outline" }}
            aria-pressed={tab() === "outline"}
            disabled={!ready(outline)?.length}
            title={ready(outline) && !ready(outline)!.length ? t("file.pdfNoOutline") : undefined}
            onClick={() => setTab("outline")}
          >
            {t("file.pdfOutline")}
          </button>
        </div>
      </div>
      <div class="pdf-side-list" ref={list}>
        <Show
          when={tab() === "pages"}
          fallback={
            <nav class="pdf-outline" aria-label={t("file.pdfOutline")}>
              <Entries entries={ready(outline) ?? []} />
            </nav>
          }
        >
          <For each={props.sizes}>
            {(size, i) => (
              <button
                type="button"
                class="pdf-thumb"
                classList={{ current: props.current === i() + 1 }}
                data-page={i() + 1}
                title={t("file.pdfPageLabel", { page: i() + 1 })}
                onClick={() => props.onGo(i() + 1)}
              >
                <PdfPage doc={props.doc} number={i() + 1} size={size} scale={THUMB_WIDTH / (size.w || 1)} watch={watch} />
                <span>{i() + 1}</span>
              </button>
            )}
          </For>
        </Show>
      </div>
    </div>
  );
}
