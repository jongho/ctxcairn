// Zoom. Scales the whole screen, not just text — row heights, the graph column, and buttons must grow together
// to stay aligned. The app uses the webview's zoom (same as the browser's Ctrl/⌘ +).

import { getCurrentWebview } from "@tauri-apps/api/webview";
import { createEffect, createRoot } from "solid-js";
import { isTauri } from "./api";
import { setSettings, settings } from "./settings";

// Shortcut notation appended to button tooltips. ⌘ on Mac, Ctrl elsewhere.
export const modKey = /Mac|iPhone|iPad/.test(navigator.platform) ? "⌘" : "Ctrl+";

export const ZOOM_MIN = 0.7;
export const ZOOM_MAX = 2;
const STEP = 0.1;

/// A stored value that isn't a number (edited settings) reads as 100%.
const clamp = (value: number) => (Number.isFinite(value) ? Math.round(Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, value)) * 10) / 10 : 1);

export const zoomIn = () => setSettings("zoom", (z) => clamp(clamp(z) + STEP));
export const zoomOut = () => setSettings("zoom", (z) => clamp(clamp(z) - STEP));
export const zoomReset = () => setSettings("zoom", 1);

/// Drawing the Canvas sharply requires knowing how many device pixels one CSS pixel is.
/// When the app's webview is zoomed, `devicePixelRatio` already includes the zoom (at 110%, 2 → 2.2).
/// Multiplying by the zoom again would draw the Canvas larger than needed and then shrink it, blurring text.
/// CSS `zoom` in the browser preview doesn't change `devicePixelRatio`, so only then is it multiplied.
export const pixelRatio = () => (window.devicePixelRatio || 1) * (isTauri ? 1 : clamp(settings.zoom));

createRoot(() => {
  createEffect(() => {
    const zoom = clamp(settings.zoom);
    if (isTauri) {
      void getCurrentWebview()
        .setZoom(zoom)
        .catch((e) => console.error("setZoom", e));
    } else {
      // The browser preview has no webview zoom. Simulated with CSS so the look can be checked
      // (mouse coordinates may be off — it's for development. For real zoom, use the browser's Ctrl/⌘ +).
      document.documentElement.style.setProperty("zoom", String(zoom));
    }
  });
});
