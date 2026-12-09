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
  return [...el.querySelectorAll<HTMLElement>(FOCUSABLE)].filter((x) => x.getClientRects().length > 0 && !x.closest("[inert]"));
}

/** Open modal dialogs, oldest first. Only the last one, on top, keeps the keyboard. */
const open: HTMLElement[] = [];

function onKey(e: KeyboardEvent) {
  const el = open[open.length - 1];
  if (!el || e.key !== "Tab" || e.defaultPrevented || e.ctrlKey || e.altKey || e.metaKey) return;
  const list = focusables(el);
  const at = document.activeElement;
  const first = list[0];
  const last = list[list.length - 1];
  let to: HTMLElement | undefined;
  if (!first) to = el;
  else if (!at || !el.contains(at)) to = e.shiftKey ? last : first;
  else if (e.shiftKey && (at === first || at === el)) to = last;
  else if (!e.shiftKey && at === last) to = first;
  if (!to) return;
  e.preventDefault();
  if (to === el && !el.hasAttribute("tabindex")) el.tabIndex = -1;
  to.focus();
}

/**
 * Makes `el` a modal dialog for the keyboard, as a `ref`:
 * - As it opens, the keyboard moves into it, unless something in it already has focus (a field focusing itself).
 *   Otherwise focus stays on the button behind that opened it, and Space or Enter would press that button again under
 *   the dialog. The dialog box itself takes focus, not its first button: in a confirmation that would be the action
 *   asked about.
 * - Tab and Shift+Tab go round inside it instead of on to the screen behind, where a hidden button could be pressed.
 * - When it closes, focus goes back to what had it before it opened — usually the button that opened it — unless the
 *   dialog's own action moved focus somewhere on purpose.
 * Must be called while the component renders (a `ref` is), as it registers the cleanup.
 */
export function modal(el: HTMLElement) {
  el.setAttribute("aria-modal", "true");
  // Taken now, before the dialog is in the document and anything in it takes focus.
  const active = document.activeElement;
  const opener = active instanceof HTMLElement && active !== document.body ? active : undefined;
  if (open.length === 0) document.addEventListener("keydown", onKey);
  open.push(el);
  queueMicrotask(() => {
    if (el.contains(document.activeElement)) return;
    if (!el.hasAttribute("tabindex")) el.tabIndex = -1;
    el.focus({ preventScroll: true });
  });
  onCleanup(() => {
    const i = open.indexOf(el);
    if (i >= 0) open.splice(i, 1);
    if (open.length === 0) document.removeEventListener("keydown", onKey);
    // After the dialog has left the document focus sits on the body, unless the action put it somewhere.
    queueMicrotask(() => {
      const now = document.activeElement;
      const lost = !now || now === document.body || el.contains(now);
      if (lost && opener?.isConnected && !opener.closest("[inert]")) opener.focus({ preventScroll: true });
    });
  });
}

/** The same as [`modal`]; dialogs with no field of their own used it first. */
export const holdFocus = modal;
