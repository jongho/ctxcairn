//! Entry point for commands the UI calls. Dispatches by command name to the session and returns the result as JSON.
//!
//! Conventions
//! - Every list is requested by range (`offset`, `limit`). No command returns "everything".
//! - Commands that deal with graph rows take a generation number. A mismatch is a `stale` error.
//! - An error is a kind (`code`) plus a human-readable sentence (`message`).

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine;
use ctxcairn_graph::{History, RefKind};
use ctxcairn_read::blob::Kind;
use ctxcairn_read::changes::{self, FileChange, Status};
use ctxcairn_read::diff::{self, LineKind};
use ctxcairn_read::highlight::Highlighter;
use ctxcairn_read::text::{self, LineIndex};
use ctxcairn_read::{blob, commit};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::dto::*;
use crate::files::{OpenDiff, OpenFile};
use crate::folder::FolderSession;
use crate::session::{Manager, Opened, Session, Snapshot};
use crate::workdir::Workdir;

/// Rows/lines returned at once. Even if the UI asks for everything by mistake, it stops here.
const MAX_PAGE: usize = 1000;
const MAX_SEARCH_HITS: usize = 20_000;
const MAX_FILES: usize = 3000;
/// Time allowed for counting +/- lines of changed files. Past it, the rest are returned uncounted.
const STATS_BUDGET: Duration = Duration::from_millis(60);
const STATS_MAX_BYTES: usize = 1024 * 1024;
/// Diffs larger than this are collapsed.
pub(crate) const DIFF_MAX_BYTES: usize = 2 * 1024 * 1024;
const DIFF_MAX_LINES: u32 = 20_000;
/// Diffs of files larger than this are not syntax highlighted. Parsing from the top takes too long.
const DIFF_HIGHLIGHT_MAX_BYTES: usize = 1024 * 1024;
const MAX_LINE_BYTES: usize = 5000;

#[derive(Debug, Clone, Serialize)]
pub struct ApiError {
    /// `bad-request` · `not-found` · `stale` · `git` · `no-worktree` · `cancelled` · `busy` · `auth` · `push-rejected` · `pull-diverged` · `local-changes` · `branch-in-worktree` · `lock-held` · `holds-worktree` · `unsafe-repository` · `no-repository` · `nested-repository` · `submodule` · `holds-submodule` · `submodule-unregistered`
    pub code: &'static str,
    pub message: String,
}

impl ApiError {
    pub(crate) fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }
}

pub(crate) type Api<T> = Result<T, ApiError>;

pub(crate) fn git<E: std::fmt::Display>(e: E) -> ApiError {
    let text = e.to_string();
    // Whatever the command, a repository git won't trust is told apart: the fix is the same everywhere.
    ApiError::new(if crate::remote::unsafe_repository(&text) { "unsafe-repository" } else { "git" }, text)
}

fn args<T: DeserializeOwned>(value: Value) -> Api<T> {
    serde_json::from_value(value).map_err(|e| ApiError::new("bad-request", format!("invalid arguments: {e}")))
}

pub(crate) fn json<T: Serialize>(value: T) -> Api<Value> {
    serde_json::to_value(value).map_err(|e| ApiError::new("bad-request", e.to_string()))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InSession {
    session: u32,
}

pub fn dispatch(manager: &Manager, command: &str, input: Value) -> Api<Value> {
    if command == "open_repo" {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct In {
            path: String,
            #[serde(default)]
            as_folder: bool,
        }
        let input: In = args(input)?;
        let (opened, from) =
            manager.open_any(&input.path, input.as_folder).map_err(|e| ApiError::new("git", format!("{}: {e}", input.path)))?;
        return match opened {
            Opened::Repo(session) => {
                if let Ok(w) = session.workdir() {
                    crate::drafts::rebase(manager, &w);
                }
                json(Summary { opened_from: from, ..summary(&session, &session.snapshot()) })
            }
            Opened::Folder(folder) => {
                crate::drafts::rebase(manager, &folder.workdir());
                json(folder.summary())
            }
        };
    }
    // Needs no repository: the update notice opens the release page before any is open.
    if command == "open_external" {
        return crate::edit::open_external(args(input)?);
    }
    // The user's languages, which old encodings a guess leans toward. Process-wide, like the languages themselves.
    if command == "set_languages" {
        #[derive(Deserialize)]
        struct In {
            tags: Vec<String>,
        }
        let input: In = args(input)?;
        text::set_languages(&input.tags);
        return Ok(Value::Null);
    }
    if command == "git_locate" {
        return json(git_locate(args(input)?));
    }
    // Need no session: they work from a path, for folders that aren't open too.
    if command == "init_preview" {
        return crate::init::preview(args(input)?);
    }
    if command == "repo_init" {
        return crate::init::init(manager, args(input)?);
    }
    if command == "folder_create" {
        return crate::init::folder_create(args(input)?);
    }
    if command == "draft_usage" {
        return crate::drafts::usage(manager);
    }
    if command == "draft_clear" {
        return crate::drafts::clear(manager);
    }
    if let Some(result) = auth(manager, command, &input) {
        return result;
    }
    if let Some(result) = crate::repos::handle(manager, command, &input) {
        return result;
    }
    let InSession { session } = args(input.clone())?;
    if command == "close_repo" {
        manager.close(session);
        return Ok(Value::Null);
    }
    if command == "watch_open_files" {
        #[derive(Deserialize)]
        struct In {
            paths: Vec<String>,
        }
        let input: In = args(input)?;
        manager.watch_open_files(session, &input.paths)?;
        return Ok(Value::Null);
    }
    if command == "watch_nested_heads" {
        #[derive(Deserialize)]
        struct In {
            paths: Vec<String>,
        }
        let input: In = args(input)?;
        manager.watch_nested_heads(session, &input.paths)?;
        return Ok(Value::Null);
    }
    if command == "set_work_watch" {
        #[derive(Deserialize)]
        struct In {
            enabled: bool,
        }
        let input: In = args(input)?;
        let on = manager
            .set_work_watch(session, input.enabled)
            .ok_or_else(|| ApiError::new("not-found", "the repository session is closed or does not exist"))?;
        return Ok(Value::Bool(on));
    }
    if let Some(folder) = manager.get_folder(session) {
        return folder_dispatch(manager, &folder, command, input);
    }
    let session =
        manager.get(session).ok_or_else(|| ApiError::new("not-found", "the repository session is closed or does not exist"))?;
    let s = session.as_ref();
    // A browsing copy fetches the file contents a read needs first. Nothing in it is changed.
    if s.git.is_none() && crate::browse::session_url(s).is_some() {
        if !crate::browse::READS.contains(&command) {
            return Err(ApiError::new("read-only", "a remote repository being browsed is view only"));
        }
        crate::browse::hold(&s.path);
        let fetched = match command {
            "commit_files" => match input.get("id").and_then(Value::as_str) {
                Some(id) => crate::browse::ensure_commit(s, id)?,
                None => false,
            },
            // The file's own old and new contents, however many others the commit changed.
            "file_diff" => match (input.get("id").and_then(Value::as_str), input.get("path").and_then(Value::as_str)) {
                (Some(id), Some(path)) => {
                    let repo = s.repo.to_thread_local();
                    let list = changes_of(s, &repo, id)?;
                    let ids = list.iter().filter(|c| c.path == path && !c.submodule).flat_map(|c| [c.old_id, c.new_id]).flatten().collect();
                    crate::browse::ensure(s, ids)?
                }
                _ => false,
            },
            "file_open" | "md_render_at" | "file_lines" | "file_tokens" | "file_search" => {
                let file = input.get("file").unwrap_or(&input);
                match (file.get("commit").and_then(Value::as_str), file.get("path").and_then(Value::as_str)) {
                    (Some(commit), Some(path)) => crate::browse::ensure_file(s, commit, path)?,
                    _ => false,
                }
            }
            _ => false,
        };
        if fetched {
            crate::browse::trim(manager);
        }
    }
    match command {
        "summary" => json(summary(s, &s.snapshot())),
        "browse_fetch" => {
            let result = crate::browse::fetch(s, args(input)?);
            crate::browse::trim(manager);
            result
        }
        "tree_list" => crate::browse::tree_list(s, args(input)?),
        "set_view" => set_view(s, args(input)?),
        "graph_rows" => graph_rows(s, args(input)?),
        "search" => search(s, args(input)?),
        "locate" => locate(s, args(input)?),
        "commit_detail" => commit_detail(s, args(input)?),
        "merge_base" => crate::nav::merge_base(s, args(input)?),
        "fork" => crate::nav::fork(s, args(input)?),
        "merge_nav" => crate::nav::merge(s, args(input)?),
        "commit_files" => commit_files(s, args(input)?),
        "file_diff" => file_diff(s, args(input)?),
        "diff_tokens" => diff_tokens(s, args(input)?),
        "file_open" => file_open(&s.viewer(), args(input)?),
        "md_render_at" => md_render_at(&s.viewer(), args(input)?),
        "file_lines" => file_lines(&s.viewer(), args(input)?),
        "file_tokens" => file_tokens(&s.viewer(), args(input)?),
        "file_search" => file_search(&s.viewer(), args(input)?),
        "status" => crate::work::status(s),
        "work_diff" => crate::work::work_diff(s, args(input)?),
        "stage" => crate::work::stage(s, args(input)?),
        "unstage" => crate::work::unstage(s, args(input)?),
        "discard_preview" => crate::work::discard_preview(s, args(input)?),
        "discard" => crate::work::discard(s, args(input)?),
        "ignore_nested" => crate::work::ignore_nested(s, args(input)?),
        "submodule_update" => crate::remote::submodule_update(s, args(input)?),
        "apply_lines" => crate::work::apply_lines(s, args(input)?),
        "patch_text" => crate::patch::patch_text(s, args(input)?),
        "patch_save" => crate::patch::patch_save(s, args(input)?),
        "patch_inspect" => crate::patch::patch_inspect(s, args(input)?),
        "patch_apply" => crate::patch::patch_apply(s, args(input)?),
        "commit" => crate::work::commit(s, args(input)?),
        "branches" => json(crate::remote::branch_list(s)?),
        "worktrees" => json(crate::worktrees::list(s)),
        "worktree_suggest" => crate::worktrees::suggest(s, args(input)?),
        "worktree_add" => crate::worktrees::add(s, args(input)?),
        "worktree_remove_preview" => crate::worktrees::remove_preview(s, args(input)?),
        "worktree_remove" => crate::worktrees::remove(manager, s, args(input)?),
        "worktree_prune" => crate::worktrees::prune(s, args(input)?),
        "worktree_lock" => crate::worktrees::lock(s, args(input)?),
        "worktree_repair" => crate::worktrees::repair(s, args(input)?),
        "branch_create" => crate::remote::branch_create(s, args(input)?),
        "branch_switch" => crate::remote::branch_switch(s, args(input)?),
        "branch_delete" => crate::remote::branch_delete(s, args(input)?),
        "branch_rename" => crate::remote::branch_rename(s, args(input)?),
        "fetch" => crate::remote::fetch(s, args(input)?),
        "pull" => crate::remote::pull(s, args(input)?),
        "auto_pull" => crate::remote::auto_pull(s, args(input)?),
        "push" => crate::remote::push(s, args(input)?),
        "cancel_job" => {
            let reads = crate::browse::cancel_reads(s);
            let job = crate::remote::cancel_job(s)?;
            json(reads || job == Value::Bool(true))
        }
        "auth_reset_remote" => crate::remote::auth_reset_remote(s, args(input)?),
        "remote_list" => crate::remotes::remote_list(s),
        "remote_add" => crate::remotes::remote_add(s, args(input)?),
        "remote_rename" => crate::remotes::remote_rename(s, args(input)?),
        "remote_set_url" => crate::remotes::remote_set_url(s, args(input)?),
        "remote_remove" => crate::remotes::remote_remove(s, args(input)?),
        "remote_set_head" => crate::remotes::remote_set_head(s, args(input)?),
        "branch_set_upstream" => crate::remotes::branch_set_upstream(s, args(input)?),
        "remote_ref_delete" => crate::remotes::remote_ref_delete(s, args(input)?),
        "push_to" => crate::remotes::push_to(s, args(input)?),
        "dir_list" => {
            let listed = crate::edit::dir_list(&s.workdir()?, args(input)?);
            if s.nested.take_changed() {
                s.replan_work_watch();
            }
            listed
        }
        "link_info" => crate::edit::link_info(&s.workdir()?, args(input)?),
        "md_render" => crate::edit::md_render(&s.workdir()?, args(input)?),
        "md_preview" => crate::edit::md_preview(args(input)?),
        "text_view" => crate::edit::text_view(&s.workdir()?, args(input)?),
        "text_read" => crate::edit::text_read(&s.workdir()?, args(input)?),
        "text_write" => crate::edit::text_write(&s.workdir()?, args(input)?),
        "document_path" => crate::edit::document_path(&s.workdir()?, args(input)?),
        "file_names" => crate::edit::file_names(&s.workdir()?),
        "nested_file_names" => crate::edit::nested_file_names(&s.workdir()?, args(input)?),
        "find_in_files" => crate::edit::find(&s.workdir()?, args(input)?),
        "file_history" => crate::edit::file_history(s, args(input)?),
        "line_marks" => crate::edit::line_marks(s, args(input)?),
        "local_path" => crate::edit::local_path(&s.workdir()?, args(input)?),
        "path_inside" => crate::edit::path_inside(&s.workdir()?, args(input)?),
        "text_diff" => crate::edit::text_diff(s, args(input)?),
        "replace_in_files" => crate::edit::replace_in_files(&s.workdir()?, args(input)?),
        "backlinks" => crate::edit::backlinks(&s.workdir()?, args(input)?),
        "file_create" => crate::edit::file_create(&s.workdir()?, args(input)?),
        "file_rename" => crate::edit::file_rename(&s.workdir()?, args(input)?),
        "file_delete" => crate::edit::file_delete(&s.workdir()?, args(input)?),
        "nested_list" => json(crate::nested::list(&s.workdir()?)),
        "draft_save" => crate::drafts::save(manager, &s.workdir()?, args(input)?),
        "draft_read" => crate::drafts::read(manager, &s.workdir()?, args(input)?),
        "draft_drop" => crate::drafts::drop(manager, &s.workdir()?, args(input)?),
        "draft_paths" => crate::drafts::paths(manager, &s.workdir()?),
        "op_history" => crate::undo::history(s),
        "op_undo" => crate::undo::undo(s),
        "op_redo" => crate::undo::redo(s),
        "merge_preview" => crate::merge::preview(s, args(input)?),
        "merge" => crate::merge::merge(s, args(input)?),
        "rebase" => crate::merge::rebase(s, args(input)?),
        "op_continue" => crate::merge::continue_op(s),
        "op_skip" => crate::merge::skip(s),
        "op_abort" => crate::merge::abort(s),
        "conflict_file" => crate::merge::conflict_file(s, args(input)?),
        "conflict_resolve" => crate::merge::conflict_resolve(s, args(input)?),
        "conflict_side" => crate::merge::conflict_side(s, args(input)?),
        other => Err(ApiError::new("bad-request", format!("unknown command: {other}"))),
    }
}

/// The read-only file viewer's commands, for a file of a folder without git (see `preview`).
pub(crate) fn view_file(f: &FolderSession, real_name: Option<&str>, command: &str, input: Value) -> Api<Value> {
    let viewer = Viewer { slot: &f.open_file, workdir: Some(f.workdir()), repo: None, real_name };
    match command {
        "file_open" => file_open(&viewer, args(input)?),
        "file_lines" => file_lines(&viewer, args(input)?),
        "file_tokens" => file_tokens(&viewer, args(input)?),
        "file_search" => file_search(&viewer, args(input)?),
        other => Err(ApiError::new("bad-request", format!("unknown command: {other}"))),
    }
}

/// Reads one file of the folder as `file_open` does, but only if it is an image. The file being viewed stays the open one.
pub(crate) fn view_image(f: &FolderSession, path: &str) -> Api<Value> {
    let viewer = Viewer { slot: &Mutex::new(None), workdir: Some(f.workdir()), repo: None, real_name: None };
    // Told by the name alone first, so nothing else is even read.
    if !matches!(blob::classify(path, b""), Kind::Image { .. }) {
        return Err(ApiError::new("bad-request", "not an image"));
    }
    file_open(&viewer, FileIn { file: FileKey { commit: None, path: path.to_owned(), encoding: None } })
}

/// Commands for a folder open in folder mode: edit mode, without anything that needs git.
fn folder_dispatch(manager: &Manager, f: &FolderSession, command: &str, input: Value) -> Api<Value> {
    let w = f.workdir();
    match command {
        "summary" => json(f.summary()),
        "dir_list" => {
            let listed = crate::edit::dir_list(&w, args(input)?);
            if f.nested.take_changed() {
                f.nested_noticed();
            }
            listed
        }
        "nested_list" => json(crate::nested::list(&w)),
        "link_info" => crate::edit::link_info(&w, args(input)?),
        "md_render" => crate::edit::md_render(&w, args(input)?),
        "md_preview" => crate::edit::md_preview(args(input)?),
        "text_view" => crate::edit::text_view(&w, args(input)?),
        "text_read" => crate::edit::text_read(&w, args(input)?),
        "text_write" => crate::edit::text_write(&w, args(input)?),
        "document_path" => crate::edit::document_path(&w, args(input)?),
        "file_names" => crate::edit::file_names(&w),
        "nested_file_names" => crate::edit::nested_file_names(&w, args(input)?),
        "find_in_files" => crate::edit::find(&w, args(input)?),
        "replace_in_files" => crate::edit::replace_in_files(&w, args(input)?),
        "backlinks" => crate::edit::backlinks(&w, args(input)?),
        "local_path" => crate::edit::local_path(&w, args(input)?),
        "path_inside" => crate::edit::path_inside(&w, args(input)?),
        "file_create" => crate::edit::file_create(&w, args(input)?),
        "file_rename" => crate::edit::file_rename(&w, args(input)?),
        "file_delete" => crate::edit::file_delete(&w, args(input)?),
        "draft_save" => crate::drafts::save(manager, &w, args(input)?),
        "draft_read" => crate::drafts::read(manager, &w, args(input)?),
        "draft_drop" => crate::drafts::drop(manager, &w, args(input)?),
        "draft_paths" => crate::drafts::paths(manager, &w),
        "file_open" | "file_lines" | "file_tokens" | "file_search" => view_file(f, None, command, input),
        "line_marks" => json(LineMarks { state: "no-repository".to_owned(), marks: Vec::new() }),
        "op_history" => json(OpHistory { entries: Vec::new(), undo: None, redo: None }),
        "check_repo" => Ok(Value::Bool(f.became_repo())),
        _ => Err(ApiError::new("no-repository", "this folder is not managed by git")),
    }
}

/// Answers to the auth dialog and management of remembered credentials. These commands are repository-independent, so they take no session.
#[derive(Deserialize)]
struct GitLocate {
    /// The path from settings. Empty means not set.
    #[serde(default)]
    path: String,
}

/// Finds git (settings path → `PATH` → usual install locations) and makes it the program every later git command runs.
/// Repositories already open keep the git they started with until they are opened again.
fn git_locate(input: GitLocate) -> GitInfo {
    use ctxcairn_write::locate::{self, Source};
    let located = locate::locate(&input.path);
    let mut info = GitInfo {
        custom_error: located.custom_error.unwrap_or_default(),
        os: std::env::consts::OS.to_owned(),
        ..Default::default()
    };
    if let Some(found) = located.found {
        locate::use_program(found.path.clone());
        info.found = true;
        info.path = found.path.to_string_lossy().into_owned();
        info.version = found.version;
        info.source = match found.source {
            Source::Custom => "custom",
            Source::Path => "path",
            Source::Common => "common",
        }
        .to_owned();
    }
    info
}

fn auth(manager: &Manager, command: &str, input: &Value) -> Option<Api<Value>> {
    if !command.starts_with("auth_") || command == "auth_reset_remote" {
        return None;
    }
    let Some(broker) = manager.broker.as_ref() else {
        return Some(Err(ApiError::new("git", "could not start the credential broker")));
    };
    #[derive(Deserialize)]
    struct Answer {
        id: u32,
        #[serde(default)]
        value: String,
        password: Option<String>,
        #[serde(default)]
        remember: bool,
    }
    #[derive(Deserialize)]
    struct Id {
        id: u32,
    }
    #[derive(Deserialize)]
    struct Target {
        target: Option<String>,
    }
    Some(match command {
        "auth_answer" => args::<Answer>(input.clone()).map(|a| {
            let answer = ctxcairn_write::askpass::Answer { value: a.value, password: a.password, remember: a.remember };
            Value::Bool(broker.answer(a.id, answer))
        }),
        "auth_cancel" => args::<Id>(input.clone()).map(|i| Value::Bool(broker.cancel(i.id))),
        "auth_list" => json(
            broker
                .remembered()
                .into_iter()
                .map(|r| RememberedAuth { kind: r.kind.name().to_owned(), target: r.target, user: r.user })
                .collect::<Vec<_>>(),
        ),
        "auth_forget" => args::<Target>(input.clone()).map(|t| {
            broker.forget(t.target.as_deref());
            Value::Null
        }),
        other => Err(ApiError::new("bad-request", format!("unknown command: {other}"))),
    })
}

fn kind_name(kind: RefKind) -> &'static str {
    match kind {
        RefKind::Branch => "branch",
        RefKind::Remote => "remote",
        RefKind::Tag => "tag",
        RefKind::Worktree => "worktree",
    }
}

pub(crate) fn summary(session: &Session, snapshot: &Snapshot) -> Summary {
    let history = &snapshot.pack.history;
    let t = history.timings;
    let browse = crate::browse::session_url(session);
    // A browsing copy's folder is named by a hash: the address's last part names it instead.
    let named = browse.as_deref().map(crate::browse::name_of);
    Summary {
        session: session.id,
        kind: "repo".to_owned(),
        opened_from: None,
        generation: snapshot.generation,
        path: session.path.display().to_string(),
        name: named.clone().unwrap_or_else(|| session.name.clone()),
        common: session.common.display().to_string(),
        main: session.main.as_ref().map(|m| m.display().to_string()),
        linked: session.linked,
        repo_name: named.unwrap_or_else(|| session.repo_name.clone()),
        commits: Some(history.len() as u32),
        loading: snapshot.loading,
        rows: Some(snapshot.view.len() as u32),
        max_lanes: Some(snapshot.view.layout.max_lanes as u32),
        refs: history
            .refs
            .iter()
            .map(|r| RefDto {
                head: history.head_ref.as_deref() == Some(&r.full_name),
                full_name: r.full_name.clone(),
                name: r.name.clone(),
                kind: kind_name(r.kind).to_owned(),
                target: r.target.to_string(),
                hidden: r.hidden,
                worktree: r.worktree.clone(),
            })
            .collect(),
        filter: snapshot.filter.clone(),
        refs_ms: t.refs_ms,
        walk_ms: t.walk_ms,
        topo_ms: t.topo_ms,
        layout_ms: snapshot.layout_ms,
        filter_ms: snapshot.filter_ms,
        total_ms: snapshot.total_ms,
        browse,
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SetView {
    #[serde(default)]
    hidden: Vec<String>,
    #[serde(default)]
    filter: Filter,
}

fn set_view(session: &Session, input: SetView) -> Api<Value> {
    let hidden: HashSet<String> = input.hidden.into_iter().collect();
    let snapshot = session.set_view(hidden, input.filter).map_err(git)?;
    json(summary(session, &snapshot))
}

fn current(session: &Session, generation: u64) -> Api<Arc<Snapshot>> {
    let snapshot = session.snapshot();
    if snapshot.generation == generation {
        Ok(snapshot)
    } else {
        Err(ApiError::new("stale", "the graph changed in the meantime"))
    }
}

fn row_refs(history: &History, index: u32) -> Vec<RowRef> {
    history.labels.get(&index).map_or_else(Vec::new, |labels| {
        labels
            .iter()
            .map(|&k| {
                let r = &history.refs[k as usize];
                RowRef {
                    name: r.name.clone(),
                    kind: kind_name(r.kind).to_owned(),
                    head: history.head_ref.as_deref() == Some(&r.full_name),
                    worktree: r.worktree.clone(),
                }
            })
            .collect()
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphRows {
    generation: u64,
    offset: usize,
    limit: usize,
}

fn graph_rows(session: &Session, input: GraphRows) -> Api<Value> {
    let snapshot = current(session, input.generation)?;
    let history = &snapshot.pack.history;
    let view = &snapshot.view;
    let end = input.offset.saturating_add(input.limit.min(MAX_PAGE)).min(view.len());
    let start = input.offset.min(end);
    let repo = session.repo.to_thread_local();
    let rows = (start..end)
        .map(|r| {
            let h = view.rows[r];
            let id = history.ids[h as usize];
            // Even if one commit can't be read, the rest of the rows on screen must be drawn.
            let (subject, author) = commit::summary(&repo, id).unwrap_or_default();
            Row {
                idx: r as u32,
                id: id.to_string(),
                lane: view.layout.lane(r) as u32,
                through: view.layout.through(r),
                ins: view.layout.ins(r).to_vec(),
                outs: view.layout.outs(r).to_vec(),
                parents: history.parent_count(h as usize) as u32,
                refs: row_refs(history, h),
                head: history.head == Some(h),
                subject,
                author,
                time: history.time[h as usize],
            }
        })
        .collect();
    json(Rows { generation: snapshot.generation, rows })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Search {
    generation: u64,
    query: String,
    /// The UI's time zone in minutes east of UTC, for dates in the query.
    #[serde(default)]
    offset: i32,
}

fn search(session: &Session, input: Search) -> Api<Value> {
    let snapshot = current(session, input.generation)?;
    let query = crate::query::Query::parse(&input.query, input.offset);
    if query.is_empty() {
        return json(SearchResult { rows: Vec::new(), truncated: false });
    }
    let history = &snapshot.pack.history;
    let texts = query.needs_texts().then(|| session.texts(&snapshot.pack));
    let mut rows = Vec::new();
    let mut truncated = false;
    for (r, &h) in snapshot.view.rows.iter().enumerate() {
        if query.matches(history, texts, h as usize) {
            if rows.len() == MAX_SEARCH_HITS {
                truncated = true;
                break;
            }
            rows.push(r as u32);
        }
    }
    json(SearchResult { rows, truncated })
}

#[derive(Deserialize)]
struct Locate {
    ids: Vec<String>,
}

/// Which row on screen a commit id is on now. Used to restore selection and scroll after the graph changes.
fn locate(session: &Session, input: Locate) -> Api<Value> {
    let snapshot = session.snapshot();
    let rows: Vec<Option<u32>> = input
        .ids
        .iter()
        .map(|id| {
            let id = gix::ObjectId::from_hex(id.as_bytes()).ok()?;
            snapshot.view.row_of(snapshot.pack.history.position(&id)?)
        })
        .collect();
    json(serde_json::json!({ "generation": snapshot.generation, "rows": rows }))
}

fn object_id(hex: &str) -> Api<gix::ObjectId> {
    gix::ObjectId::from_hex(hex.as_bytes()).map_err(|_| ApiError::new("bad-request", format!("not a commit id: {hex}")))
}

#[derive(Deserialize)]
struct ById {
    id: String,
}

fn commit_detail(session: &Session, input: ById) -> Api<Value> {
    let id = object_id(&input.id)?;
    let repo = session.repo.to_thread_local();
    let d = commit::detail(&repo, id).map_err(git)?;
    let person = |p: commit::Person| PersonDto { name: p.name, email: p.email, time: p.time, offset: p.offset };
    let history = &session.snapshot().pack.history;
    json(CommitDto {
        id: d.id,
        message: d.message,
        author: person(d.author),
        committer: person(d.committer),
        parents: d.parents,
        refs: history.position(&id).map_or_else(Vec::new, |h| row_refs(history, h)),
    })
}

fn status_letter(status: Status) -> &'static str {
    match status {
        Status::Added => "A",
        Status::Modified => "M",
        Status::Deleted => "D",
        Status::Renamed => "R",
        Status::Copied => "C",
    }
}

fn changes_of(session: &Session, repo: &gix::Repository, commit: &str) -> Api<Arc<Vec<FileChange>>> {
    let mut cache = session.changes.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((id, list)) = cache.as_ref()
        && id == commit
    {
        return Ok(list.clone());
    }
    let list = Arc::new(changes::changed_files(repo, object_id(commit)?).map_err(git)?);
    *cache = Some((commit.to_owned(), list.clone()));
    Ok(list)
}

fn blob_data(repo: &gix::Repository, id: Option<gix::ObjectId>) -> Api<Vec<u8>> {
    match id {
        Some(id) => Ok(repo.find_object(id).map_err(git)?.detach().data),
        None => Ok(Vec::new()),
    }
}

fn blob_size(repo: &gix::Repository, id: Option<gix::ObjectId>) -> usize {
    id.and_then(|id| repo.find_header(id).ok()).map_or(0, |h| h.size() as usize)
}

fn commit_files(session: &Session, input: ById) -> Api<Value> {
    let repo = session.repo.to_thread_local();
    let list = changes_of(session, &repo, &input.id)?;
    let started = Instant::now();
    let files = list
        .iter()
        .take(MAX_FILES)
        .map(|c| {
            let mut dto = FileChangeDto {
                path: c.path.clone(),
                old_path: c.old_path.clone(),
                status: status_letter(c.status).to_owned(),
                added: None,
                removed: None,
                binary: false,
                submodule: c.submodule,
            };
            // Line counts are only computed within a set time, so the list stays fast for commits with thousands of files.
            // Past it, not even the sizes are looked up: the first read of a newly written object can be slow (an
            // antivirus scanning it on Windows), and thousands of them would cost seconds.
            if !c.submodule
                && started.elapsed() < STATS_BUDGET
                && blob_size(&repo, c.old_id) <= STATS_MAX_BYTES
                && blob_size(&repo, c.new_id) <= STATS_MAX_BYTES
                && let (Ok(old), Ok(new)) = (blob_data(&repo, c.old_id), blob_data(&repo, c.new_id))
            {
                if diff::is_binary(&old) || diff::is_binary(&new) {
                    dto.binary = true;
                } else {
                    let d = diff::diff_lines(&old, &new, 0);
                    dto.added = Some(d.added);
                    dto.removed = Some(d.removed);
                }
            }
            dto
        })
        .collect();
    json(CommitFiles { files, total: list.len() as u32 })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DiffIn {
    id: String,
    path: String,
    #[serde(default = "default_context")]
    context: u32,
    #[serde(default)]
    force: bool,
}

fn default_context() -> u32 {
    3
}

fn file_diff(session: &Session, input: DiffIn) -> Api<Value> {
    let repo = session.repo.to_thread_local();
    let list = changes_of(session, &repo, &input.id)?;
    let change = list
        .iter()
        .find(|c| c.path == input.path)
        .ok_or_else(|| ApiError::new("not-found", format!("{}: not changed in this commit", input.path)))?;
    let mut dto = FileDiffDto {
        path: change.path.clone(),
        old_path: change.old_path.clone(),
        status: status_letter(change.status).to_owned(),
        submodule: change.submodule,
        submodule_old: change.submodule.then(|| change.old_id.filter(|id| !id.is_null()).map(|id| id.to_string())).flatten(),
        submodule_new: change.submodule.then(|| change.new_id.filter(|id| !id.is_null()).map(|id| id.to_string())).flatten(),
        old_size: blob_size(&repo, change.old_id) as u64,
        new_size: blob_size(&repo, change.new_id) as u64,
        ..Default::default()
    };
    if change.submodule {
        return json(dto);
    }
    let old_raw = if !input.force && (dto.old_size + dto.new_size) as usize > DIFF_MAX_BYTES {
        dto.too_large = true;
        return json(dto);
    } else {
        blob_data(&repo, change.old_id)?
    };
    let new_raw = blob_data(&repo, change.new_id)?;
    let path = change.path.clone();
    fill_diff(session, &mut dto, &old_raw, &new_raw, &input.id, &path, input.context, input.force);
    json(dto)
}

/// Fills `dto` with the diff of two contents and remembers it so syntax highlighting can follow.
/// Shared by commit diffs and working-change diffs. `owner` is a name identifying whose diff it is.
#[allow(clippy::too_many_arguments)]
pub(crate) fn fill_diff(
    session: &Session,
    dto: &mut FileDiffDto,
    old_raw: &[u8],
    new_raw: &[u8],
    owner: &str,
    path: &str,
    context: u32,
    force: bool,
) -> Option<diff::FileDiff> {
    dto.old_size = old_raw.len() as u64;
    dto.new_size = new_raw.len() as u64;
    if !force && old_raw.len() + new_raw.len() > DIFF_MAX_BYTES {
        dto.too_large = true;
        return None;
    }
    if diff::is_binary(old_raw) || diff::is_binary(new_raw) {
        dto.binary = true;
        return None;
    }
    let d = diff::diff_lines(old_raw, new_raw, context);
    dto.old_lines = d.old_lines;
    dto.new_lines = d.new_lines;
    dto.added = d.added;
    dto.removed = d.removed;
    if !force && d.hunks.iter().map(|h| h.lines.len() as u32).sum::<u32>() > DIFF_MAX_LINES {
        dto.too_large = true;
        return None;
    }
    // Text for display. Fetched by line number, so it is kept separate from the original byte ranges.
    let old = text::decode(old_raw, None);
    let new = text::decode(new_raw, None);
    let old_index = LineIndex::new(&old.text);
    let new_index = LineIndex::new(&new.text);
    dto.encoding = if new_raw.is_empty() { old.encoding } else { new.encoding }.to_owned();
    dto.hunks = d
        .hunks
        .iter()
        .map(|h| DiffHunk {
            old_start: h.old_start,
            old_len: h.old_len,
            new_start: h.new_start,
            new_len: h.new_len,
            lines: h
                .lines
                .iter()
                .map(|l| {
                    let (k, raw, line) = match l.kind {
                        LineKind::Context => (" ", old_raw, line_text(&old.text, &old_index, l.old_no)),
                        LineKind::Del => ("-", old_raw, line_text(&old.text, &old_index, l.old_no)),
                        LineKind::Add => ("+", new_raw, line_text(&new.text, &new_index, l.new_no)),
                    };
                    DiffLine {
                        k: k.to_owned(),
                        o: l.old_no,
                        n: l.new_no,
                        t: line,
                        no_eol: raw[l.range.clone()].last() != Some(&b'\n'),
                    }
                })
                .collect(),
        })
        .collect();
    let highlightable = old.text.len().max(new.text.len()) <= DIFF_HIGHLIGHT_MAX_BYTES;
    dto.language = highlightable
        .then(|| Highlighter::for_path(path, first_line(&new.text, &new_index)))
        .flatten()
        .map(|h| h.language().to_owned());
    *session.open_diff.lock().unwrap_or_else(|e| e.into_inner()) = Some(OpenDiff {
        commit: owner.to_owned(),
        path: path.to_owned(),
        context,
        old: old.text,
        new: new.text,
        diff: d.clone(),
    });
    Some(d)
}

fn first_line<'a>(text: &'a str, index: &LineIndex) -> &'a str {
    if index.is_empty() { "" } else { index.line(text, 0) }
}

/// Content of a 1-based line number. Overlong lines are truncated.
pub(crate) fn line_text(text: &str, index: &LineIndex, number: u32) -> String {
    let i = number as usize;
    if i == 0 || i > index.len() {
        return String::new();
    }
    cut(index.line(text, i - 1)).0.to_owned()
}

/// Truncates at a character boundary. Also returns the number of bytes cut.
fn cut(line: &str) -> (&str, u32) {
    if line.len() <= MAX_LINE_BYTES {
        return (line, 0);
    }
    let mut end = MAX_LINE_BYTES;
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    (&line[..end], (line.len() - end) as u32)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DiffTokensIn {
    id: String,
    path: String,
    #[serde(default = "default_context")]
    context: u32,
}

/// Syntax highlighting for the diff just viewed. The diff body is shown first and colors follow.
fn diff_tokens(session: &Session, input: DiffTokensIn) -> Api<Value> {
    let guard = session.open_diff.lock().unwrap_or_else(|e| e.into_inner());
    let Some(open) = guard.as_ref().filter(|o| o.commit == input.id && o.path == input.path && o.context == input.context)
    else {
        return Err(ApiError::new("stale", "a different diff is open"));
    };
    let side = |text: &str, pick: fn(&diff::Line) -> u32| -> (Vec<Vec<u32>>, u32) {
        let index = LineIndex::new(text);
        let numbers = open.diff.hunks.iter().flat_map(|h| h.lines.iter().map(pick)).filter(|&n| n > 0);
        let (Some(min), Some(max)) = (numbers.clone().min(), numbers.max()) else { return (Vec::new(), 0) };
        match Highlighter::for_path(&input.path, first_line(text, &index)) {
            Some(mut h) => (h.tokens(text, &index, (min - 1) as usize..max as usize), min),
            None => (Vec::new(), 0),
        }
    };
    let (old_tokens, old_min) = side(&open.old, |l| if l.kind == LineKind::Add { 0 } else { l.old_no });
    let (new_tokens, new_min) = side(&open.new, |l| if l.kind == LineKind::Add { l.new_no } else { 0 });
    let take = |tokens: &[Vec<u32>], min: u32, number: u32| -> Vec<u32> {
        tokens.get(number.wrapping_sub(min) as usize).cloned().unwrap_or_default()
    };
    let hunks = open
        .diff
        .hunks
        .iter()
        .map(|h| {
            h.lines
                .iter()
                .map(|l| match l.kind {
                    LineKind::Add => take(&new_tokens, new_min, l.new_no),
                    _ => take(&old_tokens, old_min, l.old_no),
                })
                .collect()
        })
        .collect();
    json(DiffTokens { hunks })
}

/// Where the file viewer reads from: a repository session, or a plain folder (folder mode), which has no commits.
pub(crate) struct Viewer<'a> {
    pub slot: &'a Mutex<Option<OpenFile>>,
    /// None for a bare repository: no working folder, only commits.
    pub workdir: Option<Workdir<'a>>,
    pub repo: Option<&'a gix::ThreadSafeRepository>,
    /// The file's real name in the folder, when it is shown under another one (`preview`).
    pub real_name: Option<&'a str>,
}

impl Session {
    fn viewer(&self) -> Viewer<'_> {
        Viewer { slot: &self.open_file, workdir: self.workdir().ok(), repo: Some(&self.repo), real_name: None }
    }
}

/// Passes the open file with the same key to `f`, or reads it fresh if none is open.
fn with_file<T>(v: &Viewer, key: &FileKey, f: impl FnOnce(&mut OpenFile) -> Api<T>) -> Api<T> {
    let mut guard = v.slot.lock().unwrap_or_else(|e| e.into_inner());
    if guard.as_ref().is_none_or(|open| open.key != *key) {
        // Check the path before reading, and follow any WSL link Windows can't traverse while keeping the requested key.
        let target = match &key.commit {
            None => {
                let w = v.workdir.as_ref().ok_or_else(|| ApiError::new("no-worktree", "the repository has no working folder"))?;
                let path = v.real_name.unwrap_or(&key.path);
                let checked = crate::edit::inside(w, path)?;
                FileKey { path: crate::edit::follow(w, path, checked)?.0, ..key.clone() }
            }
            Some(_) => key.clone(),
        };
        let mut open = match (v.repo, &target.commit) {
            (Some(repo), _) => OpenFile::load(&repo.to_thread_local(), &target).map_err(git)?,
            (None, None) => {
                let w = v.workdir.as_ref().expect("checked above");
                match v.real_name {
                    Some(_) => OpenFile::load_named(&w.root, &target.path, key),
                    None => OpenFile::load_folder(&w.root, &target),
                }
                .map_err(git)?
            }
            (None, Some(_)) => return Err(ApiError::new("no-repository", "this folder is not managed by git")),
        };
        open.key = key.clone();
        *guard = Some(open);
    }
    f(guard.as_mut().expect("filled just above"))
}

#[derive(Deserialize)]
pub(crate) struct FileIn {
    file: FileKey,
}

/// Renders a Markdown or HTML file as kept in a commit, for the preview of a file that isn't in a working folder.
pub(crate) fn md_render_at(v: &Viewer, input: FileIn) -> Api<Value> {
    if input.file.commit.is_none() {
        return Err(ApiError::new("bad-request", "a commit is needed; a working-folder file is rendered with md_render"));
    }
    with_file(v, &input.file, |open| match open.kind {
        Kind::Text => crate::edit::md_render_text(&open.key.path, &open.text, open.size),
        Kind::TooLarge => Err(ApiError::new("too-large", format!("too large to preview ({} bytes)", open.size))),
        _ => Err(ApiError::new("not-text", "not a text file")),
    })
}

pub(crate) fn file_open(v: &Viewer, input: FileIn) -> Api<Value> {
    // Working-folder files are read fresh on every open. Reusing a held copy would hide content saved in the
    // meantime (edit mode). Follow-up line requests (`file_lines`) use what was read this time.
    if input.file.commit.is_none() {
        *v.slot.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
    with_file(v, &input.file, |open| {
        let (kind, image, lfs_size) = match &open.kind {
            Kind::Text => ("text", None, None),
            Kind::Binary => ("binary", None, None),
            Kind::TooLarge => ("too-large", None, None),
            Kind::LfsPointer { size } => ("lfs", None, Some(*size)),
            Kind::Image { mime } if !open.raw.is_empty() && open.raw.len() <= blob::MAX_IMAGE_BYTES => {
                let data = base64::engine::general_purpose::STANDARD.encode(&open.raw);
                ("image", Some(format!("data:{mime};base64,{data}")), None)
            }
            Kind::Image { .. } => ("binary", None, None),
            Kind::Pdf if !open.raw.is_empty() => {
                let data = base64::engine::general_purpose::STANDARD.encode(&open.raw);
                ("pdf", Some(format!("data:application/pdf;base64,{data}")), None)
            }
            Kind::Pdf => ("binary", None, None),
            Kind::Document(format) if !open.raw.is_empty() => {
                let data = base64::engine::general_purpose::STANDARD.encode(&open.raw);
                (format.kind(), Some(format!("data:application/octet-stream;base64,{data}")), None)
            }
            Kind::Document(_) => ("binary", None, None),
            Kind::Font(_) => match &open.font {
                Some((_, mime)) if !open.raw.is_empty() => {
                    let data = base64::engine::general_purpose::STANDARD.encode(&open.raw);
                    ("font", Some(format!("data:{mime};base64,{data}")), None)
                }
                _ => ("binary", None, None),
            },
        };
        let font = open.font.as_ref().map(|(f, _)| FontInfo {
            format: f.format.to_owned(),
            family: f.family.clone(),
            family_local: f.family_local.iter().map(|(lang, name)| FontName { lang: (*lang).to_owned(), name: name.clone() }).collect(),
            style: f.style.clone(),
            full_name: f.full_name.clone(),
            version: f.version.clone(),
            designer: f.designer.clone(),
            manufacturer: f.manufacturer.clone(),
            copyright: f.copyright.clone(),
            license: f.license.clone(),
            license_url: f.license_url.clone(),
            glyphs: f.glyphs,
            fonts: f.fonts,
            embedding: f.embedding.to_owned(),
            axes: f.axes.iter().map(|a| FontAxis { tag: a.tag.clone(), name: a.name.clone(), min: a.min, default: a.default, max: a.max }).collect(),
            coverage: f
                .coverage
                .iter()
                .map(|c| FontCoverage { set: c.set.to_owned(), langs: c.langs.iter().map(|l| (*l).to_owned()).collect(), have: c.have, total: c.total })
                .collect(),
            characters: f.characters,
            ranges: f.ranges.iter().flat_map(|&(a, b)| [a, b]).collect(),
        });
        let binary = open.binary.as_ref().map(|b| BinaryInfo {
            name: b.name.clone(),
            short_name: b.short_name.clone(),
            media_type: b.media_type.clone(),
            extension: b.extension.clone(),
            category: b.category.to_owned(),
            summary: b.summary.clone(),
            details: b.details.iter().map(|d| BinaryDetail { key: d.key.to_owned(), value: d.value.clone() }).collect(),
            hex_preview: b.hex_preview.clone(),
        });
        json(FileInfo {
            path: open.key.path.clone(),
            kind: kind.to_owned(),
            size: open.size,
            lines: open.index.len() as u32,
            encoding: open.encoding.to_owned(),
            guessed: open.guessed,
            had_errors: open.had_errors,
            language: open.highlighter.as_ref().map(|h| h.language().to_owned()),
            image,
            lfs_size,
            binary,
            font,
        })
    })
}

#[derive(Deserialize)]
pub(crate) struct FileRange {
    file: FileKey,
    start: usize,
    count: usize,
}

pub(crate) fn file_lines(v: &Viewer, input: FileRange) -> Api<Value> {
    with_file(v, &input.file, |open| {
        let end = input.start.saturating_add(input.count.min(MAX_PAGE)).min(open.index.len());
        let start = input.start.min(end);
        let lines = (start..end)
            .map(|i| {
                let (t, cut) = cut(open.index.line(&open.text, i));
                FileLine { t: t.to_owned(), cut }
            })
            .collect();
        json(FileLines { start: start as u32, lines })
    })
}

pub(crate) fn file_tokens(v: &Viewer, input: FileRange) -> Api<Value> {
    with_file(v, &input.file, |open| {
        let end = input.start.saturating_add(input.count.min(MAX_PAGE)).min(open.index.len());
        let start = input.start.min(end);
        let tokens = match open.highlighter.as_mut() {
            Some(h) => h.tokens(&open.text, &open.index, start..end),
            None => Vec::new(),
        };
        json(serde_json::json!({ "start": start, "tokens": tokens }))
    })
}

#[derive(Deserialize)]
pub(crate) struct FileSearchIn {
    file: FileKey,
    query: String,
}

pub(crate) fn file_search(v: &Viewer, input: FileSearchIn) -> Api<Value> {
    with_file(v, &input.file, |open| {
        let needle = crate::fold::Needle::new(&input.query, false);
        let mut lines = Vec::new();
        let mut truncated = false;
        if !needle.is_empty() {
            for i in 0..open.index.len() {
                if needle.is_match(open.index.line(&open.text, i)) {
                    if lines.len() == MAX_SEARCH_HITS {
                        truncated = true;
                        break;
                    }
                    lines.push(i as u32);
                }
            }
        }
        json(FileSearch { lines, truncated })
    })
}
