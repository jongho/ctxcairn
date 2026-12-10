//! Repositories inside the open folder: other worktrees, submodules, and repositories of their own.
//!
//! Git's boundary is a folder holding a `.git` (a folder or a file): what is below it belongs to that repository, and
//! `git status`, `git ls-files`, and `git grep` don't go in. Watching, searching, and the explorer follow the same
//! boundary, from this one list, whether the open folder is a repository or a plain folder.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::Serialize;
use ts_rs::TS;

use crate::workdir::Workdir;

/// How deep below the top repositories of their own are looked for. Submodules and worktrees are found at any depth,
/// from the index and the worktree list. A deeper repository is added when the explorer lists the folder holding it.
const MAX_DEPTH: usize = 4;
/// Stops looking after this many.
const MAX_FOUND: usize = 500;
/// Stops looking after reading this many folders, so opening a very large folder (a home folder) isn't held up.
const MAX_DIRS: usize = 20_000;
/// Folders not looked into: full of files, and next to never holding a repository.
const SKIP: [&str; 2] = ["node_modules", "target"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export)]
pub enum NestedKind {
    /// Another worktree of the open repository.
    Worktree,
    /// A submodule that is checked out.
    Submodule,
    /// A submodule recorded in the index but not checked out (an empty folder, or none).
    SubmoduleMissing,
    /// A repository of its own: not a submodule of the open one.
    Repo,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct NestedRepo {
    /// Relative to the top, `/`-separated.
    pub path: String,
    pub kind: NestedKind,
    /// The open repository's ignore rules leave it out (it doesn't show in the changes list).
    pub ignored: bool,
    /// For a submodule: whether `.gitmodules` has it. One without can't be checked out.
    pub registered: bool,
}

/// The list for one open folder, found when first asked for and kept until something may have changed it.
#[derive(Default)]
pub(crate) struct Cache {
    found: Mutex<Option<Vec<NestedRepo>>>,
    /// Watches the folders of open files inside repositories here, which the folder's own watch leaves out.
    open_files: Mutex<Option<notify::RecommendedWatcher>>,
    /// Watches the `HEAD` and `index` of repositories here whose changes are shown.
    heads: Mutex<Option<notify::RecommendedWatcher>>,
    /// The explorer changed the list (see [`notice`]) and watches made from it are out of date.
    changed: AtomicBool,
}

impl Cache {
    pub(crate) fn clear(&self) {
        self.take();
    }

    /// Empties the list, returning what it held.
    pub(crate) fn take(&self) -> Option<Vec<NestedRepo>> {
        self.found.lock().unwrap_or_else(|e| e.into_inner()).take()
    }

    /// Whether a repository in the list has lost its `.git` (removed, or moved away), so the list is out of date.
    /// `root` is the real path of the top.
    pub(crate) fn has_gone(&self, root: &Path) -> bool {
        let found = self.found.lock().unwrap_or_else(|e| e.into_inner());
        found.as_ref().is_some_and(|list| list.iter().any(|n| n.kind != NestedKind::SubmoduleMissing && !root.join(&n.path).join(".git").exists()))
    }

    pub(crate) fn stop_watching(&self) {
        *self.open_files.lock().unwrap_or_else(|e| e.into_inner()) = None;
        *self.heads.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// Whether [`notice`] changed the list since last asked.
    pub(crate) fn take_changed(&self) -> bool {
        self.changed.swap(false, Ordering::Relaxed)
    }
}

/// The repositories inside `w`, sorted by path.
pub(crate) fn list(w: &Workdir) -> Vec<NestedRepo> {
    if let Some(found) = w.nested.found.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        return found.clone();
    }
    let found = find(w);
    *w.nested.found.lock().unwrap_or_else(|e| e.into_inner()) = Some(found.clone());
    found
}

/// Adds repositories the explorer came across that the list doesn't have (deeper than [`MAX_DEPTH`], or made since),
/// and drops ones whose `.git` is gone. True if the list changed.
pub(crate) fn notice(w: &Workdir, seen: &[(String, bool)]) -> bool {
    let mut slot = w.nested.found.lock().unwrap_or_else(|e| e.into_inner());
    let Some(found) = slot.as_mut() else { return false };
    let mut changed = false;
    for (path, repo) in seen {
        let at = found.iter().position(|n| &n.path == path);
        match (at, repo) {
            (None, true) => {
                found.push(NestedRepo { path: path.clone(), kind: NestedKind::Repo, ignored: false, registered: false });
                changed = true;
            }
            (Some(i), false) if found[i].kind == NestedKind::Repo => {
                found.remove(i);
                changed = true;
            }
            _ => {}
        }
    }
    if changed {
        // Whether a newly seen one is ignored is worked out on the next full look.
        found.sort_by(|a, b| a.path.cmp(&b.path));
        w.nested.changed.store(true, Ordering::Relaxed);
    }
    changed
}

/// The real paths of everything in the list, for leaving them out of watches.
pub(crate) fn real_paths(w: &Workdir) -> Vec<PathBuf> {
    let root = crate::edit::real(&w.root);
    list(w).iter().map(|n| crate::edit::real(&root.join(&n.path))).collect()
}

/// The entry `rel` is, or is inside, if any.
pub(crate) fn containing(w: &Workdir, rel: &str) -> Option<NestedRepo> {
    let rel = normalize_rel(rel);
    if rel.is_empty() {
        return None;
    }
    list(w).into_iter().find(|n| rel_within(&rel, &n.path))
}

/// Whether the file system tells names apart only by case where they differ in it: not on Windows and macOS (by
/// default), where `Libs/Foo` is `libs/foo`. Guards compare as it does, so another spelling doesn't get past them.
const FOLDS_CASE: bool = cfg!(any(windows, target_os = "macos"));

/// `/`-separated `rel` is `base`, or inside it, as the file system compares names.
pub(crate) fn rel_within(rel: &str, base: &str) -> bool {
    let (rel, base) = if FOLDS_CASE { (rel.to_lowercase(), base.to_lowercase()) } else { (rel.to_owned(), base.to_owned()) };
    rel == base || rel.starts_with(&format!("{base}/"))
}

/// `path` is `base`, or inside it, as the file system compares names.
pub(crate) fn path_within(path: &std::path::Path, base: &std::path::Path) -> bool {
    if !FOLDS_CASE {
        return path.starts_with(base);
    }
    let fold = |p: &std::path::Path| p.components().map(|c| c.as_os_str().to_string_lossy().to_lowercase()).collect::<Vec<_>>();
    let (path, base) = (fold(path), fold(base));
    path.len() >= base.len() && path[..base.len()] == base[..]
}

/// Normalizes a relative path (`./`, duplicate slashes, and on Windows `\`) into `/`-separated form for prefix
/// matching. Elsewhere `\` is a character a name may hold, as in the paths repositories are listed by.
fn normalize_rel(rel: &str) -> String {
    rel.split(|c| c == '/' || (cfg!(windows) && c == '\\')).filter(|p| !p.is_empty() && *p != ".").collect::<Vec<_>>().join("/")
}

/// Watches the open files (`rels`) that are inside repositories here, and reports them as `OpenFilesChanged` when they
/// change. Each file's folder is watched, not the file: an editor saving by writing a new file and renaming it over the
/// old one, or a checkout replacing it, would end a watch on the file itself. Replaces what was watched before; an empty
/// list stops watching.
pub(crate) fn watch_open_files(w: &Workdir, session: u32, rels: &[String], emit: crate::session::Emit) {
    let root = crate::edit::real(&w.root);
    let mut files: Watched = Default::default();
    for rel in rels {
        if containing(w, rel).is_none() {
            continue;
        }
        // Checked as any path asked for is (`..`, a link out of the folder): only what is inside gets watched.
        let Ok(full) = crate::edit::inside(w, rel) else { continue };
        let (Some(dir), Some(name)) = (full.parent(), full.file_name()) else { continue };
        let dir = crate::edit::real(dir);
        if !dir.starts_with(&root) {
            continue;
        }
        files.entry(dir).or_default().push((name.to_owned(), rel.clone()));
    }
    let mut slot = w.nested.open_files.lock().unwrap_or_else(|e| e.into_inner());
    *slot = watch_names(files, move |paths| emit(crate::session::Event::OpenFilesChanged { session, paths }));
}

/// Watches `HEAD` and `index` of the repositories here at `rels`, and reports which changed as `NestedRepoChanged`:
/// a commit, a checkout, or staging there, which changes what they show. Their folders, as with open files: git
/// writes both by renaming a new file over the old. Replaces what was watched before; an empty list stops watching.
pub(crate) fn watch_heads(w: &Workdir, session: u32, rels: &[String], emit: crate::session::Emit) {
    let root = crate::edit::real(&w.root);
    let known = list(w);
    let mut files: Watched = Default::default();
    for rel in rels {
        let rel = rel.trim_matches('/');
        if !known.iter().any(|n| n.path == rel && matches!(n.kind, NestedKind::Submodule | NestedKind::Repo)) {
            continue;
        }
        let Some(dir) = git_dir(&root.join(rel)) else { continue };
        let names = files.entry(crate::edit::real(&dir)).or_default();
        for name in ["HEAD", "index"] {
            names.push((name.into(), rel.to_owned()));
        }
    }
    let mut slot = w.nested.heads.lock().unwrap_or_else(|e| e.into_inner());
    *slot = watch_names(files, move |paths| emit(crate::session::Event::NestedReposChanged { session, paths }));
}

/// The git folder of the repository at `dir`: its `.git` folder, or where its `.git` file points (a submodule, a
/// worktree).
fn git_dir(dir: &Path) -> Option<PathBuf> {
    let dot = dir.join(".git");
    if dot.is_dir() {
        return Some(dot);
    }
    let text = std::fs::read_to_string(&dot).ok()?;
    let target = text.lines().find_map(|l| l.strip_prefix("gitdir:"))?.trim();
    let target = Path::new(target);
    Some(if target.is_absolute() { target.to_owned() } else { dir.join(target) })
}

/// Folders to watch, each with the file names wanted there and what to report for each.
type Watched = std::collections::HashMap<PathBuf, Vec<(std::ffi::OsString, String)>>;

/// Watches each folder of `files` by itself and calls `report` with what to report for the files that changed,
/// gathered over a moment. Nothing to watch gives `None`.
fn watch_names(files: Watched, report: impl Fn(Vec<String>) + Send + 'static) -> Option<notify::RecommendedWatcher> {
    if files.is_empty() {
        return None;
    }
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    let watched = files.clone();
    let handler = move |event: notify::Result<notify::Event>| {
        let Ok(event) = event else { return };
        if crate::session::is_read(&event.kind) {
            return;
        }
        for path in &event.paths {
            let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else { continue };
            if let Some(names) = watched.get(dir).or_else(|| watched.get(&crate::edit::real(dir))) {
                for (_, rel) in names.iter().filter(|(n, _)| n == name) {
                    let _ = tx.send(rel.clone());
                }
            }
        }
    };
    let mut watcher = notify::recommended_watcher(handler).ok()?;
    for dir in files.keys() {
        let _ = notify::Watcher::watch(&mut watcher, dir, notify::RecursiveMode::NonRecursive);
    }
    // Ends when the watcher, holding the sender, is dropped.
    std::thread::spawn(move || {
        while let Ok(first) = rx.recv() {
            std::thread::sleep(std::time::Duration::from_millis(150));
            let mut paths = std::collections::BTreeSet::from([first]);
            paths.extend(rx.try_iter());
            report(paths.into_iter().collect());
        }
    });
    Some(watcher)
}

fn find(w: &Workdir) -> Vec<NestedRepo> {
    let root = crate::edit::real(&w.root);
    let mut out: Vec<NestedRepo> = Vec::new();
    for path in crate::edit::nested_worktrees(w) {
        if let Some(rel) = relative(&root, &path) {
            out.push(NestedRepo { path: rel, kind: NestedKind::Worktree, ignored: false, registered: false });
        }
    }
    let registered = registered_submodules(&root);
    for rel in gitlinks(w) {
        if out.iter().any(|n| n.path == rel) {
            continue;
        }
        let checked_out = root.join(&rel).join(".git").exists();
        let kind = if checked_out { NestedKind::Submodule } else { NestedKind::SubmoduleMissing };
        out.push(NestedRepo { registered: registered.contains(&rel), path: rel, kind, ignored: false });
    }
    let known: HashSet<String> = out.iter().map(|n| n.path.clone()).collect();
    let own = own_repos(&root, &known);
    let ignored = ignored(w, &root, &own);
    for rel in own {
        out.push(NestedRepo { ignored: ignored.contains(&rel), path: rel, kind: NestedKind::Repo, registered: false });
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

/// Folders below `root` (relative paths) holding a repository, other than those in `known`, as deep as [`MAX_DEPTH`].
/// A repository found isn't looked into.
pub(crate) fn own_repos(root: &Path, known: &HashSet<String>) -> Vec<String> {
    let mut own = Vec::new();
    // Breadth first: if the folder limit stops it, what was looked at is the nearest to the top.
    let mut queue = std::collections::VecDeque::from([(root.to_owned(), 0usize)]);
    let mut read = 0;
    while let Some((dir, depth)) = queue.pop_front() {
        if own.len() >= MAX_FOUND || read >= MAX_DIRS {
            break;
        }
        if depth > 0 {
            let Some(rel) = relative(root, &dir) else { continue };
            if known.contains(&rel) {
                continue;
            }
            if dir.join(".git").exists() {
                own.push(rel);
                continue;
            }
        }
        if depth >= MAX_DEPTH {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        read += 1;
        for entry in entries.flatten() {
            let name = entry.file_name();
            if name.eq_ignore_ascii_case(".git") || SKIP.iter().any(|s| name == *s) {
                continue;
            }
            // Links aren't followed: they could loop, or lead out of the folder.
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                queue.push_back((entry.path(), depth + 1));
            }
        }
    }
    own.sort();
    own
}

fn relative(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// Paths of gitlinks (mode 160000) in the index: the submodules, checked out or not.
fn gitlinks(w: &Workdir) -> Vec<String> {
    let Some(repo) = w.repo else { return Vec::new() };
    let repo = repo.to_thread_local();
    let Ok(index) = repo.index_or_empty() else { return Vec::new() };
    index
        .entries()
        .iter()
        .filter(|e| e.mode == gix::index::entry::Mode::COMMIT)
        .map(|e| e.path(&index).to_string())
        .collect()
}

/// The `path = …` values of `.gitmodules`.
fn registered_submodules(root: &Path) -> HashSet<String> {
    let Ok(text) = std::fs::read_to_string(root.join(".gitmodules")) else { return HashSet::new() };
    text.lines()
        .filter_map(|line| {
            let (key, value) = line.split_once('=')?;
            (key.trim() == "path").then(|| value.trim().trim_matches('"').trim_end_matches('/').to_owned())
        })
        .collect()
}

/// Which of `rels` (folders) the ignore rules leave out: git's own in a repository, the `.gitignore` files otherwise.
fn ignored(w: &Workdir, root: &Path, rels: &[String]) -> HashSet<String> {
    if rels.is_empty() {
        return HashSet::new();
    }
    match w.git {
        Some(git) => {
            // Asked without a trailing `/`: git still treats a folder as one and applies folder-only rules, while a
            // blank line in a CRLF `.gitignore` matches every path asked with a trailing `/`.
            let input: Vec<u8> = rels.iter().flat_map(|r| format!("{r}\0").into_bytes()).collect();
            // Exit code 1 means none is ignored, which `run` reports as an error; the output is empty then anyway.
            let Ok((_, out)) = git.run_raw(&["check-ignore", "-z", "--stdin"], Some(&input)) else { return HashSet::new() };
            out.stdout
                .split(|&b| b == 0)
                .filter(|p| !p.is_empty())
                .map(|p| String::from_utf8_lossy(p).trim_end_matches('/').to_owned())
                .collect()
        }
        None => crate::walk::ignored(root, rels),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gitmodules_paths() {
        let dir = std::env::temp_dir().join(format!("ctxcairn-nested-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(".gitmodules"), "[submodule \"foo\"]\n\tpath = libs/foo\n\turl = https://example.test/foo.git\n").unwrap();
        assert_eq!(registered_submodules(&dir), HashSet::from(["libs/foo".to_owned()]));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn relative_paths_are_normalized_for_matching() {
        assert_eq!(normalize_rel("./tools//helper/a.txt"), "tools/helper/a.txt");
        assert_eq!(normalize_rel("/tools/helper/"), "tools/helper");
        // `\` separates folders only on Windows; elsewhere a name may hold it, as a repository's folder name may.
        if cfg!(windows) {
            assert_eq!(normalize_rel(r"tools\helper\a.txt"), "tools/helper/a.txt");
        } else {
            assert_eq!(normalize_rel(r"a\b/x.txt"), r"a\b/x.txt");
        }
    }
}
