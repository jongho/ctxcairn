// A search box with a clear button inside its right end, shown while there is text — the usual round ×.
// Escape clears it too, unless the box's own `onKeyDown` already handled Escape (a box where Escape leaves for
// somewhere else). The browser's own clear button is hidden, as it looks different on each system.

import { type JSX, Show } from "solid-js";
import { t } from "../i18n";

export default function SearchField(props: {
  value: string;
  onInput: (value: string) => void;
  placeholder?: string;
  /** Classes of the input box (`small`, …). */
  class?: string;
  /** Grows to fill the row, as `grow` does for a bare input. */
  grow?: boolean;
  ref?: (el: HTMLInputElement) => void;
  onKeyDown?: JSX.EventHandler<HTMLInputElement, KeyboardEvent>;
}) {
  let box!: HTMLInputElement;
  const clear = () => {
    props.onInput("");
    box.focus();
  };
  return (
    <div class="search-field" classList={{ grow: props.grow }}>
      <input
        ref={(el) => {
          box = el;
          props.ref?.(el);
        }}
        class={props.class}
        type="search"
        placeholder={props.placeholder}
        value={props.value}
        onInput={(e) => props.onInput(e.currentTarget.value)}
        onKeyDown={(e) => {
          props.onKeyDown?.(e);
          if (e.key === "Escape" && props.value && !e.defaultPrevented) {
            clear();
            e.preventDefault();
            e.stopPropagation();
          }
        }}
      />
      <Show when={props.value}>
        {/* Not a tab stop: Escape does the same from the box. */}
        <button type="button" class="search-clear" tabIndex={-1} title={t("search.clear")} aria-label={t("search.clear")} onClick={clear}>
          <svg viewBox="0 0 10 10" aria-hidden="true">
            <path d="M3 3l4 4M7 3l-4 4" />
          </svg>
        </button>
      </Show>
    </div>
  );
}
