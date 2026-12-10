// The dialog shown when git asks for a password.
//
// Values received are sent only to the core's broker. They're not kept in screen state (gone when the dialog closes)
// and not written to storage (localStorage). With "remember", the core holds them in memory only.

import { createSignal, Match, onMount, Show, Switch } from "solid-js";
import { api } from "../api";
import { t } from "../i18n";
import { modal } from "./dialogFocus";

export interface AuthRequest {
  id: number;
  kind: string;
  text: string;
  target: string;
  user: string | null;
}

export default function AuthDialog(props: { request: AuthRequest; onDone: (answered: boolean) => void }) {
  const [name, setName] = createSignal(props.request.user ?? "");
  const [secret, setSecret] = createSignal("");
  const [remember, setRemember] = createSignal(false);
  let first: HTMLInputElement | undefined;
  onMount(() => first?.focus());

  const kind = () => props.request.kind;
  const ready = () => (kind() === "username" ? name().trim() !== "" && secret() !== "" : kind() === "confirm" || secret() !== "");

  // One answer per prompt: a double click or Enter during the round trip must not answer (or cancel) twice.
  let sent = false;
  async function answer(value: string, password: string | null) {
    if (sent) return;
    sent = true;
    await api.authAnswer(props.request.id, value, password, remember()).catch(() => undefined);
    props.onDone(true);
  }
  async function cancel() {
    if (sent) return;
    sent = true;
    await api.authCancel(props.request.id).catch(() => undefined);
    props.onDone(false);
  }
  const submit = () => (kind() === "username" ? answer(name().trim(), secret()) : answer(secret(), null));

  return (
    // Clicking outside doesn't close it — git is waiting for an answer, so cancel vs. answer must be explicit.
    <div class="overlay">
      <form
        ref={modal}
        class="dialog auth"
        role={kind() === "confirm" ? "alertdialog" : "dialog"}
        aria-label={t(kind() === "confirm" ? "auth.confirmTitle" : "auth.title")}
        onSubmit={(e) => {
          e.preventDefault();
          if (ready()) void submit();
        }}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.preventDefault();
            e.stopPropagation();
            void cancel();
          }
        }}
      >
        <h2>{t(kind() === "confirm" ? "auth.confirmTitle" : "auth.title")}</h2>
        <Show when={props.request.target}>
          <p class="auth-target">{props.request.target}</p>
        </Show>
        <Switch>
          <Match when={kind() === "confirm"}>
            {/* Questions such as whether to trust an unknown host. Shows what ssh said as is. */}
            <pre class="auth-text">{props.request.text}</pre>
          </Match>
          <Match when={kind() === "username"}>
            <label>
              <span>{t("auth.username")}</span>
              <input ref={first} type="text" autocomplete="off" spellcheck={false} value={name()} onInput={(e) => setName(e.currentTarget.value)} />
            </label>
            <label>
              <span>{t("auth.password")}</span>
              <input type="password" autocomplete="off" value={secret()} onInput={(e) => setSecret(e.currentTarget.value)} />
            </label>
            <p class="dim auth-hint">{t("auth.tokenHint")}</p>
          </Match>
          <Match when={true}>
            <Show when={props.request.user}>{(user) => <p class="dim">{t("auth.asUser", { user: user() })}</p>}</Show>
            <label>
              <span>{t(kind() === "passphrase" ? "auth.passphrase" : "auth.password")}</span>
              <input ref={first} type="password" autocomplete="off" value={secret()} onInput={(e) => setSecret(e.currentTarget.value)} />
            </label>
            <Show when={kind() === "other"}>
              <pre class="auth-text">{props.request.text}</pre>
            </Show>
          </Match>
        </Switch>
        <Show when={kind() !== "confirm"}>
          <label class="check">
            <input type="checkbox" checked={remember()} onChange={(e) => setRemember(e.currentTarget.checked)} />
            <span>
              {t("auth.remember")}
              <br />
              <small class="dim">{t("auth.rememberHint")}</small>
            </span>
          </label>
        </Show>
        <div class="row end">
          <Show
            when={kind() === "confirm"}
            fallback={
              <>
                <button type="button" class="secondary" onClick={() => void cancel()}>
                  {t("confirm.cancel")}
                </button>
                <button type="submit" disabled={!ready()}>
                  {t("auth.login")}
                </button>
              </>
            }
          >
            <button type="button" class="secondary" onClick={() => void answer("no", null)}>
              {t("auth.no")}
            </button>
            <button type="button" onClick={() => void answer("yes", null)}>
              {t("auth.yes")}
            </button>
          </Show>
        </div>
      </form>
    </div>
  );
}
