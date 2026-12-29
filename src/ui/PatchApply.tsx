// Applying a patch: from a file (picked or dropped on the window) or text (pasted or on the clipboard), to the working
// folder, to it and staged, or as the commits it was made from.
//
// What it changes and whether it applies are checked first (`git apply --check`), so a choice that won't work is off
// with git's reason beside it.

import { createEffect, createResource, createSignal, For, on, Show } from "solid-js";
import { api, pickPatch, type PatchInfo, type PatchSource, type PatchTarget, type WorkStatus } from "../api";
import { formatNumber, type MessageKey, t } from "../i18n";
import { modal } from "./dialogFocus";

const TARGETS: { to: PatchTarget; label: MessageKey; hint: MessageKey }[] = [
  { to: "commit", label: "patch.toCommit", hint: "patch.toCommitHint" },
  { to: "index", label: "patch.toIndex", hint: "patch.toIndexHint" },
  { to: "work", label: "patch.toWork", hint: "patch.toWorkHint" },
];

/** Shown at most. The rest are counted. */
const FILES_SHOWN = 30;

export default function PatchApply(props: {
  session: number;
  /** The patch to start with: a dropped file, or the clipboard's text. Absent: one is chosen here. */
  source?: PatchSource;
  onApplied: (status: WorkStatus, to: PatchTarget) => void;
  onError: (e: unknown) => void;
  onClose: () => void;
}) {
  const [source, setSource] = createSignal<PatchSource | undefined>(props.source);
  const [busy, setBusy] = createSignal(false);
  const [problem, setProblem] = createSignal("");
  const [info, { refetch }] = createResource(source, async (s): Promise<PatchInfo | undefined> => {
    setProblem("");
    try {
      return await api.patchInspect(props.session, s);
    } catch (e) {
      setProblem(e instanceof Error ? e.message : String((e as { message?: string })?.message ?? e));
      return undefined;
    }
  });
  const [to, setTo] = createSignal<PatchTarget>("work");
  // Commits are made again when the patch has them; otherwise the working folder, as `git apply` does.
  createEffect(on(info, (i) => i && setTo(i.commits.length > 0 && !i.indexError ? "commit" : "work")));

  const whyNot = (target: PatchTarget, i: PatchInfo): string | undefined => {
    if (target === "commit" && i.commits.length === 0) return t("patch.noCommits");
    // `git am` applies to the working folder and the index together.
    const error = target === "work" ? i.workError : i.indexError;
    return error ?? undefined;
  };
  const close = () => !busy() && props.onClose();
  const label = () => {
    const s = source();
    if (!s) return "";
    if ("file" in s) return s.file;
    return t("patch.pasted", { count: formatNumber(s.text.split("\n").length) });
  };

  async function fromClipboard() {
    const text = await navigator.clipboard.readText().catch(() => "");
    if (text.trim()) setSource({ text });
    else setProblem(t("patch.clipboardEmpty"));
  }

  async function apply() {
    const s = source();
    const i = info();
    if (!s || !i || info.loading || whyNot(to(), i) || busy()) return;
    setBusy(true);
    try {
      const status = await api.patchApply(props.session, s, to(), i.token);
      props.onApplied(status, to());
      props.onClose();
    } catch (e) {
      props.onError(e);
      void refetch();
    } finally {
      setBusy(false);
    }
  }

  return (
    <div class="overlay" onClick={close}>
      <div
        ref={modal}
        class="dialog patch-apply"
        role="dialog"
        aria-label={t("patch.applyTitle")}
        onClick={(e) => e.stopPropagation()}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.preventDefault();
            e.stopPropagation();
            close();
          }
        }}
        // Pasting anywhere in the dialog takes the text as the patch, line ends as they are.
        onPaste={(e) => {
          const text = e.clipboardData?.getData("text/plain") ?? "";
          if (!text.trim()) return;
          e.preventDefault();
          setSource({ text });
        }}
      >
        <h2>{t("patch.applyTitle")}</h2>
        <div class="row">
          <button
            type="button"
            class="secondary"
            disabled={busy()}
            onClick={async () => {
              const file = await pickPatch();
              if (file) setSource({ file });
            }}
          >
            {t("patch.chooseFile")}
          </button>
          <button type="button" class="secondary" disabled={busy()} onClick={() => void fromClipboard()}>
            {t("patch.fromClipboard")}
          </button>
          <span class="dim patch-source" title={label()}>
            {label() || t("patch.sourceHint")}
          </span>
        </div>
        <Show when={problem()}>
          <pre class="notice warn patch-problem">{problem()}</pre>
        </Show>
        <Show when={info.loading}>
          <p class="dim">{t("patch.checking")}</p>
        </Show>
        <Show when={!info.loading && info()}>
          {(i) => (
            <>
              <Show when={i().commits.length > 0}>
                <div class="patch-commits">
                  <span class="dim">{t("patch.commits", { count: formatNumber(i().commits.length) })}</span>
                  <ul class="confirm-list">
                    <For each={i().commits.slice(0, 8)}>{(subject) => <li>{subject}</li>}</For>
                    <Show when={i().commits.length > 8}>
                      <li class="dim">… +{i().commits.length - 8}</li>
                    </Show>
                  </ul>
                </div>
              </Show>
              <span class="dim">{t("patch.files", { count: formatNumber(i().files.length) })}</span>
              <ul class="confirm-list patch-files">
                <For each={i().files.slice(0, FILES_SHOWN)}>
                  {(f) => (
                    <li>
                      <span class="file-name">{f.oldPath ? `${f.oldPath} → ${f.path}` : f.path}</span>
                      <Show when={f.added != null} fallback={<span class="dim"> {t("patch.binary")}</span>}>
                        <span class="plus"> +{f.added}</span>
                        <span class="minus"> −{f.removed}</span>
                      </Show>
                    </li>
                  )}
                </For>
                <Show when={i().files.length > FILES_SHOWN}>
                  <li class="dim">… +{i().files.length - FILES_SHOWN}</li>
                </Show>
              </ul>
              <Show when={i().applied}>
                <p class="notice">{t("patch.alreadyApplied")}</p>
              </Show>
              <div class="patch-targets" role="radiogroup" aria-label={t("patch.target")}>
                <For each={TARGETS}>
                  {(target) => (
                    <label class="check patch-target" classList={{ dim: !!whyNot(target.to, i()) }}>
                      <input
                        type="radio"
                        name="patch-target"
                        checked={to() === target.to}
                        disabled={!!whyNot(target.to, i())}
                        onChange={() => setTo(target.to)}
                      />
                      <span>
                        {t(target.label)}
                        <span class="dim patch-target-hint">{whyNot(target.to, i()) ?? t(target.hint)}</span>
                      </span>
                    </label>
                  )}
                </For>
              </div>
            </>
          )}
        </Show>
        <div class="row end">
          <button class="secondary" disabled={busy()} onClick={close}>
            {t("confirm.cancel")}
          </button>
          <button disabled={busy() || info.loading || !info() || !!whyNot(to(), info()!)} onClick={() => void apply()}>
            {busy() ? t("patch.applying") : t("patch.apply")}
          </button>
        </div>
      </div>
    </div>
  );
}
