// File and folder icons. Made in-house rather than taken from someone else's icon set —
// folders are a small picture, files a two-letter tag showing the kind. No image files are bundled, so the app stays light.
//
// The kind is decided by name and extension only. Files aren't opened.

import { Show } from "solid-js";

interface Kind {
  label: string;
  color: string;
}

const k = (label: string, color: string): Kind => ({ label, color });

// Colors are mid-brightness so they read in both light and dark themes.
const BLUE = "#3b82d6";
const YELLOW = "#c59a1c";
const ORANGE = "#d9742b";
const RED = "#d6584f";
const GREEN = "#3aa76d";
const PURPLE = "#8a6fdf";
const PINK = "#c2528b";
const TEAL = "#1fa3a3";
const GRAY = "#7d8794";

const BY_EXT: Record<string, Kind> = {
  ts: k("TS", BLUE), tsx: k("TS", BLUE), mts: k("TS", BLUE), cts: k("TS", BLUE),
  js: k("JS", YELLOW), jsx: k("JS", YELLOW), mjs: k("JS", YELLOW), cjs: k("JS", YELLOW),
  rs: k("RS", ORANGE), go: k("GO", TEAL), py: k("PY", BLUE), pyi: k("PY", BLUE), rb: k("RB", RED), php: k("PH", PURPLE),
  java: k("JV", ORANGE), kt: k("KT", PURPLE), kts: k("KT", PURPLE), scala: k("SC", RED), groovy: k("GV", TEAL), gradle: k("GR", TEAL),
  c: k("C", BLUE), h: k("H", BLUE), cpp: k("C+", BLUE), cc: k("C+", BLUE), cxx: k("C+", BLUE), hpp: k("H+", BLUE), cs: k("C#", GREEN),
  swift: k("SW", ORANGE), m: k("OC", BLUE), mm: k("OC", BLUE), dart: k("DT", TEAL), lua: k("LU", BLUE), r: k("R", BLUE), pl: k("PL", TEAL),
  sh: k("$", GREEN), bash: k("$", GREEN), zsh: k("$", GREEN), fish: k("$", GREEN), ps1: k(">_", BLUE), bat: k(">_", GRAY), cmd: k(">_", GRAY),
  md: k("MD", BLUE), mdx: k("MD", BLUE), markdown: k("MD", BLUE), rst: k("RS", GRAY), adoc: k("AD", GRAY), txt: k("TX", GRAY), log: k("LG", GRAY),
  json: k("{}", YELLOW), jsonc: k("{}", YELLOW), json5: k("{}", YELLOW), jsonl: k("{}", YELLOW), ndjson: k("{}", YELLOW), geojson: k("{}", YELLOW),
  yaml: k("YM", RED), yml: k("YM", RED), toml: k("TM", ORANGE), ini: k("CF", GRAY), conf: k("CF", GRAY), cfg: k("CF", GRAY), env: k("EV", YELLOW), properties: k("CF", GRAY),
  xml: k("<>", ORANGE), xsd: k("<>", ORANGE), xsl: k("<>", ORANGE), plist: k("<>", GRAY), html: k("<>", RED), htm: k("<>", RED), vue: k("VU", GREEN), svelte: k("SV", RED),
  css: k("#", PURPLE), scss: k("#", PINK), sass: k("#", PINK), less: k("#", PURPLE),
  sql: k("DB", PINK), db: k("DB", PINK), sqlite: k("DB", PINK), csv: k("CS", GREEN), tsv: k("CS", GREEN),
  png: k("IM", GREEN), jpg: k("IM", GREEN), jpeg: k("IM", GREEN), gif: k("IM", GREEN), webp: k("IM", GREEN), bmp: k("IM", GREEN), heic: k("IM", GREEN), heif: k("IM", GREEN), ico: k("IM", GREEN), svg: k("SV", YELLOW), psd: k("PS", BLUE),
  pdf: k("PD", RED), doc: k("DC", BLUE), docx: k("DC", BLUE), xls: k("XL", GREEN), xlsx: k("XL", GREEN), ppt: k("PP", ORANGE), pptx: k("PP", ORANGE), hwp: k("HW", BLUE), hwpx: k("HW", BLUE),
  zip: k("ZP", YELLOW), gz: k("ZP", YELLOW), tgz: k("ZP", YELLOW), tar: k("ZP", YELLOW), "7z": k("ZP", YELLOW), rar: k("ZP", YELLOW), jar: k("JR", ORANGE),
  lock: k("LK", GRAY), bin: k("BN", GRAY), exe: k("EX", GRAY), dll: k("DL", GRAY), so: k("SO", GRAY), wasm: k("WA", PURPLE),
  proto: k("PB", TEAL), tf: k("TF", PURPLE), tfvars: k("TF", PURPLE), ipynb: k("NB", ORANGE), pem: k("KY", RED), key: k("KY", RED), crt: k("KY", RED),
  mp3: k("AU", PINK), wav: k("AU", PINK), mp4: k("VD", PINK), mov: k("VD", PINK), ttf: k("FT", GRAY), otf: k("FT", GRAY), woff: k("FT", GRAY), woff2: k("FT", GRAY), ttc: k("FT", GRAY), otc: k("FT", GRAY),
};

// Ones with no extension or recognized by the whole name.
const BY_NAME: Record<string, Kind> = {
  dockerfile: k("DK", BLUE), makefile: k("MK", ORANGE), justfile: k("MK", ORANGE), "cmakelists.txt": k("MK", ORANGE),
  license: k("LI", YELLOW), "license.md": k("LI", YELLOW), "license.txt": k("LI", YELLOW),
  ".gitignore": k("GI", RED), ".gitattributes": k("GI", RED), ".gitmodules": k("GI", RED), ".gitkeep": k("GI", RED),
  ".editorconfig": k("CF", GRAY), ".env": k("EV", YELLOW), ".npmrc": k("CF", GRAY), ".prettierrc": k("{}", YELLOW), ".eslintrc": k("{}", YELLOW), ".babelrc": k("{}", YELLOW),
  "package.json": k("NP", RED), "cargo.toml": k("CG", ORANGE), "cargo.lock": k("LK", GRAY), "go.mod": k("GO", TEAL), "go.sum": k("LK", GRAY),
  "readme.md": k("i", BLUE), readme: k("i", BLUE),
};

export function iconKind(name: string): Kind | undefined {
  const lower = name.toLowerCase();
  const exact = BY_NAME[lower];
  if (exact) return exact;
  // Ones whose leading part is the kind, like `.env.local` or `Dockerfile.dev`.
  if (lower.startsWith(".env")) return BY_NAME[".env"];
  if (lower.startsWith("dockerfile")) return BY_NAME.dockerfile;
  const dot = lower.lastIndexOf(".");
  return dot > 0 || (dot === 0 && lower.length > 1) ? BY_EXT[lower.slice(dot + 1)] : undefined;
}

export default function FileIcon(props: { name: string; dir?: boolean; open?: boolean }) {
  const kind = () => (props.dir ? undefined : iconKind(props.name));
  return (
    <span class="file-icon" aria-hidden="true">
      <Show
        when={props.dir}
        fallback={
          <Show
            when={kind()}
            fallback={
              // Unknown kind — a sheet with a folded corner.
              <svg viewBox="0 0 16 16" width="14" height="14">
                <path d="M4 1.5h5.2L12.5 4.8V14a.5.5 0 0 1-.5.5H4a.5.5 0 0 1-.5-.5V2a.5.5 0 0 1 .5-.5z" fill="none" stroke="currentColor" stroke-width="1" opacity="0.55" />
                <path d="M9 1.7V5h3.3" fill="none" stroke="currentColor" stroke-width="1" opacity="0.55" />
              </svg>
            }
          >
            {(found) => (
              <span class="file-badge" style={{ color: found().color }}>
                {found().label}
              </span>
            )}
          </Show>
        }
      >
        <svg viewBox="0 0 16 16" width="15" height="15">
          <Show
            when={props.open}
            fallback={<path d="M1.5 3.5a1 1 0 0 1 1-1h3.4l1.4 1.5h6.2a1 1 0 0 1 1 1v7.5a1 1 0 0 1-1 1h-11a1 1 0 0 1-1-1z" fill="var(--icon-folder)" />}
          >
            <path d="M1.5 3.5a1 1 0 0 1 1-1h3.4l1.4 1.5h5.2a1 1 0 0 1 1 1V6H4.2a1 1 0 0 0-.95.7L1.5 12z" fill="var(--icon-folder)" opacity="0.75" />
            <path d="M3.9 6.5h10.4a.6.6 0 0 1 .57.8l-1.7 5.5a1 1 0 0 1-.95.7H2a.5.5 0 0 1-.48-.65l1.7-5.9a.7.7 0 0 1 .68-.45z" fill="var(--icon-folder)" />
          </Show>
        </svg>
      </Show>
    </span>
  );
}
