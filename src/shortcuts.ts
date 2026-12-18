// Keyboard shortcuts as people see them: the shortcut list, button tooltips, and the hints shown while Ctrl (⌘) is held.
// The keys are handled in App.tsx (`onKey`) and in the components. When a key changes there, change it here too.
// Combinations follow conventions of widely used editors and Git tools (command palette, quick open, find in files, etc.).

import { type MessageKey, t } from "./i18n";
import { modKey } from "./zoom";

export const mac = modKey === "⌘";
// Mac uses symbols, others use words — each OS's notation convention.
const MOD = mac ? "⌘" : "Ctrl+";
const SHIFT = mac ? "⇧" : "Shift+";
const ALT = mac ? "⌥" : "Alt+";
const CTRL = mac ? "⌃" : "Ctrl+";
/// Stands for a mouse click in a key; shown in the app's language (`keyText`).
const CLICK = "{click}";
// The same keys in `aria-keyshortcuts` notation.
const ARIA_MOD = mac ? "Meta" : "Control";

export interface Shortcut {
  /** Keys as shown, first one first. */
  keys: string[];
  /** The same keys for `aria-keyshortcuts`, in the same order. Only for shortcuts that have a button. */
  aria?: string[];
  label: MessageKey;
}

export type ShortcutGroup = "general" | "git" | "edit";

export const SHORTCUTS = {
  palette: { keys: [`${MOD}K`, `${MOD}${SHIFT}P`, "F1"], aria: [`${ARIA_MOD}+K`, `${ARIA_MOD}+Shift+P`, "F1"], label: "app.palette" },
  openRepo: { keys: [`${MOD}O`], aria: [`${ARIA_MOD}+O`], label: "cmd.open" },
  settings: { keys: [`${MOD},`], aria: [`${ARIA_MOD}+,`], label: "cmd.settings" },
  closeWindow: { keys: [`${MOD}${SHIFT}W`], label: "menubar.closeWindow" },
  modeGit: { keys: [`${MOD}1`], aria: [`${ARIA_MOD}+1`], label: "cmd.modeGit" },
  modeEdit: { keys: [`${MOD}2`], aria: [`${ARIA_MOD}+2`], label: "cmd.modeEdit" },
  sidebar: { keys: [`${MOD}B`], label: "cmd.toggleSidebar" },
  manage: { keys: [`${MOD}${SHIFT}O`], aria: [`${ARIA_MOD}+Shift+O`], label: "manage.openCurrent" },
  repoUp: { keys: [`${MOD}${SHIFT}${mac ? "⌫" : "Backspace"}`], aria: [`${ARIA_MOD}+Shift+Backspace`], label: "tree.up" },
  undo: { keys: [`${MOD}Z`], aria: [`${ARIA_MOD}+Z`], label: "cmd.undo" },
  redo: { keys: [`${MOD}${SHIFT}Z`], aria: [`${ARIA_MOD}+Shift+Z`], label: "cmd.redo" },
  zoom: { keys: [`${MOD}+`, `${MOD}−`, `${MOD}0`], aria: [`${ARIA_MOD}+Plus`, `${ARIA_MOD}+-`, `${ARIA_MOD}+0`], label: "settings.zoom" },
  escape: { keys: ["Esc"], label: "keys.escape" },
  search: { keys: [`${MOD}F`], aria: [`${ARIA_MOD}+F`], label: "cmd.search" },
  gitOpen: { keys: [`${MOD}P`], label: "cmd.open" },
  work: { keys: [`${CTRL}${SHIFT}G`], label: "cmd.work" },
  commit: { keys: [`${MOD}Enter`], label: "work.commit" },
  graphMove: { keys: ["↑", "↓", "PageUp", "PageDown", "Home", "End"], label: "keys.graphMove" },
  graphSwitch: { keys: ["Enter"], label: "keys.graphSwitch" },
  graphMerge: { keys: [`${ALT}↓`, `${ALT}↑`], aria: ["Alt+ArrowDown", "Alt+ArrowUp"], label: "keys.graphMerge" },
  graphFork: { keys: [`${ALT}${SHIFT}↓`, `${ALT}${SHIFT}↑`], aria: ["Alt+Shift+ArrowDown", "Alt+Shift+ArrowUp"], label: "keys.graphFork" },
  workPick: { keys: [`${MOD}${CLICK}`, `${SHIFT}${CLICK}`, `${SHIFT}↑↓`, `${MOD}A`], label: "keys.workPick" },
  workStage: { keys: ["Space", "Enter"], label: "keys.workStage" },
  workDiscard: { keys: [mac ? "⌘⌫" : "Delete"], label: "keys.workDiscard" },
  quickOpen: { keys: [`${MOD}P`], aria: [`${ARIA_MOD}+P`], label: "cmd.quickOpen" },
  findInFiles: { keys: [`${MOD}${SHIFT}F`], aria: [`${ARIA_MOD}+Shift+F`], label: "cmd.findInFiles" },
  explorer: { keys: [`${MOD}${SHIFT}E`], aria: [`${ARIA_MOD}+Shift+E`], label: "keys.explorer" },
  save: { keys: [`${MOD}S`], aria: [`${ARIA_MOD}+S`], label: "edit.save" },
  closeTab: { keys: [`${MOD}W`], label: "menubar.closeTab" },
  findInEditor: { keys: [`${MOD}F`], aria: [`${ARIA_MOD}+F`], label: "keys.findInEditor" },
  replaceInEditor: { keys: [mac ? `${ALT}${MOD}F` : "Ctrl+H"], label: "keys.replaceInEditor" },
  replaceInFiles: { keys: [`${MOD}${SHIFT}H`], label: "cmd.replaceInFiles" },
  wrap: { keys: [`${ALT}Z`], label: "edit.wrap" },
  cycleTabs: { keys: [`${CTRL}Tab`, `${CTRL}${SHIFT}Tab`], label: "keys.cycleTabs" },
  moveTab: { keys: [`${CTRL}${SHIFT}PageUp`, `${CTRL}${SHIFT}PageDown`], label: "keys.moveTab" },
  treeMove: { keys: ["↑", "↓", "←", "→", "Enter"], label: "keys.treeMove" },
  rename: { keys: ["F2"], label: "edit.rename" },
  refreshTree: { keys: ["F5"], aria: ["F5"], label: "edit.refreshTree" },
  delete: { keys: [mac ? "⌘⌫" : "Delete"], label: "edit.delete" },
} satisfies Record<string, Shortcut>;

export type ShortcutId = keyof typeof SHORTCUTS;

/** The shortcut list, group by group, in the order it is shown. */
export const GROUPS: { group: ShortcutGroup; title: MessageKey; ids: ShortcutId[] }[] = [
  {
    group: "general",
    title: "keys.general",
    ids: ["palette", "openRepo", "settings", "closeWindow", "modeGit", "modeEdit", "sidebar", "manage", "repoUp", "undo", "redo", "zoom", "escape"],
  },
  { group: "git", title: "keys.git", ids: ["search", "gitOpen", "work", "commit", "graphMove", "graphSwitch", "graphMerge", "graphFork", "workPick", "workStage", "workDiscard"] },
  {
    group: "edit",
    title: "keys.edit",
    ids: [
      "quickOpen",
      "findInFiles",
      "explorer",
      "save",
      "closeTab",
      "findInEditor",
      "replaceInEditor",
      "replaceInFiles",
      "wrap",
      "cycleTabs",
      "moveTab",
      "treeMove",
      "rename",
      "refreshTree",
      "delete",
    ],
  },
];

/// Ctrl/⌘ Shift Backspace: up to the repository around the open one. Left to a text field, which deletes with it.
export const upKey = (e: KeyboardEvent) => (e.metaKey || e.ctrlKey) && e.shiftKey && !e.altKey && e.key === "Backspace";

/** The key shown for a shortcut — its first one, or the one at `index`. */
/** A key as shown: a mouse click in it is a word, in the app's language. */
export const keyText = (key: string): string => key.replace(CLICK, t("keys.click"));

export const keyOf = (id: ShortcutId, index = 0): string => keyText(SHORTCUTS[id].keys[index] ?? SHORTCUTS[id].keys[0]);

/** A tooltip with the shortcut after it: "Settings (Ctrl+,)". */
export const withKey = (text: string, id: ShortcutId, index = 0) => `${text} (${keyOf(id, index)})`;

/**
 * Attributes for a button (or field) that a shortcut also triggers: the hint shown while Ctrl (⌘) is held reads
 * `data-shortcut`, and `aria-keyshortcuts` tells assistive technology about the key.
 */
export function shortcutAttrs(id: ShortcutId, index = 0) {
  const shortcut: Shortcut = SHORTCUTS[id];
  return {
    "data-shortcut": keyOf(id, index),
    "data-shortcut-id": id,
    "aria-keyshortcuts": shortcut.aria?.[index] ?? shortcut.aria?.[0],
  };
}

/// The letter a shortcut key stands for, lowercase. The character typed when it is a Latin letter, so shortcuts follow
/// the layout (Ctrl+Z is where Z is on a QWERTZ or AZERTY keyboard); otherwise the key's place on a US keyboard, so
/// Ctrl+S still saves while a Cyrillic or Greek layout is on. Other keys come back as `e.key`, lowercased.
export function shortcutKey(e: KeyboardEvent): string {
  if (/^[a-z]$/i.test(e.key)) return e.key.toLowerCase();
  if (/^Key[A-Z]$/.test(e.code) && !altGraph(e)) return e.code.slice(3).toLowerCase();
  return e.key.toLowerCase();
}

/// The digit of a number key, by its place: on AZERTY the top row types `&`, `é`, … without Shift.
export function shortcutDigit(e: KeyboardEvent): number | undefined {
  const m = /^(?:Digit|Numpad)([0-9])$/.exec(e.code);
  if (m && !altGraph(e)) return Number(m[1]);
  return /^[0-9]$/.test(e.key) ? Number(e.key) : undefined;
}

/// Whether the key types a character with AltGr. Windows reports AltGr as Ctrl+Alt, so those keys (German `}`, French
/// `@`, Polish `ś`) look like shortcuts; they go by the character typed, never the key's place.
function altGraph(e: KeyboardEvent): boolean {
  return e.getModifierState?.("AltGraph") || (e.ctrlKey && e.altKey);
}
