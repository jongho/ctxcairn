// Screen colors (light, dark, follow system). The colors themselves are chosen by CSS via the `data-theme` attribute (set by settings.ts).
// This handles the rest — the app window's title bar, and telling the Canvas the colors changed.

import { getCurrentWindow } from "@tauri-apps/api/window";
import { createEffect, createRoot, createSignal } from "solid-js";
import { isTauri } from "./api";
import { settings } from "./settings";

const system = window.matchMedia("(prefers-color-scheme: dark)");
const [systemDark, setSystemDark] = createSignal(system.matches);
system.addEventListener("change", (e) => setSystemDark(e.matches));

/// Whether the screen is dark now. Places that read CSS variables directly to draw, like the Canvas, reread when this changes.
export const isDark = () => (settings.theme === "system" ? systemDark() : settings.theme === "dark");

createRoot(() => {
  createEffect(() => {
    if (!isTauri) return;
    // The OS draws the title bar. It looks odd if only the app is light or dark, so the window theme is matched too. `null` follows the system.
    void getCurrentWindow()
      .setTheme(settings.theme === "system" ? null : settings.theme)
      .catch((e) => console.error("setTheme", e));
  });
});
