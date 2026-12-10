// Before doing something irreversible, shows what will change and asks for confirmation.

import { For, type JSX, Show } from "solid-js";
import { t } from "../i18n";
import { modal } from "./dialogFocus";

export interface ConfirmRequest {
  title: string;
  body: string;
  /** List of affected items. Only the first part is shown if long. */
  items?: string[];
  note?: string;
  /** Text of the action button. Defaults to "Discard". */
  ok?: string;
  /** The second choice when choosing between two. */
  alt?: { label: string; run: () => void };
  /** Not irreversible. The action button isn't red. */
  safe?: boolean;
  /** Informational dialog with a single dismiss button (no Cancel beside it). */
  single?: boolean;
  run: () => void;
}

export default function Confirm(props: { request: ConfirmRequest; onClose: () => void }): JSX.Element {
  const shown = () => (props.request.items ?? []).slice(0, 12);
  return (
    <div class="overlay" onClick={props.onClose}>
      <div
        ref={modal}
        class="dialog"
        role="alertdialog"
        aria-label={props.request.title}
        onClick={(e) => e.stopPropagation()}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.preventDefault();
            e.stopPropagation();
            props.onClose();
          }
        }}
      >
        <h2>{props.request.title}</h2>
        <p class="confirm-body">{props.request.body}</p>
        <Show when={shown().length > 0}>
          <ul class="confirm-list">
            <For each={shown()}>{(item) => <li>{item}</li>}</For>
            <Show when={(props.request.items?.length ?? 0) > shown().length}>
              <li class="dim">… +{(props.request.items?.length ?? 0) - shown().length}</li>
            </Show>
          </ul>
        </Show>
        <Show when={props.request.note}>
          <p class="notice warn">{props.request.note}</p>
        </Show>
        <div class="row end">
          <Show when={!props.request.single}>
            <button type="button" class="secondary" onClick={props.onClose}>
              {t("confirm.cancel")}
            </button>
          </Show>
          <Show when={props.request.alt}>
            {(alt) => (
              <button
                class="secondary"
                onClick={() => {
                  const run = alt().run;
                  props.onClose();
                  run();
                }}
              >
                {alt().label}
              </button>
            )}
          </Show>
          <button
            classList={{ danger: !props.request.safe }}
            onClick={() => {
              // Closing the dialog drops the request. Capture what to do first, then close.
              const run = props.request.run;
              props.onClose();
              run();
            }}
          >
            {props.request.ok ?? t("confirm.ok")}
          </button>
        </div>
      </div>
    </div>
  );
}
