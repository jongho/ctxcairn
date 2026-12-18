// Draws the commit graph on a single Canvas.
//
// No DOM rows are created — 100k rows in the DOM make scrolling stutter. The scroll area is
// an empty div with only a height, and only the 30–60 visible rows are redrawn each frame. Row data is
// requested from the core by page and cached briefly.
//
// Selection is held as a row number but reported outward as a commit (row data). When the graph changes, row
// numbers change, so the parent finds the new row by commit id and reports it back via `select`.

import { createEffect, createSignal, on, onCleanup, onMount } from "solid-js";
import { api, isStale, type Row, type Summary } from "../api";
import { contentLang, currentLanguage, formatTime, t } from "../i18n";
import { setSettings, settings } from "../settings";
import { isDark } from "../theme";
import { pixelRatio } from "../zoom";
import { badges, drawIcon, refIcon } from "./Icon";

/** Ref badge icon size. */
const ICON = 11;

const ROW_H = 26;
const LANE_W = 16;
const GRAPH_PAD = 14;
const PAGE = 200;
const MAX_PAGES = 64;
const DASHED = 0x8000;

// Lane colors. Chosen independently rather than taken from another Git GUI's palette.
const LANE_COLORS = ["#2f7de1", "#d9822b", "#3aa76d", "#c2528b", "#8a6fdf", "#1fa3a3", "#c9a227", "#d6584f"];

export interface GraphHandle {
  /** Selects that row. `restore` means restoring the selection after a graph change, not a user pick. */
  select: (row: number, reveal?: "center" | "nearest" | "keep", restore?: boolean) => void;
  /** The top visible row and how many px the selected row is from the top of the screen. Used to restore position when the graph changes. */
  anchor: () => { topRow: number; selectedRow: number; selectedOffset: number };
  /** Returns to a position obtained with `anchor`. */
  restore: (row: number, offset: number) => void;
  focus: () => void;
  /** Clears the selected row. A commit left selected while viewing changes is confusing. */
  clearSelection: () => void;
  /** Rereads size, scale, and colors, reallocates the buffer, and draws. Called when shown again after being hidden. */
  refresh: () => void;
  /** Scrolls the graph by itself for `seconds` seconds and measures frame intervals (for performance measurement). */
  benchScroll: (seconds: number) => Promise<ScrollBench>;
}

export interface ScrollBench {
  frames: number;
  seconds: number;
  /** Frame intervals (ms). */
  median: number;
  p95: number;
  p99: number;
  max: number;
  /** Percentage of frames over 20 ms. These are frames that missed 60 fps. */
  over20: number;
}

interface Props {
  summary: Summary;
  /** Rows matching the search (ascending). */
  hits: number[];
  /** When `restored` is true it was restored, not picked by the user. The screen isn't switched. */
  onSelect: (row: Row | undefined, restored: boolean) => void;
  /** Right-clicked on a row. Called after that row is selected. */
  onContext?: (row: Row, event: MouseEvent) => void;
  /** Double-clicked a row, or pressed Enter on the selected one. `at` is where a menu for it would open. */
  onActivate?: (row: Row, at: { x: number; y: number }) => void;
  /** Alt ↑ or ↓ on a row: to the nearest merge along its line, newer or older. */
  onMerge?: (row: Row, older: boolean) => void;
  /** Alt Shift ↑ or ↓ on a row: to the nearest fork along its line, newer or older. */
  onFork?: (row: Row, older: boolean) => void;
  onDrawMs: (ms: number) => void;
  handle: (h: GraphHandle) => void;
}

interface Theme {
  bg: string;
  fg: string;
  dim: string;
  rowAlt: string;
  selected: string;
  hit: string;
  badgeFg: string;
  branch: string;
  remote: string;
  tag: string;
  worktree: string;
  font: string;
  /** The HEAD commit's line. */
  fontBold: string;
  mono: string;
}

function readTheme(el: HTMLElement): Theme {
  const css = getComputedStyle(el);
  const v = (name: string) => css.getPropertyValue(name).trim();
  return {
    bg: v("--bg"),
    fg: v("--fg"),
    dim: v("--dim"),
    rowAlt: v("--row-alt"),
    selected: v("--selected"),
    hit: v("--hit"),
    badgeFg: v("--badge-fg"),
    branch: v("--ref-branch"),
    remote: v("--ref-remote"),
    tag: v("--ref-tag"),
    worktree: v("--ref-worktree"),
    // Weights as the settings make them (see `settings.ts`); the defaults if the variables can't be read.
    font: `${v("--font-w") || "400"} 13px ${v("--font")}`,
    fontBold: `${v("--font-w-bold") || "600"} 13px ${v("--font")}`,
    mono: `${v("--mono-w") || "400"} 12px ${v("--mono")}`,
  };
}

export default function GraphCanvas(props: Props) {
  let scroller!: HTMLDivElement;
  let canvas!: HTMLCanvasElement;

  const pages = new Map<number, Row[]>();
  // Pages of the previous generation of the same repository, drawn until the new ones arrive. While history is
  // read in the background the graph changes every few seconds, and rows already on screen almost never move,
  // so blanking them for each step would only flicker.
  let stale = new Map<number, Row[]>();
  let wasLoading = false;
  const pending = new Set<number>();
  let theme: Theme;
  let width = 0;
  let height = 0;
  let scheduled = false;
  let selected = -1;
  // Remembered so that when the selected row's data hasn't arrived yet, it can be reported once it does.
  // The canvas is invisible to screen readers: the selected commit is spoken through a live region instead.
  const [spoken, setSpoken] = createSignal("");
  const speak = (row: Row) => setSpoken(t("graph.spoken", { subject: row.subject, id: row.id.slice(0, 8), author: row.author, time: formatTime(row.time) }));
  let announce = -1;
  let announceRestored = false;
  let drawAvg = 0;
  // Graph column: width is changed by dragging; when lanes overflow it scrolls horizontally.
  let laneOffset = 0;
  const [graphW, setGraphW] = createSignal(0);
  const [viewH, setViewH] = createSignal(0);
  let hitSet = new Set<number>();

  const rowAt = (i: number): Row | undefined => pages.get(Math.floor(i / PAGE))?.[i % PAGE];
  /** For drawing only: falls back to the previous generation's row. Selection always uses `rowAt`. */
  const shownAt = (i: number): Row | undefined => rowAt(i) ?? stale.get(Math.floor(i / PAGE))?.[i % PAGE];
  const fullGraphW = () => (props.summary.maxLanes ?? 0) * LANE_W + GRAPH_PAD;

  function request(page: number) {
    if (pages.has(page) || pending.has(page)) return;
    pending.add(page);
    const { session, generation } = props.summary;
    // Generations are counted per repository (each starts at 1), so both must still match.
    const current = () => session === props.summary.session && generation === props.summary.generation;
    api
      .graphRows(session, generation, page * PAGE, PAGE)
      .then((result) => {
        // If the graph changed in the meantime (or another repository is shown), these rows are old. Discard.
        if (!current()) return;
        pages.set(page, result.rows);
        stale.delete(page);
        while (pages.size > MAX_PAGES) pages.delete(pages.keys().next().value!);
        if (announce >= 0 && rowAt(announce)) {
          speak(rowAt(announce)!);
          props.onSelect(rowAt(announce), announceRestored);
          announce = -1;
        }
        schedule();
      })
      .catch((e) => {
        if (!isStale(e)) console.error("graph_rows", e);
      })
      // A late answer must not clear the same page's request for the graph shown now.
      .finally(() => current() && pending.delete(page));
  }

  function schedule() {
    if (scheduled) return;
    scheduled = true;
    requestAnimationFrame(() => {
      scheduled = false;
      draw();
    });
  }

  function draw() {
    const started = performance.now();
    const ctx = canvas.getContext("2d")!;
    const dpr = pixelRatio();
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.fillStyle = theme.bg;
    ctx.fillRect(0, 0, width, height);

    const total = (props.summary.rows ?? 0);
    const top = scroller.scrollTop;
    const first = Math.max(0, Math.floor(top / ROW_H));
    const last = Math.min(total, first + Math.ceil(height / ROW_H) + 1);
    const gw = graphW();
    const laneX = (l: number) => GRAPH_PAD + (l & ~DASHED) * LANE_W - laneOffset;
    const rowY = (i: number) => i * ROW_H - top;

    // Right columns collapse in narrow windows. The subject matters most.
    const idW = 76;
    const dateW = width > 900 ? 132 : 0;
    const authorW = width > 700 ? 130 : 0;
    const textX = gw + 10;
    const textEnd = width - idW - dateW - authorW - 8;

    if (total > 0) for (let p = Math.floor(first / PAGE); p <= Math.floor(Math.max(first, last - 1) / PAGE); p++) request(p);

    // 1. Background — stripes, search-matching rows, selected row
    for (let i = first; i < last; i++) {
      if (i === selected) ctx.fillStyle = theme.selected;
      else if (hitSet.has(i)) ctx.fillStyle = theme.hit;
      else if (i % 2 === 1) ctx.fillStyle = theme.rowAlt;
      else continue;
      ctx.fillRect(0, rowY(i), width, ROW_H);
    }

    // 2. Graph — lines first, dots on top of lines
    ctx.save();
    ctx.beginPath();
    ctx.rect(0, 0, gw, height);
    ctx.clip();
    ctx.lineWidth = 2;
    ctx.lineCap = "round";
    const stroke = (l: number) => {
      ctx.strokeStyle = LANE_COLORS[(l & ~DASHED) % LANE_COLORS.length];
      // Edges skipping commits removed by a filter are dashed.
      ctx.setLineDash(l & DASHED ? [3, 4] : []);
    };
    for (let i = first; i < last; i++) {
      const row = shownAt(i);
      if (!row) continue;
      const y = rowY(i);
      const mid = y + ROW_H / 2;
      const nx = laneX(row.lane);
      for (const l of row.through) {
        stroke(l);
        ctx.beginPath();
        ctx.moveTo(laneX(l), y);
        ctx.lineTo(laneX(l), y + ROW_H);
        ctx.stroke();
      }
      for (const l of row.ins) {
        stroke(l);
        ctx.beginPath();
        ctx.moveTo(laneX(l), y);
        if ((l & ~DASHED) === row.lane) ctx.lineTo(nx, mid);
        else ctx.bezierCurveTo(laneX(l), mid, nx, y, nx, mid);
        ctx.stroke();
      }
      for (const l of row.outs) {
        stroke(l);
        ctx.beginPath();
        ctx.moveTo(nx, mid);
        if ((l & ~DASHED) === row.lane) ctx.lineTo(laneX(l), y + ROW_H);
        else ctx.bezierCurveTo(nx, y + ROW_H, laneX(l), mid, laneX(l), y + ROW_H);
        ctx.stroke();
      }
    }
    ctx.setLineDash([]);
    for (let i = first; i < last; i++) {
      const row = shownAt(i);
      if (!row) continue;
      const color = LANE_COLORS[row.lane % LANE_COLORS.length];
      ctx.beginPath();
      ctx.arc(laneX(row.lane), rowY(i) + ROW_H / 2, row.head ? 5.5 : 4.5, 0, Math.PI * 2);
      // Merge commits are hollow so they stand out at a glance.
      ctx.fillStyle = row.parents > 1 ? theme.bg : color;
      ctx.fill();
      ctx.strokeStyle = color;
      ctx.stroke();
    }
    ctx.restore();
    // Column border — where dragging changes the width.
    ctx.fillStyle = theme.rowAlt;
    ctx.fillRect(gw, 0, 1, height);

    // 3. Ref badges and subject
    ctx.save();
    ctx.beginPath();
    ctx.rect(textX, 0, Math.max(0, textEnd - textX), height);
    ctx.clip();
    ctx.textBaseline = "middle";
    for (let i = first; i < last; i++) {
      const row = shownAt(i);
      const mid = rowY(i) + ROW_H / 2;
      if (!row) {
        // A row not received yet. Briefly visible when scrolling fast.
        ctx.fillStyle = theme.rowAlt;
        ctx.fillRect(textX, mid - 4, 220, 8);
        continue;
      }
      let x = textX;
      ctx.font = theme.mono;
      for (const { ref, inWorktree } of badges(row.refs)) {
        // An icon as well as the color says which kind it is: branch, remote, tag or worktree. A branch checked out in
        // a worktree adds the folder.
        const icons = inWorktree ? 2 * ICON + 2 : ICON;
        const w = ctx.measureText(ref.name).width + 12 + icons + 3;
        ctx.fillStyle =
          ref.kind === "branch" ? theme.branch : ref.kind === "remote" ? theme.remote : ref.kind === "worktree" ? theme.worktree : theme.tag;
        ctx.beginPath();
        ctx.roundRect(x, mid - 9, w, 18, 4);
        ctx.fill();
        drawIcon(ctx, refIcon(ref.kind), x + 5, mid - ICON / 2, ICON, theme.badgeFg);
        if (inWorktree) drawIcon(ctx, "repo", x + 5 + ICON + 2, mid - ICON / 2, ICON, theme.badgeFg);
        ctx.fillStyle = theme.badgeFg;
        ctx.fillText(ref.name, x + 6 + icons + 3, mid + 0.5);
        x += w + 6;
      }
      ctx.font = row.head ? theme.fontBold : theme.font;
      ctx.fillStyle = theme.fg;
      ctx.fillText(row.subject, x, mid + 0.5);
    }
    ctx.restore();

    // 4. Author, time, short id
    ctx.textBaseline = "middle";
    ctx.fillStyle = theme.dim;
    for (let i = first; i < last; i++) {
      const row = shownAt(i);
      if (!row) continue;
      const mid = rowY(i) + ROW_H / 2 + 0.5;
      let x = textEnd + 8;
      if (authorW) {
        ctx.font = theme.font;
        ctx.save();
        ctx.beginPath();
        ctx.rect(x, rowY(i), authorW - 8, ROW_H);
        ctx.clip();
        ctx.fillText(row.author, x, mid);
        ctx.restore();
        x += authorW;
      }
      ctx.font = theme.mono;
      if (dateW) {
        // Clipped like the author: a language's own date format can be longer than the ISO one the column fits.
        ctx.save();
        ctx.beginPath();
        ctx.rect(x, rowY(i), dateW - 8, ROW_H);
        ctx.clip();
        ctx.fillText(formatTime(row.time), x, mid);
        ctx.restore();
        x += dateW;
      }
      ctx.fillText(row.id.slice(0, 8), x, mid);
    }

    const cost = performance.now() - started;
    drawAvg = drawAvg === 0 ? cost : drawAvg * 0.9 + cost * 0.1;
    props.onDrawMs(drawAvg);
  }

  function resize() {
    const dpr = pixelRatio();
    // When the screen is hidden by a mode switch, the size comes as 0. Leave things alone then.
    if (scroller.clientWidth === 0 || scroller.clientHeight === 0) return;
    const before = height;
    width = scroller.clientWidth;
    height = scroller.clientHeight;
    setViewH(height);
    // With a fractional scale (1.6 at 80%), `width × scale` isn't an integer. Rounding the buffer while leaving the CSS size as is
    // makes the browser stretch or shrink the whole Canvas by under a pixel and text goes blurry.
    // The buffer is sized in integers and the CSS size fitted to it — a sub-pixel gap is background color and invisible.
    canvas.width = Math.floor(width * dpr);
    canvas.height = Math.floor(height * dpr);
    canvas.style.width = `${canvas.width / dpr}px`;
    canvas.style.height = `${canvas.height / dpr}px`;
    // The graph got shorter (the diff pane opened below or grew) and now covers the selected row: bring it to the
    // middle. Done after the canvas has its new size, or the old, taller one still limits how far it can scroll.
    if (before > 0 && height < before && selected >= 0) {
      const y = selected * ROW_H;
      if (y < scroller.scrollTop || y + ROW_H > scroller.scrollTop + height) scroller.scrollTop = y - height / 2 + ROW_H / 2;
    }
    // Setting the buffer size clears it. Drawn now, not on the next frame, or the graph shows blank for one frame.
    draw();
  }

  function select(row: number, reveal: "center" | "nearest" | "keep" = "nearest", restore = false) {
    const total = (props.summary.rows ?? 0);
    if (total === 0) return;
    selected = Math.max(0, Math.min(total - 1, row));
    const y = selected * ROW_H;
    if (reveal === "center") scroller.scrollTop = y - height / 2 + ROW_H / 2;
    else if (reveal === "nearest") {
      if (y < scroller.scrollTop) scroller.scrollTop = y;
      else if (y + ROW_H > scroller.scrollTop + height) scroller.scrollTop = y + ROW_H - height;
    }
    const data = rowAt(selected);
    if (data) {
      speak(data);
      props.onSelect(data, restore);
    }
    else {
      announce = selected;
      announceRestored = restore;
      request(Math.floor(selected / PAGE));
    }
    schedule();
  }

  // When the screen scale changes (moving the window to a monitor with a different scale) the size is the same, so ResizeObserver isn't called.
  // Left alone, the buffer stays at the old scale and text goes blurry. Scale changes are watched separately.
  let dprQuery: MediaQueryList | undefined;
  function watchDpr() {
    dprQuery?.removeEventListener("change", onDpr);
    dprQuery = window.matchMedia(`(resolution: ${window.devicePixelRatio || 1}dppx)`);
    dprQuery.addEventListener("change", onDpr);
  }
  function onDpr() {
    watchDpr();
    requestAnimationFrame(refresh);
  }

  /** When shown after being hidden, etc. — even at the same size, reallocates the buffer, rereads colors, and draws. */
  //
  // Reallocating the buffer isn't enough on its own: while the app window launches hidden, WebKit can build the Canvas's
  // compositing layer at 1x and keep it, so the graph looks blurry the first time it's shown. The Canvas is taken out for
  // one frame and put back to force a new layer. The empty frame falls at the moment of switching modes, so it isn't noticeable.
  function refresh() {
    theme = readTheme(scroller);
    canvas.style.display = "none";
    requestAnimationFrame(() => {
      canvas.style.display = "";
      resize();
    });
  }

  onMount(() => {
    theme = readTheme(scroller);
    watchDpr();
    onCleanup(() => dprQuery?.removeEventListener("change", onDpr));
    // Resizing on the spot would trigger the observer again and the browser warns. Defer to the next frame.
    const observer = new ResizeObserver(() => requestAnimationFrame(resize));
    observer.observe(scroller);
    // When colors change (whether the system setting or the app's), reread the CSS variables and draw.
    // Deferred one frame so the attribute change has reached the computed values before reading.
    createEffect(
      // Same when fonts change. The Canvas reads the font name from the variable and uses it directly.
      // The date format and language change what each row's date reads.
      on([isDark, () => settings.fontUi, () => settings.fontCode, () => settings.fontUiWeight, () => settings.fontCodeWeight, contentLang, () => settings.dateFormat, currentLanguage], () =>
        requestAnimationFrame(() => {
          theme = readTheme(scroller);
          schedule();
        }),
      ),
    );
    onCleanup(() => observer.disconnect());
    resize();
    props.handle({
      select,
      anchor: () => ({
        topRow: Math.floor(scroller.scrollTop / ROW_H),
        selectedRow: selected,
        selectedOffset: selected * ROW_H - scroller.scrollTop,
      }),
      restore: (row, offset) => {
        scroller.scrollTop = row * ROW_H - offset;
        schedule();
      },
      focus: () => scroller.focus(),
      refresh,
      clearSelection: () => {
        selected = -1;
        schedule();
      },
      benchScroll: (seconds) =>
        new Promise((resolve) => {
          const gaps: number[] = [];
          const limit = Math.max(0, scroller.scrollHeight - scroller.clientHeight);
          // One and a half rows per frame — the speed of a fast wheel spin. Bounces back at the end.
          let step = ROW_H * 1.5;
          let last = 0;
          let started = 0;
          const tick = (now: number) => {
            if (!started) started = now;
            else gaps.push(now - last);
            last = now;
            if (now - started >= seconds * 1000) {
              gaps.sort((a, b) => a - b);
              const at = (q: number) => gaps[Math.min(gaps.length - 1, Math.floor(gaps.length * q))] ?? 0;
              return resolve({
                frames: gaps.length,
                seconds: (now - started) / 1000,
                median: at(0.5),
                p95: at(0.95),
                p99: at(0.99),
                max: gaps[gaps.length - 1] ?? 0,
                over20: gaps.length ? (gaps.filter((g) => g > 20).length / gaps.length) * 100 : 0,
              });
            }
            const next = scroller.scrollTop + step;
            if (next <= 0 || next >= limit) step = -step;
            scroller.scrollTop = Math.max(0, Math.min(limit, next));
            requestAnimationFrame(tick);
          };
          requestAnimationFrame(tick);
        }),
    });
  });

  // When the graph changes (another repository, filter, external commit), clear the cache. Row numbers changed.
  createEffect(
    on(
      () => [props.summary.session, props.summary.generation],
      (now, before) => {
        // Only a step of the background load keeps the old rows; after a filter or a new commit they may all have moved.
        const growing = before !== undefined && now[0] === before[0] && wasLoading;
        wasLoading = props.summary.loading;
        stale = growing ? new Map([...stale, ...pages]) : new Map();
        while (stale.size > MAX_PAGES) stale.delete(stale.keys().next().value!);
        // The first run finds only what the first draw asked for this very graph; dropping it would ask again.
        if (before) {
          pages.clear();
          pending.clear();
        }
        announce = -1;
        // If the repository changed, start from the top. For the same repository the parent restores the position.
        if (!before || now[0] !== before[0]) {
          selected = -1;
          laneOffset = 0;
          // If a width was set by dragging, start with it. In a repository with few lanes, use at most that repository's maximum
          // (the stored value is kept — returning to a repository with many lanes brings that width back).
          const wanted = settings.graphWidth > 0 ? Math.max(3 * LANE_W, settings.graphWidth) : 14 * LANE_W + GRAPH_PAD;
          setGraphW(Math.min(fullGraphW(), wanted));
          if (scroller) scroller.scrollTop = 0;
        } else {
          setGraphW((w) => Math.min(Math.max(w, 3 * LANE_W), fullGraphW()));
          laneOffset = Math.max(0, Math.min(laneOffset, fullGraphW() - graphW()));
        }
        schedule();
      },
    ),
  );

  createEffect(() => {
    hitSet = new Set(props.hits);
    schedule();
  });

  function onKey(e: KeyboardEvent) {
    // Alt/⌥ ↑ and ↓: to the nearest merge up or down this line; with Shift, to where history parts.
    if (e.altKey && !e.ctrlKey && !e.metaKey && (e.key === "ArrowUp" || e.key === "ArrowDown")) {
      const row = selected >= 0 ? rowAt(selected) : undefined;
      if (row) (e.shiftKey ? props.onFork : props.onMerge)?.(row, e.key === "ArrowDown");
      e.preventDefault();
      return;
    }
    // Other keys with Alt aren't this list's.
    if (e.altKey) return;
    const page = Math.max(1, Math.floor(height / ROW_H) - 1);
    const moves: Record<string, number> = { ArrowDown: 1, ArrowUp: -1, PageDown: page, PageUp: -page };
    if (e.key in moves) select((selected < 0 ? Math.floor(scroller.scrollTop / ROW_H) - 1 : selected) + moves[e.key]);
    else if (e.key === "Enter" && selected >= 0 && rowAt(selected)) {
      const box = scroller.getBoundingClientRect();
      props.onActivate?.(rowAt(selected)!, { x: box.left + graphW() + 24, y: box.top + (selected + 1) * ROW_H - scroller.scrollTop });
    } else if (e.key === "Home") select(0);
    else if (e.key === "End") select((props.summary.rows ?? 0) - 1);
    else return;
    e.preventDefault();
  }

  // Drag the column border to change the graph column width.
  function startResize(e: PointerEvent) {
    const startX = e.clientX;
    const startW = graphW();
    const move = (m: PointerEvent) => {
      setGraphW(Math.max(3 * LANE_W, Math.min(fullGraphW(), startW + m.clientX - startX)));
      laneOffset = Math.max(0, Math.min(laneOffset, fullGraphW() - graphW()));
      schedule();
    };
    const stop = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", stop);
      // Save once on release, not while dragging.
      setSettings("graphWidth", graphW());
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", stop);
    e.preventDefault();
  }

  return (
    <div
      class="graph-scroller"
      lang={contentLang()}
      ref={scroller}
      tabIndex={0}
      role="group"
      aria-label={t("graph.label")}
      aria-describedby="graph-spoken"
      onKeyDown={onKey}
      onScroll={schedule}
      onWheel={(e) => {
        // Scrolling horizontally (or Shift+wheel) over the graph column scrolls overflowing lanes.
        const dx = e.shiftKey ? e.deltaY : e.deltaX;
        const overGraph = e.clientX - scroller.getBoundingClientRect().left < graphW();
        if (!overGraph || Math.abs(dx) <= Math.abs(e.shiftKey ? 0 : e.deltaY)) return;
        laneOffset = Math.max(0, Math.min(fullGraphW() - graphW(), laneOffset + dx));
        schedule();
        e.preventDefault();
      }}
      onClick={(e) => {
        const y = e.clientY - scroller.getBoundingClientRect().top + scroller.scrollTop;
        select(Math.floor(y / ROW_H), "keep");
      }}
      onDblClick={(e) => {
        const y = e.clientY - scroller.getBoundingClientRect().top + scroller.scrollTop;
        const index = Math.floor(y / ROW_H);
        const row = rowAt(index);
        if (!row || index >= (props.summary.rows ?? 0)) return;
        props.onActivate?.(row, { x: e.clientX, y: e.clientY });
      }}
      onContextMenu={(e) => {
        const y = e.clientY - scroller.getBoundingClientRect().top + scroller.scrollTop;
        const index = Math.floor(y / ROW_H);
        const row = rowAt(index);
        // A row not received yet has nothing to put in the menu. Just block the default menu.
        e.preventDefault();
        if (!row || index >= (props.summary.rows ?? 0)) return;
        select(index, "keep");
        props.onContext?.(row, e);
      }}
    >
      <canvas ref={canvas} class="graph-canvas" aria-hidden="true" />
      <div id="graph-spoken" class="sr-only" aria-live="polite">
        {spoken()}
      </div>
      <div class="graph-resizer" style={{ "margin-left": `${graphW() - 3}px`, "margin-top": `${-viewH()}px`, height: `${viewH()}px` }} onPointerDown={startResize} />
      {/* An empty box that only creates scroll length. The canvas is sticky, so its height is subtracted. */}
      <div style={{ height: `${Math.max(0, (props.summary.rows ?? 0) * ROW_H - viewH())}px` }} />
    </div>
  );
}
