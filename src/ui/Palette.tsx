// Command palette (Ctrl/Cmd+K). The framework that makes every action on screen doable from the keyboard.

import { fold } from "../fold";
import { createMemo, createSignal, For, onMount, Show } from "solid-js";
import { type MessageKey, t } from "../i18n";
import Icon, { type IconName } from "./Icon";
import { followCursor } from "./followCursor";
import { modal } from "./dialogFocus";
import { composing } from "../ime";
import { keyOf, type ShortcutId } from "../shortcuts";

export interface Command {
  title: MessageKey;
  /** Icon identifying the action. */
  icon?: IconName;
  /** Its keyboard shortcut, shown beside it. */
  key?: ShortcutId;
  run: () => void;
}

export default function Palette(props: { commands: Command[]; onClose: () => void }) {
  const [query, setQuery] = createSignal("");
  const [at, setAt] = createSignal(0);
  let list: HTMLUListElement | undefined;
  followCursor(at, () => list);
  let input!: HTMLInputElement;
  onMount(() => input.focus());

  const found = createMemo(() => {
    const q = fold(query().trim());
    // Exact names first, then names starting with the query, then the rest — so Enter on a full name runs that
    // command, not a longer one that only contains it ("Show Changes" vs. "Show Changes: Inline ↔ Side by Side").
    const rank = (title: string) => (title === q ? 0 : title.startsWith(q) ? 1 : 2);
    return props.commands
      .map((c, i) => ({ c, i, title: fold(t(c.title)) }))
      .filter((x) => x.title.includes(q))
      .sort((a, b) => rank(a.title) - rank(b.title) || a.i - b.i)
      .map((x) => x.c);
  });

  function run(command: Command | undefined) {
    if (!command) return;
    props.onClose();
    command.run();
  }

  return (
    <div class="overlay" onClick={props.onClose}>
      <div
        ref={modal}
        class="palette"
        role="dialog"
        aria-label={t("app.palette")}
        onClick={(e) => e.stopPropagation()}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.preventDefault();
            e.stopPropagation();
            props.onClose();
          }
        }}
      >
        <input
          ref={input}
          type="text"
          placeholder={t("cmd.placeholder")}
          value={query()}
          onInput={(e) => {
            setQuery(e.currentTarget.value);
            setAt(0);
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter" && !composing(e)) run(found()[at()]);
            else if (e.key === "ArrowDown") setAt((i) => Math.max(0, Math.min(found().length - 1, i + 1)));
            else if (e.key === "ArrowUp") setAt((i) => Math.max(0, i - 1));
            else return;
            e.preventDefault();
          }}
        />
        <ul ref={list}>
          <For each={found()}>
            {(command, i) => (
              <li classList={{ on: i() === at() }} onMouseEnter={() => setAt(i())} onClick={() => run(command)}>
                <span class="palette-icon">
                  <Show when={command.icon}>{(name) => <Icon name={name()} />}</Show>
                </span>
                <span class="palette-title">{t(command.title)}</span>
                <Show when={command.key}>{(id) => <kbd>{keyOf(id())}</kbd>}</Show>
              </li>
            )}
          </For>
          <Show when={found().length === 0}>
            <li class="dim">{t("cmd.none")}</li>
          </Show>
        </ul>
      </div>
    </div>
  );
}
