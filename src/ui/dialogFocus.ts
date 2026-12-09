// Focus for dialogs that have no field to type in.

/**
 * Moves the keyboard into a dialog as it opens, unless something in it already has focus. Otherwise focus stays on the
 * button behind it that opened it, and Space or Enter would press that button again under the dialog. The dialog box
 * itself takes focus, not its first button: in a confirmation that would be the action asked about.
 */
export function holdFocus(el: HTMLElement) {
  queueMicrotask(() => {
    if (el.contains(document.activeElement)) return;
    if (!el.hasAttribute("tabindex")) el.tabIndex = -1;
    el.focus({ preventScroll: true });
  });
}
