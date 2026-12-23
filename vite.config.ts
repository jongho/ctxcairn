import { defineConfig, type Plugin } from "vite";
import solid from "vite-plugin-solid";
// @ts-expect-error type error without @types/node package
import process from "node:process";
// @ts-expect-error type error without @types/node package
import { cpSync, readFileSync } from "node:fs";
const host = process.env.TAURI_DEV_HOST;
// The product version, shown in Settings. package.json carries the same version as tauri.conf.json and Cargo.toml.
const version: string = JSON.parse(readFileSync(new URL("./package.json", import.meta.url), "utf8")).version;

/// pdf.js reads some files at run time rather than from the bundle: character maps (needed for CJK text), the fonts
/// a PDF names without embedding them, and image decoders. They are served under `/pdfjs/` — straight from
/// node_modules while developing, and copied next to the app by a build. Each folder keeps its license files.
const PDFJS_ROOT = "node_modules/pdfjs-dist";
const PDFJS_DIRS = ["cmaps", "standard_fonts", "wasm"];
// pdf.js runs without WebAssembly (`useWasm: false` in the PDF view), so only its plain JavaScript decoders are shipped.
const pdfjsFile = (path: string) => !path.endsWith(".wasm") && !path.endsWith("quickjs-eval.js");

function pdfjsAssets(): Plugin {
  return {
    name: "ctxcairn-pdfjs-assets",
    configureServer(server) {
      server.middlewares.use("/pdfjs", (req, res, next) => {
        // Typed loosely here: the project has no @types/node.
        const path = decodeURIComponent(((req as { url?: string }).url ?? "").split("?")[0]);
        const dir = path.split("/")[1];
        if (!PDFJS_DIRS.includes(dir) || path.includes("..") || !pdfjsFile(path)) return next();
        try {
          const data = readFileSync(`${PDFJS_ROOT}${path}`);
          res.setHeader("Content-Type", path.endsWith(".js") ? "text/javascript" : "application/octet-stream");
          res.end(data);
        } catch {
          next();
        }
      });
    },
    writeBundle(options) {
      for (const dir of PDFJS_DIRS) {
        cpSync(`${PDFJS_ROOT}/${dir}`, `${options.dir ?? "dist"}/pdfjs/${dir}`, { recursive: true, filter: pdfjsFile });
      }
    },
  };
}

// https://vite.dev/config/
export default defineConfig(() => ({
  plugins: [solid(), pdfjsAssets()],
  define: { __APP_VERSION__: JSON.stringify(version) },

  // Two pages: the app, and the preview app (`src-preview`).
  build: { rollupOptions: { input: ["index.html", "preview.html"] } },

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
