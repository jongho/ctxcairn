// What a file is, by its name, and the paths documents write in links. Shared by edit mode, remote browsing, and the
// preview app.

/// Kinds that can be shown pretty. Must match the core's `pretty::Kind::for_path` list —
/// used here only to decide whether to show the button and to pick the editor syntax. The core does the indenting.
export function prettyKind(path: string): "json" | "yaml" | "xml" | undefined {
  const name = baseOf(path).toLowerCase();
  const ext = name.includes(".") ? name.slice(name.lastIndexOf(".") + 1) : "";
  if (/^(json|jsonc|json5|geojson|webmanifest|ipynb|map|har|tfstate|jsonl|ndjson)$/.test(ext)) return "json";
  if ([".babelrc", ".eslintrc", ".prettierrc", "composer.lock"].includes(name)) return "json";
  if (ext === "yaml" || ext === "yml") return "yaml";
  if (/^(xml|svg|plist|xsd|xsl|xslt|csproj|vbproj|props|targets|resx|xaml|nuspec|wsdl|rss|atom|kml|gpx|iml)$/.test(ext)) return "xml";
  return undefined;
}

export const isMarkdown = (path: string) => /\.(md|markdown|mdx)$/i.test(path);
export const isHtml = (path: string) => /\.(html?|xhtml)$/i.test(path);

export const dirOf = (path: string) => (path.includes("/") ? path.slice(0, path.lastIndexOf("/")) : "");
export const baseOf = (path: string) => path.slice(path.lastIndexOf("/") + 1);

/// Resolves a relative path seen from document `from` into a working-folder path. `undefined` if it leaves the folder.
export function resolvePath(from: string, target: string): string | undefined {
  const parts = target.startsWith("/") ? [] : dirOf(from).split("/").filter(Boolean);
  for (const part of target.split("/")) {
    if (part === "" || part === ".") continue;
    if (part === "..") {
      if (parts.length === 0) return undefined;
      parts.pop();
    } else parts.push(part);
  }
  return parts.join("/");
}

/// Decodes `%xx` in a link, or leaves it as written when it isn't valid escaping (`growth_100%.png`), instead of
/// throwing and stopping the image or link from loading.
export function safeDecode(text: string, decode: (s: string) => string): string {
  try {
    return decode(text);
  } catch {
    return text;
  }
}
