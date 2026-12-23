// Find in a rendered document. It is HTML, not an editor, so CodeMirror's find box can't be used: this one has the same
// look and keys. Matches are marked by wrapping text pieces in <mark> — the document HTML is sanitized by the core, so
// only text pieces are handled.

import { createSignal, Show } from "solid-js";
import { findFolded } from "../fold";
import { t } from "../i18n";
import { composing } from "../ime";
import { hiddenFromFind } from "./mermaid";

/// `box` is the rendered document while it is on screen. Call `run(false)` after its content changes.
export function createDocFind(box: () => HTMLElement | undefined) {
  const [mdFindOpen, setMdFindOpen] = createSignal(false);
  const [mdQuery, setMdQuery] = createSignal("");
  const [mdCase, setMdCase] = createSignal(false);
  const [mdCount, setMdCount] = createSignal(0);
  const [mdAt, setMdAt] = createSignal(0);
  let mdFindBox: HTMLInputElement | undefined;

  function clearMdMarks() {
    const root = box();
    if (!root) return;
    for (const mark of [...root.querySelectorAll("mark.md-hit")]) {
      const parent = mark.parentNode;
      if (!parent) continue;
      parent.replaceChild(document.createTextNode(mark.textContent ?? ""), mark);
      parent.normalize();
    }
  }

  function runMdFind(reset = true) {
    clearMdMarks();
    const query = mdQuery();
    const root = box();
    if (!root || !query) return void (setMdCount(0), setMdAt(0));
    // Without "match case", the same folding as everywhere else (accents, `ß`, full width). Ranges are found in the
    // text itself, never in a lowercased copy whose length can differ (`İ`).
    const nextHit = (text: string, from: number): [number, number] | undefined => {
      if (mdCase()) {
        const at = text.indexOf(query, from);
        return at >= 0 ? [at, at + query.length] : undefined;
      }
      const hit = findFolded(text.slice(from), query);
      return hit && [hit[0] + from, hit[1] + from];
    };
    // Not inside a drawn diagram, nor the code it stands for (see `hiddenFromFind`).
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT, {
      acceptNode: (node) => (hiddenFromFind(node) ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_ACCEPT),
    });
    const nodes: Text[] = [];
    while (walker.nextNode()) nodes.push(walker.currentNode as Text);
    let count = 0;
    for (const node of nodes) {
      const text = node.data;
      let from = 0;
      let hit = nextHit(text, from);
      if (!hit) continue;
      const pieces = document.createDocumentFragment();
      while (hit && hit[1] > hit[0]) {
        pieces.append(text.slice(from, hit[0]));
        const mark = document.createElement("mark");
        mark.className = "md-hit";
        mark.textContent = text.slice(hit[0], hit[1]);
        pieces.append(mark);
        count++;
        from = hit[1];
        hit = nextHit(text, from);
      }
      pieces.append(text.slice(from));
      node.replaceWith(pieces);
    }
    setMdCount(count);
    const next = reset ? 0 : Math.min(mdAt(), Math.max(0, count - 1));
    setMdAt(next);
    showMdHit(next);
  }

  function showMdHit(index: number) {
    const root = box();
    if (!root) return;
    const marks = [...root.querySelectorAll<HTMLElement>("mark.md-hit")];
    marks.forEach((m, i) => m.classList.toggle("current", i === index));
    marks[index]?.scrollIntoView({ block: "center" });
  }

  function moveMd(delta: number) {
    const count = mdCount();
    if (count === 0) return;
    const next = (mdAt() + delta + count) % count;
    setMdAt(next);
    showMdHit(next);
  }

  function openMdFind() {
    setMdFindOpen(true);
    queueMicrotask(() => {
      mdFindBox?.focus();
      mdFindBox?.select();
      if (mdQuery()) runMdFind(false);
    });
  }

  function closeMdFind() {
    clearMdMarks();
    setMdFindOpen(false);
  }

  const Bar = () => (
    <Show when={mdFindOpen()}>
      <div
        class="view-find"
        role="search"
        onKeyDown={(e) => {
          if (e.key === "Escape" && !composing(e) && e.target !== mdFindBox) {
            e.preventDefault();
            e.stopPropagation();
            closeMdFind();
          }
        }}
      >
        <input
          ref={mdFindBox}
          type="text"
          placeholder={t("viewFind.placeholder")}
          value={mdQuery()}
          onInput={(e) => (setMdQuery(e.currentTarget.value), runMdFind())}
          onKeyDown={(e) => {
            if (e.key === "Enter" && !composing(e)) moveMd(e.shiftKey ? -1 : 1);
            else if (e.key === "Escape") closeMdFind();
            else return;
            e.preventDefault();
            e.stopPropagation();
          }}
          spellcheck={false}
        />
        <span class="dim view-find-count">{mdQuery() ? (mdCount() ? `${mdAt() + 1} / ${mdCount()}` : t("search.none")) : ""}</span>
        <button type="button" disabled={mdCount() === 0} onClick={() => moveMd(1)}>
          {t("viewFind.next")}
        </button>
        <button type="button" disabled={mdCount() === 0} onClick={() => moveMd(-1)}>
          {t("viewFind.prev")}
        </button>
        <label>
          <input type="checkbox" checked={mdCase()} onChange={(e) => (setMdCase(e.currentTarget.checked), runMdFind())} />
          {t("viewFind.case")}
        </label>
        <button type="button" class="view-find-close" title={t("settings.close")} aria-label={t("settings.close")} onClick={closeMdFind}>
          ×
        </button>
      </div>
    </Show>
  );

  return { isOpen: mdFindOpen, open: openMdFind, close: closeMdFind, run: runMdFind, Bar };
}
