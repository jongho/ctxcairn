// Keeps a keyboard cursor in a scrolling list visible.

import { type Accessor, createEffect, on } from "solid-js";

/**
 * Scrolls the item marked as the cursor (`selector`, inside `box()`) into view whenever `at` changes, so arrow keys
 * past the visible rows don't leave it off-screen. An item already in view doesn't move, so hovering doesn't scroll.
 */
export function followCursor(at: Accessor<number>, box: () => HTMLElement | undefined, selector = ".on") {
  createEffect(
    on(at, () => {
      // After the list has redrawn the mark.
      queueMicrotask(() => box()?.querySelector<HTMLElement>(selector)?.scrollIntoView({ block: "nearest" }));
    }),
  );
}
