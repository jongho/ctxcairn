// "Open Remote" dialog: an address, opened to browse without cloning (view only).

import { createSignal, For, onCleanup, onMount, Show } from "solid-js";
import { api, onEvent } from "../api";
import { formatNumber, type MessageKey, t } from "../i18n";
import { describeUrl, type HostKind, remoteKey } from "../remoteUrl";
import { settings } from "../settings";
import { modal } from "./dialogFocus";
import Icon from "./Icon";

const HOSTS: Record<HostKind, MessageKey> = {
  github: "host.github",
  gitlab: "host.gitlab",
  bitbucket: "host.bitbucket",
  forgejo: "host.forgejo",
  git: "host.git",
};

const PROTOCOLS: Record<string, MessageKey> = {
  https: "protocol.https",
  http: "protocol.http",
  ssh: "protocol.ssh",
  git: "protocol.git",
};

/// A recent address's short name: the repository, without `.git`.
function repoName(url: string): string {
  const last = url.replace(/[\\/]+$/, "").split(/[/:]/).pop() ?? url;
  return last.replace(/\.git$/i, "") || url;
}

/// What kind of server a recent address is on and how it is reached, as the Open window marks its rows.
/// `git@host:…` reads as SSH, and `http://` stands out as unencrypted.
function RecentBadges(props: { url: string }) {
  const about = () => describeUrl(props.url);
  return (
    <Show when={about()?.protocol !== "local" ? about() : undefined}>
      {(a) => (
        <span class="row-badges">
          <span class="rb">{t(HOSTS[a().kind])}</span>
          <span class="rb" classList={{ warn: a().protocol === "http" }}>
            {t(PROTOCOLS[a().protocol])}
          </span>
        </span>
      )}
    </Show>
  );
}

/// Why an address didn't open, in words the user can act on. `clone`: cloning may still work.
function failure(e: unknown): { text: string; clone: boolean } {
  const err = e as { code?: string; message?: string };
  const msg = err?.message ?? String(e);
  if (err?.code === "cancelled") return { text: t("browse.cancelled"), clone: false };
  if (/filter|partial clone|does not support|not support/i.test(msg)) return { text: t("browse.noFilter"), clone: true };
  if (/empty repository|cloned an empty/i.test(msg)) return { text: t("browse.empty"), clone: true };
  if (/repository not found|404/i.test(msg)) return { text: t("browse.notFound"), clone: false };
  if (err?.code === "auth" || /Authentication failed|could not read Username|Permission denied/i.test(msg)) return { text: t("browse.authFailed"), clone: false };
  if (err?.code === "network" || /Could not resolve|unable to access|Connection (refused|timed out)|not found/i.test(msg)) return { text: t("browse.unreachable"), clone: false };
  return { text: msg, clone: false };
}

export default function RemoteOpen(props: {
  url?: string;
  /** Opens `url` right away, as when it was picked from a list of addresses opened before. */
  start?: boolean;
  /** Opens the copy at `path`, made from `url`. */
  onOpened: (path: string, url: string) => Promise<void> | void;
  /** Goes to Clone with this address instead. */
  onClone: (url: string) => void;
  onClose: () => void;
}) {
  const [url, setUrl] = createSignal(props.url ?? "");
  const [busy, setBusy] = createSignal(false);
  const [phase, setPhase] = createSignal("");
  const [error, setError] = createSignal<{ text: string; clone: boolean }>();
  const about = () => describeUrl(url());
  const ready = () => !busy() && !!about() && about()!.protocol !== "local";

  // A clone reports its progress as session 0.
  const stop = onEvent((e) => {
    if (busy() && e.type === "jobProgress" && e.session === 0) setPhase(e.percent != null ? `${e.phase} ${formatNumber(e.percent)}%` : e.phase);
  });
  onCleanup(stop);

  onMount(() => {
    if (props.start) void go();
  });

  async function go() {
    if (!ready()) return;
    const address = url().trim();
    setBusy(true);
    setError(undefined);
    setPhase("");
    try {
      const path = await api.browseOpen(address);
      await props.onOpened(path, address);
    } catch (e) {
      setError(failure(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div class="overlay" onClick={() => !busy() && props.onClose()}>
      <form
        ref={modal}
        class="dialog remote-open"
        role="dialog"
        aria-label={t("browse.openTitle")}
        onClick={(e) => e.stopPropagation()}
        onSubmit={(e) => {
          e.preventDefault();
          void go();
        }}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.preventDefault();
            e.stopPropagation();
            if (!busy()) props.onClose();
          }
        }}
      >
        <h2>{t("browse.openTitle")}</h2>
        <label class="init-field">
          <span class="remote-open-label">
            <span>{t("browse.address")}</span>
            <span class="dim remote-open-about" aria-live="polite">
              <Show when={url().trim()}>
                <Show when={about()} fallback={<span class="warn">{t("browse.badAddress")}</span>}>
                  {(a) => (
                    <Show when={a().protocol !== "local"} fallback={<span class="warn">{t("browse.localAddress")}</span>}>
                      {`${t(HOSTS[a().kind])} · ${t(PROTOCOLS[a().protocol])}`}
                      <Show when={a().protocol === "http"}>
                        <span class="warn">{` · ${t("manage.remoteInsecure")}`}</span>
                      </Show>
                    </Show>
                  )}
                </Show>
              </Show>
            </span>
          </span>
          <input
            type="text"
            value={url()}
            placeholder="https://github.com/owner/repo"
            disabled={busy()}
            onInput={(e) => (setUrl(e.currentTarget.value), setError(undefined))}
            ref={(el) => queueMicrotask(() => el.focus())}
            spellcheck={false}
            autocomplete="off"
          />
        </label>
        <Show when={settings.recentRemotes.length > 0 && !busy()}>
          <div class="remote-open-recent" role="group" aria-label={t("browse.recent")}>
            <div class="open-section">{t("browse.recent")}</div>
            <For each={settings.recentRemotes.slice(0, 6)}>
              {(r) => (
                <button
                  type="button"
                  class="open-row remote-recent-row"
                  classList={{ on: !!url().trim() && remoteKey(url()) === remoteKey(r) }}
                  title={r}
                  onClick={() => (setUrl(r), setError(undefined))}
                  onDblClick={() => (setUrl(r), void go())}
                >
                  <span class="repo-icon" aria-hidden="true">
                    <Icon name="cloud" size={14} />
                  </span>
                  <span class="repo-body">
                    <span class="repo-top">
                      <span class="repo-name">{repoName(r)}</span>
                      <span class="spacer" />
                      <RecentBadges url={r} />
                    </span>
                    <span class="repo-path mono">
                      <span class="repo-path-tail">{r}</span>
                    </span>
                  </span>
                </button>
              )}
            </For>
          </div>
        </Show>
        <Show when={error()}>
          {(e) => (
            <p class="error-line" role="alert">
              {e().text}
            </p>
          )}
        </Show>
        <div class="remote-open-foot">
          <p class="dim">{busy() ? phase() || t("browse.opening") : t("browse.viewOnly")}</p>
          <div class="row end">
            <button type="button" class="secondary" disabled={busy() || !about() || about()!.protocol === "local"} onClick={() => props.onClone(url().trim())}>
              {t("manage.clone")}
            </button>
            <span class="spacer" />
            <Show
              when={busy()}
              fallback={
                <button type="button" class="secondary" onClick={props.onClose}>
                  {t("confirm.cancel")}
                </button>
              }
            >
              <button type="button" class="secondary" onClick={() => void api.repoCloneCancel()}>
                {t("manage.cloneStop")}
              </button>
            </Show>
            <button type="submit" disabled={!ready()}>
              {t("browse.open")}
            </button>
          </div>
        </div>
      </form>
    </div>
  );
}
