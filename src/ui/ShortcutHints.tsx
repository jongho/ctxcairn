// Shortcut hints. Holding Ctrl (⌘ on Mac) by itself for half a second shows each visible button's shortcut as a small
// badge on it, and lists the shortcuts that have no button in a corner. Letting go hides them; so does pressing any
// other key, clicking, or leaving the window, so Ctrl used as part of a shortcut or Ctrl+click never shows them.
// Buttons opt in with `shortcutAttrs()` (`data-shortcut`). While a dialog is open, only its buttons get badges.

import { createSignal, For, onCleanup, onMount, Show } from "solid-js";
import { t } from "../i18n";
import { settings } from "../settings";
import { GROUPS, mac, SHORTCUTS, type ShortcutId } from "../shortcuts";

const HOLD_MS = 500;

interface Badge {
  key: string;
  x: number;
  y: number;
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
    const dialogs = [...document.querySelectorAll<HTMLElement>('[role="dialog"]')].filter(visible);
    const scope: ParentNode = dialogs[dialogs.length - 1] ?? document;
    const found = [...scope.querySelectorAll<HTMLElement>("[data-shortcut]")].filter(visible);
    setBadges(
      found.map((el) => {
        const r = el.getBoundingClientRect();
        return { key: el.dataset.shortcut ?? "", x: r.left + r.width / 2, y: r.bottom };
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
    window.addEventListener("blur", hide);
    document.addEventListener("visibilitychange", hide);
  });
  onCleanup(() => {
    hide();
    window.removeEventListener("keydown", onDown, true);
    window.removeEventListener("keyup", onUp, true);
    window.removeEventListener("pointerdown", hide, true);
    window.removeEventListener("wheel", hide, true);
    window.removeEventListener("blur", hide);
    document.removeEventListener("visibilitychange", hide);
  });

  return (
    <Show when={shown()}>
      <div class="shortcut-hints" aria-hidden="true">
        <For each={badges()}>
          {(b) => (
            <span class="shortcut-badge" style={{ left: `${Math.max(4, Math.min(b.x, window.innerWidth - 4))}px`, top: `${Math.min(b.y - 6, window.innerHeight - 22)}px` }}>
              {b.key}
            </span>
          )}
        </For>
        <Show when={rest().length > 0}>
          <div class="shortcut-rest">
            <For each={rest()}>
              {(id) => (
                <div class="shortcut-row">
                  <span>{t(SHORTCUTS[id].label)}</span>
                  <span class="shortcut-keys">
                    <For each={SHORTCUTS[id].keys}>{(key) => <kbd>{key}</kbd>}</For>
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
