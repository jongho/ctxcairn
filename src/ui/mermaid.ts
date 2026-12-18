// Mermaid diagrams in the Markdown view: a ```mermaid code block is drawn as a diagram, with its code a click away.
// The library is part of the app (nothing comes from the internet) and loads only when a document has a diagram.

import { t } from "../i18n";

type Mermaid = typeof import("mermaid").default;
type Drawn = { svg: string; id: string } | { error: string };
/** What a diagram is drawn in: Mermaid's theme name and, for a Markdown color theme, its colors. */
type Theme = NonNullable<import("mermaid").MermaidConfig["theme"]>;
type Look = { theme: Theme; themeVariables?: Record<string, string | boolean> };
/** Mermaid's theme for each diagram style, light and dark. */
const STYLES: Record<string, [Theme, Theme]> = {
  default: ["default", "dark"],
  classic: ["classic", "classic-dark"],
  neo: ["neo", "neo-dark"],
  redux: ["redux", "redux-dark"],
};

let loading: Promise<Mermaid> | undefined;
/** Diagrams drawn already, by look and text: the preview redraws on every keystroke. */
const drawn = new Map<string, Drawn>();
const MAX_DRAWN = 100;
/** One diagram at a time: drawing measures text in the page. */
let queue: Promise<unknown> = Promise.resolve();
let next = 0;

function load(): Promise<Mermaid> {
  loading ??= import("mermaid").then((m) => {
    // `stricter`: no scripts or click handlers in diagrams, and no images from the internet (they would be fetched).
    m.default.initialize({ startOnLoad: false, securityLevel: "stricter" });
    return m.default;
  });
  return loading;
}

/** An id that is never the start of another (`…-1-` isn't the start of `…-12-`): every id in a drawing begins with it. */
const freshId = () => `ctxcairn-mmd-${next++}-`;

/** A CSS color as `#rrggbb`, whatever form it is computed in (`color-mix()` comes back as `color(srgb …)`). */
let canvas: CanvasRenderingContext2D | null | undefined;
function hex(color: string): string | undefined {
  canvas ??= Object.assign(document.createElement("canvas"), { width: 1, height: 1 }).getContext("2d", { willReadFrequently: true });
  if (!canvas || !color) return undefined;
  canvas.clearRect(0, 0, 1, 1);
  canvas.fillStyle = "#000";
  canvas.fillStyle = color;
  canvas.fillRect(0, 0, 1, 1);
  const [r, g, b] = canvas.getImageData(0, 0, 1, 1).data;
  return `#${[r, g, b].map((v) => v.toString(16).padStart(2, "0")).join("")}`;
}

/** The look for diagrams inside `body` (a `.md-body`): light or dark, in the Markdown color theme if one is chosen. */
function lookOf(body: Element | null): Look {
  const dark = getComputedStyle(document.documentElement).colorScheme.includes("dark");
  const chosen = document.documentElement.dataset.mdDiagrams;
  if (chosen && Object.prototype.hasOwnProperty.call(STYLES, chosen)) return { theme: STYLES[chosen][dark ? 1 : 0] };
  if (!body || !document.documentElement.dataset.mdColors) return { theme: dark ? "dark" : "default" };
  // The theme's colors are custom properties mixed in CSS: read them through an element that uses them.
  const probe = document.createElement("span");
  probe.style.display = "none";
  body.append(probe);
  const color = (v: string) => {
    probe.style.color = `var(${v})`;
    return hex(getComputedStyle(probe).color);
  };
  const [fg, bg, line, head, zebra, accent] = ["--fg", "--bg", "--mdc-line", "--mdc-head-bg", "--mdc-zebra", "--mdc-text"].map(color);
  probe.remove();
  if (!fg || !bg || !line || !head || !accent) return { theme: dark ? "dark" : "default" };
  return {
    theme: "base",
    themeVariables: {
      darkMode: dark,
      background: bg,
      primaryColor: head,
      primaryBorderColor: line,
      primaryTextColor: fg,
      secondaryColor: zebra ?? head,
      tertiaryColor: zebra ?? bg,
      lineColor: accent,
      textColor: fg,
    },
  };
}

/** Draws `text`, unless `wanted` says the block has gone by the time its turn comes (then undefined). */
async function draw(text: string, look: Look, wanted: () => boolean): Promise<Drawn | undefined> {
  const key = `${JSON.stringify(look)}\n${text}`;
  const known = drawn.get(key);
  if (known) return known;
  const mermaid = await load();
  const run = queue.then(async (): Promise<Drawn | undefined> => {
    if (!wanted()) return undefined;
    const id = freshId();
    try {
      const out = await mermaid.render(id, text, { config: look });
      return { svg: out.svg, id };
    } catch (e) {
      return { error: e instanceof Error ? e.message : String(e) };
    }
  });
  queue = run;
  const result = await run;
  if (!result) return undefined;
  if (drawn.size >= MAX_DRAWN) drawn.delete(drawn.keys().next().value as string);
  drawn.set(key, result);
  return result;
}

/** The drawing's svg with its own ids: the same drawing shown twice must not share ids, or one's arrowheads (found by
 *  id) go missing while the other is hidden. */
function svgOf(result: { svg: string; id: string }): string {
  return result.svg.split(result.id).join(freshId());
}

function isDiagramBlock(wrap: Element) {
  return wrap.querySelector("pre.md-code")?.getAttribute("data-lang")?.toLowerCase() === "mermaid";
}

/** The diagrams of a box as it was before new HTML went in: shown again in the same places until redrawn, so what is
 *  below doesn't jump while a diagram is being edited. */
export type Kept = { figure: HTMLElement; code: boolean }[];

export function keepDiagrams(box: HTMLElement): Kept {
  const kept: Kept = [];
  for (const wrap of box.querySelectorAll<HTMLElement>(".md-code-box")) {
    if (!isDiagramBlock(wrap)) continue;
    const figure = wrap.querySelector<HTMLElement>(":scope > .md-mermaid");
    if (figure) kept.push({ figure, code: wrap.classList.contains("show-code") });
  }
  return kept;
}

function showAsDiagram(wrap: HTMLElement, figure: HTMLElement, code: boolean) {
  wrap.classList.add("md-diagram");
  wrap.classList.toggle("show-code", code);
  wrap.prepend(figure);
  const toggle = document.createElement("button");
  toggle.type = "button";
  toggle.className = "md-code-toggle secondary small-button";
  toggle.textContent = t(code ? "edit.showDiagram" : "edit.showCode");
  wrap.append(toggle);
}

/**
 * Draws the ```mermaid blocks in `box` (each already wrapped with its copy button in `.md-code-box`). The code stays
 * in the page, hidden, so copying and the "Show code" button keep working. A block that doesn't parse stays as code,
 * with the reason below it. `kept` (from {@link keepDiagrams} before the new HTML) fills the places at once. `done`
 * runs each time something changed.
 */
export async function drawDiagrams(box: HTMLElement, kept: Kept, done: () => void) {
  const blocks = [...box.querySelectorAll<HTMLElement>(".md-code-box")].filter(isDiagramBlock);
  // At once, before anything is painted: the earlier drawings where they were.
  blocks.forEach((wrap, i) => {
    if (kept[i]) showAsDiagram(wrap, kept[i].figure, kept[i].code);
  });
  const look = lookOf(box);
  lastLook = signature();
  for (const wrap of blocks) {
    const text = wrap.querySelector("pre.md-code code")?.textContent ?? "";
    if (!text.trim()) continue;
    const result = await draw(text, look, () => wrap.isConnected);
    // Replaced meanwhile (the document was edited or another file opened).
    if (!result || !wrap.isConnected) continue;
    let figure = wrap.querySelector<HTMLElement>(":scope > .md-mermaid");
    wrap.querySelector(":scope > .md-mermaid-error")?.remove();
    if ("svg" in result) {
      if (!figure) {
        figure = document.createElement("div");
        figure.className = "md-mermaid";
        figure.setAttribute("role", "img");
        figure.setAttribute("aria-label", t("edit.diagram"));
        showAsDiagram(wrap, figure, false);
      }
      figure.innerHTML = svgOf(result);
    } else {
      // While a diagram is being edited, a half-typed line doesn't parse: the last drawing stays, marked out of date,
      // so the page doesn't jump between drawing and code at each keystroke. Otherwise the code shows.
      const error = document.createElement("p");
      error.className = "md-mermaid-error";
      const message = result.error.split("\n")[0];
      error.textContent = figure ? t("edit.diagramStale", { message }) : t("edit.diagramError", { message });
      wrap.append(error);
    }
    done();
  }
}

/** The "Show code" / "Show diagram" button of a drawn diagram was pressed. */
export function toggleDiagramCode(button: HTMLButtonElement) {
  const wrap = button.closest(".md-code-box");
  if (!wrap) return;
  const showing = wrap.classList.toggle("show-code");
  button.textContent = t(showing ? "edit.showDiagram" : "edit.showCode");
}

/** Text that find-in-page should pass over: the drawings themselves (labels and styles inside an svg can't hold a
 *  highlight) and a diagram's code while the diagram is shown instead. */
export function hiddenFromFind(node: Node): boolean {
  const el = node.parentElement;
  return !!el?.closest(".md-mermaid, .md-code-box.md-diagram:not(.show-code) > pre, .md-code-toggle");
}

/** Redraws the diagrams on screen in the colors now shown: light or dark, or another Markdown color theme. */
async function redraw() {
  for (const wrap of document.querySelectorAll<HTMLElement>(".md-code-box.md-diagram")) {
    const figure = wrap.querySelector<HTMLElement>(":scope > .md-mermaid");
    const text = wrap.querySelector("pre.md-code code")?.textContent ?? "";
    if (!figure || !text.trim()) continue;
    const result = await draw(text, lookOf(wrap.closest(".md-body")), () => wrap.isConnected);
    if (result && "svg" in result && figure.isConnected) figure.innerHTML = svgOf(result);
  }
}

/** What the colors of the diagrams on screen depend on, when they were drawn. */
let lastLook: string | undefined;
function signature() {
  return `${getComputedStyle(document.documentElement).colorScheme}|${document.documentElement.dataset.mdColors ?? ""}|${document.documentElement.dataset.mdDiagrams ?? ""}`;
}
function lookMaybeChanged() {
  if (!loading) return;
  const now = signature();
  if (now === lastLook) return;
  lastLook = now;
  void redraw();
}
new MutationObserver(lookMaybeChanged).observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme", "data-md-colors", "data-md-diagrams"] });
window.matchMedia("(prefers-color-scheme: dark)").addEventListener("change", lookMaybeChanged);
