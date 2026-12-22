// Conflict resolution. Splits a file into segments and picks which side to use per conflicting segment.
//
// Shows common ancestor, ours, and theirs side by side, with the result below. When editing by hand,
// only that segment turns into a text box. Once everything is picked, "Mark resolved" writes the file and marks it resolved.

import { createMemo, createResource, createSignal, For, Match, Show, Switch } from "solid-js";
import { api, type ConflictFile, type ConflictPick, type ConflictSegment, type OpResult } from "../api";
import { contentLang, t } from "../i18n";
import { ready } from "./stableKey";

interface Chosen {
  pick: ConflictPick;
  text: string;
}

interface Props {
  session: number;
  path: string;
  /** The two sides are named differently for `merge` and `rebase`. */
  kind: string;
  /** A number bumped on every state change. When it rises, reread. */
  rev: number;
  onResult: (result: OpResult) => void;
  onError: (e: unknown) => void;
}

/// Long non-conflicting segments show only a few lines at each end.
function Plain(props: { text: string }) {
  const lines = createMemo(() => props.text.replace(/\n$/, "").split("\n"));
  const KEEP = 3;
  return (
    <Show when={lines().length > KEEP * 2 + 1} fallback={<pre class="conflict-plain" lang={contentLang()}>{props.text}</pre>}>
      <pre class="conflict-plain" lang={contentLang()}>{`${lines().slice(0, KEEP).join("\n")}\n`}</pre>
      <div class="conflict-gap">{t("conflict.lines", { count: lines().length - KEEP * 2 })}</div>
      <pre class="conflict-plain" lang={contentLang()}>{`${lines().slice(-KEEP).join("\n")}\n`}</pre>
    </Show>
  );
}

function resultOf(segment: ConflictSegment, chosen: Chosen): string {
  switch (chosen.pick) {
    case "ours":
      return segment.ours;
    case "theirs":
      return segment.theirs;
    case "base":
      return segment.base;
    case "both":
      return segment.ours + segment.theirs;
    case "both-theirs-first":
      return segment.theirs + segment.ours;
    default:
      return chosen.text;
  }
}

export default function ConflictView(props: Props) {
  const [chosen, setChosen] = createSignal<Record<number, Chosen>>({});
  const [busy, setBusy] = createSignal(false);
  // The picks and hand edits belong to one version of the conflicted file. Rereading (on focus, any status change)
  // keeps them while the file is the same — only another file, repository, or changed conflict starts over.
  let loaded = "";
  // Requests in order; an answer overtaken by a later one (another file) changes nothing.
  let asked = 0;
  const [file] = createResource(
    () => ({ session: props.session, path: props.path, rev: props.rev }),
    async (key, info: { value?: ConflictFile }): Promise<ConflictFile> => {
      const run = ++asked;
      const next = await api.conflictFile(key.session, key.path);
      if (run !== asked) return info.value ?? next;
      const id = `${key.session}\0${key.path}\0${next.token}`;
      // The same version as shown: the shown object is kept, so the text boxes (and what is being typed in them,
      // with the cursor and undo) aren't made again.
      if (id === loaded && info.value) return info.value;
      setChosen({});
      loaded = id;
      return next;
    },
  );

  const rebase = () => props.kind === "rebase";
  const oursName = () => t(rebase() ? "conflict.oursRebase" : "conflict.oursMerge");
  const theirsName = () => t(rebase() ? "conflict.theirsRebase" : "conflict.theirsMerge");
  /// Segment index → which conflict it is.
  const fileOk = () => ready(file);
  const order = createMemo(() => {
    let n = 0;
    return (fileOk()?.segments ?? []).map((s) => (s.conflict ? n++ : -1));
  });
  const chosenCount = () => Object.keys(chosen()).length;
  const allChosen = () => !!fileOk() && chosenCount() === fileOk()!.conflicts;

  const choose = (index: number, value: Chosen) => setChosen({ ...chosen(), [index]: value });
  const chooseAll = (pick: ConflictPick) =>
    setChosen(Object.fromEntries(order().filter((n) => n >= 0).map((n) => [n, { pick, text: "" }])));

  async function run(action: () => Promise<OpResult>) {
    if (busy()) return;
    setBusy(true);
    try {
      props.onResult(await action());
    } catch (e) {
      props.onError(e);
    } finally {
      setBusy(false);
    }
  }

  const save = () =>
    run(() => {
      const f = file()!;
      const choices = Array.from({ length: f.conflicts }, (_, n) => chosen()[n]);
      return api.conflictResolve(props.session, props.path, f.token, choices);
    });
  const takeSide = (side: "ours" | "theirs") => run(() => api.conflictSide(props.session, props.path, side));

  return (
    <div class="viewer">
      <header class="viewer-bar">
        <span class="status status-U" title={t("status.U")}>
          U
        </span>
        <span class="viewer-path" title={props.path}>
          {props.path}
        </span>
        <Show when={fileOk()?.editable}>
          <span class="dim">{t("conflict.title", { count: fileOk()!.conflicts, chosen: chosenCount() })}</span>
        </Show>
        <span class="spacer" />
        <Show when={fileOk()?.editable}>
          <button class="quiet" disabled={busy()} onClick={() => chooseAll("ours")}>
            {t("conflict.allOurs", { side: oursName() })}
          </button>
          <button class="quiet" disabled={busy()} onClick={() => chooseAll("theirs")}>
            {t("conflict.allOurs", { side: theirsName() })}
          </button>
          <button class="small-button" disabled={busy() || !allChosen()} onClick={save}>
            {t("conflict.save")}
          </button>
        </Show>
      </header>
      <Show when={file.error}>
        <div class="notice error">{String(file.error?.message ?? file.error)}</div>
      </Show>
      <Show when={fileOk()}>
        {(f) => (
          <Show
            when={f().editable}
            fallback={
              <div class="notice">
                <p>
                  <Switch fallback={t("conflict.wholeOnly")}>
                    <Match when={f().deletedBy === "ours"}>{t("conflict.deletedByOurs", { ours: oursName(), theirs: theirsName() })}</Match>
                    <Match when={f().deletedBy === "theirs"}>{t("conflict.deletedByTheirs", { ours: oursName(), theirs: theirsName() })}</Match>
                    <Match when={f().binary}>
                      {t("conflict.binary")} {t("conflict.wholeOnly")}
                    </Match>
                  </Switch>
                </p>
                <div class="row">
                  <button disabled={busy()} onClick={() => takeSide("ours")}>
                    {t("conflict.takeSide", { side: oursName() })}
                  </button>
                  <button disabled={busy()} onClick={() => takeSide("theirs")}>
                    {t("conflict.takeSide", { side: theirsName() })}
                  </button>
                </div>
              </div>
            }
          >
            <div class="conflict-body">
              <For each={f().segments}>
                {(segment, i) => (
                  <Show when={segment.conflict} fallback={<Plain text={segment.text} />}>
                    {(() => {
                      const n = () => order()[i()];
                      const mine = () => chosen()[n()];
                      const pickButton = (pick: ConflictPick, label: string) => (
                        <button classList={{ on: mine()?.pick === pick }} onClick={() => choose(n(), { pick, text: "" })}>
                          {label}
                        </button>
                      );
                      return (
                        <section class="conflict" classList={{ done: !!mine() }}>
                          <div class="conflict-sides">
                            <div class="conflict-side ours">
                              <h4>{oursName()}</h4>
                              <pre lang={contentLang()}>{segment.ours}</pre>
                            </div>
                            <div class="conflict-side base">
                              <h4>{t("conflict.base")}</h4>
                              <pre lang={contentLang()}>{segment.base}</pre>
                            </div>
                            <div class="conflict-side theirs">
                              <h4>{theirsName()}</h4>
                              <pre lang={contentLang()}>{segment.theirs}</pre>
                            </div>
                          </div>
                          <div class="conflict-picks segmented" role="group">
                            {pickButton("ours", oursName())}
                            {pickButton("theirs", theirsName())}
                            {pickButton("both", t("conflict.pickBoth"))}
                            {pickButton("both-theirs-first", t("conflict.pickBothReversed"))}
                            <button
                              classList={{ on: mine()?.pick === "text" }}
                              // Continue editing from the current result. If nothing is picked yet, start from ours.
                              onClick={() => choose(n(), { pick: "text", text: mine() ? resultOf(segment, mine()!) : segment.ours })}
                            >
                              {t("conflict.pickText")}
                            </button>
                          </div>
                          <div class="conflict-result">
                            <h4>{t("conflict.result")}</h4>
                            <Show when={mine()} fallback={<p class="dim">{t("conflict.unchosen")}</p>}>
                              {(c) => (
                                <Show
                                  when={c().pick === "text"}
                                  fallback={
                                    <pre lang={contentLang()}>{resultOf(segment, c()) || t("conflict.resultEmpty")}</pre>
                                  }
                                >
                                  <textarea
                                    rows={Math.min(14, Math.max(3, c().text.split("\n").length + 1))}
                                    value={c().text}
                                    onInput={(e) => choose(n(), { pick: "text", text: e.currentTarget.value })}
                                    spellcheck={false}
                                  />
                                </Show>
                              )}
                            </Show>
                          </div>
                        </section>
                      );
                    })()}
                  </Show>
                )}
              </For>
            </div>
          </Show>
        )}
      </Show>
    </div>
  );
}
