import { defineConfig } from "vite";
import solid from "vite-plugin-solid";
// @ts-expect-error type error without @types/node package
import process from "node:process";
// @ts-expect-error type error without @types/node package
import { readFileSync } from "node:fs";
const host = process.env.TAURI_DEV_HOST;
// The product version, shown in Settings. package.json carries the same version as tauri.conf.json and Cargo.toml.
const version: string = JSON.parse(readFileSync(new URL("./package.json", import.meta.url), "utf8")).version;

// https://vite.dev/config/
export default defineConfig(() => ({
  plugins: [solid()],
  define: { __APP_VERSION__: JSON.stringify(version) },

  // Vite options tailored for Tauri development and only applied in `tauri dev` or `tauri build`
  //
  // 1. prevent Vite from obscuring rust errors
  clearScreen: false,
  // 2. tauri expects a fixed port, fail if that port is not available
  server: {
    port: 1420,
    // When only the UI runs in a browser, core calls are forwarded to the dev bridge (`just bridge`).
    proxy: { "/rpc": "http://127.0.0.1:1430", "/events": "http://127.0.0.1:1430" },
    strictPort: true,
    host: host || false,
    hmr: host
      ? {
          protocol: "ws",
          host,
          port: 1421,
        }
      : undefined,
    watch: {
      // 3. tell Vite to ignore watching `src-tauri` and the Cargo build output (`target`), which
      //    holds thousands of files; on Windows, watching build-script executables that are still
      //    running fails with EBUSY
      ignored: ["**/src-tauri/**", "**/target/**"],
    },
  },
}));
