//! Multiple repositories — badges in the registered list, folder scanning, clone.
//!
//! These commands don't open sessions. Registering 100 repositories must not grow memory, so what the list
//! shows (branch, changed or not, ahead/behind) is read with a single `git status` each time and discarded.

use std::path::{Path, PathBuf};

use ctxcairn_write::{Cancel, Git, redact, status};
use serde::Deserialize;
use serde_json::Value;

use crate::api::{Api, ApiError, json};
use crate::dto::{EventDto, RepoBadge};
use crate::remote::classify;
use crate::session::Manager;

/// Number of git processes launched at once. Keeps the PC from being swamped when reading badges in bulk.
const PARALLEL: usize = 6;
/// Maximum number of repositories a folder scan returns, and how deep it goes.
const MAX_FOUND: usize = 500;
const MAX_DEPTH: usize = 4;

/// `inside`: a repository found inside the open folder rather than one the user added, whose config is not to run
/// programs ([`foreign_repo_envs`](ctxcairn_write::git::foreign_repo_envs)).
fn badge(path: &str, inside: bool) -> RepoBadge {
    let dir = Path::new(path);
    let name = dir.file_name().map_or_else(|| path.to_owned(), |n| n.to_string_lossy().into_owned());
    if !dir.is_dir() {
        return RepoBadge { path: path.to_owned(), name, problem: Some("missing".into()), ..Default::default() };
    }
    if crate::folder::no_repository(dir) {
        return RepoBadge { path: path.to_owned(), name, ok: true, folder: true, ..Default::default() };
    }
    let git = if inside { Git::new(dir).with_envs(ctxcairn_write::git::foreign_repo_envs()) } else { Git::new(dir) };
    match status::read(&git) {
        Ok(s) => RepoBadge {
            path: path.to_owned(),
            name,
            ok: true,
            branch: s.branch.unwrap_or_default(),
            head: s.head.map(|h| h.chars().take(8).collect()).unwrap_or_default(),
            changes: (s.staged.len() + s.unstaged.len() + s.untracked.len() + s.conflicted.len()) as u32,
            ahead: s.ahead,
            behind: s.behind,
            main: main_of_linked(dir),
            last_commit: head_info(dir).and_then(|h| h.time),
            ..Default::default()
        },
        // `git status` needs a working folder. A bare repository has none but is still a repository: the usual base
        // of worktrees, not a failure.
        Err(e) => match bare_badge(dir) {
            Some((branch, head)) => {
                RepoBadge { path: path.to_owned(), name, ok: true, bare: true, branch, head, ..Default::default() }
            }
            None => failed(path, name, &e),
        },
    }
}

/// A folder that is there but that git couldn't read as a repository, with what git said.
fn failed(path: &str, name: String, error: &ctxcairn_write::GitError) -> RepoBadge {
    let text = error.to_string();
    let output = match error {
        ctxcairn_write::GitError::Failed { output, .. } => output.as_str(),
        _ => text.as_str(),
    };
    let unsafe_repository = crate::remote::unsafe_repository(output);
    RepoBadge {
        path: path.to_owned(),
        name,
        problem: Some(if unsafe_repository { "unsafe-repository" } else { "git" }.into()),
        fix: if unsafe_repository { crate::remote::safe_directory_command(output) } else { None },
        detail: Some(output.trim().to_owned()),
        ..Default::default()
    }
}

/// The branch and short commit of a bare repository's `HEAD`. Read from files; no git process.
fn bare_badge(dir: &Path) -> Option<(String, String)> {
    let repo = gix::open(dir).ok().filter(|r| r.is_bare())?;
    let branch = repo.head_name().ok().flatten().map(|n| n.shorten().to_string()).unwrap_or_default();
    let head = repo.head_id().map(|id| id.to_string().chars().take(8).collect()).unwrap_or_default();
    Some((branch, head))
}

/// What a repository's `HEAD` is, read from files; no git process.
pub(crate) struct HeadInfo {
    /// Empty for a detached `HEAD`.
    pub branch: String,
    /// First 8 characters of the commit. Empty with no commits.
    pub head: String,
    /// Commit time, seconds since 1970.
    pub time: Option<i64>,
}

pub(crate) fn head_info(dir: &Path) -> Option<HeadInfo> {
    let repo = gix::open(dir).ok()?;
    let branch = repo.head_name().ok().flatten().map(|n| n.shorten().to_string()).unwrap_or_default();
    let commit = repo.head_commit().ok();
    let head = commit.as_ref().map(|c| c.id().to_string().chars().take(8).collect()).unwrap_or_default();
    let time = commit.and_then(|c| c.time().ok()).map(|t| t.seconds);
    Some(HeadInfo { branch, head, time })
}

/// Badges from files only (see `RepoBadge::light`): quick enough for hundreds of repositories at once.
fn light_badges(paths: Vec<String>) -> Vec<RepoBadge> {
    paths
        .into_iter()
        .map(|path| {
            let dir = Path::new(&path);
            let name = dir.file_name().map_or_else(|| path.clone(), |n| n.to_string_lossy().into_owned());
            match head_info(dir) {
                Some(h) => RepoBadge { path, name, ok: true, light: true, branch: h.branch, head: h.head, last_commit: h.time, ..Default::default() },
                None => RepoBadge { path, name, light: true, problem: Some("git".into()), ..Default::default() },
            }
        })
        .collect()
}

/// The main worktree's folder if `dir` is a linked worktree. Read from files; no git process.
fn main_of_linked(dir: &Path) -> Option<String> {
    let repo = gix::discover(dir).ok()?;
    let list = ctxcairn_graph::worktrees::list(&repo);
    let current = list.iter().find(|w| w.current)?;
    if current.main {
        return None;
    }
    list.iter().find(|w| w.main && !w.bare).map(|w| w.path.display().to_string())
}

fn badges(paths: Vec<String>, inside: bool) -> Vec<RepoBadge> {
    let mut out: Vec<Option<RepoBadge>> = vec![None; paths.len()];
    for (chunk_at, chunk) in paths.chunks(PARALLEL).enumerate() {
        let done: Vec<RepoBadge> = std::thread::scope(|scope| {
            let handles: Vec<_> = chunk.iter().map(|p| scope.spawn(move || badge(p, inside))).collect();
            handles.into_iter().map(|h| h.join().unwrap_or_default()).collect()
        });
        for (i, b) in done.into_iter().enumerate() {
            out[chunk_at * PARALLEL + i] = Some(b);
        }
    }
    out.into_iter().flatten().collect()
}

/// Finds git repositories (working folders) under `dir`. Doesn't descend into a repository.
fn scan(root: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut stack = vec![(root.to_owned(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        if found.len() >= MAX_FOUND {
            break;
        }
        if dir.join(".git").exists() {
            found.push(dir.to_string_lossy().into_owned());
            continue;
        }
        if depth >= MAX_DEPTH {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            // Skip hidden folders and folders full of files that can't contain repositories.
            if name.starts_with('.') || matches!(name.as_ref(), "node_modules" | "target" | "Library" | "vendor") {
                continue;
            }
            // Symbolic links are not followed. There could be cycles.
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                stack.push((entry.path(), depth + 1));
            }
        }
    }
    found.sort();
    found
}

fn parse_progress(line: &str) -> Option<(String, u8)> {
    let line = line.strip_prefix("remote: ").unwrap_or(line);
    let (phase, rest) = line.split_once(':')?;
    let percent = rest.split('%').next()?.trim().parse::<u8>().ok().filter(|p| *p <= 100)?;
    Some((phase.trim().to_owned(), percent))
}

/// Folder name git picks for `url`: the last path segment with `.git` stripped.
fn clone_dir_name(url: &str) -> &str {
    // Like git, `\` separates too on Windows, where a local path is usually spelled with it.
    let is_sep = |c: char| c == '/' || (cfg!(windows) && c == '\\');
    let last = url.trim_end_matches(is_sep).rsplit(|c| is_sep(c) || c == ':').next().unwrap_or_default();
    last.strip_suffix(".git").unwrap_or(last)
}

/// Clones a remote repository under `parent`. Returns the path of the cloned folder.
fn clone(manager: &Manager, url: &str, parent: &str) -> Api<Value> {
    let url = url.trim();
    if url.is_empty() || url.starts_with('-') {
        return Err(ApiError::new("bad-request", "the address is not valid"));
    }
    let parent_dir = PathBuf::from(parent);
    if !parent_dir.is_dir() {
        return Err(ApiError::new("not-found", format!("no such folder to clone into: {parent}")));
    }
    let name = clone_dir_name(url);
    if name.is_empty() || name.starts_with('.') {
        return Err(ApiError::new("bad-request", "cannot derive a folder name from the address"));
    }
    let target = parent_dir.join(name);
    if target.exists() {
        return Err(ApiError::new("bad-request", format!("the folder already exists: {}", target.display())));
    }
    run_clone(manager, url, &parent_dir, &["clone", "--progress", "--", url, name])?;
    json(target.to_string_lossy())
}

/// Runs a `git clone …` in `cwd` that reaches `url`: one at a time (it can be cancelled with `repo_clone_cancel`),
/// with progress reported in slot 0 and sign-in through the broker for that host alone.
pub(crate) fn run_clone(manager: &Manager, url: &str, cwd: &Path, args: &[&str]) -> Api<()> {
    let parent_dir = cwd.to_path_buf();
    let cancel = Cancel::default();
    {
        let mut job = manager.clone_job.lock().unwrap_or_else(|e| e.into_inner());
        if job.is_some() {
            return Err(ApiError::new("busy", "another clone is already running"));
        }
        *job = Some(cancel.clone());
    }
    // Cleared however this ends — a panic too — or no clone could start again until restart.
    struct Clear<'a>(&'a std::sync::Mutex<Option<Cancel>>);
    impl Drop for Clear<'_> {
        fn drop(&mut self) {
            *self.0.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
    }
    let _clear = Clear(&manager.clone_job);
    let mut op = None;
    let envs = match (manager.broker.as_ref(), std::env::current_exe()) {
        (Some(broker), Ok(exe)) => {
            // Remembered answers go only to the host cloned from, as git sees it (`url.<base>.insteadOf` applied).
            let mut urls = vec![url.to_owned()];
            if let Ok(out) = Git::new(&parent_dir).run(&["ls-remote", "--get-url", "--", url], None) {
                urls.push(String::from_utf8_lossy(&out.stdout).trim().to_owned());
            }
            let id = broker.begin_for(&urls);
            op = Some(id);
            let mut envs = broker.env(&manager.helper_or(exe));
            let (key, value) = ctxcairn_write::askpass::Broker::op_env(id);
            envs.push((key, value));
            envs
        }
        _ => Vec::new(),
    };
    let git = Git::new(&parent_dir).with_envs(envs);
    let mut last = None;
    let result = git.run_streaming(args, &cancel, &mut |line| {
        if let Some(progress) = parse_progress(line)
            && last.as_ref() != Some(&progress)
        {
            // No session yet. Slot 0 is "clone".
            manager.emit(EventDto::JobProgress { session: 0, phase: progress.0.clone(), percent: Some(progress.1) });
            last = Some(progress);
        }
    });
    // The slot is freed here, once: freeing it again later (on drop) could clear a clone started meanwhile.
    drop(_clear);
    if let (Some(broker), Some(op)) = (&manager.broker, op) {
        broker.cancel_all(op);
    }
    let finished = match result {
        Ok(_) => Ok(()),
        Err(e) => {
            let error = classify(e);
            if error.code == "auth"
                && let (Some(broker), Some(op)) = (&manager.broker, op)
            {
                broker.forget_used(op);
            }
            // git removes a half-cloned folder by itself. If one remains it is left alone — we don't delete things.
            Err(ApiError::new(error.code, redact(&error.message)))
        }
    };
    if let (Some(broker), Some(op)) = (&manager.broker, op) {
        broker.end(op);
    }
    finished
}

/// Commands that run without a session. `None` if the command isn't one of these.
pub(crate) fn handle(manager: &Manager, command: &str, input: &Value) -> Option<Api<Value>> {
    #[derive(Deserialize)]
    struct Paths {
        paths: Vec<String>,
        /// Repositories inside the open folder: see [`badge`].
        #[serde(default)]
        inside: bool,
    }
    #[derive(Deserialize)]
    struct Dir {
        dir: String,
    }
    #[derive(Deserialize)]
    struct CheckIn {
        path: String,
        remote: String,
    }
    #[derive(Deserialize)]
    struct CloneIn {
        url: String,
        dir: String,
    }
    #[derive(Deserialize)]
    struct UrlIn {
        url: String,
    }
    fn parse<T: serde::de::DeserializeOwned>(input: &Value) -> Api<T> {
        serde_json::from_value(input.clone()).map_err(|e| ApiError::new("bad-request", format!("invalid arguments: {e}")))
    }
    Some(match command {
        "repo_badges" => parse::<Paths>(input).and_then(|i| json(badges(i.paths, i.inside))),
        "repo_heads" => parse::<Paths>(input).and_then(|i| json(light_badges(i.paths))),
        "repo_scan" => parse::<Dir>(input).and_then(|i| {
            let dir = PathBuf::from(&i.dir);
            if dir.is_dir() { json(scan(&dir)) } else { Err(ApiError::new("not-found", format!("no such folder: {}", i.dir))) }
        }),
        // Repositories inside a folder that isn't open, relative to it, as the open one's own are looked for: the
        // repository tree reads one when a folder in it is unfolded.
        "nested_scan" => parse::<Dir>(input).and_then(|i| {
            let dir = PathBuf::from(&i.dir);
            if !dir.is_dir() {
                return Err(ApiError::new("not-found", format!("no such folder: {}", i.dir)));
            }
            json(crate::nested::own_repos(&crate::edit::real(&dir), &std::collections::HashSet::new()))
        }),
        "browse_open" => parse::<UrlIn>(input).and_then(|i| crate::browse::open(manager, &i.url)),
        "browse_list" => crate::browse::list(manager),
        "browse_remove" => parse::<Dir>(input).and_then(|i| crate::browse::remove(manager, &i.dir)),
        "repo_remotes" => parse::<Paths>(input).and_then(|i| json(crate::connections::repo_remotes(i.paths))),
        "connection_check" => parse::<CheckIn>(input).and_then(|i| crate::connections::check(manager, &i.path, &i.remote)),
        "repo_clone" => parse::<CloneIn>(input).and_then(|i| clone(manager, &i.url, &i.dir)),
        "repo_clone_cancel" => {
            let job = manager.clone_job.lock().unwrap_or_else(|e| e.into_inner()).clone();
            Ok(Value::Bool(job.is_some_and(|c| {
                c.cancel();
                true
            })))
        }
        "open_sessions" => json(manager.open_paths()),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clone_progress_lines() {
        assert_eq!(parse_progress("Receiving objects:  42% (4/9)"), Some(("Receiving objects".to_owned(), 42)));
        assert_eq!(parse_progress("Cloning into 'x'..."), None);
    }

    #[test]
    fn clone_folder_names_come_from_urls_and_paths() {
        assert_eq!(clone_dir_name("https://example.test/org/ctxcairn.git"), "ctxcairn");
        assert_eq!(clone_dir_name("https://example.test/org/ctxcairn/"), "ctxcairn");
        assert_eq!(clone_dir_name("git@example.test:org/ctxcairn.git"), "ctxcairn");
        assert_eq!(clone_dir_name("/tmp/repos/src"), "src");
        if cfg!(windows) {
            assert_eq!(clone_dir_name(r"C:\repos\src"), "src");
            assert_eq!(clone_dir_name(r"C:\repos\src.git\"), "src");
        }
    }
}
