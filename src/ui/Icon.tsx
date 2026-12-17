// Small line icons. Hand-drawn — 1.4 stroke in a 16×16 box, colored with the text color.
// Nothing is taken from other icon sets. To add one, add a line to `PATHS`.

import { For } from "solid-js";

type Shape = { d: string; fill?: boolean } | { circle: [number, number, number]; fill?: boolean };

const PATHS = {
  /** Branch — a forking limb. */
  branch: [{ circle: [4.5, 3.5, 1.7] }, { circle: [4.5, 12.5, 1.7] }, { circle: [11.5, 5.5, 1.7] }, { d: "M4.5 5.2v5.6M11.5 7.2c0 2.9-7 1.5-7 3.6" }],
  /** Tag — a label with a hole. */
  tag: [{ d: "M2 2.6v4.6l6.6 6.6a.9.9 0 0 0 1.3 0l3.9-3.9a.9.9 0 0 0 0-1.3L7.2 2H2.6a.6.6 0 0 0-.6.6z" }, { circle: [5, 5, 1.1] }],
  /** Git remote — two chain links: a repository's configured link to a server, drawn apart from the browsing cloud. */
  link: [{ d: "M7 4.6l1.3-1.3a2.6 2.6 0 0 1 3.7 3.7L10.7 8.3M9 11.4l-1.3 1.3a2.6 2.6 0 0 1-3.7-3.7L5.3 7.7M6.3 9.7l3.4-3.4" }],
  /** Remote — a cloud. */
  cloud: [{ d: "M4.6 12.6a3 3 0 0 1-.4-6 4.2 4.2 0 0 1 8.1 1.1 2.5 2.5 0 0 1-.2 4.9z" }],
  /** Repository — a folder. */
  repo: [{ d: "M1.8 4.2a1 1 0 0 1 1-1h3.1l1.4 1.5h5.9a1 1 0 0 1 1 1v6.6a1 1 0 0 1-1 1H2.8a1 1 0 0 1-1-1z" }],
  /** Open — an open folder: the back of the folder with its flap tipped forward. */
  folderOpen: [{ d: "M1.8 12.8V4.2a1 1 0 0 1 1-1h3.1l1.4 1.5h4.9a1 1 0 0 1 1 1v1.1" }, { d: "M1.8 12.8l2.1-5.3a.9.9 0 0 1 .8-.6h9a.5.5 0 0 1 .5.7l-2 4.6a1 1 0 0 1-.9.6z" }],
  /** A folder inside another: a line coming down from above and turning into a small folder. */
  subfolder: [
    { d: "M2 1.8v7.4h2.6" },
    { d: "M5.5 6.6a.8.8 0 0 1 .8-.8h2.4l1.1 1.2h3.6a.8.8 0 0 1 .8.8v5a.8.8 0 0 1-.8.8H6.3a.8.8 0 0 1-.8-.8z" },
    { circle: [2, 1.8, 1.1], fill: true },
  ],
  /** Submodule — a box inside a box. */
  submodule: [{ d: "M4 2.5h8a1.5 1.5 0 0 1 1.5 1.5v8a1.5 1.5 0 0 1-1.5 1.5H4A1.5 1.5 0 0 1 2.5 12V4A1.5 1.5 0 0 1 4 2.5zM6.3 5.5h3.4a.8.8 0 0 1 .8.8v3.4a.8.8 0 0 1-.8.8H6.3a.8.8 0 0 1-.8-.8V6.3a.8.8 0 0 1 .8-.8z" }],
  /** Submodule not checked out — the outer box only, broken. */
  submoduleMissing: [{ d: "M2.5 5V4A1.5 1.5 0 0 1 4 2.5h1M7 2.5h2M11 2.5h1A1.5 1.5 0 0 1 13.5 4v1M13.5 7v2M13.5 11v1a1.5 1.5 0 0 1-1.5 1.5h-1M9 13.5H7M5 13.5H4A1.5 1.5 0 0 1 2.5 12v-1M2.5 9V7" }],
  /** More — three dots, for a row's menu. */
  more: [{ circle: [3.5, 8, 1.2], fill: true }, { circle: [8, 8, 1.2], fill: true }, { circle: [12.5, 8, 1.2], fill: true }],
  /** Add — a plus. */
  plus: [{ d: "M8 3v10M3 8h10" }],
  /** General — three slider bars. */
  general: [{ d: "M2 4h5M10.5 4H14M2 8h1.5M7 8h7M2 12h7M12.5 12H14" }, { circle: [8.7, 4, 1.6] }, { circle: [5.2, 8, 1.6] }, { circle: [10.8, 12, 1.6] }],
  /** Appearance — a half-filled circle (light and dark). */
  look: [{ circle: [8, 8, 5.8] }, { d: "M8 2.2a5.8 5.8 0 0 1 0 11.6z", fill: true }],
  /** Editor — a pencil. */
  editor: [{ d: "M10.7 2.6l2.7 2.7-7.6 7.6-3.3.6.6-3.3zM9.2 4.1l2.7 2.7" }],
  /** View — an eye. */
  eye: [{ d: "M1.6 8s2.4-4.2 6.4-4.2S14.4 8 14.4 8s-2.4 4.2-6.4 4.2S1.6 8 1.6 8z" }, { circle: [8, 8, 1.9] }],
  /** Auth — a key. */
  auth: [{ circle: [5.2, 10.8, 2.9] }, { d: "M7.3 8.7l6-6M11 5l1.9 1.9M9.2 6.8l1.4 1.4" }],
  /** Keyboard. */
  keys: [{ d: "M2.2 4.2h11.6a.9.9 0 0 1 .9.9v5.8a.9.9 0 0 1-.9.9H2.2a.9.9 0 0 1-.9-.9V5.1a.9.9 0 0 1 .9-.9zM4 6.7h.1M6.6 6.7h.1M9.2 6.7h.1M11.8 6.7h.1M5 9.4h6" }],
  /** Check mark. */
  check: [{ d: "M3 8.4l3.2 3.2L13 4.8" }],
  /** Copy — two overlapping sheets. */
  copy: [{ d: "M5.6 5.6h7a.8.8 0 0 1 .8.8v7a.8.8 0 0 1-.8.8h-7a.8.8 0 0 1-.8-.8v-7a.8.8 0 0 1 .8-.8zM2.6 10.4V3.4a.8.8 0 0 1 .8-.8h7" }],
  /** Search — a magnifying glass. */
  search: [{ circle: [7, 7, 4.3] }, { d: "M10.2 10.2l3.6 3.6" }],
  /** Filter — a funnel. */
  filter: [{ d: "M2.2 3.2h11.6L9.6 8.4v4.2l-3.2 1.2V8.4z" }],
  /** Clear filter — a funnel with a slash. */
  filterOff: [{ d: "M2.2 3.2h11.6L9.6 8.4v4.2l-3.2 1.2V8.4zM2.4 13.6L13.6 2.4" }],
  /** Left panel. */
  sidebar: [{ d: "M2.2 2.8h11.6a.8.8 0 0 1 .8.8v8.8a.8.8 0 0 1-.8.8H2.2a.8.8 0 0 1-.8-.8V3.6a.8.8 0 0 1 .8-.8zM5.8 2.8v10.4" }],
  /** Right panel. */
  panelRight: [{ d: "M2.2 2.8h11.6a.8.8 0 0 1 .8.8v8.8a.8.8 0 0 1-.8.8H2.2a.8.8 0 0 1-.8-.8V3.6a.8.8 0 0 1 .8-.8zM10.2 2.8v10.4" }],
  /** Bottom panel. */
  panelBottom: [{ d: "M2.2 2.8h11.6a.8.8 0 0 1 .8.8v8.8a.8.8 0 0 1-.8.8H2.2a.8.8 0 0 1-.8-.8V3.6a.8.8 0 0 1 .8-.8zM1.4 9.6h13.2" }],
  /** Change view layout — two side-by-side panes. */
  columns: [{ d: "M2.2 2.8h11.6a.8.8 0 0 1 .8.8v8.8a.8.8 0 0 1-.8.8H2.2a.8.8 0 0 1-.8-.8V3.6a.8.8 0 0 1 .8-.8zM8 2.8v10.4" }],
  /** Refresh — a circling arrow. */
  refresh: [{ d: "M13.2 8a5.2 5.2 0 1 1-1.6-3.8M11.8 1.6v3h-3" }],
  /** Command palette — a prompt. */
  command: [{ d: "M2.8 4.4l3.6 3.6-3.6 3.6M8 11.8h5.2" }],
  /** Settings — a cogwheel. */
  gear: [
    { circle: [8, 8, 2] },
    {
      d: "M6.5 3.5 L6.8 1.6 A6.5 6.5 0 0 1 9.2 1.6 L9.5 3.5 A4.7 4.7 0 0 1 11.1 4.5 L12.9 3.7 A6.5 6.5 0 0 1 14.1 5.9 L12.6 7 A4.7 4.7 0 0 1 12.6 9 L14.1 10.1 A6.5 6.5 0 0 1 12.9 12.3 L11.1 11.5 A4.7 4.7 0 0 1 9.5 12.5 L9.2 14.4 A6.5 6.5 0 0 1 6.8 14.4 L6.5 12.5 A4.7 4.7 0 0 1 4.9 11.5 L3.1 12.3 A6.5 6.5 0 0 1 1.9 10.1 L3.4 9 A4.7 4.7 0 0 1 3.4 7 L1.9 5.9 A6.5 6.5 0 0 1 3.1 3.7 L4.9 4.5 A4.7 4.7 0 0 1 6.5 3.5 Z",
    },
  ],
  /** System setting — a monitor. */
  monitor: [{ d: "M2.4 3h11.2a.8.8 0 0 1 .8.8v6.4a.8.8 0 0 1-.8.8H2.4a.8.8 0 0 1-.8-.8V3.8a.8.8 0 0 1 .8-.8zM5.6 13.6h4.8M8 11v2.6" }],
  /** Light — a sun. */
  sun: [{ circle: [8, 8, 2.8] }, { d: "M8 1.4v1.6M8 13v1.6M1.4 8H3M13 8h1.6M3.3 3.3l1.2 1.2M11.5 11.5l1.2 1.2M3.3 12.7l1.2-1.2M11.5 4.5l1.2-1.2" }],
  /** Dark — a moon. */
  moon: [{ d: "M13 9.6A5.6 5.6 0 0 1 6.4 3 5.6 5.6 0 1 0 13 9.6z" }],
  /** Zoom in. */
  zoomIn: [{ circle: [7, 7, 4.3] }, { d: "M10.2 10.2l3.6 3.6M5 7h4M7 5v4" }],
  /** Zoom out. */
  zoomOut: [{ circle: [7, 7, 4.3] }, { d: "M10.2 10.2l3.6 3.6M5 7h4" }],
  /** Reset zoom. */
  zoomReset: [{ circle: [7, 7, 4.3] }, { d: "M10.2 10.2l3.6 3.6M5.4 6h3.2M5.4 8h3.2" }],
  /** File. */
  file: [{ d: "M4 1.8h5.2l3 3V13.6a.6.6 0 0 1-.6.6H4a.6.6 0 0 1-.6-.6V2.4a.6.6 0 0 1 .6-.6zM9 2v3h3" }],
  /** Open outside — an arrow leaving a box, for handing a file to another program. */
  external: [{ d: "M7 2.8H3.4a.9.9 0 0 0-.9.9v8.9a.9.9 0 0 0 .9.9h8.9a.9.9 0 0 0 .9-.9V9M9.6 2.5h3.9v3.9M13.3 2.7L7.6 8.4" }],
  /** Undo — an arrow turning left. */
  undo: [{ d: "M3 6.4h6.2a3.6 3.6 0 0 1 0 7.2H6M5.6 3.6L2.8 6.4l2.8 2.8" }],
  /** Redo. */
  redo: [{ d: "M13 6.4H6.8a3.6 3.6 0 0 0 0 7.2H10M10.4 3.6l2.8 2.8-2.8 2.8" }],
  /** History — a clock. */
  clock: [{ circle: [8, 8, 5.8] }, { d: "M8 4.6V8l2.4 1.6" }],
  /** Changes — plus and minus. */
  changes: [{ d: "M4 2.6v5M1.5 5.1h5M9.5 5.1h5M2.5 13.4l11-0M5 10.4l6 0" }],
  /** Commit — a dot on a line. */
  commit: [{ circle: [8, 8, 2.6] }, { d: "M1.4 8h4M10.6 8h4" }],
  /** Measure — a gauge. */
  gauge: [{ d: "M2.4 11.6a5.9 5.9 0 1 1 11.2 0M8 9.4l2.6-3.4" }, { circle: [8, 9.8, 0.9], fill: true }],
} satisfies Record<string, Shape[]>;

export type IconName = keyof typeof PATHS;

export default function Icon(props: { name: IconName; size?: number }) {
  return (
    <svg class="icon" viewBox="0 0 16 16" width={props.size ?? 14} height={props.size ?? 14} fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
      <For each={PATHS[props.name] as Shape[]}>
        {(shape) =>
          "circle" in shape ? (
            <circle cx={shape.circle[0]} cy={shape.circle[1]} r={shape.circle[2]} fill={shape.fill ? "currentColor" : "none"} />
          ) : (
            <path d={shape.d} fill={shape.fill ? "currentColor" : "none"} />
          )
        }
      </For>
    </svg>
  );
}

/// The refs to draw as badges. A worktree whose branch is on the same commit is shown on that branch's badge, as a
/// folder icon after the branch's (`inWorktree`), not as a badge of its own: the two say where one line is checked out.
export function badges<R extends { kind: string; worktree: string | null }>(refs: R[]): { ref: R; inWorktree: boolean }[] {
  const held = new Set(refs.filter((r) => r.kind === "branch" && r.worktree).map((r) => r.worktree));
  return refs
    .filter((r) => !(r.kind === "worktree" && r.worktree && held.has(r.worktree)))
    .map((ref) => ({ ref, inWorktree: ref.kind === "branch" && !!ref.worktree }));
}

/// The icon for a kind of ref: a local branch, a remote branch, a tag, or a worktree.
export const refIcon = (kind: string): IconName =>
  kind === "remote" ? "cloud" : kind === "tag" ? "tag" : kind === "worktree" ? "repo" : "branch";

const paths = new Map<IconName, { path: Path2D; fill: boolean }[]>();

/// Draws the icon on a canvas, `size` pixels square with its top left at (x, y).
export function drawIcon(ctx: CanvasRenderingContext2D, name: IconName, x: number, y: number, size: number, color: string) {
  let list = paths.get(name);
  if (!list) {
    list = (PATHS[name] as Shape[]).map((shape) => {
      const path = new Path2D();
      if ("circle" in shape) path.arc(shape.circle[0], shape.circle[1], shape.circle[2], 0, Math.PI * 2);
      else path.addPath(new Path2D(shape.d));
      return { path, fill: !!shape.fill };
    });
    paths.set(name, list);
  }
  ctx.save();
  ctx.translate(x, y);
  ctx.scale(size / 16, size / 16);
  ctx.lineWidth = 1.4;
  ctx.lineCap = "round";
  ctx.lineJoin = "round";
  ctx.strokeStyle = color;
  ctx.fillStyle = color;
  for (const { path, fill } of list) {
    if (fill) ctx.fill(path);
    ctx.stroke(path);
  }
  ctx.restore();
}

/// Builds the same icon as a plain DOM element, for HTML that is filled in outside Solid (rendered Markdown).
export function iconElement(name: IconName, size = 14): SVGSVGElement {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  const attrs: Record<string, string> = {
    class: "icon",
    viewBox: "0 0 16 16",
    width: String(size),
    height: String(size),
    fill: "none",
    stroke: "currentColor",
    "stroke-width": "1.4",
    "stroke-linecap": "round",
    "stroke-linejoin": "round",
    "aria-hidden": "true",
  };
  for (const [k, v] of Object.entries(attrs)) svg.setAttribute(k, v);
  for (const shape of PATHS[name] as Shape[]) {
    const el = document.createElementNS(ns, "circle" in shape ? "circle" : "path");
    if ("circle" in shape) {
      el.setAttribute("cx", String(shape.circle[0]));
      el.setAttribute("cy", String(shape.circle[1]));
      el.setAttribute("r", String(shape.circle[2]));
    } else el.setAttribute("d", shape.d);
    el.setAttribute("fill", shape.fill ? "currentColor" : "none");
    svg.append(el);
  }
  return svg;
}
