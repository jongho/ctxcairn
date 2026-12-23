// What every CodeMirror editor and viewer in the app shares: colors, syntaxes, and translated strings.

import { defaultKeymap } from "@codemirror/commands";
import { foldGutter, foldKeymap, HighlightStyle, LanguageDescription, syntaxHighlighting } from "@codemirror/language";
import { languages } from "@codemirror/language-data";
import { search, searchKeymap } from "@codemirror/search";
import { EditorState, type Extension } from "@codemirror/state";
import { drawSelection, EditorView, keymap, lineNumbers } from "@codemirror/view";
import { tags } from "@lezer/highlight";
import { type MessageKey, t } from "../i18n";
import { baseOf, prettyKind } from "./fileKinds";

/// Text colors for the editor and pretty view. Colors use the app's theme variables as is (same colors as the file viewer and diff).
export const HIGHLIGHT = syntaxHighlighting(
  HighlightStyle.define([
    { tag: [tags.comment, tags.meta, tags.processingInstruction, tags.documentMeta], color: "var(--tok-comment)", fontStyle: "italic" },
    { tag: [tags.string, tags.special(tags.string), tags.attributeValue, tags.regexp, tags.escape, tags.character], color: "var(--tok-string)" },
    { tag: [tags.number, tags.bool, tags.null, tags.atom], color: "var(--tok-number)" },
    { tag: [tags.keyword, tags.operatorKeyword, tags.controlKeyword, tags.definitionKeyword, tags.moduleKeyword, tags.modifier, tags.self], color: "var(--tok-keyword)" },
    { tag: [tags.typeName, tags.className, tags.namespace, tags.propertyName, tags.definition(tags.propertyName)], color: "var(--tok-type)" },
    { tag: [tags.function(tags.variableName), tags.function(tags.propertyName), tags.macroName, tags.definition(tags.function(tags.variableName))], color: "var(--tok-function)" },
    { tag: [tags.constant(tags.variableName), tags.standard(tags.variableName), tags.labelName, tags.unit, tags.color], color: "var(--tok-constant)" },
    { tag: [tags.tagName, tags.angleBracket], color: "var(--tok-tag)" },
    { tag: tags.attributeName, color: "var(--tok-attribute)" },
    { tag: tags.heading, color: "var(--tok-keyword)", fontWeight: "var(--mono-w-bold)" },
    { tag: tags.strong, fontWeight: "var(--mono-w-bold)" },
    { tag: tags.emphasis, fontStyle: "italic" },
    { tag: tags.strikethrough, textDecoration: "line-through" },
    { tag: [tags.link, tags.url], color: "var(--accent)" },
    { tag: tags.invalid, color: "var(--minus)" },
  ]),
);

/// Picks the syntax by file name. Syntaxes from the bundle (`@codemirror/language-data`) are loaded only as needed —
/// loading them all at startup would make the app heavy. Names the bundle doesn't know are looked up again by kind (`.jsonl` → JSON).
function describe(path: string): LanguageDescription | null {
  const name = baseOf(path);
  const lower = name.toLowerCase();
  const byKind = prettyKind(path);
  return (
    LanguageDescription.matchFilename(languages, name) ??
    (byKind ? LanguageDescription.matchLanguageName(languages, byKind) : null) ??
    // Common names the bundle doesn't know.
    (/^(justfile|makefile)$|\.mk$/.test(lower) ? LanguageDescription.matchLanguageName(languages, "shell") : null) ??
    (/^\.env|\.(conf|cfg|ini|properties|editorconfig)$|^\.(gitignore|gitattributes|npmrc)$/.test(lower)
      ? LanguageDescription.matchLanguageName(languages, "properties files")
      : null)
  );
}

/// Loads a syntax. Only after this does `languageOf` return it.
export async function loadLanguage(path: string) {
  const found = describe(path);
  if (found && !found.support) await found.load().catch((e) => console.error("language", path, e));
}

/// An already loaded syntax. Empty if not yet (shown without colors).
export const languageOf = (path: string): Extension[] => {
  const support = describe(path)?.support;
  return support ? [support] : [];
};

/// Strings for the editor's find, replace, and fold UI. CodeMirror ships English strings, so each one is mapped
/// to an i18n key (`cm.*`) and filled in with the UI language.
const PHRASES: Record<string, MessageKey> = {
  Find: "cm.find",
  Replace: "cm.replace",
  next: "cm.next",
  previous: "cm.previous",
  all: "cm.all",
  "match case": "cm.matchCase",
  regexp: "cm.regexp",
  "by word": "cm.byWord",
  replace: "cm.replaceOne",
  "replace all": "cm.replaceAll",
  close: "cm.close",
  "current match": "cm.currentMatch",
  "replaced $ matches": "cm.replacedMatches",
  "replaced match on line $": "cm.replacedOnLine",
  "on line": "cm.onLine",
  "Go to line": "cm.goToLine",
  go: "cm.go",
  "Folded lines": "cm.foldedLines",
  "Unfolded lines": "cm.unfoldedLines",
  "Fold line": "cm.foldLine",
  "Unfold line": "cm.unfoldLine",
};
export const searchPhrases = () =>
  EditorState.phrases.of(Object.fromEntries(Object.entries(PHRASES).map(([phrase, key]) => [phrase, t(key)])));

/// A view-only editor: find, fold, select, and copy work as when editing. Only changing the text is blocked.
/// Load the syntax first (`loadLanguage`). `extra` sits with the gutters and colors.
export const viewOnly = (path: string, wrap: boolean, extra: Extension = []): Extension[] => [
  lineNumbers(),
  foldGutter(),
  drawSelection(),
  search({ top: true }),
  HIGHLIGHT,
  searchPhrases(),
  extra,
  ...languageOf(path),
  ...(wrap ? [EditorView.lineWrapping] : []),
  // Keep the cursor — selecting and finding text must work.
  EditorState.readOnly.of(true),
  keymap.of([...defaultKeymap, ...searchKeymap, ...foldKeymap]),
];
