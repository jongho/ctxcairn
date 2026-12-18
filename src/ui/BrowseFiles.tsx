// Browsing a remote repository: the whole folder tree of one commit, and the file chosen, view only.
// The tree comes from the copy's structure (nothing fetched); a file's content is fetched when it is opened.
// It floats over the main window as a dialog with its own close button, so closing it never reads as closing the app,
// and its header is tinted in the remote color so it isn't taken for a local repository's files.
// Markdown and HTML files can be read rendered, as in edit mode: code, rendered, or both side by side, starting as the
// "Markdown · HTML default" setting says. Images in a document are read from the same commit.

import { createEffect, createSignal, For, on, onCleanup, onMount, Show } from "solid-js";
import { api, type MdRendered, type TreeEntry } from "../api";
import { contentLang, t } from "../i18n";
import { rememberView, startMdView } from "../settings";
import type { ConfirmRequest } from "./Confirm";
import { isHtml, isMarkdown, resolvePath, safeDecode } from "./EditMode";
import { addCopyButton, copyCode } from "./mdCode";
import { drawDiagrams, keepDiagrams, toggleDiagramCode } from "./mermaid";
import FileIcon from "./FileIcon";
import FileView from "./FileView";
import Icon from "./Icon";
import { modal } from "./dialogFocus";

interface Node extends TreeEntry {
  depth: number;
}

/// How a rendered-capable file shows: its code (the file viewer), rendered, or both side by side.
type DocMode = "code" | "view" | "split";

/// The starting mode, from the edit-mode setting (its "edit" is this window's "code": nothing is edited here).
const startMode = (): DocMode => {
  const mode = startMdView();
  return mode === "edit" ? "code" : mode;
};
/// Switches and remembers the choice for the "last state" setting.
const choose = (set: (m: DocMode) => void, m: DocMode) => {
  set(m);
  rememberView(true, m === "code" ? "edit" : m);
};
const rendersAsDoc = (path: string) => isMarkdown(path) || isHtml(path);

export default function BrowseFiles(props: {
  session: number;
  /** The commit whose files show. */
  commit: string;
  /** Says which commit it is: a branch name or a short id. */
  label: string;
  onError: (e: unknown) => void;
  /** Asks before a link in a document opens outside the app. */
  confirm: (request: ConfirmRequest) => void;
  onClose: () => void;
}) {
  const [rows, setRows] = createSignal<Node[]>([]);
  const [open, setOpen] = createSignal(new Set<string>());
  const [loading, setLoading] = createSignal(new Set<string>());
  const [chosen, setChosen] = createSignal<string>();
  const [cursor, setCursor] = createSignal(0);
  const [subject, setSubject] = createSignal("");
  const [mode, setMode] = createSignal<DocMode>(startMode());
  const [doc, setDoc] = createSignal<{ path: string; rendered?: MdRendered; error?: string }>();
  /// The rendered view, once it is on screen: a signal, so a document already fetched fills a view shown later.
  const [docBox, setDocBox] = createSignal<HTMLDivElement>();
  /// The press began on the backdrop. A click ending there after a drag from inside (selecting text in the file and
  /// letting go outside) lands on the backdrop too, and must not close the window.
  let pressedOutside = false;
  let tree: HTMLDivElement | undefined;

  async function list(dir: string): Promise<TreeEntry[]> {
    return api.treeList(props.session, props.commit, dir);
  }

  onMount(async () => {
    // The commit's subject, beside its id. The commit itself is in the copy, so nothing is fetched for it.
    void api.commitDetail(props.session, props.commit).then(
      (c) => setSubject(c.message.split("\n", 1)[0].trim()),
      () => undefined,
    );
    try {
      setRows((await list("")).map((e) => ({ ...e, depth: 0 })));
      tree?.focus();
    } catch (e) {
      props.onError(e);
    }
  });

  async function toggle(n: Node) {
    if (n.kind !== "dir") {
      if (n.kind === "file" || n.kind === "link") setChosen(n.path);
      return;
    }
    const at = rows().findIndex((r) => r.path === n.path);
    if (open().has(n.path)) {
      // Fold: everything below it goes.
      const prefix = `${n.path}/`;
      setRows((list) => list.filter((r) => !r.path.startsWith(prefix)));
      setOpen((s) => {
        const next = new Set(s);
        for (const p of next) if (p === n.path || p.startsWith(prefix)) next.delete(p);
        return next;
      });
      return;
    }
    if (loading().has(n.path)) return;
    setLoading((s) => new Set(s).add(n.path));
    try {
      const inside = (await list(n.path)).map((e) => ({ ...e, depth: n.depth + 1 }));
      // The folder may have gone meanwhile (a folder above it was folded): then it stays folded.
      const i = rows().findIndex((r) => r.path === n.path);
      if (i < 0) return;
      setRows((list) => [...list.slice(0, i + 1), ...inside, ...list.slice(i + 1)]);
      setOpen((s) => new Set(s).add(n.path));
      if (at >= 0) setCursor(at);
    } catch (e) {
      props.onError(e);
    } finally {
      setLoading((s) => {
        const next = new Set(s);
        next.delete(n.path);
        return next;
      });
    }
  }

  // Each file starts in the mode the setting gives, as a newly opened tab does in edit mode.
  createEffect(on(chosen, () => setMode(startMode()), { defer: true }));

  const showsDoc = () => {
    const path = chosen();
    return !!path && rendersAsDoc(path) && mode() !== "code";
  };

  // The rendered document, fetched (with what it needs from the server) when it is first shown.
  createEffect(
    on([chosen, showsDoc], ([path, shown]) => {
      if (!path || !shown || doc()?.path === path) return;
      setDoc({ path });
      // Kept only while it is still the file asked for. Switching modes meanwhile doesn't drop it: the request for
      // this file was already made, and it is not made again.
      api.mdRenderAt(props.session, props.commit, path).then(
        (rendered) => doc()?.path === path && setDoc({ path, rendered }),
        (e: unknown) => doc()?.path === path && setDoc({ path, error: errorText(e) }),
      );
    }),
  );

  const errorText = (e: unknown) => {
    const err = e as { code?: string; message?: string };
    return err?.code === "too-large" ? t("browse.docTooLarge") : (err?.message ?? String(e));
  };

  /// Puts the rendered HTML in, with copy buttons on code, diagrams drawn, and images read from the same commit.
  function fill(box: HTMLDivElement, html: string, from: string) {
    const kept = box.dataset.from === from ? keepDiagrams(box) : [];
    box.dataset.from = from;
    box.innerHTML = html;
    for (const pre of box.querySelectorAll<HTMLPreElement>("pre.md-code")) addCopyButton(pre);
    if (box.querySelector('pre.md-code[data-lang="mermaid" i]')) void drawDiagrams(box, kept, () => undefined);
    for (const img of box.querySelectorAll<HTMLImageElement>("img.md-image")) {
      const path = resolvePath(from, safeDecode(img.dataset.path ?? "", decodeURI).split("#")[0]);
      const missing = () => img.replaceWith(document.createTextNode(`[${img.alt || path || ""}]`));
      if (!path) {
        missing();
        continue;
      }
      void api.fileOpen(props.session, { commit: props.commit, path, encoding: null }).then(
        (info) => (info.image ? (img.src = info.image) : missing()),
        missing,
      );
    }
  }

  createEffect(() => {
    const d = doc();
    const box = docBox();
    if (box && d?.rendered && d.path === chosen() && box.dataset.shown !== d.path) {
      box.dataset.shown = d.path;
      fill(box, d.rendered.html, d.path);
    }
  });

  /// Goes to a heading in the document: by its id, or by a name made from its text.
  function jump(fragment: string) {
    const box = docBox();
    if (!box || !fragment) return;
    const wanted = safeDecode(fragment, decodeURIComponent);
    const headings = doc()?.rendered?.headings ?? [];
    const slug = (text: string) => text.trim().toLowerCase().replace(/[^\p{L}\p{N}\s-]/gu, "").replace(/\s+/g, "-");
    const id = headings.find((h) => h.id === fragment)?.id ?? headings.find((h) => slug(h.text) === slug(wanted))?.id ?? fragment;
    box.querySelector(`#${CSS.escape(id)}`)?.scrollIntoView({ block: "start" });
  }

  function onDocClick(e: MouseEvent) {
    const target = e.target as HTMLElement;
    const copy = target.closest<HTMLButtonElement>("button.md-code-copy");
    if (copy) return copyCode(copy);
    const toggle = target.closest<HTMLButtonElement>("button.md-code-toggle");
    if (toggle) return toggleDiagramCode(toggle);
    const anchor = target.closest<HTMLElement>("a");
    if (!anchor) return;
    e.preventDefault();
    if (!anchor.classList.contains("md-link")) return;
    const outside = anchor.dataset.href;
    if (outside) {
      // Not opened right away as the document says: where it goes is shown first.
      return props.confirm({
        title: t("edit.openOutsideTitle"),
        body: outside,
        safe: true,
        ok: t("edit.openOutside"),
        run: () => void api.openExternal(props.session, outside).catch(props.onError),
      });
    }
    const from = chosen();
    const link = anchor.dataset.path;
    if (!from || !link) return;
    const [raw, fragment] = link.split("#");
    if (!raw) return jump(fragment ?? "");
    void follow(from, safeDecode(raw, decodeURI));
  }

  /// Opens another file of the same commit here, as picking it in the tree would: as written, or with `.md` added
  /// (as edit mode does). A link to nothing there says so instead of opening an empty view.
  async function follow(from: string, target: string) {
    const direct = resolvePath(from, target);
    const missing = () => props.onError(new Error(t("edit.linkMissing", { target })));
    if (!direct) return missing();
    const dir = direct.includes("/") ? direct.slice(0, direct.lastIndexOf("/")) : "";
    try {
      const names = new Set((await list(dir)).filter((e) => e.kind === "file" || e.kind === "link").map((e) => e.path));
      const found = [direct, `${direct}.md`].find((p) => names.has(p));
      if (found) setChosen(found);
      else missing();
    } catch {
      missing();
    }
  }

  function onKey(e: KeyboardEvent) {
    const list = rows();
    const n = list[cursor()];
    if (e.key === "ArrowDown") setCursor((c) => Math.min(list.length - 1, c + 1));
    else if (e.key === "ArrowUp") setCursor((c) => Math.max(0, c - 1));
    else if (e.key === "Home") setCursor(0);
    else if (e.key === "End") setCursor(list.length - 1);
    else if (e.key === "ArrowRight" && n?.kind === "dir" && !open().has(n.path)) void toggle(n);
    else if (e.key === "ArrowLeft" && n) {
      if (n.kind === "dir" && open().has(n.path)) void toggle(n);
      else {
        const parent = n.path.includes("/") ? n.path.slice(0, n.path.lastIndexOf("/")) : undefined;
        const i = parent ? list.findIndex((r) => r.path === parent) : -1;
        if (i >= 0) setCursor(i);
      }
    } else if ((e.key === "Enter" || e.key === " ") && n) void toggle(n);
    else return;
    e.preventDefault();
    tree?.querySelector<HTMLElement>(`[data-i="${cursor()}"]`)?.scrollIntoView({ block: "nearest" });
  }

  return (
    <div
      class="overlay browse-overlay"
      onMouseDown={(e) => (pressedOutside = e.target === e.currentTarget)}
      onClick={(e) => pressedOutside && e.target === e.currentTarget && props.onClose()}
    >
      <div
        ref={modal}
        class="dialog browse-files"
        role="dialog"
        aria-label={t("browse.files")}
        onClick={(e) => e.stopPropagation()}
        onKeyDown={(e) => {
          if (e.key === "Escape" && !e.defaultPrevented) {
            e.preventDefault();
            props.onClose();
          }
        }}
      >
        <header class="browse-files-head">
          <Icon name="cloud" size={15} />
          <h2>{t("browse.files")}</h2>
          <span class="rb remote">{t("browse.viewOnlyShort")}</span>
          <span class="browse-files-commit" title={subject() ? `${props.label} ${subject()}` : props.label}>
            <span class="mono">{props.label}</span>
            <Show when={subject()}>
              <span class="browse-files-subject">{subject()}</span>
            </Show>
          </span>
          <button type="button" class="icon head-close" title={t("browse.closeFiles")} aria-label={t("browse.closeFiles")} onClick={props.onClose}>
            ×
          </button>
        </header>
        <div class="browse-files-body">
          <div
            ref={tree}
            class="browse-tree"
            role="tree"
            tabindex="0"
            aria-label={t("browse.files")}
            aria-activedescendant={rows().length > 0 ? `browse-row-${cursor()}` : undefined}
            onKeyDown={onKey}
          >
            <For each={rows()}>
              {(n, i) => (
                <div
                  id={`browse-row-${i()}`}
                  data-i={i()}
                  role="treeitem"
                  aria-level={n.depth + 1}
                  aria-expanded={n.kind === "dir" ? open().has(n.path) : undefined}
                  aria-selected={chosen() === n.path}
                  class="browse-row"
                  classList={{ cursor: cursor() === i(), on: chosen() === n.path, dim: n.kind === "submodule" }}
                  style={{ "padding-left": `${8 + n.depth * 14}px` }}
                  title={n.kind === "submodule" ? t("browse.submodule") : n.path}
                  onClick={() => (setCursor(i()), void toggle(n))}
                >
                  <span class="browse-caret">{n.kind === "dir" ? (open().has(n.path) ? "▾" : "▸") : ""}</span>
                  <Show when={n.kind === "submodule"} fallback={<FileIcon name={n.name} dir={n.kind === "dir"} open={open().has(n.path)} />}>
                    <Icon name="submodule" size={14} />
                  </Show>
                  <span>{n.name}</span>
                  <Show when={loading().has(n.path)}>
                    <span class="dim">…</span>
                  </Show>
                </div>
              )}
            </For>
          </div>
          <div class="browse-view">
            <Show when={chosen()} keyed fallback={<p class="dim browse-empty">{t("browse.pickFile")}</p>}>
              {(path) => (
                <>
                  <Show when={rendersAsDoc(path)}>
                    <header class="viewer-bar browse-doc-bar">
                      <span class="viewer-path" title={path}>
                        {path}
                      </span>
                      <span class="spacer" />
                      <div class="segmented" role="group" aria-label={t("browse.docMode")}>
                        <button type="button" classList={{ on: mode() === "code" }} aria-pressed={mode() === "code"} onClick={() => choose(setMode, "code")}>
                          <Icon name="file" size={12} />
                          <span>{t("browse.code")}</span>
                        </button>
                        <button type="button" classList={{ on: mode() === "view" }} aria-pressed={mode() === "view"} onClick={() => choose(setMode, "view")}>
                          <Icon name="eye" size={12} />
                          <span>{t("edit.view")}</span>
                        </button>
                        <button type="button" classList={{ on: mode() === "split" }} aria-pressed={mode() === "split"} onClick={() => choose(setMode, "split")}>
                          <Icon name="columns" size={12} />
                          <span>{t("edit.split")}</span>
                        </button>
                      </div>
                    </header>
                  </Show>
                  <div class="browse-stage" classList={{ split: mode() === "split" && rendersAsDoc(path) }}>
                    <Show when={!showsDoc() || mode() === "split"}>
                      <FileView session={props.session} commit={props.commit} path={path} hidePath={rendersAsDoc(path)} />
                    </Show>
                    <Show when={showsDoc()}>
                      <Show
                        when={!doc()?.error}
                        fallback={<p class="error-line browse-doc-error">{doc()?.error}</p>}
                      >
                        <div
                          ref={(el) => {
                            setDocBox(el);
                            onCleanup(() => docBox() === el && setDocBox(undefined));
                          }}
                          class="md-body"
                          classList={{ "md-html": isHtml(path) }}
                          lang={contentLang()}
                          tabIndex={0}
                          aria-busy={!doc()?.rendered}
                          onClick={onDocClick}
                        />
                      </Show>
                    </Show>
                  </div>
                </>
              )}
            </Show>
          </div>
        </div>
      </div>
    </div>
  );
}
