// UI strings. Korean and English are included; to add a language
//   1. create a `Messages` object in `src/i18n/<code>.ts`, and
//   2. add one line to `languages` below.
// A missing key fails the type check. The language list in settings comes from `languages`.
//
// Plural forms: a string that changes with `{count}` can have variants named `<key>#<category>`, the categories
// `Intl.PluralRules` gives for the language (`zero` · `one` · `two` · `few` · `many` · `other`). The plain key is the
// `other` form, used when no variant fits.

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
  return settings.language in languages ? settings.language : FALLBACK;
}

/// The locale numbers, sizes, dates, and sorting follow: the system's own (say `en-GB`) when it is in the app's
/// language, so its regional conventions apply; otherwise just the app's language.
export function formatLocale(): string {
  const lang = currentLanguage();
  const system = (typeof navigator !== "undefined" ? (navigator.languages?.[0] ?? navigator.language) : "") || "";
  return system.split("-")[0].toLowerCase() === lang ? system : lang;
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
  let text: string = variant ?? messages[key] ?? en[key];
  if (values) {
    for (const [name, value] of Object.entries(values)) {
      text = text.split(`{${name}}`).join(typeof value === "number" ? formatNumber(value) : value);
    }
  }
  return text;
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

/// A date and time. ISO (`2026-12-09 14:05`) unless the language's own format is chosen in settings.
export function formatTime(seconds: number): string {
  const d = new Date(seconds * 1000);
  if (settings.dateFormat === "locale") return new Intl.DateTimeFormat(formatLocale(), { dateStyle: "medium", timeStyle: "short" }).format(d);
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

/// A time of day alone (`14:05:09`), in the chosen format.
export function formatClock(ms: number): string {
  const d = new Date(ms);
  if (settings.dateFormat === "locale") return new Intl.DateTimeFormat(formatLocale(), { timeStyle: "medium" }).format(d);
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
    const [lang, ...rest] = tag.split("-");
    if (lang === "ko" || lang === "ja") return lang;
    if (lang !== "zh") return undefined;
    const sub = rest.join("-").toLowerCase();
    return sub.includes("hant") || ["tw", "hk", "mo"].includes(sub) ? "zh-Hant" : "zh-Hans";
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
    const [lang, ...rest] = tag.toLowerCase().split(/[-_]/);
    for (const group of ENCODING_GROUPS) if (group.for(lang, rest.join("-"))) order.push(...group.encodings);
  }
  for (const group of ENCODING_GROUPS) order.push(...group.encodings);
  order.push("UTF-16LE", "UTF-16BE");
  return [...new Set(order)];
}
