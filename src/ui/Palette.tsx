// Command palette (Ctrl/Cmd+K). The framework that makes every action on screen doable from the keyboard.

import { createMemo, createSignal, For, onMount, Show } from "solid-js";
import { type MessageKey, t } from "../i18n";
import Icon, { type IconName } from "./Icon";

export interface Command {
  title: MessageKey;
  /** Icon identifying the action. */
  icon?: IconName;
  run: () => void;
}

export default function Palette(props: { commands: Command[]; onClose: () => void }) {
  const [query, setQuery] = createSignal("");
  const [at, setAt] = createSignal(0);
  let input!: HTMLInputElement;
  onMount(() => input.focus());

  const found = createMemo(() => {
    const q = query().trim().toLowerCase();
    return props.commands.filter((c) => t(c.title).toLowerCase().includes(q));
  });

  function run(command: Command | undefined) {
    props.onClose();
    command?.run();
  }

  return (
    <div class="overlay" onClick={props.onClose}>
      <div class="palette" role="dialog" aria-label={t("app.palette")} onClick={(e) => e.stopPropagation()}>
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
            if (e.key === "Escape") props.onClose();
            else if (e.key === "Enter") run(found()[at()]);
            else if (e.key === "ArrowDown") setAt((i) => Math.min(found().length - 1, i + 1));
            else if (e.key === "ArrowUp") setAt((i) => Math.max(0, i - 1));
            else return;
            e.preventDefault();
          }}
        />
        <ul>
          <For each={found()}>
            {(command, i) => (
              <li classList={{ on: i() === at() }} onMouseEnter={() => setAt(i())} onClick={() => run(command)}>
                <span class="palette-icon">
                  <Show when={command.icon}>{(name) => <Icon name={name()} />}</Show>
                </span>
                {t(command.title)}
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
