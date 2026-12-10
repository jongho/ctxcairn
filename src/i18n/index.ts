// UI strings. Korean and English are included; to add a language
//   1. create a `Messages` object in `src/i18n/<code>.ts`, and
//   2. add one line to `languages` below.
// A missing key fails the type check. The language list in settings comes from `languages`.
//
// Plural forms: a string that changes with `{count}` can have variants named `<key>#<category>`, the categories
// `Intl.PluralRules` gives for the language (`zero` · `one` · `two` · `few` · `many` · `other`). The plain key is the
// `other` form, used when no variant fits.
// A string with more than one number can also choose words inline, the ICU way:
// `{files, plural, one {# file} other {# files}}`, where `#` is the formatted number. Branches hold plain text only.

import { createEffect, createRoot } from "solid-js";
import { settings } from "../settings";
import { en } from "./en";
import { ko, type MessageKey } from "./ko";

export type { MessageKey };

/// Every key, plus optional plural variants.
export type Messages = Record<MessageKey, string> & Partial<Record<`${MessageKey}#${Intl.LDMLPluralRule}`, string>>;

export const languages: Record<string, { name: string; messages: Messages }> = {
  ko: { name: "한국어", messages: ko },
  en: { name: "English", messages: en },
};

export type Language = string;

/// Language used when the system language is unknown or unsupported (English).
export const FALLBACK: Language = "en";

/// The current language. English if the value in settings is an unsupported language.
export function currentLanguage(): Language {
  // Own keys only: a stored value such as `toString` must not find something on the object's prototype.
  return Object.prototype.hasOwnProperty.call(languages, settings.language) ? settings.language : FALLBACK;
}

/// The locale numbers, sizes, dates, and sorting follow: the system's own (say `en-GB`) when it is in the app's
/// language, so its regional conventions apply; otherwise just the app's language.
export function formatLocale(): string {
  const lang = currentLanguage();
  const system = systemLocale();
  return system && system.split("-")[0].toLowerCase() === lang ? system : lang;
}

/// The system's first language as a valid BCP 47 tag. Some Linux webviews pass on the POSIX form (`en_GB.UTF-8`),
/// which `Intl` rejects with an error — that would take every number and date down with it.
function systemLocale(): string | undefined {
  const raw = (typeof navigator !== "undefined" ? (navigator.languages?.[0] ?? navigator.language) : "") || "";
  const tag = raw.split(/[.@]/)[0].replace(/_/g, "-");
  try {
    return Intl.getCanonicalLocales(tag)[0];
  } catch {
    return undefined;
  }
}

const pluralRules = new Map<string, Intl.PluralRules>();
function pluralOf(lang: string, n: number): Intl.LDMLPluralRule {
  let rules = pluralRules.get(lang);
  if (!rules) pluralRules.set(lang, (rules = new Intl.PluralRules(lang)));
  return rules.select(n);
}

/// The number a `{count}` value stands for: callers pass either a number or one already formatted.
function countOf(value: string | number | undefined): number | undefined {
  if (typeof value === "number") return value;
  if (value === undefined || !/^[\d\s.,'  ]+$/.test(value)) return undefined;
  const digits = value.replace(/\D/g, "");
  return digits ? Number(digits) : undefined;
}

/// Strings for the current language. Screens using this follow when the setting changes (reads a Solid signal).
/// Numbers among `values` are formatted for the language.
export function t(key: MessageKey, values?: Record<string, string | number>): string {
  const lang = currentLanguage();
  const messages = languages[lang].messages;
  const count = countOf(values?.count);
  const variant = count === undefined ? undefined : messages[`${key}#${pluralOf(lang, count)}`];
  const text: string = variant ?? messages[key] ?? en[key];
  if (!values) return text;
  // In one pass, so a value that itself reads `{name}` (a search for "{files}") stays as typed.
  return text.replace(/\{(\w+)(?:, plural,((?:\s*\w+ \{[^{}]*\})+)\s*)?\}/g, (whole, name: string, branches?: string) => {
    if (!Object.prototype.hasOwnProperty.call(values, name)) return whole;
    const value = values[name];
    const shown = typeof value === "number" ? formatNumber(value) : value;
    if (!branches) return shown;
    const n = countOf(value);
    const forms = new Map([...branches.matchAll(/(\w+) \{([^{}]*)\}/g)].map((m) => [m[1], m[2]]));
    const form = (n === undefined ? undefined : forms.get(pluralOf(lang, n))) ?? forms.get("other") ?? "#";
    return form.replace(/#/g, () => shown);
  });
}

const numberFormats = new Map<string, Intl.NumberFormat>();
function numberFormat(options: Intl.NumberFormatOptions = {}): Intl.NumberFormat {
  const key = `${formatLocale()}|${JSON.stringify(options)}`;
  let format = numberFormats.get(key);
  if (!format) numberFormats.set(key, (format = new Intl.NumberFormat(formatLocale(), options)));
  return format;
}

/// Numbers and dates follow the language too.
export function formatNumber(n: number): string {
  return numberFormat().format(n);
}

/// A size in the language's own units and decimal mark (`1.5 MB`, `1,5 Mo`). Counted in 1024s.
export function formatBytes(n: number): string {
  // CLDR's short form of "byte" is the whole word in some languages; `B` reads alongside `kB` and `MB` everywhere.
  if (n < 1024) return `${formatNumber(n)} B`;
  const units = ["kilobyte", "megabyte", "gigabyte"];
  let value = n / 1024;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit++;
  }
  const digits = value < 10 ? 1 : 0;
  return numberFormat({ style: "unit", unit: units[unit], unitDisplay: "short", minimumFractionDigits: digits, maximumFractionDigits: digits }).format(value);
}

const pad = (n: number) => String(n).padStart(2, "0");

const dateFormats = new Map<string, Intl.DateTimeFormat>();
/// Made once per locale and style: the graph formats a date for every row it draws.
function dateFormat(options: Intl.DateTimeFormatOptions): Intl.DateTimeFormat {
  const key = `${formatLocale()}|${JSON.stringify(options)}`;
  let format = dateFormats.get(key);
  if (!format) dateFormats.set(key, (format = new Intl.DateTimeFormat(formatLocale(), options)));
  return format;
}

/// A date and time. ISO (`2026-12-09 14:05`) unless the language's own format is chosen in settings.
export function formatTime(seconds: number): string {
  const d = new Date(seconds * 1000);
  if (settings.dateFormat === "locale") return dateFormat({ dateStyle: "medium", timeStyle: "short" }).format(d);
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

/// A time of day alone (`14:05:09`), in the chosen format.
export function formatClock(ms: number): string {
  const d = new Date(ms);
  if (settings.dateFormat === "locale") return dateFormat({ timeStyle: "medium" }).format(d);
  return `${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`;
}

const collators = new Map<string, Intl.Collator>();
/// Compares names the way the language sorts them.
export function compareText(a: string, b: string): number {
  const locale = formatLocale();
  let collator = collators.get(locale);
  if (!collator) collators.set(locale, (collator = new Intl.Collator(locale, { numeric: true, sensitivity: "base" })));
  return collator.compare(a, b);
}

/// The language tag files and commit messages are shown with, so Han characters take that language's forms
/// (`lang` picks the font and its `locl` glyphs). Undefined when nothing points to a language that writes them.
export function contentLang(): string | undefined {
  if (settings.hanLang !== "auto") return settings.hanLang;
  const han = (tag: string) => {
    // `zh_TW.UTF-8`, `ZH-hant`, `zh-Latn-TW`: case, separator, and extra subtags vary.
    const [lang, ...rest] = tag.split(/[.@]/)[0].toLowerCase().split(/[-_]/);
    if (lang === "ko" || lang === "ja") return lang;
    if (lang !== "zh") return undefined;
    if (rest.includes("hans")) return "zh-Hans";
    return rest.some((sub) => sub === "hant" || ["tw", "hk", "mo"].includes(sub)) ? "zh-Hant" : "zh-Hans";
  };
  return han(currentLanguage()) ?? han(typeof navigator !== "undefined" ? (navigator.language ?? "") : "");
}

/// The user's languages, most preferred first: the app's, then the system's.
export function userLanguages(): string[] {
  const system = typeof navigator !== "undefined" ? [...(navigator.languages ?? [navigator.language])] : [];
  return [...new Set([currentLanguage(), ...system.filter(Boolean)])];
}

/// Legacy encodings by the writing they were made for, with a test for which language tags write in it.
const ENCODING_GROUPS: { encodings: string[]; for: (lang: string, rest: string) => boolean }[] = [
  { encodings: ["EUC-KR"], for: (l) => l === "ko" },
  { encodings: ["Shift_JIS", "EUC-JP", "ISO-2022-JP"], for: (l) => l === "ja" },
  { encodings: ["GBK", "GB18030"], for: (l, r) => l === "zh" && !/hant|tw|hk|mo/.test(r) },
  { encodings: ["Big5"], for: (l, r) => l === "zh" && /hant|tw|hk|mo/.test(r) },
  { encodings: ["windows-1251", "KOI8-R"], for: (l) => ["ru", "uk", "be", "bg", "sr", "mk"].includes(l) },
  { encodings: ["windows-1252", "ISO-8859-15"], for: (l) => !["ko", "ja", "zh", "ru", "uk", "be", "bg", "sr", "mk"].includes(l) },
];

/// Encodings a file can be reopened in: UTF-8 first, then those of the user's languages, then the rest.
export function encodingChoices(): string[] {
  const order: string[] = ["UTF-8"];
  for (const tag of userLanguages()) {
    // A POSIX locale (`ko_KR.UTF-8`, `ko.UTF-8`, `sr_RS@latin`) carries an encoding and modifier after the region.
    const [lang, ...rest] = tag.split(/[.@]/)[0].toLowerCase().split(/[-_]/);
    for (const group of ENCODING_GROUPS) if (group.for(lang, rest.join("-"))) order.push(...group.encodings);
  }
  for (const group of ENCODING_GROUPS) order.push(...group.encodings);
  order.push("UTF-16LE", "UTF-16BE");
  return [...new Set(order)];
}

// The page's language is the one the app is shown in, not the stored value: an unsupported one falls back to English,
// and screen readers and `:lang()` fonts must follow what is on screen.
if (typeof document !== "undefined") {
  createRoot(() => createEffect(() => (document.documentElement.lang = currentLanguage())));
}
