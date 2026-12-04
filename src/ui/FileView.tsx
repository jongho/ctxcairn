// File viewer. Shows a file from any point in time, read-only.
//
// Lines and syntax highlighting are fetched by page for the visible range only. Lines are drawn first and colors follow.

import { batch, createEffect, createResource, createSignal, For, Match, on, onCleanup, Show, Switch, createMemo } from "solid-js";
import { createStore, reconcile } from "solid-js/store";
import { api, type FileInfo, type FileKey, type LineMark } from "../api";
import { formatBytes, formatNumber, t } from "../i18n";
import LineView, { LineText, type LineViewHandle } from "./LineView";
import { stableKey } from "./stableKey";
import SearchField from "./SearchField";

const PAGE = 200;
// Only common ones. Encodings not listed are left to auto-detection.
const ENCODINGS = ["UTF-8", "EUC-KR", "Shift_JIS", "GBK", "Big5", "windows-1252", "UTF-16LE"];

interface Props {
  session: number;
  commit: string | null;
  path: string;
  onBack?: () => void;
  /** Uncommitted lines (edit mode). Colors the line-number gutter. */
  marks?: LineMark[];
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

  createEffect(on(() => [props.commit, props.path], () => setEncoding(null), { defer: true }));

  const [info] = createResource(
    stableKey(() => ({ session: props.session, key: key() })),
    async ({ session, key }): Promise<FileInfo> => {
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

  function need(first: number, last: number) {
    const file = info();
    if (!file || file.kind !== "text") return;
    const k = key();
    for (let page = Math.floor(first / PAGE); page <= Math.floor(Math.max(first, last - 1) / PAGE); page++) {
      if (requested.has(page)) continue;
      requested.add(page);
      const same = () => alive && JSON.stringify(k) === JSON.stringify(key());
      api
        .fileLines(props.session, k, page * PAGE, PAGE)
        .then((r) => same() && setLines(page, r.lines))
        .catch((e) => console.error("file_lines", e));
      if (file.language) {
        api
          .fileTokens(props.session, k, page * PAGE, PAGE)
          .then((r) => same() && setTokens(page, r.tokens))
          .catch((e) => console.error("file_tokens", e));
      }
    }
  }

  let searchTimer: number | undefined;
  function search(text: string) {
    setQuery(text);
    window.clearTimeout(searchTimer);
    // Wait briefly so a large file isn't scanned on every keystroke.
    searchTimer = window.setTimeout(async () => {
      const result = text ? await api.fileSearch(props.session, key(), text) : { lines: [] };
      setHits(result.lines);
      setHitAt(0);
      if (result.lines.length) view?.scrollToLine(result.lines[0]);
    }, 150);
  }
  onCleanup(() => window.clearTimeout(searchTimer));

  function step(by: number) {
    const all = hits();
    if (!all.length) return;
    const next = (hitAt() + by + all.length) % all.length;
    setHitAt(next);
    view?.scrollToLine(all[next]);
  }

  const hitSet = () => new Set(hits());
  const currentHit = () => hits()[hitAt()];
  /// Position of the search term. Only the first in a line is highlighted.
  const markOf = (text: string): [number, number] | undefined => {
    const q = query().toLowerCase();
    const at = q ? text.toLowerCase().indexOf(q) : -1;
    return at >= 0 ? [at, at + q.length] : undefined;
  };

  return (
    <div
      class="viewer"
      onKeyDown={(e) => {
        if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "f") {
          searchBox?.focus();
          searchBox?.select();
          e.preventDefault();
        }
      }}
    >
      <header class="viewer-bar">
        <Show when={props.onBack}>
          <button class="quiet" onClick={props.onBack}>
            ← {t("file.backToDiff")}
          </button>
        </Show>
        <span class="viewer-path" title={props.path}>
          {props.path}
        </span>
        <Show when={props.commit}>{(c) => <span class="dim">{t("file.atCommit", { id: c().slice(0, 8) })}</span>}</Show>
        <span class="spacer" />
        <Show when={info()?.kind === "text"}>
          <SearchField
            ref={(el) => (searchBox = el)}
            class="small"
            placeholder={t("file.search")}
            value={query()}
            onInput={search}
            onKeyDown={(e) => e.key === "Enter" && step(e.shiftKey ? -1 : 1)}
          />
          <Show when={query()}>
            <span class="dim">{hits().length ? t("search.count", { current: hitAt() + 1, total: hits().length }) : t("search.none")}</span>
            <span class="find">
              <button class="quiet" title={t("search.prev")} disabled={hits().length === 0} onClick={() => step(-1)}>
                ↑
              </button>
              <button class="quiet" title={t("search.next")} disabled={hits().length === 0} onClick={() => step(1)}>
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
              <For each={ENCODINGS}>{(name) => <option value={name}>{name}</option>}</For>
            </select>
          </label>
        </Show>
      </header>
      <Show when={info.error}>
        <div class="notice error">{String(info.error?.message ?? info.error)}</div>
      </Show>
      <Show when={info()}>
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
                                  <span class="dim"> {t("file.cut", { bytes: formatNumber(l().cut) })}</span>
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
                <div class="image-box">
                  <img src={file().image ?? ""} alt={props.path} />
                </div>
              </Match>
              <Match when={file().kind === "lfs"}>
                <div class="notice">{t("file.lfs", { size: formatBytes(file().lfsSize ?? 0) })}</div>
              </Match>
              <Match when={file().kind === "too-large"}>
                <div class="notice">{t("file.tooLarge", { size: formatBytes(file().size) })}</div>
              </Match>
              <Match when={true}>
                <div class="notice">{t("file.binary", { size: formatBytes(file().size) })}</div>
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
            </footer>
          </>
        )}
      </Show>
    </div>
  );
}
