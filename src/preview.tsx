/* @refresh reload */
// The preview app's window: one file, read-only. It has no repository, folder, or editor.

import { createResource, createSignal, Match, onCleanup, onMount, Show, Switch } from "solid-js";
import { render } from "solid-js/web";
import { api } from "./api";
import { t, userLanguages } from "./i18n";
import { guardComposition } from "./ime";
import { shortcutKey } from "./shortcuts";
import "./theme";
import Confirm, { type ConfirmRequest } from "./ui/Confirm";
import FileView from "./ui/FileView";
import PreviewDoc, { hasPreviewDoc } from "./ui/PreviewDoc";
import { zoomIn, zoomOut, zoomReset } from "./zoom";
import "./app.css";

guardComposition();

function Preview() {
  // The languages lean the encoding guess, so they are set before the file is read.
  const [file] = createResource(async () => {
    await api.setLanguages(userLanguages()).catch(() => {});
    return { here: await api.previewFile() };
  });
  const [confirming, setConfirming] = createSignal<ConfirmRequest>();
  let find: (() => boolean) | undefined;
  const pick = () => void api.previewPick().catch((e) => console.error("preview_pick", e));

  const onKey = (e: KeyboardEvent) => {
    if (!(e.metaKey || e.ctrlKey) || e.altKey) return;
    const key = shortcutKey(e);
    if (key === "=" || key === "+") zoomIn();
    else if (key === "-") zoomOut();
    else if (key === "0") zoomReset();
    else if (key === "o" && !e.shiftKey) pick();
    else if (key === "f" && !e.shiftKey) find?.();
    else return;
    e.preventDefault();
  };
  onMount(() => window.addEventListener("keydown", onKey));
  onCleanup(() => window.removeEventListener("keydown", onKey));

  const openMain = () =>
    void api.previewOpenMain().catch((e) => {
      console.error("preview_open_main", e);
      setConfirming({ title: t("preview.noMain"), body: "", ok: t("settings.close"), safe: true, single: true, run: () => {} });
    });

  const empty = (message: string, detail?: string) => (
    <div class="preview-empty">
      <p>{message}</p>
      {detail && <p class="dim">{detail}</p>}
      <button type="button" class="secondary" onClick={pick}>
        {t("preview.open")}
      </button>
    </div>
  );

  return (
    <div class="app">
      <Switch>
        <Match when={file.error}>{empty(t("preview.failed"), String(file.error?.message ?? file.error))}</Match>
        <Match when={file()?.here}>
          {(here) => {
            const { name, mainApp } = here();
            const actions = () => (
              <Show when={mainApp}>
                <button type="button" class="secondary small-button" title={t("preview.openMainHint")} onClick={openMain}>
                  {t("preview.openMain")}
                </button>
              </Show>
            );
            const viewer = () => (
              <FileView session={0} commit={null} path={name} hidePath actions={mainApp ? actions() : undefined} confirm={setConfirming} findHandle={(open) => (find = open)} />
            );
            return (
              <Show when={hasPreviewDoc(name)} fallback={viewer()}>
                <PreviewDoc session={0} path={name} actions={actions()} confirm={setConfirming} findHandle={(open) => (find = open)} fallback={viewer()} />
              </Show>
            );
          }}
        </Match>
        <Match when={file()}>{empty(t("preview.empty"))}</Match>
      </Switch>
      <Show when={confirming()}>{(request) => <Confirm request={request()} onClose={() => setConfirming(undefined)} />}</Show>
    </div>
  );
}

render(() => <Preview />, document.getElementById("root") as HTMLElement);
