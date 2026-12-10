// "Make a Git repository" dialog. Reads what the folder holds first, then suggests a .gitignore, flags files better
// kept out, and offers a first commit when nothing stands in the way.

import { createMemo, createSignal, For, onCleanup, onMount, Show } from "solid-js";
import { api, type InitPreview, type InitResult } from "../api";
import { formatBytes, formatNumber, type MessageKey, t } from "../i18n";
import { copyText } from "./ContextMenu";
import { modal } from "./dialogFocus";

/** The `.gitignore` templates the core knows, in the order shown. */
const TEMPLATES = ["os", "node", "rust", "python", "go", "java", "dotnet", "editor"] as const;

/** Places that need the user to confirm before anything is made. */
const DANGEROUS = ["home", "root", "system"];

export default function InitRepo(props: { path: string; onDone: (result: InitResult) => Promise<void>; onError: (e: unknown) => void; onClose: () => void }) {
  const [preview, setPreview] = createSignal<InitPreview>();
  const [branch, setBranch] = createSignal("");
  const [templates, setTemplates] = createSignal<string[]>([]);
  const [keepOut, setKeepOut] = createSignal<string[]>([]);
  /// Repositories inside go in `.gitignore` (or are left as they are: the first commit leaves them out either way).
  const [ignoreNested, setIgnoreNested] = createSignal(true);
  const [firstCommit, setFirstCommit] = createSignal(false);
  const [message, setMessage] = createSignal("Initial commit");
  const [name, setName] = createSignal("");
  const [email, setEmail] = createSignal("");
  const [globalIdentity, setGlobalIdentity] = createSignal(true);
  const [remote, setRemote] = createSignal("");
  const [placeOk, setPlaceOk] = createSignal(false);
  const [busy, setBusy] = createSignal(false);

  // Closed before the preview came: its answer, or its failure, is no longer this dialog's to act on.
  let disposed = false;
  onCleanup(() => (disposed = true));
  onMount(async () => {
    try {
      const p = await api.initPreview(props.path);
      if (disposed) return;
      setPreview(p);
      setBranch(p.defaultBranch);
      setTemplates(p.templates);
      setKeepOut(p.risky.map((r) => r.path));
      setFirstCommit(p.firstCommit);
    } catch (e) {
      if (disposed) return;
      props.onError(e);
      props.onClose();
    }
  });

  const dangerous = () => preview()?.warnings.some((w) => DANGEROUS.includes(w)) ?? false;
  const needsIdentity = () => firstCommit() && !(preview()?.identity.name && preview()?.identity.email);
  const ready = () =>
    !busy() &&
    !!preview()?.git &&
    !preview()?.alreadyRepo &&
    !!branch().trim() &&
    (!dangerous() || placeOk()) &&
    (!needsIdentity() || (!!name().trim() && !!email().trim()));
  /** Why the first commit was turned off, if it was. */
  const offReason = createMemo((): MessageKey | undefined => {
    const p = preview();
    if (!p || p.firstCommit || p.files.count === 0) return undefined;
    return p.warnings.includes("many-files") ? "init.firstCommitOffMany" : "init.firstCommitOffRisky";
  });

  const toggle = (list: string[], item: string) => (list.includes(item) ? list.filter((x) => x !== item) : [...list, item]);

  async function create() {
    if (!ready()) return;
    setBusy(true);
    try {
      const result = await api.repoInit({
        path: props.path,
        branch: branch().trim(),
        templates: templates(),
        ignore: [...keepOut(), ...(ignoreNested() ? (preview()?.nested ?? []).map((n) => `${n}/`) : [])],
        identity: needsIdentity() ? { name: name().trim(), email: email().trim(), global: globalIdentity() } : null,
        firstCommit: firstCommit() ? { message: message().trim() } : null,
        remote: remote().trim() || null,
      });
      // Busy until the repository has opened, so the dialog can't be closed or run again halfway.
      await props.onDone(result);
    } catch (e) {
      props.onError(e);
    } finally {
      setBusy(false);
    }
  }

  return (
    <div class="overlay" onClick={() => !busy() && props.onClose()}>
      <form
        ref={modal}
        class="dialog worktree-create init-repo"
        role="dialog"
        aria-label={t("init.title")}
        onClick={(e) => e.stopPropagation()}
        onSubmit={(e) => {
          e.preventDefault();
          void create();
        }}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.preventDefault();
            e.stopPropagation();
            if (!busy()) props.onClose();
          }
        }}
      >
        <h2>{t("init.title")}</h2>
        <Show when={preview()} fallback={<p class="dim">{t("init.reading")}</p>}>
          {(p) => (
            <>
              <div class="init-field">
                <label for="init-location">{t("init.location")}</label>
                <span class="init-path">
                  <input id="init-location" type="text" value={p().path} readOnly spellcheck={false} />
                  <button type="button" class="secondary" onClick={() => copyText(p().path)}>
                    {t("menu.copyPath")}
                  </button>
                </span>
              </div>
              <Show when={!p().git}>
                <p class="notice error">{t("init.gitMissing")}</p>
              </Show>
              <Show when={p().alreadyRepo}>
                <p class="notice warn">{t("init.alreadyRepo")}</p>
              </Show>
              <For each={p().warnings}>
                {(w) => (
                  <p class="notice" classList={{ error: DANGEROUS.includes(w), warn: !DANGEROUS.includes(w) }}>
                    {w === "inside-repo"
                      ? t("init.warn.insideRepo", { repo: p().insideRepo ?? "" })
                      : w === "nested-repos"
                      ? t("init.warn.nestedRepos", { count: p().nested.length })
                      : t(
                          (
                            {
                              home: "init.warn.home",
                              root: "init.warn.root",
                              system: "init.warn.system",
                              "sync-folder": "init.warn.syncFolder",
                              "many-files": "init.warn.manyFiles",
                            } as Record<string, MessageKey>
                          )[w] ?? "init.warn.manyFiles",
                        )}
                  </p>
                )}
              </For>
              <Show when={dangerous()}>
                <label class="check">
                  <input type="checkbox" checked={placeOk()} onChange={(e) => setPlaceOk(e.currentTarget.checked)} />
                  {t("init.confirmPlace")}
                </label>
              </Show>
              <label class="init-field">
                <span>{t("init.branch")}</span>
                <input type="text" value={branch()} onInput={(e) => setBranch(e.currentTarget.value)} spellcheck={false} />
              </label>
              <div class="init-field">
                <span>
                  {t("init.gitignore")}
                  <Show when={p().gitignoreExists}>
                    <span class="dim"> — {t("init.gitignoreAppend")}</span>
                  </Show>
                </span>
                <div class="init-chips">
                  <For each={TEMPLATES}>
                    {(id) => (
                      <button type="button" class="secondary small-button" classList={{ on: templates().includes(id) }} aria-pressed={templates().includes(id)} onClick={() => setTemplates((l) => toggle(l, id))}>
                        {id}
                      </button>
                    )}
                  </For>
                </div>
              </div>
              <Show when={p().risky.length > 0}>
                <div class="init-field">
                  <span>{t("init.risky")}</span>
                  <For each={p().risky}>
                    {(r) => (
                      <label class="check">
                        <input type="checkbox" checked={keepOut().includes(r.path)} onChange={() => setKeepOut((l) => toggle(l, r.path))} />
                        <code>{r.path}</code>
                        <span class="dim">{r.reason === "secret" ? t("init.riskySecret") : t("init.riskyLarge", { size: formatBytes(r.size) })}</span>
                      </label>
                    )}
                  </For>
                </div>
              </Show>
              <Show when={p().nested.length > 0}>
                <div class="init-field">
                  <span>{t("init.nested")}</span>
                  <div class="init-nested-list">
                    <For each={p().nested}>{(n) => <code>{n}</code>}</For>
                  </div>
                  <label class="check">
                    <input type="radio" name="init-nested" checked={ignoreNested()} onChange={() => setIgnoreNested(true)} />
                    {t("init.nestedIgnore")}
                  </label>
                  <label class="check">
                    <input type="radio" name="init-nested" checked={!ignoreNested()} onChange={() => setIgnoreNested(false)} />
                    {t("init.nestedLeave")}
                  </label>
                </div>
              </Show>
              <label class="check">
                <input type="checkbox" checked={firstCommit()} disabled={p().files.count === 0} onChange={(e) => setFirstCommit(e.currentTarget.checked)} />
                {t("init.firstCommit")}
                <span class="dim">
                  {t("init.firstCommitFiles", { count: `${formatNumber(p().files.count)}${p().files.truncated ? "+" : ""}`, size: formatBytes(p().files.bytes) })}
                </span>
              </label>
              <Show when={offReason()}>{(key) => <p class="dim worktree-hint">{t(key())}</p>}</Show>
              <Show when={firstCommit()}>
                <label class="init-field">
                  <span>{t("init.message")}</span>
                  <input type="text" value={message()} onInput={(e) => setMessage(e.currentTarget.value)} />
                </label>
                <Show
                  when={needsIdentity()}
                  fallback={
                    <p class="dim worktree-hint">
                      {t("init.identity")}: {p().identity.name} &lt;{p().identity.email}&gt;
                    </p>
                  }
                >
                  <div class="init-field">
                    <span>{t("init.identity")}</span>
                    <input type="text" placeholder={t("init.identityName")} value={name()} onInput={(e) => setName(e.currentTarget.value)} />
                    <input type="email" placeholder={t("init.identityEmail")} value={email()} onInput={(e) => setEmail(e.currentTarget.value)} />
                    <div class="segmented" role="group">
                      <button type="button" classList={{ on: !globalIdentity() }} onClick={() => setGlobalIdentity(false)}>
                        {t("init.identityLocal")}
                      </button>
                      <button type="button" classList={{ on: globalIdentity() }} onClick={() => setGlobalIdentity(true)}>
                        {t("init.identityGlobal")}
                      </button>
                    </div>
                    <Show when={globalIdentity()}>
                      <span class="dim worktree-hint">{t("init.identityGlobalHint")}</span>
                    </Show>
                  </div>
                </Show>
              </Show>
              <details class="init-remote">
                <summary>{t("init.remote")}</summary>
                <input type="text" placeholder="https://…" value={remote()} onInput={(e) => setRemote(e.currentTarget.value)} spellcheck={false} />
              </details>
            </>
          )}
        </Show>
        <div class="row end">
          <button type="button" class="secondary" disabled={!!busy()} onClick={props.onClose}>
            {t("confirm.cancel")}
          </button>
          <button type="submit" disabled={!ready()}>
            {busy() ? t("init.creating") : t("init.create")}
          </button>
        </div>
      </form>
    </div>
  );
}
