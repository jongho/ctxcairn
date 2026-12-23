// File viewer. Shows a file from any point in time, read-only.
//
// Lines and syntax highlighting are fetched by page for the visible range only. Lines are drawn first and colors follow.

import { shortcutKey } from "../shortcuts";
import { findFolded } from "../fold";
import { batch, type JSX, createEffect, createResource, createSignal, For, Match, on, onCleanup, onMount, Show, Switch, createMemo } from "solid-js";
import { createStore, reconcile } from "solid-js/store";
import { api, type BinaryInfo, type FileInfo, type FileKey, isStale, type LineMark } from "../api";
import { encodingChoices, formatBytes, formatNumber, type MessageKey, t } from "../i18n";
import { settings } from "../settings";
import LineView, { LineText, type LineViewHandle } from "./LineView";
import type { ConfirmRequest } from "./Confirm";
import DocView, { type DocFormat, type DocHandle } from "./DocView";
import FontView from "./FontView";
import { heifToPng, isHeif } from "./heic";
import Icon from "./Icon";
import PdfView, { type PdfHandle } from "./PdfView";
import { ready, stableKey } from "./stableKey";
import { FIT_MAX, nextZoomStep, ZOOM_STEPS } from "./zoom";

const PAGE = 200;
/// Kinds drawn as a preview instead of text. Word-processor documents are drawn by `DocView`.
export const DOC_KINDS = ["docx", "hwp", "hwpx"];
export const PREVIEW_KINDS = ["image", "pdf", "font", ...DOC_KINDS];

interface Props {
  session: number;
  commit: string | null;
  path: string;
  onBack?: () => void;
  /** Uncommitted lines (edit mode). Colors the line-number gutter. */
  marks?: LineMark[];
  /** Omit the path from the viewer header when the parent bar already shows it. */
  hidePath?: boolean;
  /** Optional SVG image data URL used when previewing unsaved edits. */
  imageOverride?: string;
  /** Reports the loaded file kind (`text`, `binary`, `image`, `pdf`, `docx`, `hwp`, `hwpx`, `font`, `lfs`, `too-large`). */
  onKind?: (kind: string) => void;
  onContextMenu?: (event: MouseEvent) => void;
  /** Receives a function that opens this view's find box. It returns false when the file has none (images, binaries). */
  findHandle?: (open: () => boolean) => void;
  /** Opens the file with the system's default program. Given only for a file of the working folder in the app; a
   *  binary's info card then shows a button for it, labelled `openDefaultLabel` (worded per OS by the caller). */
  onOpenDefault?: () => void;
  openDefaultLabel?: string;
  /** Buttons at the end of the bar, which then shows for every kind of file. */
  actions?: JSX.Element;
  /** Asks before a link in a document opens in the browser. Without it, such links don't open. */
  confirm?: (request: ConfirmRequest) => void;
}

export default function FileView(props: Props) {
  /// Line number → mark kind. A deletion spot draws a tick below the preceding line (above line 1 if at the very top).
  const changeMarks = createMemo(() => {
    const out = new Map<number, string>();
    for (const m of props.marks ?? []) {
      if (m.kind === "del") out.set(Math.max(1, m.line), m.line === 0 ? "mark-del-top" : "mark-del");
      else out.set(m.line, `mark-${m.kind}`);
    }
    return out;
  });
  const [encoding, setEncoding] = createSignal<string | null>(null);
  const key = (): FileKey => ({ commit: props.commit, path: props.path, encoding: encoding() });
  const [lines, setLines] = createStore<Record<number, { t: string; cut: number }[]>>({});
  const [tokens, setTokens] = createStore<Record<number, number[][]>>({});
  const [query, setQuery] = createSignal("");
  const [hits, setHits] = createSignal<number[]>([]);
  const [hitAt, setHitAt] = createSignal(0);
  let view: LineViewHandle | undefined;
  let requested = new Set<number>();
  // A response may arrive after closing. Check it's still alive first so values from a closed screen aren't read.
  let alive = true;
  onCleanup(() => (alive = false));
  let searchBox!: HTMLInputElement;
  // A PDF has its own find box, opened on request like the rendered Markdown view's.
  let pdf: PdfHandle | undefined;
  // Word and Hangul documents have one too.
  let docFind: DocHandle | undefined;
  const infoOk = () => ready(info);
  /// Opens the find box that fits the file: the PDF or document viewer's, or the search field in the bar for text.
  function openFind(): boolean {
    const kind = infoOk()?.kind;
    if (kind === "pdf" && pdf) {
      pdf.openFind();
      return true;
    }
    if (kind && DOC_KINDS.includes(kind) && docFind) {
      docFind.openFind();
      return true;
    }
    if (kind !== "text" || !searchBox?.isConnected) return false;
    searchBox.focus();
    searchBox.select();
    return true;
  }
  props.findHandle?.(openFind);

  createEffect(on(() => [props.commit, props.path], () => setEncoding(null), { defer: true }));

  let searchTimer: number | undefined;
  /// Counts searches, so an answer that comes after a newer search's (or after the file changed) is dropped.
  let searchRun = 0;
  const [info] = createResource(
    stableKey(() => ({ session: props.session, key: key() })),
    async ({ session, key }): Promise<FileInfo> => {
      // A search typed for the file before (waiting, or its answer on the way) ends with it.
      window.clearTimeout(searchTimer);
      searchRun++;
      batch(() => {
        setLines(reconcile({}));
        setTokens(reconcile({}));
        setHits([]);
        setQuery("");
      });
      requested = new Set();
      return api.fileOpen(session, key);
    },
  );

  createEffect(() => {
    const file = infoOk();
    // A binary shown as an info card reports "binary" even when it is also too large to read whole.
    if (file) props.onKind?.(file.binary && ![...PREVIEW_KINDS].includes(file.kind) ? "binary" : file.kind);
  });

  const showBar = () => Boolean(props.actions || props.onBack || props.commit || !props.hidePath || infoOk()?.kind === "text");

  function need(first: number, last: number) {
    const file = infoOk();
    if (!file || file.kind !== "text") return;
    const k = key();
    const session = props.session;
    for (let page = Math.floor(first / PAGE); page <= Math.floor(Math.max(first, last - 1) / PAGE); page++) {
      if (requested.has(page)) continue;
      requested.add(page);
      const same = () => alive && session === props.session && JSON.stringify(k) === JSON.stringify(key());
      api
        .fileLines(session, k, page * PAGE, PAGE)
        .then((r) => same() && setLines(page, r.lines))
        .catch((e) => console.error("file_lines", e));
      if (file.language) {
        api
          .fileTokens(session, k, page * PAGE, PAGE)
          .then((r) => same() && setTokens(page, r.tokens))
          .catch((e) => console.error("file_tokens", e));
      }
    }
  }

  function search(text: string) {
    setQuery(text);
    window.clearTimeout(searchTimer);
    const run = ++searchRun;
    // Wait briefly so a large file isn't scanned on every keystroke.
    searchTimer = window.setTimeout(async () => {
      let lines: number[] = [];
      try {
        if (text) lines = (await api.fileSearch(props.session, key(), text)).lines;
      } catch (e) {
        if (!isStale(e)) console.error("file_search", e);
      }
      if (run !== searchRun) return;
      setHits(lines);
      setHitAt(0);
      if (lines.length) view?.scrollToLine(lines[0]);
    }, 150);
  }
  onCleanup(() => (window.clearTimeout(searchTimer), searchRun++));

  function step(by: number) {
    const all = hits();
    if (!all.length) return;
    const next = (hitAt() + by + all.length) % all.length;
    setHitAt(next);
    view?.scrollToLine(all[next]);
  }

  const hitSet = createMemo(() => new Set(hits()));
  const currentHit = () => hits()[hitAt()];
  /// Position of the search term. Only the first in a line is highlighted.
  const markOf = (text: string): [number, number] | undefined => findFolded(text, query());

  return (
    <div
      class="viewer"
      onContextMenu={(e) => props.onContextMenu?.(e)}
      onKeyDown={(e) => {
        // Plain ⌘F / Ctrl+F only: with Shift or Alt it is find in files, handled further up.
        if ((e.metaKey || e.ctrlKey) && !e.shiftKey && !e.altKey && shortcutKey(e) === "f") {
          openFind();
          e.preventDefault();
          e.stopPropagation();
        }
      }}
    >
      <Show when={showBar()}>
        <header class="viewer-bar">
          <Show when={props.onBack}>
            <button class="quiet" onClick={props.onBack}>
              ← {t("file.backToDiff")}
            </button>
          </Show>
          <Show when={!props.hidePath}>
            <span class="viewer-path" title={props.path}>
              {props.path}
            </span>
          </Show>
          <Show when={props.commit}>{(c) => <span class="dim">{t("file.atCommit", { id: c().slice(0, 8) })}</span>}</Show>
          <span class="spacer" />
          <Show when={infoOk()?.kind === "text"}>
            <input
              ref={searchBox}
              class="small"
              type="search"
              placeholder={t("file.search")}
              value={query()}
              onInput={(e) => search(e.currentTarget.value)}
              onKeyDown={(e) => e.key === "Enter" && step(e.shiftKey ? -1 : 1)}
            />
            <Show when={query()}>
              <span class="dim">{hits().length ? t("search.count", { current: hitAt() + 1, total: hits().length }) : t("search.none")}</span>
              <span class="find">
                <button class="quiet" title={t("search.prev")} aria-label={t("search.prev")} disabled={hits().length === 0} onClick={() => step(-1)}>
                  ↑
                </button>
                <button class="quiet" title={t("search.next")} aria-label={t("search.next")} disabled={hits().length === 0} onClick={() => step(1)}>
                  ↓
                </button>
              </span>
            </Show>
            <input
              class="small narrow"
              type="number"
              min="1"
              placeholder={t("file.goto")}
              onKeyDown={(e) => {
                if (e.key === "Enter") view?.scrollToLine(Math.max(0, Number(e.currentTarget.value) - 1));
              }}
            />
            <label class="dim">
              {t("file.encoding")}{" "}
              <select value={encoding() ?? ""} onChange={(e) => setEncoding(e.currentTarget.value || null)}>
                <option value="">{t("file.encodingAuto")}</option>
                <For each={encodingChoices()}>{(name) => <option value={name}>{name}</option>}</For>
              </select>
            </label>
          </Show>
          {props.actions}
        </header>
      </Show>
      <Show when={info.error}>
        <div class="notice error">{String(info.error?.message ?? info.error)}</div>
      </Show>
      <Show when={infoOk()}>
        {(file) => (
          <>
            <Switch>
              <Match when={file().kind === "text"}>
                <Show when={file().hadErrors}>
                  <div class="notice warn">{t("file.decodeErrors")}</div>
                </Show>
                <LineView count={file().lines} class="file" onRange={need} handle={(h) => (view = h)}>
                  {(i) => {
                    const line = () => lines[Math.floor(i / PAGE)]?.[i % PAGE];
                    return (
                      <div class="file-line" classList={{ hit: hitSet().has(i), current: currentHit() === i }}>
                        <span class={`ln ${changeMarks().get(i + 1) ?? ""}`}>{i + 1}</span>
                        <span class="code">
                          <Show when={line()}>
                            {(l) => (
                              <>
                                <LineText
                                  text={l().t}
                                  tokens={tokens[Math.floor(i / PAGE)]?.[i % PAGE]}
                                  mark={hitSet().has(i) ? markOf(l().t) : undefined}
                                  markClass="found"
                                />
                                <Show when={l().cut > 0}>
                                  <span class="dim"> {t("file.cut", { count: formatNumber(l().cut) })}</span>
                                </Show>
                              </>
                            )}
                          </Show>
                        </span>
                      </div>
                    );
                  }}
                </LineView>
              </Match>
              <Match when={file().kind === "image"}>
                <ImageView src={props.imageOverride ?? file().image ?? ""} alt={props.path} />
              </Match>
              <Match when={file().kind === "pdf"}>
                <PdfView
                  src={file().image ?? ""}
                  handle={(h) => (pdf = h)}
                  fallback={
                    <Show when={file().binary}>
                      {(bin) => (
                        <div class="binary-view">
                          <BinaryCard info={bin()} size={file().size} onOpen={props.onOpenDefault} openLabel={props.openDefaultLabel} />
                        </div>
                      )}
                    </Show>
                  }
                />
              </Match>
              <Match when={DOC_KINDS.includes(file().kind)}>
                {/* Drawn again when the Document fonts setting changes: fonts are fixed when a page is laid out. */}
                <Show when={settings.docFonts} keyed>
                  {(_mode) => (
                    <DocView
                      src={file().image ?? ""}
                      format={file().kind as DocFormat}
                      confirm={props.confirm}
                      handle={(h) => (docFind = h)}
                      fallback={
                        <Show when={file().binary}>
                          {(bin) => (
                            <div class="binary-view">
                              <BinaryCard info={bin()} size={file().size} onOpen={props.onOpenDefault} openLabel={props.openDefaultLabel} />
                            </div>
                          )}
                        </Show>
                      }
                    />
                  )}
                </Show>
              </Match>
              <Match when={file().kind === "font" && file().font}>
                {(font) => (
                  <FontView
                    src={file().image ?? ""}
                    info={font()}
                    fallback={<Show when={file().binary}>{(bin) => <BinaryCard info={bin()} size={file().size} onOpen={props.onOpenDefault} openLabel={props.openDefaultLabel} />}</Show>}
                  />
                )}
              </Match>
              <Match when={file().kind === "lfs"}>
                <div class="notice">{t("file.lfs", { size: formatBytes(file().lfsSize ?? 0) })}</div>
              </Match>
              <Match when={file().kind === "too-large"}>
                <Show
                  when={file().binary}
                  fallback={<div class="notice">{t("file.tooLarge", { size: formatBytes(file().size) })}</div>}
                >
                  {(bin) => (
                    <div class="binary-view">
                      <div class="notice">{t("file.tooLarge", { size: formatBytes(file().size) })}</div>
                      <BinaryCard info={bin()} size={file().size} onOpen={props.onOpenDefault} openLabel={props.openDefaultLabel} />
                    </div>
                  )}
                </Show>
              </Match>
              <Match when={true}>
                <Show
                  when={file().binary}
                  fallback={<div class="notice">{t("file.binary", { size: formatBytes(file().size) })}</div>}
                >
                  {(bin) => (
                    <div class="binary-view">
                      <BinaryCard info={bin()} size={file().size} onOpen={props.onOpenDefault} openLabel={props.openDefaultLabel} />
                    </div>
                  )}
                </Show>
              </Match>
            </Switch>
            <footer class="viewer-foot">
              <span>{formatBytes(file().size)}</span>
              <Show when={file().kind === "text"}>
                <span>{t("file.lines", { count: formatNumber(file().lines) })}</span>
                <span>
                  {file().encoding}
                  {file().guessed ? ` (${t("file.guessed")})` : ""}
                </span>
                <Show when={file().language}>{(l) => <span>{l()}</span>}</Show>
              </Show>
              <Show when={file().binary}>
                {(bin) => (
                  <>
                    <span>{bin().shortName || bin().name}</span>
                    <span>{bin().mediaType}</span>
                  </>
                )}
              </Show>
            </footer>
          </>
        )}
      </Show>
    </div>
  );
}

function BinaryCard(props: { info: BinaryInfo; size: number; onOpen?: () => void; openLabel?: string }) {
  const title = () => {
    const { name, shortName } = props.info;
    return shortName && !name.includes(shortName) ? `${name} (${shortName})` : name;
  };
  const categoryLabel = () => t(`file.cat.${props.info.category}` as MessageKey);
  const detailLabel = (key: string) => t(`file.detail.${key}` as MessageKey);

  return (
    <div class="binary-card">
      <div class="binary-head">
        <h2>{title()}</h2>
        <p class="binary-note">{t("file.binaryNote", { name: title() })}</p>
        <Show when={props.onOpen}>
          {(open) => (
            <div class="binary-actions">
              <button type="button" class="secondary" onClick={() => open()()}>
                <Icon name="external" size={13} />
                {props.openLabel}
              </button>
            </div>
          )}
        </Show>
      </div>
      <dl class="binary-meta">
        <div class="binary-row">
          <dt>{t("file.binaryMime")}</dt>
          <dd class="mono">{props.info.mediaType}</dd>
        </div>
        <div class="binary-row">
          <dt>{t("file.binaryCategory")}</dt>
          <dd>{categoryLabel()}</dd>
        </div>
        <Show when={props.info.extension}>
          <div class="binary-row">
            <dt>{t("file.binaryExtension")}</dt>
            <dd class="mono">.{props.info.extension}</dd>
          </div>
        </Show>
        <div class="binary-row">
          <dt>{t("file.binarySize")}</dt>
          <dd>{formatBytes(props.size)}</dd>
        </div>
        <For each={props.info.details}>
          {(d) => (
            <div class="binary-row">
              <dt>{detailLabel(d.key)}</dt>
              <dd class="mono">{d.value}</dd>
            </div>
          )}
        </For>
      </dl>
      <Show when={props.info.hexPreview}>
        <div class="binary-hex-wrap">
          <div class="binary-hex-label">{t("file.binaryHeader")}</div>
          <pre class="binary-hex">{props.info.hexPreview}</pre>
        </div>
      </Show>
    </div>
  );
}

/// A picture with its own zoom, apart from the app's. It opens fitted to the box; the bar below steps through
/// `ZOOM_STEPS`, and Ctrl/⌘ + wheel over the picture does the same.
function ImageView(props: { src: string; alt: string }) {
  // A HEIC or HEIF picture is decoded to a PNG first; other pictures are shown as they are.
  const [shown] = createResource(
    () => props.src,
    async (src) => (isHeif(src) ? { src: await heifToPng(src) } : { src }),
  );
  const [zoom, setZoom] = createSignal<number | "fit">("fit");
  const [natural, setNatural] = createSignal<{ w: number; h: number }>();
  const [room, setRoom] = createSignal({ w: 0, h: 0 });
  let box!: HTMLDivElement;
  // An SVG scales cleanly, so fitting may enlarge it, up to `FIT_MAX`. A bitmap is only shrunk, never blown up past
  // its own size.
  const vector = () => props.src.startsWith("data:image/svg+xml");
  const fitScale = () => {
    const n = natural();
    const r = room();
    if (!n || !n.w || !n.h || r.w <= 0 || r.h <= 0) return 1;
    const s = Math.min(r.w / n.w, r.h / n.h);
    return Math.min(s, vector() ? FIT_MAX : 1);
  };
  const scale = () => {
    const z = zoom();
    return z === "fit" ? fitScale() : z / 100;
  };
  const percent = () => Math.round(scale() * 100);
  // Keeps the spot in the middle of the view where it was, rather than letting the picture grow from its top-left corner.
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
  // Another picture starts fitted again.
  createEffect(
    on(
      () => props.src,
      () => batch(() => (setZoom("fit"), setNatural(undefined))),
      { defer: true },
    ),
  );
  onMount(() => {
    const measure = () => {
      const style = getComputedStyle(box);
      const padX = parseFloat(style.paddingLeft) + parseFloat(style.paddingRight);
      const padY = parseFloat(style.paddingTop) + parseFloat(style.paddingBottom);
      setRoom({ w: box.clientWidth - padX, h: box.clientHeight - padY });
    };
    const observer = new ResizeObserver(measure);
    observer.observe(box);
    onCleanup(() => observer.disconnect());
  });
  function onWheel(e: WheelEvent) {
    if (!(e.ctrlKey || e.metaKey) || e.deltaY === 0) return;
    e.preventDefault();
    e.stopPropagation();
    step(e.deltaY < 0 ? 1 : -1);
  }
  const size = () => {
    const n = natural();
    if (!n) return undefined;
    const px = (v: number) => `${Math.max(1, Math.round(v * scale()))}px`;
    return { width: px(n.w), height: px(n.h) };
  };

  return (
    <div class="image-view">
      <div class="image-box" ref={box} onWheel={onWheel}>
        <Switch>
          <Match when={shown.error}>
            <div class="notice">{t("file.heifFailed")}</div>
          </Match>
          <Match when={ready(shown)}>
            {(img) => (
              <img
                src={img().src}
                alt={props.alt}
                style={size()}
                onLoad={(e) => setNatural({ w: e.currentTarget.naturalWidth, h: e.currentTarget.naturalHeight })}
              />
            )}
          </Match>
          <Match when={shown.loading}>
            <div class="notice">{t("file.heifLoading")}</div>
          </Match>
        </Switch>
      </div>
      <div class="image-zoom" role="group" aria-label={t("file.zoom")}>
        <button
          type="button"
          class="secondary small-button"
          title={t("file.zoomOut")}
          aria-label={t("file.zoomOut")}
          disabled={!ready(shown) || percent() <= ZOOM_STEPS[0]}
          onClick={() => step(-1)}
        >
          −
        </button>
        <select
          disabled={!ready(shown)}
          title={t("file.zoom")}
          value={zoom() === "fit" ? "fit" : String(zoom())}
          onChange={(e) => zoomTo(e.currentTarget.value === "fit" ? "fit" : Number(e.currentTarget.value))}
        >
          <option value="fit">{zoom() === "fit" ? t("file.zoomFitAt", { percent: percent() }) : t("file.zoomFit")}</option>
          <For each={ZOOM_STEPS}>{(s) => <option value={String(s)}>{s}%</option>}</For>
        </select>
        <button
          type="button"
          class="secondary small-button"
          title={t("file.zoomIn")}
          aria-label={t("file.zoomIn")}
          disabled={!shown() || percent() >= ZOOM_STEPS[ZOOM_STEPS.length - 1]}
          onClick={() => step(1)}
        >
          +
        </button>
      </div>
    </div>
  );
}
