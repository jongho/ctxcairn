// Right-click menu. Shows on the spot what can be done to the item (branch, commit, file).

import { createSignal, For, onCleanup, onMount, Show } from "solid-js";

export interface MenuItem {
  label: string;
  run: () => void;
  disabled?: boolean;
  /** Hard to undo. Shown in red. */
  danger?: boolean;
}

export interface MenuRequest {
  x: number;
  y: number;
  /** `null` is a separator. */
  items: (MenuItem | null)[];
}

/** Builds a request to open the menu from a right-click event. The browser's default menu is blocked. */
export function menuAt(event: MouseEvent, items: (MenuItem | null)[]): MenuRequest {
  event.preventDefault();
  event.stopPropagation();
  return { x: event.clientX, y: event.clientY, items };
}

export const copyText = (text: string) => void navigator.clipboard.writeText(text).catch(() => undefined);

export default function ContextMenu(props: { request: MenuRequest; onClose: () => void }) {
  let list!: HTMLUListElement;
  const [position, setPosition] = createSignal({ left: props.request.x, top: props.request.y });

  const buttons = () => [...list.querySelectorAll<HTMLButtonElement>("button:not(:disabled)")];

  onMount(() => {
    // Pull it inward so it doesn't go off the window.
    const box = list.getBoundingClientRect();
    setPosition({
      left: Math.max(4, Math.min(props.request.x, window.innerWidth - box.width - 4)),
      top: Math.max(4, Math.min(props.request.y, window.innerHeight - box.height - 4)),
    });
    buttons()[0]?.focus();
    // Close on a click outside the menu, scrolling, or leaving the window.
    const outside = (e: Event) => !list.contains(e.target as Node) && props.onClose();
    const close = () => props.onClose();
    window.addEventListener("pointerdown", outside, true);
    window.addEventListener("wheel", close, true);
    window.addEventListener("blur", close);
    window.addEventListener("resize", close);
    onCleanup(() => {
      window.removeEventListener("pointerdown", outside, true);
      window.removeEventListener("wheel", close, true);
      window.removeEventListener("blur", close);
      window.removeEventListener("resize", close);
    });
  });

  function onKey(e: KeyboardEvent) {
    const all = buttons();
    const at = all.indexOf(document.activeElement as HTMLButtonElement);
    if (e.key === "Escape") props.onClose();
    else if (e.key === "ArrowDown") all[(at + 1) % all.length]?.focus();
    else if (e.key === "ArrowUp") all[(at - 1 + all.length) % all.length]?.focus();
    else if (e.key === "Home") all[0]?.focus();
    else if (e.key === "End") all[all.length - 1]?.focus();
    else if (e.key !== "Tab") return;
    e.preventDefault();
    e.stopPropagation();
  }

  return (
    <ul
      class="menu"
      role="menu"
      ref={list}
      style={{ left: `${position().left}px`, top: `${position().top}px` }}
      onKeyDown={onKey}
      onContextMenu={(e) => e.preventDefault()}
    >
      <For each={props.request.items}>
        {(item) => (
          <Show when={item} fallback={<li class="menu-line" role="separator" />}>
            {(it) => (
              <li role="none">
                <button
                  role="menuitem"
                  classList={{ "danger-text": !!it().danger }}
                  disabled={it().disabled}
                  onClick={() => {
                    // Closing drops the request. Capture what to do first.
                    const run = it().run;
                    props.onClose();
                    run();
                  }}
                >
                  {it().label}
                </button>
              </li>
            )}
          </Show>
        )}
      </For>
    </ul>
  );
}
