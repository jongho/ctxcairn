// Mermaid diagrams in the Markdown view: a ```mermaid code block is drawn as a diagram, with its code a click away.
// The library is part of the app (nothing comes from the internet) and loads only when a document has a diagram.

import { t } from "../i18n";

type Mermaid = typeof import("mermaid").default;

let loading: Promise<Mermaid> | undefined;
/** Diagrams drawn already, by theme and text: the preview redraws on every keystroke. */
const drawn = new Map<string, { svg: string } | { error: string }>();
const MAX_DRAWN = 200;
/** One diagram at a time: drawing measures text in the page. */
let queue: Promise<unknown> = Promise.resolve();
let next = 0;
/** The colors the diagrams on screen were drawn in. */
let wasDark: boolean | undefined;

function load(): Promise<Mermaid> {
  loading ??= import("mermaid").then((m) => {
    // `stricter`: no scripts or click handlers in diagrams, and no images from the internet (they would be fetched).
    m.default.initialize({ startOnLoad: false, securityLevel: "stricter" });
    return m.default;
  });
  return loading;
}

/** Whether the app is showing dark colors (set in settings, or following the system). */
function dark(): boolean {
  return getComputedStyle(document.documentElement).colorScheme.includes("dark");
}

async function draw(text: string): Promise<{ svg: string } | { error: string }> {
  wasDark = dark();
  const theme = wasDark ? "dark" : "default";
  const key = `${theme}\n${text}`;
  const known = drawn.get(key);
  if (known) return known;
  const mermaid = await load();
  const run = queue.then(async () => {
    try {
      const out = await mermaid.render(`ctxcairn-mermaid-${next++}`, text, { config: { theme } });
      return { svg: out.svg };
    } catch (e) {
      return { error: e instanceof Error ? e.message : String(e) };
    }
  });
  queue = run;
  const result = await run;
  if (drawn.size >= MAX_DRAWN) drawn.delete(drawn.keys().next().value as string);
  drawn.set(key, result);
  return result;
}

/**
 * Draws the ```mermaid blocks in `box` (each already wrapped with its copy button in `.md-code-box`). The code stays
 * in the page, hidden, so copying and the "Show code" button keep working. A block that doesn't parse stays as code,
 * with the reason below it. `done` runs once something changed height.
 */
export async function drawDiagrams(box: HTMLElement, done: () => void) {
  const blocks = [...box.querySelectorAll<HTMLElement>(".md-code-box")].filter(
    (wrap) => wrap.querySelector("pre.md-code")?.getAttribute("data-lang")?.toLowerCase() === "mermaid",
  );
  for (const wrap of blocks) {
    const text = wrap.querySelector("pre.md-code code")?.textContent ?? "";
    if (!text.trim()) continue;
    const result = await draw(text);
    // Replaced meanwhile (the document was edited or another file opened).
    if (!wrap.isConnected) continue;
    if ("svg" in result) {
      const figure = document.createElement("div");
      figure.className = "md-mermaid";
      figure.setAttribute("role", "img");
      figure.setAttribute("aria-label", t("edit.diagram"));
      figure.innerHTML = result.svg;
      wrap.classList.add("md-diagram");
      wrap.prepend(figure);
      const toggle = document.createElement("button");
      toggle.type = "button";
      toggle.className = "md-code-toggle secondary small-button";
      toggle.textContent = t("edit.showCode");
      wrap.append(toggle);
    } else {
      const error = document.createElement("p");
      error.className = "md-mermaid-error";
      error.textContent = t("edit.diagramError", { message: result.error.split("\n")[0] });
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

/** Redraws the diagrams on screen in the colors now shown, when the app switches between light and dark. */
async function redraw() {
  for (const wrap of document.querySelectorAll<HTMLElement>(".md-code-box.md-diagram")) {
    const figure = wrap.querySelector<HTMLElement>(".md-mermaid");
    const text = wrap.querySelector("pre.md-code code")?.textContent ?? "";
    if (!figure || !text.trim()) continue;
    const result = await draw(text);
    if ("svg" in result && figure.isConnected) figure.innerHTML = result.svg;
  }
}

function themeMaybeChanged() {
  if (!loading) return;
  const now = dark();
  if (now === wasDark) return;
  wasDark = now;
  void redraw();
}
new MutationObserver(themeMaybeChanged).observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme"] });
window.matchMedia("(prefers-color-scheme: dark)").addEventListener("change", themeMaybeChanged);
