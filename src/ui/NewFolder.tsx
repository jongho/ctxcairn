// "New folder" dialog: makes an empty folder, as a Git repository from the start unless the user says otherwise.

import { createSignal, Show } from "solid-js";
import { api, isTauri, pickFolder } from "../api";
import { t } from "../i18n";
import { modal } from "./dialogFocus";

export default function NewFolder(props: {
  /** The parent folder to suggest. */
  parent: string;
  /** Git can be run: starting as a repository is offered. */
  git: boolean;
  /** `initError`: making it a repository failed; shown once the folder is open (opening clears the error line). */
  onCreated: (path: string, repo: boolean, parent: string, initError?: unknown) => void;
  onError: (e: unknown) => void;
  onClose: () => void;
}) {
  const [parent, setParent] = createSignal(props.parent);
  const [name, setName] = createSignal("");
  const [repo, setRepo] = createSignal(props.git);
  const [busy, setBusy] = createSignal(false);
  const ready = () => !busy() && !!parent().trim() && !!name().trim();

  async function create() {
    if (!ready()) return;
    setBusy(true);
    try {
      const { path } = await api.folderCreate(parent().trim(), name().trim());
      let made = false;
      let initError: unknown;
      if (repo()) {
        try {
          // An empty folder: only the .gitignore, nothing worth a first commit yet.
          const preview = await api.initPreview(path);
          const result = await api.repoInit({ path, branch: preview.defaultBranch, templates: ["os"], ignore: [], identity: null, firstCommit: null, remote: null });
          made = !!result.path;
        } catch (e) {
          // The folder exists now, so trying again here would fail on "already exists": it opens as a plain folder,
          // where it can still be made a repository.
          initError = e;
        }
      }
      props.onCreated(path, made, parent().trim(), initError);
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
        class="dialog worktree-create"
        role="dialog"
        aria-label={t("newFolder.title")}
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
        <h2>{t("newFolder.title")}</h2>
        <div class="init-field">
          <label for="new-folder-parent">{t("newFolder.parent")}</label>
          <span class="init-path">
            <input id="new-folder-parent" type="text" value={parent()} onInput={(e) => setParent(e.currentTarget.value)} spellcheck={false} />
            <Show when={isTauri}>
              <button
                type="button"
                class="secondary"
                disabled={busy()}
                onClick={async () => {
                  const picked = await pickFolder();
                  if (picked) setParent(picked);
                }}
              >
                {t("newFolder.browse")}
              </button>
            </Show>
          </span>
        </div>
        <label class="init-field">
          <span>{t("newFolder.name")}</span>
          <input type="text" value={name()} onInput={(e) => setName(e.currentTarget.value)} ref={(el) => queueMicrotask(() => el.focus())} spellcheck={false} />
        </label>
        <Show when={props.git}>
          <label class="check">
            <input type="checkbox" checked={repo()} onChange={(e) => setRepo(e.currentTarget.checked)} />
            {t("newFolder.gitStart")}
          </label>
        </Show>
        <div class="row end">
          <button type="button" class="secondary" disabled={!!busy()} onClick={props.onClose}>
            {t("confirm.cancel")}
          </button>
          <button type="submit" disabled={!ready()}>
            {t("newFolder.create")}
          </button>
        </div>
      </form>
    </div>
  );
}
