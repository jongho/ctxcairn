// Repositories inside the open folder: a list to see them at a glance and open one.
//
// Shown above the explorer of a plain folder, and as the overview in Git mode there. Reading it opens no sessions:
// branch, commit, and time come from files for all of them, and the number of changes (a `git status` each) only for
// the first ones, or when asked.

import { createEffect, createResource, createSignal, For, on, Show } from "solid-js";
import { api, type NestedRepo, type RepoBadge } from "../api";
import { formatNumber, formatTime, t } from "../i18n";
import { registerRepo } from "./repoStore";

/// Up to this many get their changes counted right away.
const COUNTED = 50;

interface Props {
  session: number;
  /// The open folder, absolute.
  root: string;
  /// `panel`: above the explorer, folded to one line unless opened. `overview`: the whole Git-mode area.
  variant: "panel" | "overview";
  /// The panel starts open (most of the folder is repositories).
  startOpen?: boolean;
  /// Opens one, by its path relative to the folder.
  onOpen: (rel: string) => void;
  /// Bumped when the repositories inside came or went.
  rev?: number;
  /// On screen. Changes are counted (a `git status` each) only then: the overview stays mounted while Edit mode shows.
  shown?: boolean;
  /// Shows them in the Manage window, under what is open.
  onManage?: () => void;
}

/// Whether a panel was left open or closed, per folder, for as long as the app runs.
const openState = new Map<string, boolean>();

const join = (root: string, rel: string) => `${root.replace(/[\\/]+$/, "")}/${rel}`;

export default function NestedRepos(props: Props) {
  const [list] = createResource(
    () => [props.session, props.rev ?? 0] as const,
    async ([session]) => (await api.nestedList(session).catch(() => [] as NestedRepo[])).filter((n) => n.kind !== "worktree"),
  );
  const [badges, setBadges] = createSignal<Record<string, RepoBadge>>({});
  /// The folder whose changes are being counted, if any. Per folder, so a count left running for the folder before
  /// doesn't hold up the next one's.
  const [counting, setCounting] = createSignal<string>();
  // Until opened or closed by hand, the panel follows `startOpen`, which is known only once the explorer has listed.
  const [chosen, setChosen] = createSignal(openState.get(props.root));
  createEffect(on(() => props.root, (root) => setChosen(openState.get(root)), { defer: true }));
  const open = () => props.shown !== false && (props.variant === "overview" || (chosen() ?? !!props.startOpen));

  async function count(rels: string[]) {
    if (rels.length === 0) return;
    const root = props.root;
    setCounting(root);
    try {
      const full = await api.repoBadges(rels.map((r) => join(root, r)), true);
      // Another folder opened in the meantime.
      if (root !== props.root) return;
      setBadges((b) => ({ ...b, ...Object.fromEntries(full.map((x, i) => [rels[i], x])) }));
    } finally {
      if (counting() === root) setCounting(undefined);
    }
  }

  createEffect(
    on(list, async (found) => {
      setBadges({});
      if (!found || found.length === 0) return;
      const usable = found.filter((n) => n.kind !== "submodule-missing").map((n) => n.path);
      const light = await api.repoHeads(usable.map((r) => join(props.root, r))).catch(() => [] as RepoBadge[]);
      // A newer list came in the meantime.
      if (list() !== found) return;
      // Counted ones that came back first stay: they say more.
      const counted = (b: Record<string, RepoBadge>) => Object.fromEntries(Object.entries(b).filter(([, x]) => !x.light));
      setBadges((b) => ({ ...Object.fromEntries(light.map((x, i) => [usable[i], x])), ...counted(b) }));
    }),
  );

  function toggle() {
    const next = !open();
    setChosen(next);
    openState.set(props.root, next);
  }
  // Changes are counted for what is on screen, once the list is open.
  createEffect(
    on([open, list] as const, ([isOpen, found]) => {
      if (!isOpen || !found) return;
      const missing = found.filter((n) => n.kind !== "submodule-missing" && badges()[n.path]?.light !== false).map((n) => n.path);
      if (missing.length > 0 && counting() !== props.root) void count(missing.slice(0, COUNTED));
    }),
  );

  const uncounted = () => (list() ?? []).filter((n) => badges()[n.path]?.light).map((n) => n.path);

  const Row = (p: { repo: NestedRepo }) => {
    const b = () => badges()[p.repo.path];
    return (
      <button
        type="button"
        class="nested-row"
        disabled={p.repo.kind === "submodule-missing"}
        title={p.repo.kind === "submodule-missing" ? t("folder.submoduleMissingTip") : join(props.root, p.repo.path)}
        onClick={() => props.onOpen(p.repo.path)}
      >
        <span class="nested-path">{p.repo.path}</span>
        <Show when={p.repo.kind !== "repo"}>
          <span class="tree-worktree" classList={{ dim: p.repo.kind === "submodule-missing" }}>
            {t(p.repo.kind === "submodule" ? "work.submodule" : "folder.submoduleMissing")}
          </span>
        </Show>
        <span class="dim nested-branch">{b()?.branch || b()?.head || ""}</span>
        <span class="dim nested-time">{b()?.lastCommit != null ? formatTime(b()!.lastCommit!) : ""}</span>
        <span class="dim nested-changes">
          <Show when={b() && !b()!.light}>
            {b()!.changes > 0 ? t("nested.changes", { count: formatNumber(b()!.changes) }) : t("nested.clean")}
            <Show when={b()!.ahead > 0}> ↑{b()!.ahead}</Show>
            <Show when={b()!.behind > 0}> ↓{b()!.behind}</Show>
          </Show>
        </span>
      </button>
    );
  };

  return (
    <Show when={(list() ?? []).length > 0}>
      <section class={`nested-repos nested-${props.variant}`}>
        <header class="nested-head">
          <Show when={props.variant === "panel"} fallback={<h3>{t("nested.title", { count: formatNumber(list()!.length) })}</h3>}>
            <button
              type="button"
              class="quiet nested-toggle"
              aria-expanded={open()}
              title={t("nested.title", { count: formatNumber(list()!.length) })}
              onClick={toggle}
            >
              {open() ? "▾" : "▸"} {t("nested.short", { count: formatNumber(list()!.length) })}
            </button>
          </Show>
          <span class="spacer" />
          <Show when={open() && uncounted().length > 0}>
            <button type="button" class="quiet small-button" disabled={counting() === props.root} onClick={() => void count(uncounted())}>
              {t("nested.count")}
            </button>
          </Show>
          <Show when={props.onManage}>
            {(manage) => (
              <button type="button" class="quiet small-button" onClick={() => manage()()}>
                {t("nested.showInManage")}
              </button>
            )}
          </Show>
          <button
            type="button"
            class="quiet small-button"
            title={t("nested.registerAllTip")}
            onClick={() => {
              for (const n of list() ?? []) if (n.kind !== "submodule-missing") registerRepo(join(props.root, n.path));
            }}
          >
            {props.variant === "panel" ? t("nested.registerAllShort") : t("nested.registerAll")}
          </button>
        </header>
        <Show when={open()}>
          <div class="nested-list">
            <For each={list()}>{(repo) => <Row repo={repo} />}</For>
          </div>
        </Show>
      </section>
    </Show>
  );
}
