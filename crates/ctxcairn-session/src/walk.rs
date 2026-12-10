//! Walking and searching a folder without git: what edit mode uses in a folder git doesn't manage.
//!
//! The same files are left out as git would leave out: `.gitignore` files at every level from the top down (with `!`
//! rules) and the global excludes file. `.gitignore` files above the top don't count, as no repository holds them, and
//! neither does `.ignore`, which git doesn't read. `.git` folders are never entered, and neither is a folder holding its
//! own repository, the way `git grep` and `git ls-files` don't look inside one.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use ignore::gitignore::{Gitignore, GitignoreBuilder};
use ignore::{WalkBuilder, WalkState};

use crate::dto::{GrepHit, GrepResult};

/// A walker over `dir` (inside `root`) that skips what `.gitignore` excludes.
pub(crate) fn walker(root: &Path, dir: &Path) -> WalkBuilder {
    let root = root.to_owned();
    // The walk reads `.gitignore` files from `dir` down; those of the folders from the top to above `dir` are read
    // here, deepest first, and judge what the walk's own don't exclude.
    let above: Vec<Gitignore> = match dir.strip_prefix(&root) {
        Ok(rest) if !rest.as_os_str().is_empty() => {
            let mut level = root.clone();
            let mut levels = vec![level.clone()];
            let mut parts: Vec<_> = rest.components().collect();
            parts.pop();
            for part in parts {
                level.push(part);
                levels.push(level.clone());
            }
            levels
                .into_iter()
                .rev()
                .filter_map(|level| {
                    let file = level.join(".gitignore");
                    file.is_file().then(|| {
                        let mut builder = GitignoreBuilder::new(&level);
                        builder.add(&file);
                        builder.build().ok()
                    })?
                })
                .collect()
        }
        _ => Vec::new(),
    };
    let mut builder = WalkBuilder::new(dir);
    // Global excludes are matched relative to this; by default it is the process's current folder.
    builder.current_dir(root.clone());
    builder
        .hidden(false)
        .git_ignore(true)
        .git_exclude(false)
        .git_global(true)
        // Without this, `.gitignore` is only read inside a git repository, which a plain folder is not.
        .require_git(false)
        .ignore(false)
        .parents(false)
        .follow_links(false)
        .sort_by_file_name(|a, b| a.cmp(b))
        .filter_entry(move |entry| {
            if entry.file_name().eq_ignore_ascii_case(".git") {
                return false;
            }
            // A folder below the top that holds a repository of its own belongs to that repository.
            let is_dir = entry.file_type().is_some_and(|t| t.is_dir());
            let nested = entry.depth() > 0 && is_dir && entry.path() != root && entry.path().join(".git").exists();
            if nested {
                return false;
            }
            let excluded_above = entry.depth() > 0
                && above.iter().find_map(|rules| {
                    let found = rules.matched(entry.path(), is_dir);
                    (found.is_ignore() || found.is_whitelist()).then(|| found.is_ignore())
                }) == Some(true);
            !excluded_above
        });
    builder
}

/// Which of `rels` (working-folder paths, `/`-separated) the `.gitignore` files above them exclude.
pub(crate) fn ignored(root: &Path, rels: &[String]) -> HashSet<String> {
    let mut cache: HashMap<PathBuf, Option<Gitignore>> = HashMap::new();
    // Rooted at the top: `Gitignore::global` roots its rules at the process's current folder, and matching a path
    // outside its root panics.
    let global = GitignoreBuilder::new(root).build_global().0;
    let mut out = HashSet::new();
    for rel in rels {
        let parts: Vec<&str> = rel.split('/').filter(|p| !p.is_empty()).collect();
        // Like git: a folder that is excluded is never entered, so nothing inside it comes back, not even by a `!` rule
        // further down. Each folder on the way is judged first, then the entry itself. Each is judged by the deepest
        // `.gitignore` above it that has a say, then the global excludes.
        let excluded = (1..=parts.len()).any(|depth| {
            let full = root.join(parts[..depth].join("/"));
            let is_dir = depth < parts.len() || full.is_dir();
            let mut verdict = None;
            for k in (0..depth).rev() {
                let level = if k == 0 { root.to_owned() } else { root.join(parts[..k].join("/")) };
                let rules = cache.entry(level.clone()).or_insert_with(|| {
                    let file = level.join(".gitignore");
                    file.is_file().then(|| {
                        let mut builder = GitignoreBuilder::new(&level);
                        builder.add(&file);
                        builder.build().ok()
                    })?
                });
                let Some(rules) = rules else { continue };
                let found = rules.matched(&full, is_dir);
                if found.is_ignore() {
                    verdict = Some(true);
                    break;
                }
                if found.is_whitelist() {
                    verdict = Some(false);
                    break;
                }
            }
            verdict.unwrap_or_else(|| global.matched(&full, is_dir).is_ignore())
        });
        if excluded {
            out.insert(rel.clone());
        }
    }
    out
}

/// `path` relative to `root`, `/`-separated.
fn rel_of(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    Some(parts.join("/"))
}

/// Every file `.gitignore` doesn't exclude, sorted. Stops at `max` names or after `budget`; the flag says so.
pub(crate) fn names(root: &Path, max: usize, budget: Duration) -> (Vec<String>, bool) {
    let started = Instant::now();
    let mut names = Vec::new();
    let mut truncated = false;
    for entry in walker(root, root).build().flatten() {
        if !entry.file_type().is_some_and(|t| t.is_file() || t.is_symlink()) {
            continue;
        }
        if names.len() >= max || started.elapsed() > budget {
            truncated = true;
            break;
        }
        if let Some(rel) = rel_of(root, entry.path()) {
            names.push(rel);
        }
    }
    names.sort_unstable();
    (names, truncated)
}

/// Folders `.gitignore` doesn't exclude, top first, for the watcher. At most `max`; the flag says some were left out.
pub(crate) fn folders(root: &Path, max: usize) -> (Vec<PathBuf>, bool) {
    folders_in(root, root, max)
}

/// Every folder under `dir` (inside `root`, `dir` too) that `.gitignore` at any level from `root` doesn't exclude.
pub(crate) fn folders_in(root: &Path, dir: &Path, max: usize) -> (Vec<PathBuf>, bool) {
    let mut out = Vec::new();
    for entry in walker(root, dir).build().flatten() {
        if entry.file_type().is_some_and(|t| t.is_dir()) {
            if out.len() >= max {
                return (out, true);
            }
            out.push(entry.into_path());
        }
    }
    (out, false)
}

pub(crate) struct GrepOptions<'a> {
    pub case_sensitive: bool,
    /// Search only under this folder (relative to the root, already checked); the whole tree if empty.
    pub dir: &'a str,
    /// Only files with these extensions (lowercase, without the dot); every file if empty.
    pub extensions: &'a [String],
    /// Files larger than this are skipped.
    pub max_bytes: u64,
    pub max_hits: usize,
    /// Which matching lines to keep, judged on the whole line before it is cut for the screen.
    pub keep: &'a (dyn Fn(&str) -> bool + Sync),
}

/// Lines holding any of `patterns` (literal, not regex), sorted by path and line, like `git grep -n -I -F --untracked`.
pub(crate) fn grep(root: &Path, patterns: &[&str], options: &GrepOptions) -> GrepResult {
    let start = if options.dir.is_empty() { root.to_owned() } else { root.join(options.dir) };
    let needles = needles(patterns, options.case_sensitive);
    let hits = Mutex::new(Vec::new());
    let full = AtomicBool::new(false);
    walker(root, &start).build_parallel().run(|| {
        let (hits, full, needles) = (&hits, &full, &needles);
        Box::new(move |entry| {
            if full.load(Ordering::Relaxed) {
                return WalkState::Quit;
            }
            let Ok(entry) = entry else { return WalkState::Continue };
            if !entry.file_type().is_some_and(|t| t.is_file()) {
                return WalkState::Continue;
            }
            let Some(rel) = rel_of(root, entry.path()) else { return WalkState::Continue };
            if collect(entry.path(), rel, needles, options, hits) {
                full.store(true, Ordering::Relaxed);
                return WalkState::Quit;
            }
            WalkState::Continue
        })
    });
    finish(hits, full, options)
}

/// Like [`grep`], over files already listed (relative paths, as `git ls-files` gives them, sorted). When there are
/// more hits than `max_hits`, the ones kept are those of the first files, as `git grep` would give them.
pub(crate) fn grep_paths(root: &Path, paths: &[String], patterns: &[&str], options: &GrepOptions) -> GrepResult {
    let needles = needles(patterns, options.case_sensitive);
    let threads = std::thread::available_parallelism().map_or(4, |t| t.get()).min(8);
    let mut hits = Vec::new();
    // Batches searched in parallel, appended in order; stop after the batch that fills the result.
    for batch in paths.chunks(threads * 32) {
        let found: Vec<Mutex<Vec<GrepHit>>> = batch.iter().map(|_| Mutex::new(Vec::new())).collect();
        let next = std::sync::atomic::AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..threads {
                scope.spawn(|| {
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(rel) = batch.get(i) else { break };
                        collect(&root.join(rel), rel.clone(), &needles, options, &found[i]);
                    }
                });
            }
        });
        for file in found {
            hits.extend(file.into_inner().unwrap_or_else(|e| e.into_inner()));
        }
        if hits.len() > options.max_hits {
            break;
        }
    }
    let truncated = hits.len() > options.max_hits;
    hits.truncate(options.max_hits);
    GrepResult { hits, truncated }
}

fn needles(patterns: &[&str], case_sensitive: bool) -> Vec<crate::fold::Needle> {
    patterns.iter().map(|p| crate::fold::Needle::new(p, case_sensitive)).filter(|n| !n.is_empty()).collect()
}

/// Adds the matching lines of one file to `hits`. True once there are enough.
fn collect(path: &Path, rel: String, needles: &[crate::fold::Needle], options: &GrepOptions, hits: &Mutex<Vec<GrepHit>>) -> bool {
    if !options.extensions.is_empty() {
        let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        if !options.extensions.contains(&ext) {
            return false;
        }
    }
    // Not a file (a symlink, which may point out of the folder; a submodule; a deleted one still listed), or too large.
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.is_file() && m.len() <= options.max_bytes => {}
        _ => return false,
    }
    let Ok(bytes) = std::fs::read(path) else { return false };
    // A NUL near the start marks a binary file, as `git grep -I` treats it.
    if bytes[..bytes.len().min(8000)].contains(&0) {
        return false;
    }
    let text = ctxcairn_read::text::decode(&bytes, None).text;
    let mut found = Vec::new();
    for (k, line) in text.lines().enumerate() {
        if needles.iter().any(|n| n.is_match(line)) && (options.keep)(line) {
            // Cut so files with very long lines (minified JS) don't flood the screen.
            found.push(GrepHit { path: rel.clone(), line: k as u32 + 1, text: line.chars().take(300).collect() });
        }
    }
    if found.is_empty() {
        return false;
    }
    let mut all = hits.lock().unwrap_or_else(|e| e.into_inner());
    all.extend(found);
    all.len() >= options.max_hits
}

fn finish(hits: Mutex<Vec<GrepHit>>, full: AtomicBool, options: &GrepOptions) -> GrepResult {
    let mut hits = hits.into_inner().unwrap_or_else(|e| e.into_inner());
    // The search runs on several threads, so results come in any order.
    hits.sort_by(|a, b| a.path.cmp(&b.path).then(a.line.cmp(&b.line)));
    let truncated = hits.len() > options.max_hits || full.into_inner();
    hits.truncate(options.max_hits);
    GrepResult { hits, truncated }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_walk_below_the_top_keeps_the_rules_above_it() {
        let root = std::env::temp_dir().join(format!("ctxcairn-walk-above-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for dir in ["app/node_modules/x", "app/src", "app/web/dist"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        std::fs::write(root.join(".gitignore"), "node_modules/\n").unwrap();
        std::fs::write(root.join("app/.gitignore"), "/web/dist/\n").unwrap();
        let (found, _) = folders_in(&root, &root.join("app/web"), 100);
        assert_eq!(found, vec![root.join("app/web")]);
        let (found, _) = folders_in(&root, &root.join("app"), 100);
        assert_eq!(found, vec![root.join("app"), root.join("app/src"), root.join("app/web")]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn nothing_comes_back_from_inside_an_excluded_folder() {
        let root = std::env::temp_dir().join(format!("ctxcairn-walk-ignored-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("build/sub")).unwrap();
        std::fs::create_dir_all(root.join("docs")).unwrap();
        std::fs::write(root.join(".gitignore"), "build/\n*.log\n").unwrap();
        // Has no effect in git: `build/` is never entered.
        std::fs::write(root.join("build/.gitignore"), "!keep.txt\n").unwrap();
        std::fs::write(root.join("docs/.gitignore"), "!keep.log\n").unwrap();
        for f in ["build/keep.txt", "build/sub/a.txt", "docs/keep.log", "docs/other.log", "docs/a.md"] {
            std::fs::write(root.join(f), "x").unwrap();
        }
        let rels: Vec<String> = ["build/keep.txt", "build/sub/a.txt", "docs/keep.log", "docs/other.log", "docs/a.md", "build"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let got = ignored(&root, &rels);
        let mut got: Vec<&str> = got.iter().map(String::as_str).collect();
        got.sort();
        assert_eq!(got, ["build", "build/keep.txt", "build/sub/a.txt", "docs/other.log"]);
        let _ = std::fs::remove_dir_all(&root);
    }
}
