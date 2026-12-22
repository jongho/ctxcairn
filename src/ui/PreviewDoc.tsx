// The preview app's views of files that edit mode shows in more than one way: Markdown and HTML rendered, and JSON,
// YAML, and XML tidied. View only, with no way to the source. What can't be shown so (too large, not text) is left to
// the file viewer.

import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { openSearchPanel } from "@codemirror/search";
import { createResource, type JSX, Match, onCleanup, onMount, Show, Switch } from "solid-js";
import { api, type MdRendered, type TextView } from "../api";
import { contentLang, t } from "../i18n";
import { settings } from "../settings";
import { loadLanguage, viewOnly } from "./codeEditor";
import type { ConfirmRequest } from "./Confirm";
import { createDocFind } from "./docFind";
import { isHtml, isMarkdown, prettyKind } from "./fileKinds";
import { copyCode } from "./mdCode";
import { toggleDiagramCode } from "./mermaid";
import { fillDocument, jumpTo } from "./renderedDoc";

interface Props {
  session: number;
  path: string;
  /** Buttons at the end of the bar. */
  actions: JSX.Element;
  confirm: (request: ConfirmRequest) => void;
  findHandle: (open: () => boolean) => void;
  /** The file viewer, for a file that can't be shown rendered or tidied. */
  fallback: JSX.Element;
}

type Loaded = { md: MdRendered } | { text: TextView } | undefined;

/// Whether a file is shown rendered or tidied. An SVG is XML too, but it is shown as a picture.
export const hasPreviewDoc = (path: string) => isMarkdown(path) || isHtml(path) || (!!prettyKind(path) && !/\.svg$/i.test(path));

export default function PreviewDoc(props: Props) {
  const [loaded] = createResource(async (): Promise<{ data: Loaded }> => {
    try {
      if (isMarkdown(props.path) || isHtml(props.path)) return { data: { md: await api.mdRender(props.session, props.path) } };
      const text = await api.textView(props.session, props.path, true);
      if (text.reason) return { data: undefined };
      await loadLanguage(props.path);
      return { data: { text } };
    } catch (e) {
      // The file viewer reads the file itself, and says what is wrong if it can't either.
      console.error("preview", e);
      return { data: undefined };
    }
  });
  const md = () => {
    const data = loaded()?.data;
    return data && "md" in data ? data.md : undefined;
  };
  const text = () => {
    const data = loaded()?.data;
    return data && "text" in data ? data.text : undefined;
  };

  return (
    <Switch>
      <Match when={md()}>{(doc) => <Rendered {...props} doc={doc()} />}</Match>
      <Match when={text()}>{(view) => <Tidied {...props} view={view()} />}</Match>
      <Match when={loaded()}>{props.fallback}</Match>
    </Switch>
  );
}

function Rendered(props: Props & { doc: MdRendered }) {
  let box!: HTMLDivElement;
  const find = createDocFind(() => box);
  const refind = () => find.isOpen() && find.run(false);
  props.findHandle(() => (find.open(), true));
  onMount(() => {
    fillDocument(box, props.doc.html, props.path, {
      image: (path) => api.fileOpen(props.session, { commit: null, path, encoding: null }).then((info) => info.image),
      onDiagram: refind,
    });
    // So that the arrow and Page keys scroll at once.
    box.focus({ preventScroll: true });
  });

  function onClick(e: MouseEvent) {
    const target = e.target as HTMLElement;
    const copy = target.closest<HTMLButtonElement>("button.md-code-copy");
    if (copy) return copyCode(copy);
    const toggle = target.closest<HTMLButtonElement>("button.md-code-toggle");
    if (toggle) {
      toggleDiagramCode(toggle);
      refind();
      return;
    }
    const anchor = target.closest<HTMLElement>("a");
    if (!anchor) return;
    e.preventDefault();
    if (!anchor.classList.contains("md-link")) return;
    const outside = anchor.dataset.href;
    if (outside) {
      return props.confirm({
        title: t("edit.openOutsideTitle"),
        body: outside,
        safe: true,
        ok: t("edit.openOutside"),
        run: () => void api.openUrl(outside).catch((err) => console.error("open_external", err)),
      });
    }
    const link = anchor.dataset.path ?? "";
    if (link.startsWith("#")) return jumpTo(box, props.doc.headings, link.slice(1));
    if (link) props.confirm({ title: t("preview.linkTitle"), body: link, note: t("preview.linkBody"), ok: t("settings.close"), safe: true, single: true, run: () => {} });
  }

  return (
    <div class="viewer">
      <header class="viewer-bar">
        <span class="spacer" />
        {props.actions}
      </header>
      <div class={`edit-stage is-viewing md-w-${settings.mdWidth} view-bg-${settings.editBackground} view-tint-${settings.editTint}`}>
        <find.Bar />
        <div
          ref={box}
          class="md-body"
          classList={{ "md-html": isHtml(props.path) }}
          lang={contentLang()}
          tabIndex={0}
          onClick={onClick}
          onKeyDown={(e) => {
            if (e.key !== "Escape" || !find.isOpen()) return;
            find.close();
            e.preventDefault();
          }}
        />
      </div>
    </div>
  );
}

function Tidied(props: Props & { view: TextView }) {
  let box!: HTMLDivElement;
  onMount(() => {
    const view = new EditorView({ parent: box, state: EditorState.create({ doc: props.view.text, extensions: viewOnly(props.path, true) }) });
    onCleanup(() => view.destroy());
    props.findHandle(() => openSearchPanel(view));
    view.focus();
  });
  return (
    <div class="viewer">
      <header class="viewer-bar">
        <span class="spacer" />
        {props.actions}
      </header>
      <Show when={props.view.note}>
        <div class="notice warn">{t("edit.prettyFailed", { why: props.view.note })}</div>
      </Show>
      <div class={`edit-stage is-viewing view-bg-${settings.editBackground} view-tint-${settings.editTint}`}>
        <div ref={box} class="edit-editor edit-viewer" lang={contentLang()} />
      </div>
    </div>
  );
}
