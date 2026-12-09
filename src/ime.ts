// Keys typed while an input method (IME) is composing — Japanese, Chinese, Korean input — belong to the composition:
// Enter commits the candidate, Esc cancels it. They must not also run the app's commands (submit a dialog, close a
// panel, step through results). One guard for every input, rather than a check in each handler.

/// Whether this key press is part of an IME composition. Key code 229 alone isn't taken as one: WebKit sends it for the
/// Enter that ends a Korean syllable, which should still submit.
export const composing = (e: KeyboardEvent) => e.isComposing;

/// Stops composition keys before any of the app's handlers see them. Registered first, in the capture phase, on the
/// window. The browser's own handling — the IME itself — still runs, since nothing is prevented. The code editor is
/// left alone: it follows compositions itself.
export function guardComposition() {
  window.addEventListener(
    "keydown",
    (e) => {
      if (!composing(e)) return;
      const target = e.target instanceof Element ? e.target : null;
      if (target?.closest(".cm-editor")) return;
      e.stopImmediatePropagation();
    },
    true,
  );
}
