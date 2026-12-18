//! Browsing a remote repository without cloning it: view only.
//!
//! What is kept is a bare partial clone in the app's cache (`browse/<key>.git`): the recent commits and their folder
//! structure, without file contents (`--filter=blob:none --depth 1000`). A file's content is fetched when it is
//! shown. git's own lazy fetching is not relied on — it would reach the network from any read, out of the app's sight
//! — so contents are fetched here, before the reads that need them, with sign-in through the broker.
//!
//! The cache is bounded ([`CACHE_LIMIT`]): past it, the copies opened longest ago go first, never one that is open —
//! in this app or, by the lock each holds ([`LOCK`]), in another one running at the same time. It is trimmed whenever
//! a copy is opened, has fetched, or is closed.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ctxcairn_write::{Cancel, Git, redact};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

use crate::api::{Api, ApiError, json};
use crate::dto::EventDto;
use crate::remote::{Job, classify};
use crate::session::{Manager, Session};

/// What a browsing session may be asked: reads only. Everything else is turned away as view only.
pub(crate) const READS: &[&str] = &[
    "summary", "browse_fetch", "tree_list", "set_view", "graph_rows", "search", "locate", "commit_detail", "merge_base", "fork", "merge_nav",
    "commit_files", "file_diff", "diff_tokens", "file_open", "md_render_at", "file_lines", "file_tokens", "file_search", "status", "branches",
    "worktrees", "remote_list", "cancel_job", "op_history",
];

/// The cache's size limit, all copies together.
const CACHE_LIMIT: u64 = 50 * 1024 * 1024;
/// Commits fetched at first, and each time more are asked for.
pub(crate) const DEPTH: &str = "1000";
/// Contents fetched in one request.
const BATCH: usize = 200;
/// Contents fetched for one commit at most. A commit changing more shows the rest without line counts.
const MAX_BLOBS: usize = 3000;
/// The file in a copy that says when it was last opened.
const OPENED: &str = "ctxcairn-opened";
/// The config key holding the masked address a copy was made from.
const URL_KEY: &str = "ctxcairn.browseurl";
/// How a copy keeps the server's branches; a copy laid out otherwise is made again when next opened. `remotes`: every
/// branch as `origin/<name>` (none of them is a branch of this computer), with HEAD on the default one. Copies made
/// before held one branch only (`--depth` alone implies `--single-branch`), or every branch as a local branch.
const LAYOUT_KEY: &str = "ctxcairn.browselayout";
const LAYOUT: &str = "remotes";
/// How a copy is cloned: bare, no file contents, the last [`DEPTH`] commits of every branch.
pub(crate) const CLONE_FLAGS: [&str; 6] = ["--progress", "--bare", "--filter=blob:none", "--depth", DEPTH, "--no-single-branch"];
/// The file an app keeps locked (shared) while it has a copy open, so no app's clean-up removes the copy.
const LOCK: &str = "ctxcairn.lock";
/// A content fetch that has sent nothing for this long is taken as stuck and stopped — not while a sign-in is asked.
const IDLE_LIMIT: Duration = Duration::from_secs(45);

/// Content fetches running, by session (its address: ids are only unique within one `Manager`), for `cancel_job`
/// and closing to stop.
type Fetches = HashMap<usize, Vec<(u64, Cancel)>>;
static FETCHES: LazyLock<Mutex<Fetches>> = LazyLock::new(Default::default);
static NEXT_FETCH: AtomicU64 = AtomicU64::new(1);
/// The copies this app has open, each with its lock held.
static HELD: LazyLock<Mutex<HashMap<PathBuf, std::fs::File>>> = LazyLock::new(Default::default);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn real(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

fn lock_file(copy: &Path) -> Option<std::fs::File> {
    std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(copy.join(LOCK)).ok()
}

/// Marks a copy as open in this app, for as long as it is (until [`closed`]).
pub(crate) fn hold(copy: &Path) {
    let key = real(copy);
    let mut held = lock(&HELD);
    if held.contains_key(&key) {
        return;
    }
    if let Some(file) = lock_file(copy)
        && file.lock_shared().is_ok()
    {
        held.insert(key, file);
    }
}

/// Whether no app has the copy open. Copies are removed only when free.
fn free(copy: &Path) -> bool {
    lock_file(copy).is_none_or(|file| file.try_lock().is_ok())
}

/// Only the person using the computer may read a copy: its remote address may hold a token.
fn private(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700));
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// Where the copies live.
fn root(manager: &Manager) -> PathBuf {
    manager.cache_dir().unwrap_or_else(std::env::temp_dir).join("browse")
}

/// The address without user info, as copies are told apart by.
fn plain(url: &str) -> String {
    let trimmed = url.trim().trim_end_matches('/');
    match trimmed.split_once("://") {
        Some((scheme, rest)) => {
            let (authority, path) = rest.split_once('/').map_or((rest, ""), |(a, p)| (a, p));
            let host = authority.rsplit('@').next().unwrap_or(authority);
            format!("{}://{}/{}", scheme.to_ascii_lowercase(), host.to_ascii_lowercase(), path)
        }
        None => trimmed.to_owned(),
    }
}

/// A stable name for an address's copy (FNV-1a): the same address always finds the same copy.
fn key(url: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in plain(url).trim_end_matches(".git").bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn touch(dir: &Path) {
    let _ = std::fs::write(dir.join(OPENED), now().to_string());
}

fn opened_at(dir: &Path) -> u64 {
    std::fs::read_to_string(dir.join(OPENED)).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0)
}

fn size_of(dir: &Path) -> u64 {
    let mut total = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else { continue };
        for e in entries.flatten() {
            match e.file_type() {
                Ok(t) if t.is_dir() => stack.push(e.path()),
                Ok(t) if t.is_file() => total += e.metadata().map_or(0, |m| m.len()),
                _ => {}
            }
        }
    }
    total
}

/// The masked address a copy was made from, if `dir` is one.
pub(crate) fn url_of(dir: &Path) -> Option<String> {
    let out = Git::new(dir).run(&["config", "--get", URL_KEY], None).ok()?;
    let url = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (!url.is_empty()).then_some(url)
}

/// The copy keeps the server's branches as [`LAYOUT`] says.
fn laid_out(dir: &Path) -> bool {
    Git::new(dir).run(&["config", "--get", LAYOUT_KEY], None).is_ok_and(|out| String::from_utf8_lossy(&out.stdout).trim() == LAYOUT)
}

/// Turns a fresh bare clone's branches into remote branches (`refs/heads/x` → `refs/remotes/origin/x`), points
/// `origin/HEAD` and HEAD at the default one, and fetches into the same place from then on.
fn as_remotes(git: &Git) -> Api<()> {
    let text = |args: &[&str]| git.run(args, None).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned()).map_err(classify);
    let default = text(&["symbolic-ref", "-q", "HEAD"]).ok().and_then(|r| r.strip_prefix("refs/heads/").map(str::to_owned));
    let mut moves = String::new();
    for line in text(&["for-each-ref", "--format=%(objectname) %(refname)", "refs/heads"])?.lines() {
        let Some((id, full)) = line.split_once(' ') else { continue };
        let Some(name) = full.strip_prefix("refs/heads/") else { continue };
        moves.push_str(&format!("create refs/remotes/origin/{name} {id}\ndelete {full} {id}\n"));
    }
    if !moves.is_empty() {
        git.run(&["update-ref", "--stdin"], Some(moves.as_bytes())).map_err(classify)?;
    }
    git.run(&["config", "remote.origin.fetch", "+refs/heads/*:refs/remotes/origin/*"], None).map_err(classify)?;
    // git 2.48 and later then keep `origin/HEAD` on the server's default branch as it changes; older ones ignore this.
    git.run(&["config", "remote.origin.followRemoteHEAD", "always"], None).map_err(classify)?;
    if let Some(name) = default {
        let target = format!("refs/remotes/origin/{name}");
        git.run(&["symbolic-ref", "refs/remotes/origin/HEAD", &target], None).map_err(classify)?;
        git.run(&["symbolic-ref", "HEAD", &target], None).map_err(classify)?;
    }
    git.run(&["config", LAYOUT_KEY, LAYOUT], None).map_err(classify)?;
    Ok(())
}

/// After a fetch, HEAD goes where `origin/HEAD` is: the server's default branch, if it changed. When that is gone too
/// (`--prune` removed the branch), HEAD and `origin/HEAD` move to another of the server's branches.
fn keep_head(git: &Git) {
    let resolves = |name: &str| matches!(git.run_raw(&["rev-parse", "--verify", "-q", &format!("{name}^{{commit}}")], None), Ok((Some(0), _)));
    let symref = |name: &str| git.run(&["symbolic-ref", "-q", name], None).ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned());
    if resolves("refs/remotes/origin/HEAD") {
        if let Some(default) = symref("refs/remotes/origin/HEAD").filter(|d| symref("HEAD").as_ref() != Some(d)) {
            let _ = git.run(&["symbolic-ref", "HEAD", &default], None);
        }
        return;
    }
    if resolves("HEAD") {
        return;
    }
    let Ok(out) = git.run(&["for-each-ref", "--count=2", "--format=%(refname)", "refs/remotes/origin"], None) else { return };
    let list = String::from_utf8_lossy(&out.stdout);
    let Some(other) = list.lines().find(|r| *r != "refs/remotes/origin/HEAD") else { return };
    let _ = git.run(&["symbolic-ref", "HEAD", other], None);
    let _ = git.run(&["symbolic-ref", "refs/remotes/origin/HEAD", other], None);
}

/// The repository's name in an address: its last part, without `.git`.
pub(crate) fn name_of(url: &str) -> String {
    let last = url.trim_end_matches('/').rsplit(['/', ':']).next().unwrap_or(url);
    last.strip_suffix(".git").unwrap_or(last).to_owned()
}

/// The address a session browses, when it is a copy in the cache.
pub(crate) fn session_url(session: &Session) -> Option<String> {
    if session.git.is_some() {
        return None;
    }
    let repo = session.repo.to_thread_local();
    let url = repo.config_snapshot().string(URL_KEY)?.to_string();
    Some(url)
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct BrowseCopy {
    pub path: String,
    /// The address, masked.
    pub url: String,
    #[ts(type = "number")]
    pub size: u64,
    #[ts(type = "number")]
    pub opened_at: u64,
}

fn copies(manager: &Manager) -> Vec<(PathBuf, BrowseCopy)> {
    let Ok(entries) = std::fs::read_dir(root(manager)) else { return Vec::new() };
    entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "git") && p.is_dir())
        .map(|p| {
            let copy = BrowseCopy {
                path: p.to_string_lossy().into_owned(),
                url: url_of(&p).unwrap_or_default(),
                size: size_of(&p),
                opened_at: opened_at(&p),
            };
            (p, copy)
        })
        .collect()
}

/// The same folder however it is written (symbolic links, `..`), for telling which copies are open.
fn same(a: &Path, b: &Path) -> bool {
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    a == b || real(a) == real(b)
}

fn is_open(manager: &Manager, path: &Path) -> bool {
    manager.open_paths().iter().any(|o| same(Path::new(o), path))
}

/// Trims the cache to its limit ([`evict`]): after a copy has fetched, or one was closed.
pub(crate) fn trim(manager: &Manager) {
    evict(manager, None);
}

/// A session was closed: if it was a copy no longer open, its lock is let go and the cache trimmed.
pub(crate) fn closed(manager: &Manager, path: &Path) {
    if !path.parent().is_some_and(|p| same(p, &root(manager))) || is_open(manager, path) {
        return;
    }
    lock(&HELD).remove(&real(path));
    evict(manager, None);
}

/// Removes the copies opened longest ago until all fit the limit. Never `keep`, nor one that is open.
fn evict(manager: &Manager, keep: Option<&Path>) {
    let mut list = copies(manager);
    let mut total: u64 = list.iter().map(|(_, c)| c.size).sum();
    list.sort_by_key(|(_, c)| c.opened_at);
    for (path, copy) in list {
        if total <= CACHE_LIMIT {
            break;
        }
        if keep.is_some_and(|k| same(&path, k)) || is_open(manager, &path) || !free(&path) {
            continue;
        }
        if std::fs::remove_dir_all(&path).is_ok() {
            total = total.saturating_sub(copy.size);
        }
    }
}

/// Opens a remote repository to browse: its copy in the cache, made first if there is none. Returns the copy's path
/// for `open_repo`.
pub(crate) fn open(manager: &Manager, url: &str) -> Api<Value> {
    let url = url.trim();
    crate::remotes::valid_url(url)?;
    if crate::remotes::protocol(url) == "local" {
        return Err(ApiError::new("bad-request", "a local folder is opened as a folder, not browsed"));
    }
    let dir = root(manager);
    std::fs::create_dir_all(&dir).map_err(|e| ApiError::new("git", format!("could not make the cache folder: {e}")))?;
    private(&dir);
    let name = format!("{}.git", key(url));
    let copy = dir.join(&name);
    // A copy laid out the old way is made again, unless another ctxcairn has it open.
    if copy.is_dir() && url_of(&copy).is_some() && !laid_out(&copy) && free(&copy) {
        let _ = std::fs::remove_dir_all(&copy);
    }
    if copy.is_dir() && url_of(&copy).is_some() {
        touch(&copy);
        hold(&copy);
        evict(manager, Some(&copy));
        return json(copy.to_string_lossy());
    }
    // Left over from a copy that didn't finish: ours to remove.
    if copy.exists() {
        let _ = std::fs::remove_dir_all(&copy);
    }
    let mut args = vec!["clone"];
    args.extend(CLONE_FLAGS);
    args.extend(["--", url, &name]);
    let made = crate::repos::run_clone(manager, url, &dir, &args);
    if let Err(e) = made {
        let _ = std::fs::remove_dir_all(&copy);
        return Err(e);
    }
    let git = Git::new(&copy);
    if let Err(e) = as_remotes(&git) {
        let _ = std::fs::remove_dir_all(&copy);
        return Err(e);
    }
    git.run(&["config", URL_KEY, &redact(url)], None).map_err(classify)?;
    private(&copy);
    touch(&copy);
    hold(&copy);
    evict(manager, Some(&copy));
    json(copy.to_string_lossy())
}

pub(crate) fn list(manager: &Manager) -> Api<Value> {
    let mut list: Vec<BrowseCopy> = copies(manager).into_iter().map(|(_, c)| c).collect();
    list.sort_by_key(|c| std::cmp::Reverse(c.opened_at));
    json(list)
}

/// Removes one copy, unless it is open.
pub(crate) fn remove(manager: &Manager, path: &str) -> Api<Value> {
    let path = PathBuf::from(path);
    let inside = path.parent().is_some_and(|p| same(p, &root(manager))) && path.extension().is_some_and(|x| x == "git");
    if !inside || url_of(&path).is_none() {
        return Err(ApiError::new("bad-request", "not a browsing copy"));
    }
    if is_open(manager, &path) || !free(&path) {
        return Err(ApiError::new("busy", "the copy is open"));
    }
    std::fs::remove_dir_all(&path).map_err(|e| ApiError::new("git", e.to_string()))?;
    json(true)
}

// ── Contents, fetched when needed ─────────────────────────

/// Runs a git command that talks to the server for a browsing session, with sign-in through the broker.
/// With `idle`, a command that sends nothing for [`IDLE_LIMIT`] is stopped (code `timeout`) — not while a sign-in is asked.
fn talk(session: &Session, args: &[&str], cancel: &Cancel, progress: bool, idle: bool) -> Api<String> {
    let git = crate::worktrees::runner(session);
    let urls: Vec<String> = git
        .run(&["remote", "get-url", "origin"], None)
        .map(|o| vec![String::from_utf8_lossy(&o.stdout).trim().to_owned()])
        .unwrap_or_default();
    let op = session.broker.as_ref().map(|b| b.begin_for(&urls));
    let git = match op {
        Some(op) => {
            let (k, v) = ctxcairn_write::askpass::Broker::op_env(op);
            git.with_envs(session.helper_envs.clone()).with_env(k, v)
        }
        None => git,
    };
    let mut last = None;
    let started = Instant::now();
    // Milliseconds after `started` that the command last said something.
    let heard = AtomicU64::new(0);
    let timed_out = AtomicBool::new(false);
    let (stop, stopped) = std::sync::mpsc::channel::<()>();
    let result = std::thread::scope(|scope| {
        let (heard, timed_out) = (&heard, &timed_out);
        if idle {
            scope.spawn(move || {
                while let Err(std::sync::mpsc::RecvTimeoutError::Timeout) = stopped.recv_timeout(Duration::from_secs(1)) {
                    let now = started.elapsed().as_millis() as u64;
                    if let (Some(broker), Some(op)) = (&session.broker, op)
                        && broker.asking(op)
                    {
                        heard.store(now, Ordering::Relaxed);
                    } else if now.saturating_sub(heard.load(Ordering::Relaxed)) > IDLE_LIMIT.as_millis() as u64 {
                        timed_out.store(true, Ordering::Relaxed);
                        cancel.cancel();
                        break;
                    }
                }
            });
        }
        let result = git.run_streaming(args, cancel, &mut |line| {
            heard.store(started.elapsed().as_millis() as u64, Ordering::Relaxed);
            if !progress {
                return;
            }
            if let Some(p) = crate::remote::parse_progress(line)
                && last.as_ref() != Some(&p)
            {
                session.notify(EventDto::JobProgress { session: session.id, phase: p.0.clone(), percent: p.1 });
                last = Some(p);
            }
        });
        drop(stop);
        result
    });
    if let (Some(broker), Some(op)) = (&session.broker, op) {
        broker.cancel_all(op);
        if matches!(&result, Err(e) if matches!(e, ctxcairn_write::GitError::Failed { .. })) {
            // A remembered answer that was refused is forgotten, as for any remote operation.
            let failed = result.as_ref().err().map(|e| e.to_string()).unwrap_or_default();
            if failed.contains("Authentication failed") {
                broker.forget_used(op);
            }
        }
        broker.end(op);
    }
    if timed_out.load(Ordering::Relaxed) {
        return Err(ApiError::new("timeout", "the server stopped answering, so fetching was stopped"));
    }
    result.map(|o| o.stderr).map_err(|e| {
        let error = classify(e);
        ApiError::new(error.code, redact(&error.message))
    })
}

/// Fetches the contents among `ids` that the copy lacks. Returns whether anything was fetched. `cancel_job` stops it.
pub(crate) fn ensure(session: &Session, ids: Vec<gix::ObjectId>) -> Api<bool> {
    let repo = session.repo.to_thread_local();
    let missing: Vec<String> = ids.into_iter().filter(|id| !id.is_null() && !repo.has_object(id)).map(|id| id.to_string()).collect();
    if missing.is_empty() {
        return Ok(false);
    }
    let cancel = Cancel::default();
    let n = NEXT_FETCH.fetch_add(1, Ordering::Relaxed);
    let key = std::ptr::from_ref(session) as usize;
    lock(&FETCHES).entry(key).or_default().push((n, cancel.clone()));
    session.notify(EventDto::BrowseFetching { session: session.id, active: true });
    let mut result = Ok(true);
    for chunk in missing.chunks(BATCH) {
        let mut args =
            vec!["-c", "fetch.negotiationAlgorithm=noop", "fetch", "--progress", "--no-tags", "--no-write-fetch-head", "--recurse-submodules=no", "origin"];
        args.extend(chunk.iter().map(String::as_str));
        if let Err(e) = talk(session, &args, &cancel, false, true) {
            result = Err(e);
            break;
        }
    }
    {
        let mut fetches = lock(&FETCHES);
        if let Some(list) = fetches.get_mut(&key) {
            list.retain(|(m, _)| *m != n);
            if list.is_empty() {
                fetches.remove(&key);
            }
        }
    }
    session.notify(EventDto::BrowseFetching { session: session.id, active: false });
    result
}

/// Stops the content fetches running for a session. Returns whether there were any.
pub(crate) fn cancel_reads(session: &Session) -> bool {
    let list = lock(&FETCHES).get(&(std::ptr::from_ref(session) as usize)).cloned().unwrap_or_default();
    for (_, cancel) in &list {
        cancel.cancel();
    }
    !list.is_empty()
}

/// The contents a commit's changes need (old and new of each changed file), against its first parent.
pub(crate) fn ensure_commit(session: &Session, commit: &str) -> Api<bool> {
    if commit.starts_with('-') {
        return Ok(false);
    }
    let git = crate::worktrees::runner(session);
    let parent = git.run_raw(&["rev-parse", "--verify", "-q", &format!("{commit}^1")], None).ok().filter(|(c, _)| *c == Some(0));
    let out = match parent {
        Some((_, p)) => {
            let p = String::from_utf8_lossy(&p.stdout).trim().to_owned();
            git.run(&["diff-tree", "-r", "-z", "--no-renames", &p, commit], None)
        }
        None => git.run(&["diff-tree", "-r", "-z", "--no-renames", "--root", commit], None),
    }
    .map_err(classify)?;
    // ":<mode> <mode> <old> <new> <status>\0<path>\0"
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let mut ids = Vec::new();
    for field in text.split('\0').filter(|f| f.starts_with(':')) {
        let parts: Vec<&str> = field[1..].split(' ').collect();
        if parts.len() < 4 {
            continue;
        }
        // Submodules (160000) point at commits elsewhere: nothing to fetch.
        for (mode, id) in [(parts[0], parts[2]), (parts[1], parts[3])] {
            if mode != "160000"
                && let Ok(id) = gix::ObjectId::from_hex(id.as_bytes())
            {
                ids.push(id);
            }
        }
        if ids.len() >= MAX_BLOBS {
            break;
        }
    }
    ensure(session, ids)
}

/// The content of one file in a commit.
pub(crate) fn ensure_file(session: &Session, commit: &str, path: &str) -> Api<bool> {
    if commit.starts_with('-') {
        return Ok(false);
    }
    let git = crate::worktrees::runner(session);
    let Ok((Some(0), out)) = git.run_raw(&["rev-parse", "--verify", "-q", &format!("{commit}:{path}")], None) else { return Ok(false) };
    let id = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    match gix::ObjectId::from_hex(id.as_bytes()) {
        Ok(id) => ensure(session, vec![id]),
        Err(_) => Ok(false),
    }
}

#[derive(Deserialize)]
pub struct FetchIn {
    /// Fetch older commits too (another [`DEPTH`]).
    #[serde(default)]
    deepen: bool,
}

/// Brings the copy up to date with the server, or reaches further back. Returns the new summary.
pub(crate) fn fetch(session: &Session, input: FetchIn) -> Api<Value> {
    let job = Job::claim(session)?;
    let cancel = job.cancel.clone();
    let args: Vec<&str> = if input.deepen {
        vec!["fetch", "--progress", "--filter=blob:none", "--deepen", DEPTH, "origin"]
    } else {
        vec!["fetch", "--progress", "--filter=blob:none", "--prune", "origin"]
    };
    let out = talk(session, &args, &cancel, true, false);
    drop(job);
    out?;
    keep_head(&crate::worktrees::runner(session));
    let _ = session.refresh_if_changed();
    json(crate::api::summary(session, &session.snapshot()))
}

#[derive(Deserialize)]
pub struct TreeIn {
    commit: String,
    /// The folder, `/`-separated, empty for the top.
    #[serde(default)]
    dir: String,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TreeEntry {
    pub name: String,
    pub path: String,
    /// `dir`, `file`, `link`, or `submodule`.
    pub kind: String,
}

/// One folder of a commit, as stored: no file contents needed, so nothing is fetched. Folders first, then by name.
pub(crate) fn tree_list(session: &Session, input: TreeIn) -> Api<Value> {
    if input.commit.starts_with('-') || input.dir.starts_with('-') || input.dir.split('/').any(|p| p == "..") {
        return Err(ApiError::new("bad-request", "not a folder of a commit"));
    }
    let git = crate::worktrees::runner(session);
    let dir = input.dir.trim_matches('/');
    let mut args = vec!["-c", "core.quotePath=false", "ls-tree", "-z", "--full-tree", input.commit.as_str()];
    let spec = format!("{dir}/");
    if !dir.is_empty() {
        args.extend(["--", spec.as_str()]);
    }
    let out = git.run(&args, None).map_err(classify)?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let mut list: Vec<TreeEntry> = text
        .split('\0')
        .filter_map(|line| {
            let (meta, path) = line.split_once('\t')?;
            let mut parts = meta.split(' ');
            let mode = parts.next()?;
            let kind = match (mode, parts.next()?) {
                ("160000", _) => "submodule",
                ("120000", _) => "link",
                (_, "tree") => "dir",
                _ => "file",
            };
            let name = path.rsplit('/').next().unwrap_or(path).to_owned();
            Some(TreeEntry { name, path: path.to_owned(), kind: kind.to_owned() })
        })
        .collect();
    list.sort_by(|a, b| (a.kind != "dir").cmp(&(b.kind != "dir")).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    json(list)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_address_finds_one_copy_whatever_the_user_info_or_ending() {
        assert_eq!(key("https://github.com/a/b.git"), key("https://me:tok@GitHub.com/a/b"));
        assert_eq!(key("https://github.com/a/b/"), key("https://github.com/a/b"));
        assert_ne!(key("https://github.com/a/b"), key("https://github.com/a/c"));
        assert_eq!(plain("https://me:tok@Host.example/x/"), "https://host.example/x");
        assert_eq!(name_of("https://github.com/a/b.git"), "b");
        assert_eq!(name_of("git@h:team/c"), "c");
    }

    #[test]
    fn a_copy_holds_every_branch_as_a_remote_branch() {
        let tmp = std::env::temp_dir().join(format!("ctxcairn-browse-branches-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git").current_dir(&tmp).env("GIT_CONFIG_GLOBAL", "/dev/null").args(args).output().unwrap();
            assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8_lossy(&out.stdout).trim().to_owned()
        };
        let commit = |m: &str| git(&["-C", "src", "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", m]);
        git(&["init", "-q", "-b", "main", "src"]);
        commit("a");
        git(&["-C", "src", "branch", "dev"]);
        git(&["-C", "src", "branch", "feature/x"]);
        let url = format!("file://{}", tmp.join("src").display());
        let mut args = vec!["clone", "-q"];
        args.extend(CLONE_FLAGS.iter().filter(|f| **f != "--progress"));
        args.extend(["--", url.as_str(), "copy.git"]);
        git(&args);
        let copy = tmp.join("copy.git");
        assert!(!laid_out(&copy));
        as_remotes(&Git::new(&copy)).unwrap();
        assert!(laid_out(&copy));
        let refs = || git(&["-C", "copy.git", "for-each-ref", "--format=%(refname)"]);
        assert_eq!(refs().lines().collect::<Vec<_>>(), ["refs/remotes/origin/HEAD", "refs/remotes/origin/dev", "refs/remotes/origin/feature/x", "refs/remotes/origin/main"]);
        assert_eq!(git(&["-C", "copy.git", "symbolic-ref", "HEAD"]), "refs/remotes/origin/main");

        // Fetching again keeps them there: a new branch arrives as a remote branch, and HEAD follows its branch.
        git(&["-C", "src", "branch", "late"]);
        commit("b");
        git(&["-C", "copy.git", "fetch", "-q", "--prune", "origin"]);
        assert!(refs().contains("refs/remotes/origin/late"));
        assert!(!refs().contains("refs/heads/"));
        assert_eq!(git(&["-C", "copy.git", "rev-parse", "HEAD"]), git(&["-C", "src", "rev-parse", "main"]));

        // The server's default branch changes (`origin/HEAD` moved, as a fetch with followRemoteHEAD does): HEAD follows.
        git(&["-C", "copy.git", "symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/late"]);
        keep_head(&Git::new(&copy));
        assert_eq!(git(&["-C", "copy.git", "symbolic-ref", "HEAD"]), "refs/remotes/origin/late");
        git(&["-C", "copy.git", "symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/main"]);
        keep_head(&Git::new(&copy));

        // The branch HEAD was on goes away on the server: HEAD moves to another one.
        git(&["-C", "src", "checkout", "-q", "dev"]);
        git(&["-C", "src", "branch", "-q", "-D", "main"]);
        git(&["-C", "copy.git", "fetch", "-q", "--prune", "origin"]);
        keep_head(&Git::new(&copy));
        assert_eq!(git(&["-C", "copy.git", "symbolic-ref", "HEAD"]), "refs/remotes/origin/dev");
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
