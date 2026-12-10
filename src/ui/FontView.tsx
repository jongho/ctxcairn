// Font preview: what the font says about itself, then type samples at a chosen size (in the languages it covers), Han
// forms by language, vertical text, sizes side by side, and the variable axes. The font is loaded through the FontFace API under a name of its own, and dropped again when the view closes.

import { createEffect, createMemo, createResource, createSignal, For, type JSX, onCleanup, Show } from "solid-js";
import { api, type FontInfo } from "../api";
import { contentLang, currentLanguage, formatNumber, type MessageKey, t } from "../i18n";

const SIZES = [12, 16, 20, 24, 32, 48, 64, 96];
const MIN_SIZE = 8;
const MAX_SIZE = 200;
/// Sample lines by language, each shown only when the font has every character in it. Pangrams where a language has
/// a well-known one. Each line carries its language, so Han characters take that language's forms.
const SAMPLES: { lang: string; lines: string[] }[] = [
  { lang: "en", lines: ["The quick brown fox jumps over the lazy dog."] },
  { lang: "fr", lines: ["Portez ce vieux whisky au juge blond qui fume."] },
  { lang: "de", lines: ["Victor jagt zwölf Boxkämpfer quer über den großen Sylter Deich."] },
  { lang: "es", lines: ["El veloz murciélago hindú comía feliz cardillo y kiwi."] },
  { lang: "ru", lines: ["Съешь же ещё этих мягких французских булок, да выпей чаю."] },
  { lang: "ja", lines: ["いろはにほへと ちりぬるを", "吾輩は猫である。名前はまだ無い。"] },
  { lang: "zh-Hans", lines: ["我能吞下玻璃而不伤身体。"] },
  { lang: "zh-Hant", lines: ["我能吞下玻璃而不傷身體。"] },
  { lang: "ko", lines: ["다람쥐 헌 쳇바퀴에 타고파", "키스의 고유 조건은 입술끼리 만나야 하고 특별한 기술은 필요치 않다."] },
];
/// Shown after the language lines.
const EXTRA: { lang: string; line: string }[] = [
  { lang: "ko", line: "ㄱㄴㄷㄹㅁㅂㅅㅇㅈㅊㅋㅌㅍㅎ ㅏㅑㅓㅕㅗㅛㅜㅠㅡㅣ" },
  { lang: "ko", line: "天地玄黃 宇宙洪荒 日月盈昃 辰宿列張" },
  { lang: "en", line: "ABCDEFGHIJKLMNOPQRSTUVWXYZ" },
  { lang: "en", line: "abcdefghijklmnopqrstuvwxyz" },
  { lang: "en", line: "0123456789 !?&@#%*()[]{}.,:;'\"-+=/" },
];
/// Han characters drawn differently in Japanese, Simplified and Traditional Chinese, and Korean — the same code
/// points, so a font with language-specific forms (`locl`) shows the difference.
const COMPARE = "今令直骨角次器海述化";
const COMPARE_LANGS = [
  { lang: "ja", name: "日本語" },
  { lang: "zh-Hans", name: "简体中文" },
  { lang: "zh-Hant", name: "繁體中文" },
  { lang: "ko", name: "한국어" },
];
const VERTICAL = [
  { lang: "ja", text: "吾輩は猫である。名前はまだ無い。どこで生れたかとんと見当がつかぬ。" },
  { lang: "zh-Hant", text: "我能吞下玻璃而不傷身體。天地玄黃，宇宙洪荒。" },
];
let faces = 0;

/// The language tags to put first: the UI's, then the one Han characters are shown in.
function preferred(): string[] {
  return [currentLanguage(), contentLang() ?? ""].filter(Boolean);
}

interface Props {
  /** The font as a `data:` URL. */
  src: string;
  info: FontInfo;
  /** Shown when the webview refuses the font. */
  fallback: JSX.Element;
}

export default function FontView(props: Props) {
  const family = `ctxcairn-font-${++faces}`;
  const [text, setText] = createSignal("");
  const [size, setSize] = createSignal(16);
  const [axes, setAxes] = createSignal<Record<string, number>>({});
  const [face] = createResource(
    () => props.src,
    async (src) => {
      const face = new FontFace(family, `url("${src}")`);
      await face.load();
      return face;
    },
  );
  createEffect(() => {
    const f = face.state === "ready" ? face() : undefined;
    if (!f) return;
    document.fonts.add(f);
    onCleanup(() => document.fonts.delete(f));
  });
  // Another file starts from its own defaults.
  createEffect(() => setAxes(Object.fromEntries(props.info.axes.map((a) => [a.tag, a.default]))));

  const has = (set: string) => (props.info.coverage.find((c) => c.set === set)?.have ?? 0) > 0;
  /// Whether the font has a glyph for every character of `text` (spaces aside).
  const covers = (text: string) => {
    const r = props.info.ranges;
    for (const ch of text) {
      if (/\s/.test(ch)) continue;
      const c = ch.codePointAt(0) ?? 0;
      // Binary search over [first, last] pairs.
      let lo = 0;
      let hi = r.length / 2 - 1;
      let found = false;
      while (lo <= hi) {
        const mid = (lo + hi) >> 1;
        if (c < r[mid * 2]) hi = mid - 1;
        else if (c > r[mid * 2 + 1]) lo = mid + 1;
        else {
          found = true;
          break;
        }
      }
      if (!found) return false;
    }
    return true;
  };
  /// Lines in the languages the font can show whole, the user's own first — so a Latin font isn't shown in some other
  /// font's Hangul or kana.
  const samples = createMemo(() => {
    const first = preferred();
    const rank = (lang: string) => {
      const at = first.findIndex((p) => p === lang || p.split("-")[0] === lang);
      return at < 0 ? first.length : at;
    };
    const lines = [...SAMPLES]
      .sort((a, b) => rank(a.lang) - rank(b.lang))
      .filter((s) => s.lines.every(covers))
      .flatMap((s) => s.lines.map((line) => ({ lang: s.lang, line })));
    lines.push(...EXTRA.filter((e) => covers(e.line)));
    return lines.length ? lines : EXTRA.slice(2);
  });
  const waterfall = () => (text() ? { lang: undefined, line: text() } : samples()[0]);
  /// Language forms side by side, for a font that has the characters.
  const compare = () => covers(COMPARE) && (has("kana") || has("gb2312") || has("big5") || has("hanja"));
  const vertical = () => VERTICAL.find((v) => covers(v.text));
  const style = (px: number): JSX.CSSProperties => {
    // A tag CSS can't quote (four printable ASCII characters, no `"` or `\\`) would void the whole declaration.
    const settings = Object.entries(axes())
      .filter(([tag]) => /^[\x20-\x7e]{4}$/.test(tag) && !/["\\]/.test(tag))
      .map(([tag, v]) => `"${tag}" ${v}`)
      .join(", ");
    return { "font-family": `"${family}"`, "font-size": `${px}px`, "font-variation-settings": settings || undefined };
  };

  return (
    <Show when={face.state !== "errored"} fallback={<div class="binary-view"><div class="notice">{t("file.fontFailed")}</div>{props.fallback}</div>}>
      <div class="font-view">
        <div class="font-bar">
          <input
            type="text"
            class="font-text"
            value={text()}
            placeholder={t("file.fontSample")}
            aria-label={t("file.fontSample")}
            onInput={(e) => setText(e.currentTarget.value)}
          />
          <label class="font-control">
            <span>{t("file.fontSize")}</span>
            <input
              type="range"
              min={MIN_SIZE}
              max={MAX_SIZE}
              value={size()}
              onInput={(e) => setSize(Number(e.currentTarget.value))}
            />
            <span class="font-value">{size()}px</span>
          </label>
          <For each={props.info.axes}>
            {(a) => (
              <label class="font-control" title={a.name || a.tag}>
                <span>{a.name || a.tag}</span>
                <input
                  type="range"
                  min={a.min}
                  max={a.max}
                  step={a.max - a.min > 20 ? 1 : 0.1}
                  value={axes()[a.tag] ?? a.default}
                  onInput={(e) => setAxes({ ...axes(), [a.tag]: Number(e.currentTarget.value) })}
                />
                <span class="font-value">{Math.round((axes()[a.tag] ?? a.default) * 10) / 10}</span>
              </label>
            )}
          </For>
        </div>
        <div class="font-body">
          <FontCard info={props.info} />
          <Show when={face.state === "ready"} fallback={<div class="notice">{t("file.fontLoading")}</div>}>
            <section class="font-samples">
              <Show when={text()} fallback={<For each={samples()}>{(s) => <p lang={s.lang} style={style(size())}>{s.line}</p>}</For>}>
                <p style={style(size())}>{text()}</p>
              </Show>
            </section>
            <Show when={compare()}>
              <section class="font-compare" aria-label={t("file.fontCompare")}>
                <h3>{t("file.fontCompare")}</h3>
                <p class="dim">{t("file.fontCompareHint")}</p>
                <For each={COMPARE_LANGS}>
                  {(c) => (
                    <div class="font-step">
                      <span class="font-compare-lang" lang={c.lang}>
                        {c.name}
                      </span>
                      <span class="font-step-text" lang={c.lang} style={style(Math.max(size(), 32))}>
                        {COMPARE}
                      </span>
                    </div>
                  )}
                </For>
              </section>
            </Show>
            <Show when={vertical()}>
              {(v) => (
                <section class="font-vertical" aria-label={t("file.fontVertical")}>
                  <h3>{t("file.fontVertical")}</h3>
                  <p lang={v().lang} style={style(size())}>
                    {v().text}
                  </p>
                </section>
              )}
            </Show>
            <section class="font-waterfall" aria-label={t("file.fontSizes")}>
              <For each={SIZES}>
                {(px) => (
                  <div class="font-step">
                    <span class="font-step-size">{px}</span>
                    <span class="font-step-text" lang={waterfall().lang} style={style(px)}>
                      {waterfall().line}
                    </span>
                  </div>
                )}
              </For>
            </section>
          </Show>
        </div>
      </div>
    </Show>
  );
}

function FontCard(props: { info: FontInfo }) {
  const row = (key: MessageKey, value: JSX.Element | string | undefined) =>
    value ? (
      <div class="binary-row">
        <dt>{t(key)}</dt>
        <dd>{value}</dd>
      </div>
    ) : null;
  const link = (url: string) =>
    /^https?:\/\//i.test(url) ? (
      <a
        href={url}
        onClick={(e) => {
          e.preventDefault();
          api.openUrl(url).catch(() => undefined);
        }}
        // A middle click would otherwise open it inside the app's own window.
        onAuxClick={(e) => e.preventDefault()}
      >
        {url}
      </a>
    ) : (
      url
    );
  const i = () => props.info;
  /// The family name, and after it the name in the user's languages when the font has one.
  const family = () => {
    const own = preferred()
      .map((lang) => i().familyLocal.find((n) => n.lang === lang || n.lang.split("-")[0] === lang)?.name)
      .filter((n, k, all): n is string => !!n && all.indexOf(n) === k);
    return own.length ? `${i().family} (${own.join(", ")})` : i().family;
  };
  /// Sets every language needs, those of the user's languages, and any other the font has characters from.
  const shown = () =>
    i().coverage.filter((c) => !c.langs.length || c.have > 0 || c.langs.some((l) => preferred().some((p) => p === l || p.split("-")[0] === l)));
  return (
    <div class="binary-card font-card">
      <div class="binary-head">
        <h2>{t("file.fontInfo")}</h2>
      </div>
      <dl class="binary-meta">
        {row("file.font.family", family())}
        {row("file.font.style", i().style)}
        {row("file.font.fullName", i().fullName)}
        {row("file.font.version", i().version)}
        {row("file.font.format", i().format)}
        {row("file.font.fonts", i().fonts > 1 ? t("file.font.fontsValue", { count: formatNumber(i().fonts) }) : undefined)}
        {row("file.font.manufacturer", i().manufacturer)}
        {row("file.font.designer", i().designer)}
        {row("file.font.copyright", i().copyright)}
        {row("file.font.license", i().license)}
        {row("file.font.licenseUrl", i().licenseUrl ? link(i().licenseUrl) : undefined)}
        {row("file.font.embedding", i().embedding ? t(`file.font.embed.${i().embedding}` as MessageKey) : undefined)}
        {row("file.font.glyphs", formatNumber(i().glyphs))}
        {row("file.font.characters", formatNumber(i().characters))}
        {row(
          "file.font.axes",
          i().axes.length
            ? i()
                .axes.map((a) => `${a.name || a.tag} (${a.tag}) ${a.min}–${a.max}`)
                .join(", ")
            : undefined,
        )}
        <div class="binary-row">
          <dt>{t("file.font.coverage")}</dt>
          <dd>
            <ul class="font-coverage">
              <For each={shown()}>
                {(c) => (
                  <li classList={{ full: c.have === c.total, none: c.have === 0 }}>
                    <span>{t(`file.font.set.${c.set}` as MessageKey)}</span>
                    {/* The numbers beside it say the same to a screen reader. */}
                    <meter min={0} max={c.total} value={c.have} aria-hidden="true" />
                    <span class="mono">
                      {formatNumber(c.have)} / {formatNumber(c.total)}
                    </span>
                  </li>
                )}
              </For>
            </ul>
          </dd>
        </div>
      </dl>
    </div>
  );
}
