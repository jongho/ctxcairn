// Shortcut hints. Holding Ctrl (⌘ on Mac) by itself for half a second shows each visible button's shortcut as a small
// badge on it, and lists the shortcuts that have no button in a corner. Letting go hides them; so does pressing any
// other key, clicking, or leaving the window, so Ctrl used as part of a shortcut or Ctrl+click never shows them.
// Buttons opt in with `shortcutAttrs()` (`data-shortcut`). While a dialog is open, only its buttons get badges.

import { createSignal, For, onCleanup, onMount, Show } from "solid-js";
import { t } from "../i18n";
import { settings } from "../settings";
import { GROUPS, keyText, mac, SHORTCUTS, type ShortcutId } from "../shortcuts";

const HOLD_MS = 500;

interface Badge {
  key: string;
  /** The button's box on screen. */
  left: number;
  right: number;
  top: number;
  bottom: number;
}

/** Shown on screen: not hidden, has a size, and at least partly inside the window. */
function visible(el: HTMLElement) {
  const r = el.getBoundingClientRect();
  if (r.width === 0 || r.height === 0) return false;
  if (r.bottom < 0 || r.right < 0 || r.top > window.innerHeight || r.left > window.innerWidth) return false;
  return el.checkVisibility ? el.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true }) : true;
}

export default function ShortcutHints() {
  const [badges, setBadges] = createSignal<Badge[]>([]);
  const [rest, setRest] = createSignal<ShortcutId[]>([]);
  const [shown, setShown] = createSignal(false);
  let timer = 0;

  const hide = () => {
    window.clearTimeout(timer);
    timer = 0;
    setShown(false);
  };

  // Takes one snapshot of where the buttons are. The hints are gone again as soon as anything happens.
  const show = () => {
    timer = 0;
    const dialogs = [...document.querySelectorAll<HTMLElement>('[role="dialog"], [role="alertdialog"]')].filter(visible);
    const scope: ParentNode = dialogs[dialogs.length - 1] ?? document;
    const found = [...scope.querySelectorAll<HTMLElement>("[data-shortcut]")].filter(visible);
    setBadges(
      found.map((el) => {
        const r = el.getBoundingClientRect();
        return { key: el.dataset.shortcut ?? "", left: r.left, right: r.right, top: r.top, bottom: r.bottom };
      }),
    );
    // In a dialog, the screen behind it doesn't take keys, so the corner list is left out.
    const withButton = new Set(found.map((el) => el.dataset.shortcutId));
    setRest(
      dialogs.length
        ? []
        : GROUPS.filter((g) => g.group === "general" || g.group === settings.mode)
            .flatMap((g) => g.ids)
            .filter((id) => !withButton.has(id)),
    );
    setShown(true);
    requestAnimationFrame(place);
  };

  // Badges are drawn hidden first, then placed once their size is known: centered under their button, kept inside the
  // window, above the button when there's no room below, and pushed apart where neighbours would overlap.
  let layer: HTMLDivElement | undefined;
  const place = () => {
    if (!layer) return;
    const els = [...layer.querySelectorAll<HTMLElement>(".shortcut-badge")];
    const placed = els.map((el, i) => {
      const b = badges()[i];
      const w = el.offsetWidth;
      const h = el.offsetHeight;
      const left = Math.max(4, Math.min((b.left + b.right) / 2 - w / 2, window.innerWidth - 4 - w));
      const below = b.bottom - 6;
      const top = below + h > window.innerHeight - 2 ? b.top - h + 6 : below;
      return { el, left, top, w, h };
    });
    // Badges at about the same height form a row. In each row, push overlapping badges right, then pull the row back
    // from the right edge, so none is cut off or hidden behind another.
    placed.sort((a, b) => a.top - b.top || a.left - b.left);
    const rows: (typeof placed)[] = [];
    for (const p of placed) {
      const row = rows[rows.length - 1];
      if (row && Math.abs(row[0].top - p.top) < p.h) row.push(p);
      else rows.push([p]);
    }
    for (const row of rows) {
      row.sort((a, b) => a.left - b.left);
      for (let i = 1; i < row.length; i++) row[i].left = Math.max(row[i].left, row[i - 1].left + row[i - 1].w + 2);
      let limit = window.innerWidth - 4;
      for (let i = row.length - 1; i >= 0; i--) {
        row[i].left = Math.min(row[i].left, limit - row[i].w);
        limit = row[i].left - 2;
      }
    }
    for (const p of placed) {
      p.el.style.left = `${Math.max(4, p.left)}px`;
      p.el.style.top = `${p.top}px`;
      p.el.style.visibility = "visible";
    }
  };

  const holdKey = mac ? "Meta" : "Control";
  const onDown = (e: KeyboardEvent) => {
    if (e.key === holdKey && !e.shiftKey && !e.altKey && !(mac ? e.ctrlKey : e.metaKey)) {
      // Holding the key repeats the event. Only the first press starts the timer.
      if (!timer && !shown() && !e.repeat) timer = window.setTimeout(show, HOLD_MS);
      return;
    }
    hide();
  };
  const onUp = (e: KeyboardEvent) => {
    if (e.key === holdKey) hide();
  };

  onMount(() => {
    window.addEventListener("keydown", onDown, true);
    window.addEventListener("keyup", onUp, true);
    window.addEventListener("pointerdown", hide, true);
    window.addEventListener("wheel", hide, true);
    // Keys during an IME composition never reach `onDown` (the composition guard stops them first), so starting one
    // hides the hints too.
    window.addEventListener("compositionstart", hide, true);
    window.addEventListener("blur", hide);
    document.addEventListener("visibilitychange", hide);
  });
  onCleanup(() => {
    hide();
    window.removeEventListener("keydown", onDown, true);
    window.removeEventListener("keyup", onUp, true);
    window.removeEventListener("pointerdown", hide, true);
    window.removeEventListener("wheel", hide, true);
    window.removeEventListener("compositionstart", hide, true);
    window.removeEventListener("blur", hide);
    document.removeEventListener("visibilitychange", hide);
  });

  return (
    <Show when={shown()}>
      <div class="shortcut-hints" aria-hidden="true" ref={layer}>
        <For each={badges()}>
          {(b) => (
            <span class="shortcut-badge">{b.key}</span>
          )}
        </For>
        <Show when={rest().length > 0}>
          <div class="shortcut-rest">
            <For each={rest()}>
              {(id) => (
                <div class="shortcut-row">
                  <span>{t(SHORTCUTS[id].label)}</span>
                  <span class="shortcut-keys">
                    <For each={SHORTCUTS[id].keys}>{(key) => <kbd>{keyText(key)}</kbd>}</For>
                  </span>
                </div>
              )}
            </For>
          </div>
        </Show>
      </div>
    </Show>
  );
}
