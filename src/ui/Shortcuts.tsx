// Keyboard shortcut list. This table is the reference — when adding or changing a shortcut, update this table too.
// Combinations follow conventions of widely used editors and Git tools (command palette, quick open, find in files, sidebar, etc.).

import { For } from "solid-js";
import { type MessageKey, t } from "../i18n";
import { modKey } from "../zoom";

const mac = modKey === "⌘";
// Mac uses symbols, others use words — each OS's notation convention.
const MOD = mac ? "⌘" : "Ctrl+";
const SHIFT = mac ? "⇧" : "Shift+";
const ALT = mac ? "⌥" : "Alt+";
const CTRL = mac ? "⌃" : "Ctrl+";

interface Row {
  keys: string[];
  label: MessageKey;
}

const GROUPS: { title: MessageKey; rows: Row[] }[] = [
  {
    title: "keys.general",
    rows: [
      { keys: [`${MOD}K`, `${MOD}${SHIFT}P`, "F1"], label: "app.palette" },
      { keys: [`${MOD}O`], label: "cmd.open" },
      { keys: [`${MOD},`], label: "cmd.settings" },
      { keys: [`${MOD}${SHIFT}W`], label: "menubar.closeWindow" },
      { keys: [`${MOD}1`], label: "cmd.modeGit" },
      { keys: [`${MOD}2`], label: "cmd.modeEdit" },
      { keys: [`${MOD}B`], label: "cmd.toggleSidebar" },
      { keys: [`${MOD}Z`], label: "cmd.undo" },
      { keys: [`${MOD}${SHIFT}Z`], label: "cmd.redo" },
      { keys: [`${MOD}+`, `${MOD}−`, `${MOD}0`], label: "settings.zoom" },
      { keys: ["Esc"], label: "keys.escape" },
    ],
  },
  {
    title: "keys.git",
    rows: [
      { keys: [`${MOD}F`], label: "cmd.search" },
      { keys: [`${MOD}P`], label: "cmd.open" },
      { keys: [`${CTRL}${SHIFT}G`], label: "cmd.work" },
      { keys: [`${MOD}Enter`], label: "work.commit" },
      { keys: ["↑", "↓", "PageUp", "PageDown", "Home", "End"], label: "keys.graphMove" },
    ],
  },
  {
    title: "keys.edit",
    rows: [
      { keys: [`${MOD}P`], label: "cmd.quickOpen" },
      { keys: [`${MOD}${SHIFT}F`], label: "cmd.findInFiles" },
      { keys: [`${MOD}${SHIFT}E`], label: "keys.explorer" },
      { keys: [`${MOD}S`], label: "edit.save" },
      { keys: [`${MOD}W`], label: "menubar.closeTab" },
      { keys: [`${MOD}F`], label: "keys.findInEditor" },
      { keys: [mac ? `${ALT}${MOD}F` : "Ctrl+H"], label: "keys.replaceInEditor" },
      { keys: [`${MOD}${SHIFT}H`], label: "cmd.replaceInFiles" },
      { keys: [`${ALT}Z`], label: "edit.wrap" },
      { keys: [`${CTRL}Tab`, `${CTRL}${SHIFT}Tab`], label: "keys.cycleTabs" },
      { keys: [`${CTRL}${SHIFT}PageUp`, `${CTRL}${SHIFT}PageDown`], label: "keys.moveTab" },
      { keys: ["↑", "↓", "←", "→", "Enter"], label: "keys.treeMove" },
      { keys: ["F2"], label: "edit.rename" },
      { keys: ["F5"], label: "edit.refreshTree" },
      { keys: [mac ? "⌘⌫" : "Delete"], label: "edit.delete" },
    ],
  },
];

export default function Shortcuts(props: { onClose: () => void }) {
  return (
    <div class="overlay" onClick={props.onClose}>
      <div class="dialog shortcuts" role="dialog" aria-label={t("keys.title")} onClick={(e) => e.stopPropagation()}>
        <h2>{t("keys.title")}</h2>
        <div class="shortcut-groups">
          <For each={GROUPS}>
            {(group) => (
              <section>
                <h3 class="settings-section">{t(group.title)}</h3>
                <For each={group.rows}>
                  {(row) => (
                    <div class="shortcut-row">
                      <span>{t(row.label)}</span>
                      <span class="shortcut-keys">
                        <For each={row.keys}>{(key) => <kbd>{key}</kbd>}</For>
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
