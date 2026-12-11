// The open folder or repository and the repositories inside it, as a tree, to move between them with the mouse or keys.
//
// The top is where the trail of repositories gone into starts (the open one when none). Every repository on the trail is
// unfolded. A repository already visited shows the repositories inside it as it listed them; any other is looked into
// (without opening it) when unfolded.

import { createEffect, createMemo, createSignal, For, onMount, Show } from "solid-js";
import { api, type NestedRepo } from "../api";
import { holdsFolded } from "../fold";
import { t } from "../i18n";
import { composing } from "../ime";
import { modal } from "./dialogFocus";
import { followCursor } from "./followCursor";
import Icon from "./Icon";
import { keyOf } from "../shortcuts";

export interface TreeStep {
  path: string;
  name: string;
}

type Kind = NestedRepo["kind"] | "top";

interface Child {
  rel: string;
  kind: Kind;
}

interface Row {
  path: string;
  /** Shown: the path below the row above it, or the top's name. */
  label: string;
  depth: number;
  kind: Kind;
  /** The repositories (or folder) around it, outermost first: the trail when it is opened. */
  ancestors: TreeStep[];
  /** Whether it has repositories inside. `undefined`: not looked into yet. */
  children: Child[] | undefined;
  open: boolean;
  current: boolean;
  /** On the trail from the top to the open one. */
  onTrail: boolean;
}

/// Repositories inside each folder looked at, by absolute path, for as long as the app runs.
const known = new Map<string, Child[]>();

const trim = (path: string) => path.replace(/[\\/]+$/, "");
const join = (root: string, rel: string) => `${trim(root)}/${rel}`;
const baseName = (path: string) => trim(path).split(/[\\/]/).pop() || path;

/// Keeps what the open repository listed inside it, so the tree shows it after going elsewhere.
export function rememberNested(path: string, list: NestedRepo[]) {
  known.set(
    trim(path),
    list.filter((n) => n.kind !== "worktree").map((n) => ({ rel: n.path, kind: n.kind })),
  );
}

interface Props {
  /** The trail and the open one last: the folder or repository the tree starts at first. */
  chain: TreeStep[];
  session: number;
  /** Opens `path`, with `trail` as the way back out. */
  onGo: (path: string, trail: TreeStep[]) => void;
  /** Adds the open repository to the repository list. Absent when it is there. */
  onRegister?: () => void;
  onClose: () => void;
}

export default function RepoTree(props: Props) {
  const chain = () => props.chain.map((s) => ({ ...s, path: trim(s.path) }));
  const current = () => chain()[chain().length - 1]?.path ?? "";
  const [lists, setLists] = createSignal(new Map(known));
  const [opened, setOpened] = createSignal(new Set(chain().map((s) => s.path)));
  const [loading, setLoading] = createSignal(new Set<string>());
  const [heads, setHeads] = createSignal<Record<string, string>>({});
  const [query, setQuery] = createSignal("");
  const [at, setAt] = createSignal(-1);
  let list: HTMLUListElement | undefined;
  let input!: HTMLInputElement;
  followCursor(at, () => list);

  const store = (path: string, children: Child[]) => {
    known.set(path, children);
    setLists((m) => new Map(m).set(path, children));
  };

  /// Looks into a folder not visited, once.
  async function look(path: string) {
    if (lists().has(path) || loading().has(path)) return;
    setLoading((s) => new Set(s).add(path));
    const found = await api.nestedScan(path).catch(() => [] as string[]);
    store(path, found.map((rel) => ({ rel, kind: "repo" as const })));
    setLoading((s) => {
      const next = new Set(s);
      next.delete(path);
      return next;
    });
  }

  onMount(async () => {
    input.focus();
    // The open one is read fresh; the ones around it are looked into if no visit left their list.
    const here = current();
    const mine = await api.nestedList(props.session).catch(() => undefined);
    if (mine) {
      rememberNested(here, mine);
      setLists((m) => new Map(m).set(here, known.get(here)!));
    }
    for (const step of chain().slice(0, -1)) void look(step.path);
  });

  /// What is inside `path`: as listed or looked into, with the next step of the trail always there.
  const childrenOf = (path: string, index: number): Child[] | undefined => {
    const found = lists().get(path);
    const next = index >= 0 ? chain()[index + 1] : undefined;
    if (!next) return found;
    const rel = next.path.startsWith(`${path}/`) ? next.path.slice(path.length + 1) : undefined;
    if (!rel) return found;
    const all = found ?? [];
    return all.some((c) => c.rel === rel) ? all : [...all, { rel, kind: "repo" as const }].sort((a, b) => a.rel.localeCompare(b.rel));
  };

  const rows = createMemo(() => {
    const steps = chain();
    const top = steps[0];
    if (!top) return [] as Row[];
    const q = query().trim();
    const out: Row[] = [];
    // Depth first. With a search, every row looked into shows, kept when it or one inside it matches.
    const walk = (path: string, label: string, kind: Kind, depth: number, ancestors: TreeStep[]): boolean => {
      const index = steps.findIndex((s) => s.path === path);
      const children = childrenOf(path, index);
      const open = q ? true : opened().has(path);
      const row: Row = { path, label, depth, kind, ancestors, children, open, current: path === current(), onTrail: index >= 0 };
      const at = out.length;
      out.push(row);
      let inside = false;
      if (open && children) {
        const name = index >= 0 ? steps[index].name : baseName(path);
        for (const c of children) {
          if (walk(join(path, c.rel), c.rel, c.kind, depth + 1, [...ancestors, { path, name }])) inside = true;
        }
      }
      const keep = !q || inside || holdsFolded(label, q);
      if (!keep) out.splice(at);
      return keep;
    };
    walk(top.path, top.name, "top", 0, []);
    return out;
  });

  // A search looks into what wasn't looked into yet, a level at a time, so it finds repositories in folded ones too.
  createEffect(() => {
    if (!query().trim()) return;
    const unlooked: string[] = [];
    const visit = (path: string, index: number) => {
      const children = childrenOf(path, index);
      if (!children) return void unlooked.push(path);
      for (const c of children) {
        const child = join(path, c.rel);
        if (c.kind !== "submodule-missing") visit(child, chain().findIndex((s) => s.path === child));
      }
    };
    if (chain()[0]) visit(chain()[0].path, 0);
    for (const path of unlooked.slice(0, 20)) void look(path);
  });

  // The cursor starts on the open one.
  createEffect(() => {
    if (at() >= 0) return;
    const i = rows().findIndex((r) => r.current);
    if (i >= 0) setAt(i);
  });

  // Branches of the rows shown, read from files once each.
  createEffect(() => {
    const missing = rows()
      .filter((r) => r.kind !== "submodule-missing" && !(r.path in heads()))
      .map((r) => r.path);
    if (missing.length === 0) return;
    setHeads((h) => ({ ...h, ...Object.fromEntries(missing.map((p) => [p, ""])) }));
    void api
      .repoHeads(missing)
      .then((found) => setHeads((h) => ({ ...h, ...Object.fromEntries(found.map((b, i) => [missing[i], b.folder ? "" : b.branch || b.head?.slice(0, 8) || ""])) })))
      .catch(() => {});
  });

  function setOpen(row: Row, open: boolean) {
    setOpened((s) => {
      const next = new Set(s);
      if (open) next.add(row.path);
      else next.delete(row.path);
      return next;
    });
    if (open && !row.children) void look(row.path);
  }

  const canUnfold = (row: Row) => row.children === undefined || row.children.length > 0;

  function go(row: Row | undefined) {
    if (!row || row.kind === "submodule-missing") return;
    props.onClose();
    if (!row.current) props.onGo(row.path, row.ancestors);
  }

  function onKey(e: KeyboardEvent) {
    const list = rows();
    const row = list[at()];
    const move = (to: number) => setAt(Math.max(0, Math.min(list.length - 1, to)));
    // Left and right move in the text while there is some; otherwise they fold and unfold, as in a tree.
    const sideways = query() === "";
    if (e.key === "Enter" && !composing(e)) go(row);
    else if (e.key === "ArrowDown") move(at() + 1);
    else if (e.key === "ArrowUp" && !e.altKey) move(at() - 1);
    else if (e.key === "PageDown") move(at() + 10);
    else if (e.key === "PageUp") move(at() - 10);
    else if (e.key === "ArrowRight" && sideways && row) {
      if (!row.open && canUnfold(row)) setOpen(row, true);
      else if (row.open && row.children?.length) move(at() + 1);
    } else if ((e.key === "ArrowLeft" && sideways) || (e.key === "ArrowUp" && e.altKey)) {
      if (!row) return;
      if (e.key === "ArrowLeft" && row.open && row.depth > 0 && canUnfold(row)) setOpen(row, false);
      else {
        // To the row around it.
        for (let i = at() - 1; i >= 0; i--) if (list[i].depth < row.depth) return void (setAt(i), e.preventDefault());
      }
    } else return;
    e.preventDefault();
  }

  return (
    <div class="overlay" onClick={props.onClose}>
      <div
        ref={modal}
        class="palette repo-tree"
        role="dialog"
        aria-label={t("tree.title")}
        onClick={(e) => e.stopPropagation()}
        // Here, not on the field: the keys keep working after a click elsewhere in the dialog.
        onKeyDown={(e) => {
          // Escape, or the arrow keys that opened it (Ctrl/⌘ Shift ↑ or ↓, Alt ↓): the field has no use for them.
          const arrow = e.key === "ArrowUp" || e.key === "ArrowDown";
          const opener =
            ((e.metaKey || e.ctrlKey) && e.shiftKey && !e.altKey && arrow) ||
            (e.altKey && !e.ctrlKey && !e.metaKey && !e.shiftKey && e.key === "ArrowDown");
          if (e.key === "Escape" || opener) {
            e.preventDefault();
            e.stopPropagation();
            props.onClose();
          } else onKey(e);
        }}
      >
        <input
          ref={input}
          type="text"
          placeholder={t("tree.placeholder")}
          value={query()}
          onInput={(e) => {
            setQuery(e.currentTarget.value);
            setAt(0);
          }}
          role="combobox"
          aria-expanded="true"
          aria-controls="repo-tree-list"
          aria-activedescendant={at() >= 0 ? `repo-tree-${at()}` : undefined}
          spellcheck={false}
        />
        <ul ref={list} id="repo-tree-list" role="tree" aria-label={t("tree.title")}>
          <For each={rows()}>
            {(row, i) => (
              <li
                id={`repo-tree-${i()}`}
                role="treeitem"
                aria-level={row.depth + 1}
                aria-expanded={canUnfold(row) ? row.open : undefined}
                aria-selected={i() === at()}
                aria-current={row.current ? "true" : undefined}
                aria-disabled={row.kind === "submodule-missing" ? "true" : undefined}
                classList={{ on: i() === at(), head: row.current, trail: row.onTrail, dim: row.kind === "submodule-missing" }}
                style={{ "padding-left": `${8 + row.depth * 16}px` }}
                title={row.kind === "submodule-missing" ? t("folder.submoduleMissingTip") : row.path}
                onMouseEnter={() => setAt(i())}
                onClick={() => go(row)}
              >
                <span
                  class="tree-fold"
                  aria-hidden="true"
                  onClick={(e) => {
                    if (!canUnfold(row) || query()) return;
                    e.stopPropagation();
                    setAt(i());
                    setOpen(row, !row.open);
                    input.focus();
                  }}
                >
                  {loading().has(row.path) ? "…" : canUnfold(row) ? (row.open ? "▾" : "▸") : ""}
                </span>
                <span class="palette-icon">
                  <Icon name="repo" />
                </span>
                <span class="tree-name">
                  <Show when={row.current}>
                    <span class="head-mark" aria-hidden="true">
                      ●{" "}
                    </span>
                  </Show>
                  {row.label}
                </span>
                <Show when={row.kind === "submodule" || row.kind === "submodule-missing"}>
                  <span class="tree-worktree">{t(row.kind === "submodule" ? "work.submodule" : "folder.submoduleMissing")}</span>
                </Show>
                <span class="dim tree-branch">{heads()[row.path] ?? ""}</span>
              </li>
            )}
          </For>
          <Show when={rows().length === 0}>
            <li class="dim">{t("tree.none")}</li>
          </Show>
        </ul>
        <footer class="repo-tree-foot dim">
          <span>{t("tree.keys", { up: keyOf("repoUp") })}</span>
          <span class="spacer" />
          <Show when={props.onRegister}>
            {(register) => (
              <button type="button" class="link" onClick={() => (register()(), props.onClose())}>
                {t("nested.registerThis")}
              </button>
            )}
          </Show>
        </footer>
      </div>
    </div>
  );
}
