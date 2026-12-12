// Keyboard focus for modal dialogs.

import { onCleanup } from "solid-js";

const FOCUSABLE = [
  "a[href]",
  "button:not([disabled])",
  "input:not([disabled]):not([type=hidden])",
  "select:not([disabled])",
  "textarea:not([disabled])",
  "[contenteditable=''], [contenteditable='true']",
  "[tabindex]:not([tabindex='-1'])",
].join(", ");

/** What Tab can reach inside `el`, in order: enabled and shown. */
function focusables(el: HTMLElement): HTMLElement[] {
  // `tabindex="-1"` takes focus from code or a click but is out of the Tab order, as the browser's own Tab treats it.
  return [...el.querySelectorAll<HTMLElement>(FOCUSABLE)].filter(
    (x) => x.getClientRects().length > 0 && !x.closest("[inert]") && x.getAttribute("tabindex") !== "-1",
  );
}

/**
 * Open modal dialogs, oldest first. The last one that is shown keeps the keyboard. A dialog can stay open but hidden:
 * the Edit mode pane is hidden, not removed, while Git mode is shown, and so are the dialogs open in it.
 */
const open: HTMLElement[] = [];

/** The dialog on top among those that are shown. */
function shownTop(): HTMLElement | undefined {
  for (let i = open.length - 1; i >= 0; i--) if (open[i].getClientRects().length > 0) return open[i];
  return undefined;
}

/** Whether any modal dialog is currently visible on screen. */
export function hasVisibleModal(): boolean {
  return !!shownTop();
}

/// A press on a dialog's backdrop that doesn't close it (a sign-in prompt, a dialog busy) would leave focus on the page,
/// where Escape and the dialog's other keys no longer reach it. The press still clicks; only the focus stays.
function onDown(e: MouseEvent) {
  const el = shownTop();
  const target = e.target;
  if (el && target instanceof Element && !el.contains(target) && (target.classList.contains("overlay") || target.classList.contains("popover-backdrop"))) {
    e.preventDefault();
  }
}

function onKey(e: KeyboardEvent) {
  const el = shownTop();
  if (!el || e.key !== "Tab" || e.defaultPrevented || e.ctrlKey || e.altKey || e.metaKey) return;
  const list = focusables(el);
  const at = document.activeElement;
  const first = list[0];
  const last = list[list.length - 1];
  let to: HTMLElement | undefined;
  if (!first) to = el;
  else if (!at || !el.contains(at)) to = e.shiftKey ? last : first;
  else {
    // By position, so focus on something out of the Tab order (the dialog box after a click, a list row) moves on
    // from where it is. Past either end it goes round.
    const after = (x: HTMLElement) => !!(at.compareDocumentPosition(x) & Node.DOCUMENT_POSITION_FOLLOWING) && !at.contains(x);
    to = e.shiftKey ? ([...list].reverse().find((x) => x !== at && !after(x) && !x.contains(at)) ?? last) : (list.find((x) => x !== at && after(x)) ?? first);
  }
  e.preventDefault();
  if (to === el && !el.hasAttribute("tabindex")) el.tabIndex = -1;
  to.focus();
}

/**
 * Makes `el` a modal dialog for the keyboard, as a `ref`:
 * - As it opens, the keyboard moves into it, unless something in it already has focus (a field focusing itself).
 *   Otherwise focus stays on the button behind that opened it, and Space or Enter would press that button again under
 *   the dialog. The element marked `data-autofocus` takes focus — in a confirmation, Cancel for an irreversible action
 *   and the action button for a safe one. Without one the dialog box itself does, not its first button, which could be
 *   the action asked about.
 * - Tab and Shift+Tab go round inside it instead of on to the screen behind, where a hidden button could be pressed.
 * - When it closes, focus goes back to what had it before it opened — usually the button that opened it — unless the
 *   dialog's own action moved focus somewhere on purpose.
 * Must be called while the component renders (a `ref` is), as it registers the cleanup.
 */
export function modal(el: HTMLElement) {
  el.setAttribute("aria-modal", "true");
  // Keep clicks on empty space inside the dialog from dropping focus to the page so its own keys (e.g. Escape) still reach it.
  if (!el.hasAttribute("tabindex")) el.tabIndex = -1;
  // Taken now, before the dialog is in the document and anything in it takes focus.
  const active = document.activeElement;
  const opener = active instanceof HTMLElement && active !== document.body ? active : undefined;
  if (open.length === 0) {
    document.addEventListener("keydown", onKey);
    document.addEventListener("mousedown", onDown, true);
  }
  open.push(el);
  queueMicrotask(() => {
    if (el.contains(document.activeElement)) return;
    const preferred = [...el.querySelectorAll<HTMLElement>("[data-autofocus]")].find((x) => x.getClientRects().length > 0 && !x.matches(":disabled"));
    (preferred ?? el).focus({ preventScroll: true });
  });
  onCleanup(() => {
    const i = open.indexOf(el);
    if (i >= 0) open.splice(i, 1);
    if (open.length === 0) {
      document.removeEventListener("keydown", onKey);
      document.removeEventListener("mousedown", onDown, true);
    }
    // After the dialog has left the document focus sits on the body, unless the action put it somewhere.
    queueMicrotask(() => {
      const now = document.activeElement;
      const lost = !now || now === document.body || el.contains(now);
      if (!lost) return;
      if (opener?.isConnected && !opener.closest("[inert]")) opener.focus({ preventScroll: true });
      // What opened it is gone or disabled (a menu item, or a button now busy): the dialog underneath takes focus back.
      if (!opener || document.activeElement !== opener) shownTop()?.focus({ preventScroll: true });
    });
  });
}
