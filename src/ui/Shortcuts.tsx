// Keyboard shortcut list. The shortcuts themselves are defined in `src/shortcuts.ts` — change them there.

import { For } from "solid-js";
import { t } from "../i18n";
import { GROUPS, keyText, SHORTCUTS } from "../shortcuts";
import { modal } from "./dialogFocus";

export default function Shortcuts(props: { onClose: () => void }) {
  return (
    <div class="overlay" onClick={props.onClose}>
      <div ref={modal} class="dialog shortcuts" role="dialog" aria-label={t("keys.title")} onClick={(e) => e.stopPropagation()}>
        <h2>{t("keys.title")}</h2>
        <div class="shortcut-groups">
          <For each={GROUPS}>
            {(group) => (
              <section>
                <h3 class="settings-section">{t(group.title)}</h3>
                <For each={group.ids}>
                  {(id) => (
                    <div class="shortcut-row">
                      <span>{t(SHORTCUTS[id].label)}</span>
                      <span class="shortcut-keys">
                        <For each={SHORTCUTS[id].keys}>{(key) => <kbd>{keyText(key)}</kbd>}</For>
                      </span>
                    </div>
                  )}
                </For>
              </section>
            )}
          </For>
        </div>
        <div class="row end">
          <button type="button" onClick={props.onClose}>
            {t("settings.close")}
          </button>
        </div>
      </div>
    </div>
  );
}
