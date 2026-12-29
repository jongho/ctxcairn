// Puts a rendered Markdown or HTML document on screen. The core made and sanitized the HTML and turned internet images
// into text; copy buttons, diagrams, and the document's own images are added here. Shared by edit mode, remote browsing,
// and the preview app.

import type { MdRendered } from "../api";
import { resolvePath, safeDecode } from "./fileKinds";
import { addCopyButton } from "./mdCode";
import { drawDiagrams, keepDiagrams } from "./mermaid";

interface Fill {
  /** Reads an image the document names, as a `data:` URL. `path` is from the top of the folder `from` is in. */
  image: (path: string) => Promise<string | null>;
  /** A diagram was drawn. */
  onDiagram?: () => void;
  /** An image was loaded. */
  onImage?: () => void;
}

/// `from` is the document's path: links and images in it are relative to that.
export function fillDocument(box: HTMLDivElement, html: string, from: string, fill: Fill) {
  // The same file again (the preview while typing): its diagrams stay where they were until redrawn.
  const kept = box.dataset.from === from ? keepDiagrams(box) : [];
  box.dataset.from = from;
  box.innerHTML = html;
  for (const link of box.querySelectorAll<HTMLAnchorElement>("a.md-link")) {
    link.setAttribute("role", "link");
    link.tabIndex = 0;
    link.onkeydown = (event) => {
      if (event.key !== "Enter" || event.repeat) return;
      event.preventDefault();
      event.stopPropagation();
      link.click();
    };
  }
  for (const pre of box.querySelectorAll<HTMLPreElement>("pre.md-code")) addCopyButton(pre);
  if (box.querySelector('pre.md-code[data-lang="mermaid" i]')) void drawDiagrams(box, kept, () => fill.onDiagram?.());
  for (const img of box.querySelectorAll<HTMLImageElement>("img.md-image")) {
    const path = resolvePath(from, safeDecode((img.dataset.path ?? "").split("#")[0], decodeURIComponent));
    const missing = () => img.replaceWith(document.createTextNode(`[${img.alt || path || ""}]`));
    if (!path) {
      missing();
      continue;
    }
    void fill.image(path).then((src) => {
      if (!src) return missing();
      img.addEventListener("load", () => fill.onImage?.(), { once: true });
      img.src = src;
    }, missing);
  }
}

/// Reduces a heading so it can be compared with a URL `#anchor` (similar to what GitHub does).
const slug = (text: string) =>
  text
    .trim()
    .toLowerCase()
    .replace(/[^\p{L}\p{N}\s-]/gu, "")
    .replace(/\s+/g, "-");

/// Goes to a spot in the document: a heading's id, or a name made from its text.
export function jumpTo(box: HTMLElement, headings: MdRendered["headings"], fragment: string) {
  const wanted = slug(safeDecode(fragment, decodeURIComponent));
  const id = headings.find((h) => h.id === fragment)?.id ?? headings.find((h) => slug(h.text) === wanted)?.id ?? fragment;
  if (id) box.querySelector(`#${CSS.escape(id)}`)?.scrollIntoView({ block: "start" });
}
