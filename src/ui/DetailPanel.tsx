// Info and changed-file list of the selected commit.

import { createMemo, createResource, createSignal, For, Show } from "solid-js";
import { api, type FileChangeDto } from "../api";
import { contentLang, formatNumber, formatTime, t } from "../i18n";
import { setSettings, settings } from "../settings";
import { ready, stableKey } from "./stableKey";
import Icon, { badges, refIcon } from "./Icon";

interface Props {
  session: number;
  commit: string | undefined;
  selectedPath: string | undefined;
  onFile: (file: FileChangeDto) => void;
  onJump: (commit: string) => void;
  onFileMenu: (event: MouseEvent, file: FileChangeDto) => void;
}

/// One row of the tree view — a folder or a file.
interface TreeRow {
  depth: number;
  name: string;
  file?: FileChangeDto;
}

/// Expands a path-sorted file list into a list with folder rows interleaved.
function toTree(files: FileChangeDto[]): TreeRow[] {
  const rows: TreeRow[] = [];
  let open: string[] = [];
  for (const file of files) {
    const parts = file.path.split("/");
    const dirs = parts.slice(0, -1);
    let same = 0;
    while (same < open.length && same < dirs.length && open[same] === dirs[same]) same++;
    for (let d = same; d < dirs.length; d++) rows.push({ depth: d, name: dirs[d] });
    open = dirs;
    rows.push({ depth: dirs.length, name: parts[parts.length - 1], file });
  }
  return rows;
}

export default function DetailPanel(props: Props) {
  const key = stableKey(() => (props.commit ? { session: props.session, id: props.commit } : undefined));
  const [detail] = createResource(key, (k) => api.commitDetail(k.session, k.id));
  const [files] = createResource(key, (k) => api.commitFiles(k.session, k.id));
  const [copied, setCopied] = createSignal(false);

  const detailOk = () => ready(detail);
  const filesOk = () => ready(files);
  const subject = () => detailOk()?.message.split("\n")[0] ?? "";
  const body = () => detailOk()?.message.split("\n").slice(1).join("\n").trim() ?? "";
  const tree = createMemo(() => toTree(filesOk()?.files ?? []));

  async function copyId() {
    const id = detailOk()?.id;
    if (!id) return;
    await navigator.clipboard.writeText(id).catch(() => undefined);
    setCopied(true);
    window.setTimeout(() => setCopied(false), 1200);
  }

  const FileRow = (p: { file: FileChangeDto; label: string; depth: number }) => (
    <button
      class="file-row"
      classList={{ on: props.selectedPath === p.file.path }}
      style={{ "padding-left": `${8 + p.depth * 14}px` }}
      title={p.file.oldPath ? `${p.file.oldPath} → ${p.file.path}` : p.file.path}
      onClick={() => props.onFile(p.file)}
      onContextMenu={(e) => props.onFileMenu(e, p.file)}
    >
      <span class={`status status-${p.file.status}`} title={t(`status.${p.file.status}` as "status.M")}>
        {p.file.status}
      </span>
      <span class="file-name">{p.label}</span>
      <Show when={p.file.added != null}>
        <span class="stat">
          <span class="plus">+{p.file.added}</span> <span class="minus">−{p.file.removed}</span>
        </span>
      </Show>
    </button>
  );

  return (
    <aside class="detail">
      <Show when={props.commit} fallback={<div class="notice">{t("commit.none")}</div>}>
        <Show when={detail.error}>
          <div class="notice error">{String(detail.error?.message ?? detail.error)}</div>
        </Show>
        <Show when={detailOk()}>
          {(d) => (
            <section class="commit-info">
              <h2 lang={contentLang()}>{subject()}</h2>
              <Show when={d().refs.length > 0}>
                <p class="badges">
                  <For each={badges(d().refs)}>{({ ref: r, inWorktree }) => <span class={`badge badge-${r.kind}`} title={r.worktree && inWorktree ? t("branch.inWorktree", { path: r.worktree }) : (r.worktree ?? undefined)}>
                        <Icon name={refIcon(r.kind)} size={11} />
                        {inWorktree && <Icon name="repo" size={11} />}
                        {r.name}
                      </span>}</For>
                </p>
              </Show>
              <Show when={body()}>
                <pre class="commit-body" lang={contentLang()}>{body()}</pre>
              </Show>
              <dl>
                <dt>{t("commit.author")}</dt>
                <dd>
                  {d().author.name} <span class="dim">&lt;{d().author.email}&gt;</span>
                  <br />
                  <span class="dim">{formatTime(d().author.time)}</span>
                </dd>
                <Show when={d().committer.name !== d().author.name || d().committer.time !== d().author.time}>
                  <dt>{t("commit.committer")}</dt>
                  <dd>
                    {d().committer.name} <span class="dim">{formatTime(d().committer.time)}</span>
                  </dd>
                </Show>
                <dt>{t("commit.id")}</dt>
                <dd>
                  <code>{d().id.slice(0, 12)}</code>{" "}
                  <button class="quiet" onClick={copyId}>
                    {copied() ? t("commit.copied") : t("commit.copyId")}
                  </button>
                </dd>
                <Show when={d().parents.length > 0}>
                  <dt>{t("commit.parents")}</dt>
                  <dd>
                    <For each={d().parents}>
                      {(p) => (
                        <button class="link" onClick={() => props.onJump(p)}>
                          <code>{p.slice(0, 8)}</code>
                        </button>
                      )}
                    </For>
                  </dd>
                </Show>
              </dl>
            </section>
          )}
        </Show>
        <section class="files">
          <header>
            <h3>{t("commit.files", { count: formatNumber(filesOk()?.total ?? 0) })}</h3>
            <div class="segmented" role="group">
              <button classList={{ on: settings.filesView === "list" }} onClick={() => setSettings("filesView", "list")}>
                {t("commit.viewList")}
              </button>
              <button classList={{ on: settings.filesView === "tree" }} onClick={() => setSettings("filesView", "tree")}>
                {t("commit.viewTree")}
              </button>
            </div>
          </header>
          <Show when={files.error}>
            <div class="notice error">{String(files.error?.message ?? files.error)}</div>
          </Show>
          <Show when={filesOk()}>
            {(f) => (
              <>
                <Show when={f().total === 0}>
                  <div class="notice">{t("commit.noFiles")}</div>
                </Show>
                <div class="file-list">
                  <Show
                    when={settings.filesView === "tree"}
                    fallback={<For each={f().files}>{(file) => <FileRow file={file} label={file.path} depth={0} />}</For>}
                  >
                    <For each={tree()}>
                      {(row) => (
                        <Show
                          when={row.file}
                          fallback={
                            <div class="dir-row" style={{ "padding-left": `${8 + row.depth * 14}px` }}>
                              {row.name}/
                            </div>
                          }
                        >
                          {(file) => <FileRow file={file()} label={row.name} depth={row.depth} />}
                        </Show>
                      )}
                    </For>
                  </Show>
                </div>
                <Show when={f().total > f().files.length}>
                  <div class="notice">{t("commit.filesMore", { total: formatNumber(f().total), shown: formatNumber(f().files.length) })}</div>
                </Show>
              </>
            )}
          </Show>
        </section>
      </Show>
    </aside>
  );
}
