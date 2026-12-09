// Font preview: what the font says about itself, then type samples at a chosen size, sizes side by side, and the
// variable axes. The font is loaded through the FontFace API under a name of its own, and dropped again when the view closes.

import { createEffect, createMemo, createResource, createSignal, For, type JSX, onCleanup, Show } from "solid-js";
import { api, type FontInfo } from "../api";
import { formatNumber, type MessageKey, t } from "../i18n";

const SIZES = [12, 16, 20, 24, 32, 48, 64, 96];
const MIN_SIZE = 8;
const MAX_SIZE = 200;
const SAMPLE_KO = "다람쥐 헌 쳇바퀴에 타고파";
const SAMPLE_EN = "The quick brown fox jumps over the lazy dog.";
let faces = 0;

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
  /// Lines in the scripts the font covers, so a Latin font isn't shown in some other font's Hangul.
  const samples = createMemo(() => {
    const lines: string[] = [];
    if (has("hangul")) lines.push(SAMPLE_KO, "키스의 고유 조건은 입술끼리 만나야 하고 특별한 기술은 필요치 않다.");
    if (has("jamo")) lines.push("ㄱㄴㄷㄹㅁㅂㅅㅇㅈㅊㅋㅌㅍㅎ ㅏㅑㅓㅕㅗㅛㅜㅠㅡㅣ");
    if (has("hanja")) lines.push("天地玄黃 宇宙洪荒 日月盈昃 辰宿列張");
    if (has("latin") || !lines.length) {
      lines.push(SAMPLE_EN, "ABCDEFGHIJKLMNOPQRSTUVWXYZ", "abcdefghijklmnopqrstuvwxyz", "0123456789 !?&@#%*()[]{}.,:;'\"-+=/");
    }
    return lines;
  });
  const waterfall = () => text() || (has("hangul") ? `${SAMPLE_KO} ${SAMPLE_EN}` : SAMPLE_EN);
  const style = (px: number): JSX.CSSProperties => {
    const settings = Object.entries(axes())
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
              <Show when={text()} fallback={<For each={samples()}>{(line) => <p style={style(size())}>{line}</p>}</For>}>
                <p style={style(size())}>{text()}</p>
              </Show>
            </section>
            <section class="font-waterfall" aria-label={t("file.fontSizes")}>
              <For each={SIZES}>
                {(px) => (
                  <div class="font-step">
                    <span class="font-step-size">{px}</span>
                    <span class="font-step-text" style={style(px)}>
                      {waterfall()}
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
          void api.openUrl(url);
        }}
      >
        {url}
      </a>
    ) : (
      url
    );
  const i = () => props.info;
  return (
    <div class="binary-card font-card">
      <div class="binary-head">
        <h2>{t("file.fontInfo")}</h2>
      </div>
      <dl class="binary-meta">
        {row("file.font.family", i().familyKo ? `${i().family} (${i().familyKo})` : i().family)}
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
              <For each={i().coverage}>
                {(c) => (
                  <li classList={{ full: c.have === c.total, none: c.have === 0 }}>
                    <span>{t(`file.font.set.${c.set}` as MessageKey)}</span>
                    <meter min={0} max={c.total} value={c.have} />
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
