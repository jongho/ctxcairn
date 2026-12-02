// UI strings. Korean and English are included; to add a language
//   1. create a `Record<MessageKey, string>` in `src/i18n/<code>.ts`, and
//   2. add one line to `languages` below.
// A missing key fails the type check. The language list in settings comes from `languages`.

import { settings } from "../settings";
import { en } from "./en";
import { ko, type MessageKey } from "./ko";

export type { MessageKey };

export const languages = {
  ko: { name: "한국어", messages: ko as Record<MessageKey, string> },
  en: { name: "English", messages: en },
} as const;

export type Language = keyof typeof languages;

/// Language used when the system language is unknown or unsupported (English).
export const FALLBACK: Language = "en";

/// The current language. English if the value in settings is an unsupported language.
export function currentLanguage(): Language {
  return settings.language in languages ? settings.language : FALLBACK;
}

/// Strings for the current language. Screens using this follow when the setting changes (reads a Solid signal).
export function t(key: MessageKey, values?: Record<string, string | number>): string {
  let text: string = languages[currentLanguage()].messages[key] ?? en[key];
  if (values) for (const [name, value] of Object.entries(values)) text = text.split(`{${name}}`).join(String(value));
  return text;
}

/// Numbers and dates follow the language too.
export function formatNumber(n: number): string {
  return n.toLocaleString(currentLanguage());
}

export function formatBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  const units = ["KB", "MB", "GB"];
  let value = n / 1024;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit++;
  }
  return `${value.toFixed(value < 10 ? 1 : 0)} ${units[unit]}`;
}

export function formatTime(seconds: number): string {
  const d = new Date(seconds * 1000);
  const p = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
}
