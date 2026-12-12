// Branch switch dialog. Opens from the branch button at the top — so in any mode you can see the current branch and move right away.
// Type to narrow by name and press Enter to switch. Picking a remote-only branch goes to a local branch tracking it.
// A branch checked out in another worktree can't be checked out here too, so picking it opens that worktree.

import { composing } from "../ime";
import { createMemo, createSignal, For, Show } from "solid-js";
import type { BranchList, Summary } from "../api";
import { t } from "../i18n";
import Icon from "./Icon";
import { fuzzy } from "./repoStore";
import { followCursor } from "./followCursor";
import { modal } from "./dialogFocus";

interface Item {
  name: string;
  remote: boolean;
  current: boolean;
  note: string;
  /** Path of another worktree that has it checked out. */
  elsewhere: string | null;
}

export default function BranchSwitch(props: {
  branches: BranchList;
  refs: Summary["refs"];
  onPick: (name: string) => void;
  onOpenWorktree: (path: string) => void;
  onClose: () => void;
}) {
  const [query, setQuery] = createSignal("");
  const [at, setAt] = createSignal(0);
  let list: HTMLUListElement | undefined;
  followCursor(at, () => list);

  const items = createMemo<Item[]>(() => {
    const local = props.branches.branches;
    const tracked = new Set(local.map((b) => b.upstream).filter(Boolean));
    const locals: Item[] = local.map((b) => ({
      name: b.name,
      remote: false,
      current: b.current,
      elsewhere: b.worktree,
      // The folder name keeps the note short; the full path is the row's tooltip.
      note: b.worktree ? t("branch.inWorktree", { path: b.worktree.split(/[\\/]/).filter(Boolean).pop() ?? b.worktree }) : [b.ahead ? `↑${b.ahead}` : "", b.behind ? `↓${b.behind}` : "", b.gone ? t("branch.gone") : (b.upstream ?? t("branch.noUpstream"))].filter(Boolean).join(" "),
    }));
    // Remote branches already tracked by a local branch are excluded. Showing the same thing twice is confusing.
    const remotes: Item[] = props.refs
      .filter((r) => r.kind === "remote" && !r.name.endsWith("/HEAD") && !tracked.has(r.name))
      .map((r) => ({ name: r.name, remote: true, current: false, elsewhere: null, note: t("branch.remoteOnly") }));
    const all = [...locals, ...remotes];
    const q = query().trim();
    if (!q) return all;
    return all
      .map((item) => ({ item, score: fuzzy(item.name, q) }))
      .filter((x) => x.score > 0)
      .sort((a, b) => b.score - a.score)
      .map((x) => x.item);
  });

  function pick(item: Item | undefined) {
    if (!item) return;
    if (item.current) return props.onClose();
    if (item.elsewhere) return props.onOpenWorktree(item.elsewhere);
    props.onPick(item.name);
  }

  return (
    <div class="overlay" onClick={props.onClose}>
      <div ref={modal} class="dialog palette branch-switch" role="dialog" aria-label={t("branch.switchTitle")} onClick={(e) => e.stopPropagation()}>
        <input
          type="text"
          placeholder={t("branch.switchPlaceholder")}
          value={query()}
          ref={(el) => queueMicrotask(() => el.focus())}
          onInput={(e) => (setQuery(e.currentTarget.value), setAt(0))}
          onKeyDown={(e) => {
            if (e.key === "ArrowDown") setAt((i) => Math.max(0, Math.min(items().length - 1, i + 1)));
            else if (e.key === "ArrowUp") setAt((i) => Math.max(0, i - 1));
            else if (e.key === "Enter" && !composing(e)) pick(items()[at()]);
            else if (e.key === "Escape") props.onClose();
            else return;
            e.preventDefault();
            e.stopPropagation();
          }}
          spellcheck={false}
        />
        <ul ref={list}>
          <Show when={items().length > 0} fallback={<li class="dim">{t("branch.noMatch")}</li>}>
            <For each={items()}>
              {(item, i) => (
                <li
                  classList={{ on: at() === i(), current: item.current, elsewhere: !!item.elsewhere }}
                  title={item.elsewhere ?? undefined}
                  onMouseEnter={() => setAt(i())}
                  onClick={() => pick(item)}
                >
                  <span class="branch-check">{item.current ? <Icon name="check" size={12} /> : ""}</span>
                  <span class="branch-name" classList={{ remote: item.remote }}>
                    {item.name}
                  </span>
                  <span class="dim branch-note">{item.note}</span>
                </li>
              )}
            </For>
          </Show>
        </ul>
        <p class="dim branch-foot">{t("branch.switchFoot")}</p>
      </div>
    </div>
  );
}
