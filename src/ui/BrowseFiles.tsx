// Browsing a remote repository: the whole folder tree of one commit, and the file chosen, view only.
// The tree comes from the copy's structure (nothing fetched); a file's content is fetched when it is opened.
// It floats over the main window as a dialog with its own close button, so closing it never reads as closing the app,
// and its header is tinted in the remote color so it isn't taken for a local repository's files.

import { createSignal, For, onMount, Show } from "solid-js";
import { api, type TreeEntry } from "../api";
import { t } from "../i18n";
import FileIcon from "./FileIcon";
import FileView from "./FileView";
import Icon from "./Icon";
import { modal } from "./dialogFocus";

interface Node extends TreeEntry {
  depth: number;
}

export default function BrowseFiles(props: {
  session: number;
  /** The commit whose files show. */
  commit: string;
  /** Says which commit it is: a branch name or a short id. */
  label: string;
  onError: (e: unknown) => void;
  onClose: () => void;
}) {
  const [rows, setRows] = createSignal<Node[]>([]);
  const [open, setOpen] = createSignal(new Set<string>());
  const [loading, setLoading] = createSignal(new Set<string>());
  const [chosen, setChosen] = createSignal<string>();
  const [cursor, setCursor] = createSignal(0);
  const [subject, setSubject] = createSignal("");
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
              {(path) => <FileView session={props.session} commit={props.commit} path={path} />}
            </Show>
          </div>
        </div>
      </div>
    </div>
  );
}
