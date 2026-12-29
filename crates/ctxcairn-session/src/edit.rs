//! Edit mode — view and edit files in the working folder.
//!
//! These commands deal with **working-folder files**, not repository history. So two things must hold.
//!
//! - **Never leave the working folder.** Every path goes through `inside`. Paths with `..`, absolute paths, paths inside any `.git`,
//!   and paths that point outside through symbolic links are rejected.
//! - **The original survives a crash mid-write.** Saving writes a temp file in the same folder in full, then renames it over.
//!   Before overwriting, the file is compared with how it was when opened. If it changed externally, it is not overwritten.

use std::collections::HashSet;
use std::hash::{Hash, Hasher};
use std::io::Write;
use std::path::{Component, Path, PathBuf};

use ctxcairn_read::{diff, htmldoc, markdown, pretty, text};
use ctxcairn_write::Git;
use serde::Deserialize;
use serde_json::Value;

use crate::api::{Api, ApiError, json};
use crate::dto::{
    DirEntryDto, EolCounts, FileCommit, FileDiffDto, FileHistory, GrepHit, GrepResult, LineMark, LineMarks, LinkInfo, MdHeading, MdRendered, ReplaceCount, ReplaceResult, ReplaceSkip,
    TextFile, TextFormat, TextView,
};
use crate::remote::classify;
use crate::session::Session;
use crate::work::{Before, Extra, record_in};
use crate::workdir::Workdir;

/// Number of entries shown per folder. Beyond it, only the first ones are returned with a note saying so.
const MAX_DIR_ENTRIES: usize = 5000;
/// Files larger than this can't be edited (view only), because the editor must hold all of it at once.
const MAX_EDIT_BYTES: u64 = 5 * 1024 * 1024;
/// The largest file a folded (case-insensitive) search reads.
const MAX_GREP_BYTES: u64 = 16 * 1024 * 1024;
/// Maximum size of Markdown rendered for preview.
const MAX_MD_BYTES: u64 = 8 * 1024 * 1024;
/// How much of a file too large to view whole is looked at for its encoding and line endings.
const SAMPLE_BYTES: u64 = 64 * 1024;
const MAX_NAMES: usize = 200_000;
const MAX_HITS: usize = 1000;

fn bad(message: impl Into<String>) -> ApiError {
    ApiError::new("bad-request", message)
}

fn io(path: &str, e: std::io::Error) -> ApiError {
    let code = if e.kind() == std::io::ErrorKind::NotFound { "not-found" } else { "io" };
    ApiError::new(code, format!("{path}: {e}"))
}

pub(crate) fn session_root(session: &Session) -> Api<PathBuf> {
    session
        .repo
        .to_thread_local()
        .workdir()
        .map(Path::to_owned)
        .ok_or_else(|| ApiError::new("no-worktree", "the repository has no working tree"))
}

fn workdir(w: &Workdir) -> Api<PathBuf> {
    Ok(w.root.clone())
}

/// Checks that the path is inside the working folder and returns the real path. An empty path is the working folder itself.
///
/// Not just a string check — the deepest existing ancestor is resolved to its real path (`canonicalize`) and checked to be
/// inside the working folder. This also catches a folder along the way being a symbolic link that points outside.
pub(crate) fn inside(w: &Workdir, rel: &str) -> Api<PathBuf> {
    let root = workdir(w)?;
    let root = dunce::canonicalize(&root).map_err(|e| io("", e))?;
    let rel_path = Path::new(rel);
    for part in rel_path.components() {
        match part {
            Component::Normal(name) => {
                // `.git` belongs to git. Neither shown nor edited — the top-level one, nor the `.git` file of a worktree
                // or submodule inside the working folder.
                if name.eq_ignore_ascii_case(".git") || (cfg!(windows) && windows_git(&name.to_string_lossy())) {
                    return Err(bad("paths inside `.git` are not handled"));
                }
            }
            Component::CurDir => {}
            _ => return Err(bad(format!("the path points outside the working tree: {rel}"))),
        }
    }
    let full = root.join(rel_path);
    let mut existing = full.as_path();
    while !existing.exists() {
        existing = existing.parent().ok_or_else(|| bad("the path cannot be resolved"))?;
    }
    let real = dunce::canonicalize(existing).map_err(|e| io(rel, e))?;
    if !real.starts_with(&root) {
        return Err(bad(format!("the path leaves the working tree through a symbolic link: {rel}")));
    }
    // The typed path was checked above; where a link inside the folder leads (`l -> .git`) is checked too.
    if real.strip_prefix(&root).is_ok_and(|rest| rest.components().any(|c| c.as_os_str().eq_ignore_ascii_case(".git"))) {
        return Err(bad("paths inside `.git` are not handled"));
    }
    Ok(full)
}

/// A name Windows opens as `.git`: it drops trailing dots and spaces (`.git.`, `.git `), and `.git:name` is a stream of it.
fn windows_git(name: &str) -> bool {
    let name = name.split(':').next().unwrap_or_default();
    name.trim_end_matches(['.', ' ']).eq_ignore_ascii_case(".git")
}

/// Where reading `rel` (already checked by `inside`, at `path`) should look when it is, or goes through, a symbolic link
/// Windows can't follow (see `ctxcairn_write::links`): the path the links lead to, so they open as they do on Linux —
/// a linked file shows its target, a linked folder lists the folder it points to. Each link's target is the one git
/// recorded, used only while the link's size still matches it. Any other path comes back as it is.
pub(crate) fn follow(w: &Workdir, rel: &str, path: PathBuf) -> Api<(String, PathBuf)> {
    let rel = rel.trim_matches('/');
    // Only such links make a path in the working folder impossible to open; anything that opens is left alone.
    if !cfg!(windows) || std::fs::metadata(&path).is_ok() {
        return Ok((rel.to_owned(), path));
    }
    let root = workdir(w)?;
    let mut rest: std::collections::VecDeque<String> = rel.split('/').filter(|p| !p.is_empty()).map(str::to_owned).collect();
    let mut done: Vec<String> = Vec::new();
    let mut hops = 0;
    while let Some(part) = rest.pop_front() {
        done.push(part);
        let here = done.join("/");
        let Some(size) = ctxcairn_write::links::unfollowable(&root.join(&here)) else { continue };
        // A link may lead to another link. Stop well before a loop would matter.
        hops += 1;
        if hops > 8 {
            return Err(bad(format!("too many symbolic links: {rel}")));
        }
        let target = w
            .git
            .as_ref()
            .and_then(|git| ctxcairn_write::links::recorded_target(git, &here))
            .filter(|t| t.len() as u64 == size)
            .ok_or_else(|| ApiError::new("unreadable-link", format!("{here}: a symbolic link Windows can't follow")))?;
        let dest = link_destination(&here, &target).ok_or_else(|| bad(format!("the path points outside the working tree: {here} → {target}")))?;
        rest = dest.split('/').filter(|p| !p.is_empty()).map(str::to_owned).chain(rest).collect();
        done.clear();
    }
    if hops == 0 {
        return Ok((rel.to_owned(), path));
    }
    let followed = done.join("/");
    let path = inside(w, &followed)?;
    Ok((followed, path))
}

/// Resolves only the parent folder of `rel` when it passes through a symbolic link Windows can't follow, leaving the
/// leaf entry itself unresolved so callers can tell whether the target being saved is itself a link.
fn follow_parent(w: &Workdir, rel: &str, path: PathBuf) -> Api<(String, PathBuf)> {
    let rel = rel.trim_matches('/');
    let Some((parent, name)) = rel.rsplit_once('/') else {
        return Ok((rel.to_owned(), path));
    };
    let parent = parent.trim_matches('/');
    let (parent_rel, _) = follow(w, parent, inside(w, parent)?)?;
    let full_rel = if parent_rel.is_empty() { name.to_owned() } else { format!("{parent_rel}/{name}") };
    let full_path = inside(w, &full_rel)?;
    Ok((full_rel, full_path))
}

/// The working-folder path a link at `link` with `target` points to, or `None` if it leaves the working folder.
fn link_destination(link: &str, target: &str) -> Option<String> {
    if target.starts_with('/') {
        return None;
    }
    let mut parts: Vec<&str> = link.split('/').collect();
    parts.pop();
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            name => parts.push(name),
        }
    }
    Some(parts.join("/"))
}

/// The path with symbolic links resolved. Paths compared with each other use this one spelling: git writes real paths
/// for worktrees, while the repository may be opened through a link (a linked home or workspace folder, `/tmp` on
/// macOS), and `inside` hands out paths under the real working folder.
///
/// A path that doesn't exist (yet, or any more) is resolved up to its deepest existing folder and the rest is kept as
/// written, so a worktree about to be created still compares with the folder it goes in.
///
/// On Windows, `dunce` keeps the ordinary `C:\…` spelling instead of the `\\?\C:\…` one `std` resolves to: these
/// paths also reach the UI, where they must match the paths git and the worktree list use.
pub(crate) fn real(path: &Path) -> PathBuf {
    let full = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    let mut base = full.as_path();
    let mut rest = Vec::new();
    loop {
        if let Ok(found) = dunce::canonicalize(base) {
            return rest.iter().rev().fold(found, |p, part| p.join(part));
        }
        match (base.parent(), base.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_owned());
                base = parent;
            }
            // A `..` left at the end, or the root: nothing more can be resolved.
            _ => return full,
        }
    }
}

#[derive(Deserialize)]
pub struct PathIn {
    #[serde(default)]
    path: String,
}

/// Sorts out paths git ignores. Runs git only once.
fn ignored(w: &Workdir, paths: &[String]) -> HashSet<String> {
    if paths.is_empty() {
        return HashSet::new();
    }
    let Some(git) = w.git else { return crate::walk::ignored(&w.root, paths) };
    let input = paths.join("\0");
    // `--no-index` is essential. Without it git scans the index for each path, which is very slow in large
    // repositories. The catch: tracked files matching ignore rules also come out as ignored — they're only dimmed,
    // so that's accepted.
    match git.run_raw(&["check-ignore", "--no-index", "-z", "--stdin"], Some(input.as_bytes())) {
        // Exits with 1 when nothing is ignored. Not an error.
        Ok((Some(0 | 1), out)) => {
            String::from_utf8_lossy(&out.stdout).split('\0').filter(|s| !s.is_empty()).map(str::to_owned).collect()
        }
        _ => HashSet::new(),
    }
}

/// Reads one level of a folder. Folders first, then by name.
pub fn dir_list(w: &Workdir, input: PathIn) -> Api<Value> {
    let (dir_rel, dir) = follow(w, &input.path, inside(w, &input.path)?)?;
    let prefix = input.path.trim_matches('/');
    let nested = nested_worktrees(w);
    let repos_inside = crate::nested::list(w);
    struct RawEntry {
        name: String,
        path: String,
        entry_path: PathBuf,
        kind: Option<std::fs::FileType>,
        symlink: bool,
        unfollowable_size: Option<u64>,
        git_rel: Option<String>,
    }
    let mut raw = Vec::new();
    let mut truncated = false;
    for entry in std::fs::read_dir(&dir).map_err(|e| io(&input.path, e))? {
        let Ok(entry) = entry else { continue };
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.eq_ignore_ascii_case(".git") {
            continue;
        }
        if raw.len() >= MAX_DIR_ENTRIES {
            truncated = true;
            break;
        }
        let kind = entry.file_type().ok();
        let path = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
        let symlink = kind.is_some_and(|k| k.is_symlink());
        let entry_path = entry.path();
        let unfollowable_size = if symlink && std::fs::metadata(&entry_path).is_err() {
            ctxcairn_write::links::unfollowable(&entry_path)
        } else {
            None
        };
        let git_rel = unfollowable_size.map(|_| if dir_rel.is_empty() { name.clone() } else { format!("{dir_rel}/{name}") });
        raw.push(RawEntry { name, path, entry_path, kind, symlink, unfollowable_size, git_rel });
    }
    let link_rels: Vec<&str> = raw.iter().filter_map(|e| e.git_rel.as_deref()).collect();
    let targets = if link_rels.is_empty() {
        std::collections::HashMap::new()
    } else {
        w.git.map(|git| ctxcairn_write::links::recorded_targets(git, &link_rels)).unwrap_or_default()
    };
    let mut entries = Vec::with_capacity(raw.len());
    for item in raw {
        let is_dir = if !item.symlink {
            item.kind.is_some_and(|k| k.is_dir())
        } else if std::fs::metadata(&item.entry_path).is_ok() {
            item.entry_path.is_dir()
        } else if let (Some(size), Some(git_rel)) = (item.unfollowable_size, item.git_rel.as_deref()) {
            // For a link Windows can't follow, check whether its target is a folder from the batched index lookup.
            targets
                .get(git_rel)
                .filter(|t| t.len() as u64 == size)
                .and_then(|target| link_destination(git_rel, target))
                .and_then(|dest| inside(w, &dest).ok().map(|p| (dest, p)))
                .is_some_and(|(dest, dest_path)| {
                    if std::fs::metadata(&dest_path).is_ok() {
                        dest_path.is_dir()
                    } else {
                        follow(w, &dest, dest_path).is_ok_and(|(_, p)| p.is_dir())
                    }
                })
        } else {
            false
        };
        let worktree = if is_dir { nested.iter().find(|w| w.as_path() == item.entry_path).map(|w| w.display().to_string()) } else { None };
        let repo = is_dir && worktree.is_none() && !item.symlink && item.entry_path.join(".git").exists();
        let kind = repos_inside.iter().find(|n| n.path == item.path).map(|n| n.kind);
        let kind = kind.or(repo.then_some(crate::nested::NestedKind::Repo));
        entries.push(DirEntryDto { name: item.name, path: item.path, dir: is_dir, symlink: item.symlink, ignored: false, worktree, repo, nested: kind });
    }
    // Repositories the list missed (deeper than it looks, or made since) or that are gone are put right, so watches and
    // searches follow what the explorer shows.
    let seen: Vec<(String, bool)> = entries
        .iter()
        .filter(|e| e.dir && e.worktree.is_none())
        .filter(|e| e.repo || repos_inside.iter().any(|n| n.path == e.path && n.kind == crate::nested::NestedKind::Repo))
        .map(|e| (e.path.clone(), e.repo))
        .collect();
    crate::nested::notice(w, &seen);
    // Asked without a trailing `/`: git still finds out a folder is one and applies folder-only rules, while a blank
    // line in a CRLF `.gitignore` (the usual checkout on Windows) becomes an empty rule that matches every path asked
    // with a trailing `/`.
    let asked: Vec<String> = entries.iter().map(|e| e.path.clone()).collect();
    let skip = ignored(w, &asked);
    for entry in &mut entries {
        entry.ignored = skip.contains(&entry.path);
    }
    entries.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())).then_with(|| a.name.cmp(&b.name)));
    json(serde_json::json!({ "entries": entries, "truncated": truncated }))
}

fn validate_rel_components(rel: &str) -> Api<String> {
    let mut parts: Vec<String> = Vec::new();
    for part in Path::new(rel).components() {
        match part {
            Component::Normal(name) => {
                if name.eq_ignore_ascii_case(".git") {
                    return Err(bad("paths inside `.git` are not handled"));
                }
                let name = name.to_str().ok_or_else(|| bad(format!("invalid path: {rel}")))?;
                parts.push(name.to_owned());
            }
            Component::CurDir => {}
            _ => return Err(bad(format!("the path points outside the working tree: {rel}"))),
        }
    }
    Ok(parts.join("/"))
}

/// Resolves any symlinked parent folders of `rel` without following the leaf entry itself.
fn resolve_leaf(w: &Workdir, root: &Path, rel: &str) -> Api<(String, PathBuf)> {
    let clean = validate_rel_components(rel)?;
    let Some((parent, name)) = clean.rsplit_once('/') else {
        return Ok((clean.clone(), if clean.is_empty() { root.to_path_buf() } else { root.join(&clean) }));
    };
    let (parent_rel, parent_path) = follow(w, parent, inside(w, parent)?)?;
    let full_rel = if parent_rel.is_empty() { name.to_owned() } else { format!("{parent_rel}/{name}") };
    Ok((full_rel, parent_path.join(name)))
}

fn read_link_target(w: &Workdir, leaf_rel: &str, leaf_path: &Path) -> Option<String> {
    if let Ok(target) = std::fs::read_link(leaf_path) {
        return Some(target.to_string_lossy().into_owned());
    }
    let size = ctxcairn_write::links::unfollowable(leaf_path)?;
    w
        .git
        .as_ref()
        .and_then(|git| ctxcairn_write::links::recorded_target(git, leaf_rel))
        .filter(|t| t.len() as u64 == size)
}

fn same_component(a: Component<'_>, b: Component<'_>) -> bool {
    if cfg!(windows) {
        match (a, b) {
            (Component::Prefix(pa), Component::Prefix(pb)) => pa.as_os_str().to_string_lossy().eq_ignore_ascii_case(&pb.as_os_str().to_string_lossy()),
            (Component::Normal(na), Component::Normal(nb)) => na.to_string_lossy().eq_ignore_ascii_case(&nb.to_string_lossy()),
            _ => a == b,
        }
    } else {
        a == b
    }
}

/// Resolves a raw symlink target against `link_rel` and verifies lexically that it stays inside `root` (and out of `.git`).
fn normalize_target_in_root(root: &Path, link_rel: &str, raw_target: &str) -> Option<String> {
    if raw_target.is_empty() {
        return None;
    }
    let target_path = Path::new(raw_target);
    if target_path.is_absolute() || raw_target.starts_with('/') {
        let simplified = dunce::simplified(target_path);
        let mut normalized: Vec<Component<'_>> = Vec::new();
        for comp in simplified.components() {
            match comp {
                Component::Prefix(_) | Component::RootDir | Component::Normal(_) => normalized.push(comp),
                Component::CurDir => {}
                Component::ParentDir => {
                    if matches!(normalized.last(), Some(Component::Normal(_))) {
                        normalized.pop();
                    }
                }
            }
        }
        let root_comps: Vec<Component<'_>> = root.components().collect();
        if normalized.len() < root_comps.len()
            || !root_comps.iter().zip(normalized.iter()).all(|(a, b)| same_component(*a, *b))
        {
            return None;
        }
        let mut rel_parts: Vec<&str> = Vec::new();
        for comp in &normalized[root_comps.len()..] {
            let Component::Normal(name) = comp else { return None };
            if name.eq_ignore_ascii_case(".git") {
                return None;
            }
            rel_parts.push(name.to_str()?);
        }
        return Some(rel_parts.join("/"));
    }
    let rel_target = if cfg!(windows) { raw_target.replace('\\', "/") } else { raw_target.to_owned() };
    let dest = link_destination(link_rel, &rel_target)?;
    if dest.split('/').any(|part| part.eq_ignore_ascii_case(".git")) {
        return None;
    }
    Some(dest)
}

fn link_error(target: Option<String>, resolved: Option<String>, reason: &str) -> Api<Value> {
    json(Some(LinkInfo {
        target,
        resolved,
        exists: false,
        dir: false,
        size: None,
        reason: reason.to_owned(),
    }))
}

/// Returns target details if `input.path` is a symbolic link (or unfollowable WSL link), or `null` for ordinary entries.
pub fn link_info(w: &Workdir, input: PathIn) -> Api<Value> {
    let rel = input.path.trim_matches('/');
    if rel.is_empty() {
        return json(None::<LinkInfo>);
    }
    let root = dunce::canonicalize(workdir(w)?).map_err(|e| io("", e))?;
    let (leaf_rel, leaf_path) = resolve_leaf(w, &root, rel)?;
    // A file that is gone is not a link: the caller's own read reports the missing file the way it always has.
    let meta = match std::fs::symlink_metadata(&leaf_path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return json(None::<LinkInfo>),
        Err(e) => return Err(io(&input.path, e)),
    };
    let is_link = meta.file_type().is_symlink() || ctxcairn_write::links::unfollowable(&leaf_path).is_some();
    if !is_link {
        return json(None::<LinkInfo>);
    }
    let Some(raw_target) = read_link_target(w, &leaf_rel, &leaf_path) else {
        return link_error(None, None, "unreadable-link");
    };

    let mut cur_rel = leaf_rel;
    let mut cur_target = raw_target.clone();
    let mut hops = 0usize;
    loop {
        let Some(next_rel) = normalize_target_in_root(&root, &cur_rel, &cur_target) else {
            return link_error(Some(raw_target), None, "outside");
        };
        if next_rel.is_empty() {
            return json(Some(LinkInfo {
                target: Some(raw_target),
                resolved: Some(String::new()),
                exists: true,
                dir: true,
                size: None,
                reason: String::new(),
            }));
        }
        let (next_full_rel, next_path) = match resolve_leaf(w, &root, &next_rel) {
            Ok(pair) => pair,
            Err(e) => {
                let reason = if e.code == "unreadable-link" {
                    "unreadable-link"
                } else if e.message.contains("too many symbolic links") {
                    "loop"
                } else {
                    "outside"
                };
                return link_error(Some(raw_target), None, reason);
            }
        };
        let Ok(next_meta) = std::fs::symlink_metadata(&next_path) else {
            return link_error(Some(raw_target), Some(next_full_rel), "missing");
        };
        if next_meta.file_type().is_symlink() || ctxcairn_write::links::unfollowable(&next_path).is_some() {
            hops += 1;
            if hops >= 8 {
                return link_error(Some(raw_target), None, "loop");
            }
            let Some(hop_target) = read_link_target(w, &next_full_rel, &next_path) else {
                return link_error(Some(raw_target), Some(next_full_rel), "unreadable-link");
            };
            cur_rel = next_full_rel;
            cur_target = hop_target;
            continue;
        }
        if !dunce::canonicalize(&next_path).is_ok_and(|real| real.starts_with(&root)) {
            return link_error(Some(raw_target), None, "outside");
        }
        let dir = next_meta.is_dir();
        let size = if dir { None } else { Some(next_meta.len()) };
        return json(Some(LinkInfo {
            target: Some(raw_target),
            resolved: Some(next_full_rel),
            exists: true,
            dir,
            size,
            reason: String::new(),
        }));
    }
}

/// Other worktrees of the repository whose folder is inside this working folder, as real paths (see `real`).
pub(crate) fn nested_worktrees(w: &Workdir) -> Vec<PathBuf> {
    let Ok(root) = workdir(w).map(|r| real(&r)) else { return Vec::new() };
    let Some(repo) = w.repo else { return Vec::new() };
    ctxcairn_graph::worktrees::list(&repo.to_thread_local())
        .into_iter()
        .filter(|w| !w.current && !w.bare)
        .map(|w| real(&w.path))
        .filter(|p| *p != root && p.starts_with(&root))
        .collect()
}

/// Not editable as text. A NUL byte marks most binary files; a PDF may be all ASCII yet still breaks if saved as text.
fn is_binary(bytes: &[u8]) -> bool {
    bytes.contains(&0) || bytes.starts_with(b"%PDF-")
}

/// Stamp for checking whether contents are the same. Uses both size and hash.
pub(crate) fn token(bytes: &[u8]) -> String {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut hasher);
    format!("{:x}-{:016x}", bytes.len(), hasher.finish())
}

/// The token of the file now on disk; empty when there is none. A file that is there but can't be read (no permission)
/// is an error, not "no file": a save meant for a new file must not overwrite it.
fn token_of(path: &Path) -> std::io::Result<String> {
    match std::fs::metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(String::new()),
        Err(e) => return Err(e),
        Ok(m) if !m.is_file() => return Ok(String::new()),
        Ok(_) => {}
    }
    std::fs::read(path).map(|bytes| token(&bytes))
}

/// Converts Markdown, or an HTML file, into HTML for preview.
pub fn md_render(w: &Workdir, input: PathIn) -> Api<Value> {
    // Chosen by the name the screen asked for, as the screen does, even when that name is a link to another file.
    md_render_as(w, &input.path, &input.path)
}

/// `md_render` of the file at `rel`, taken for Markdown or HTML by the name `shown`.
pub(crate) fn md_render_as(w: &Workdir, rel: &str, shown: &str) -> Api<Value> {
    let (_, path) = follow(w, rel, inside(w, rel)?)?;
    let meta = std::fs::metadata(&path).map_err(|e| io(rel, e))?;
    if !meta.is_file() {
        return Err(bad("not a regular file"));
    }
    let size = meta.len();
    if size > MAX_MD_BYTES {
        return Err(ApiError::new("too-large", format!("too large to preview ({size} bytes)")));
    }
    let bytes = std::fs::read(&path).map_err(|e| io(rel, e))?;
    let decoded = text::decode(&bytes, None);
    let rendered = if htmldoc::is_html(shown) { htmldoc::render(&decoded.text) } else { markdown::render(&decoded.text) };
    json(MdRendered {
        html: rendered.html,
        headings: rendered.headings.into_iter().map(|h| MdHeading { level: h.level, text: h.text, id: h.id }).collect(),
        links: rendered.links,
        token: token(&bytes),
        format: Some(format_of(&bytes, &decoded, false)),
    })
}

#[derive(Deserialize)]
pub struct ViewIn {
    path: String,
    /// JSON and XML are returned indented.
    #[serde(default)]
    pretty: bool,
    /// Unsaved editor text to view instead of reading from disk.
    #[serde(default)]
    text: Option<String>,
}

fn format_text_view(kind: Option<pretty::Kind>, pretty: bool, raw: String, out: &mut TextView) {
    match kind.filter(|_| pretty) {
        Some(kind) => match kind.format(&raw) {
            Ok(formatted) => {
                out.formatted = true;
                out.text = formatted;
            }
            // The file has invalid syntax. Show the original as is and say why.
            Err(why) => {
                out.note = why;
                out.text = raw;
            }
        },
        None => out.text = raw,
    }
}

/// Returns the whole text — used for wrapped or pretty viewing. The file is never touched.
///
/// The normal view (file viewer) fetches only visible lines and so opens even 100 MB files. This command returns
/// the whole text at once, so size is limited. Past the limit only the reason is returned and the screen stays in the normal view.
pub fn text_view(w: &Workdir, input: ViewIn) -> Api<Value> {
    if let Some(raw) = input.text {
        inside(w, &input.path)?;
        let kind = pretty::Kind::for_path(&input.path);
        let mut out = TextView { kind: kind.map(|k| k.name().to_owned()).unwrap_or_default(), ..Default::default() };
        if raw.len() as u64 > MAX_EDIT_BYTES {
            out.reason = "too-large".to_owned();
            return json(out);
        }
        format_text_view(kind, input.pretty, normalize_eol(&raw), &mut out);
        return json(out);
    }
    text_view_as(w, &input.path, None, input.pretty)
}

/// `text_view` of the file at `rel` as it is on disk. Its kind goes by `shown` if given, otherwise by the file's own name.
pub(crate) fn text_view_as(w: &Workdir, asked: &str, shown: Option<&str>, pretty: bool) -> Api<Value> {
    let (rel, path) = follow(w, asked, inside(w, asked)?)?;
    let meta = std::fs::metadata(&path).map_err(|e| io(asked, e))?;
    if meta.is_dir() {
        return Err(bad("is a folder"));
    }
    // A named pipe or device would block the read forever, waiting for a writer.
    if !meta.is_file() {
        return Err(bad("not a regular file"));
    }
    let kind = pretty::Kind::for_path(shown.unwrap_or(&rel));
    let mut out = TextView { kind: kind.map(|k| k.name().to_owned()).unwrap_or_default(), ..Default::default() };
    if meta.len() > MAX_EDIT_BYTES {
        out.reason = "too-large".to_owned();
        out.format = sample_format(&path);
        return json(out);
    }
    let bytes = std::fs::read(&path).map_err(|e| io(asked, e))?;
    if is_binary(&bytes) {
        out.reason = "binary".to_owned();
        return json(out);
    }
    let decoded = text::decode(&bytes, None);
    out.format = Some(format_of(&bytes, &decoded, false));
    format_text_view(kind, pretty, normalize_eol(&decoded.text), &mut out);
    json(out)
}

#[derive(Deserialize)]
pub struct TextIn {
    text: String,
    /// The text is an HTML file rather than Markdown.
    #[serde(default)]
    html: bool,
}

/// Renders the text of a file kept in a commit (a remote repository being browsed has no working folder), chosen by
/// its name as `md_render` does. There is no saved file to compare with, so the token is empty.
pub(crate) fn md_render_text(path: &str, text: &str, size: u64) -> Api<Value> {
    if size > MAX_MD_BYTES {
        return Err(ApiError::new("too-large", format!("too large to preview ({size} bytes)")));
    }
    let rendered = if htmldoc::is_html(path) { htmldoc::render(text) } else { markdown::render(text) };
    json(MdRendered {
        html: rendered.html,
        headings: rendered.headings.into_iter().map(|h| MdHeading { level: h.level, text: h.text, id: h.id }).collect(),
        links: rendered.links,
        token: String::new(),
        format: None,
    })
}

/// Renders not-yet-saved Markdown or HTML (when edit and preview are side by side).
pub fn md_preview(input: TextIn) -> Api<Value> {
    if input.text.len() as u64 > MAX_MD_BYTES {
        return Err(ApiError::new("too-large", "too large to preview"));
    }
    let rendered = if input.html { htmldoc::render(&input.text) } else { markdown::render(&input.text) };
    json(MdRendered {
        html: rendered.html,
        headings: rendered.headings.into_iter().map(|h| MdHeading { level: h.level, text: h.text, id: h.id }).collect(),
        links: rendered.links,
        token: String::new(),
        format: None,
    })
}

const BOM: &[u8] = &[0xEF, 0xBB, 0xBF];

/// Reads a text file for editing. If it can't be edited, the reason comes along (viewing still works).
pub fn text_read(w: &Workdir, input: PathIn) -> Api<Value> {
    let (rel, path) = follow(w, &input.path, inside(w, &input.path)?)?;
    let mut file = read_text(&path, &rel)?;
    if file.reason.is_empty() {
        fill_eol(w, &path, &rel, &mut file);
    }
    json(file)
}

/// Reads a file for editing. If it can't be edited, the reason goes in `reason` and the text is left empty.
/// Split out so the editor and "replace in files" use the same rules.
fn read_text(path: &Path, rel: &str) -> Api<TextFile> {
    let meta = std::fs::metadata(path).map_err(|e| io(rel, e))?;
    if meta.is_dir() {
        return Err(bad("is a folder"));
    }
    // A named pipe or device would block the read forever, waiting for a writer.
    if !meta.is_file() {
        return Err(bad("not a regular file"));
    }
    let mut out = TextFile { size: meta.len(), ..Default::default() };
    if meta.len() > MAX_EDIT_BYTES {
        out.reason = "too-large".to_owned();
        return Ok(out);
    }
    let bytes = std::fs::read(path).map_err(|e| io(rel, e))?;
    out.token = token(&bytes);
    if is_binary(&bytes) {
        out.reason = "binary".to_owned();
        return Ok(out);
    }
    out.bom = bytes.starts_with(BOM);
    let decoded = text::decode(&bytes, None);
    out.encoding = decoded.encoding.to_owned();
    out.eol_counts = eol_counts(&decoded.text);
    // The file's own line endings win. With none at all, the caller decides (`fill_eol`).
    out.eol = eol_kind(out.eol_counts).to_owned();
    if !out.eol.is_empty() {
        out.eol_source = "file".to_owned();
    }
    out.reason = if decoded.had_errors {
        // Undecodable characters would be corrupted when written back.
        "decode"
    } else if encoder(&out.encoding).is_none() {
        "encoding"
    } else {
        ""
    }
    .to_owned();
    // The editor treats line endings as a single `\n`. They are restored per `eol` on write.
    out.text = normalize_eol(&decoded.text);
    Ok(out)
}

/// Line breaks in `text`, by kind.
fn eol_counts(text: &str) -> EolCounts {
    let mut counts = EolCounts::default();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\r' if bytes.get(i + 1) == Some(&b'\n') => {
                counts.crlf += 1;
                i += 1;
            }
            b'\r' => counts.cr += 1,
            b'\n' => counts.lf += 1,
            _ => {}
        }
        i += 1;
    }
    counts
}

/// The file's line ending kind from its counts: `lf` · `crlf` · `cr` · `mixed`, or empty when there is none.
fn eol_kind(EolCounts { crlf, lf, cr }: EolCounts) -> &'static str {
    match (crlf > 0, lf > 0, cr > 0) {
        (false, false, false) => "",
        (true, false, false) => "crlf",
        (false, true, false) => "lf",
        (false, false, true) => "cr",
        _ => "mixed",
    }
}

/// Encoding and line endings of a file already read and decoded, for viewing. `bytes` is the whole file unless `partial`.
/// Line endings come from the file only — a file with none yet is left empty, so viewing never runs git (`default_eol`).
fn format_of(bytes: &[u8], decoded: &text::Decoded, partial: bool) -> TextFormat {
    let eol_counts = eol_counts(&decoded.text);
    let eol = eol_kind(eol_counts);
    TextFormat {
        encoding: decoded.encoding.to_owned(),
        bom: bytes.starts_with(BOM),
        eol: eol.to_owned(),
        eol_source: if eol.is_empty() { "" } else { "file" }.to_owned(),
        eol_counts,
        partial,
        // Same rules as `read_text`'s reasons.
        editable: !partial && !decoded.had_errors && encoder(decoded.encoding).is_some(),
    }
}

/// Encoding and line endings of a file too large to read whole, from its first `SAMPLE_BYTES` only.
/// Reading stops there however large the file is, and even with no line break in it. `None` for binary files.
fn sample_format(path: &Path) -> Option<TextFormat> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path).ok()?.take(SAMPLE_BYTES).read_to_end(&mut bytes).ok()?;
    if is_binary(&bytes) {
        return None;
    }
    // The sample may end inside a UTF-8 character or between `\r` and `\n`. Drop the cut piece so neither
    // turns into a wrong encoding guess or a lone `\r`.
    if let Err(e) = std::str::from_utf8(&bytes)
        && e.error_len().is_none()
    {
        bytes.truncate(e.valid_up_to());
    }
    if bytes.last() == Some(&b'\r') {
        bytes.pop();
    }
    let decoded = text::decode(&bytes, None);
    Some(format_of(&bytes, &decoded, true))
}

/// Every line break as `\n`, the way the editor holds text (it splits lines on `\r\n`, `\r`, and `\n` alike).
fn normalize_eol(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

fn eol_chars(eol: &str) -> &'static str {
    match eol {
        "crlf" => "\r\n",
        "cr" => "\r",
        _ => "\n",
    }
}

/// Line ending for a file that has no line break yet: the first of `.editorconfig` (`end_of_line`), `.gitattributes`
/// (`eol`), and git's `core.autocrlf` / `core.eol` that applies, else LF. Returns the line ending and where it came from.
fn default_eol(w: &Workdir, path: &Path, rel: &str) -> (&'static str, &'static str) {
    use ec4rs::property::EndOfLine;
    if let Ok(props) = ec4rs::properties_of(path) {
        match props.get::<EndOfLine>() {
            Ok(EndOfLine::Lf) => return ("lf", "editorconfig"),
            Ok(EndOfLine::CrLf) => return ("crlf", "editorconfig"),
            Ok(EndOfLine::Cr) => return ("cr", "editorconfig"),
            Err(_) => {}
        }
    }
    let Ok(git) = w.runner() else { return ("lf", "default") };
    // `<path>: text: set` · `<path>: eol: crlf`, one line per attribute.
    let mut text_attr = String::new();
    if let Ok(out) = git.run(&["check-attr", "text", "eol", "--", rel], None) {
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let mut cells = line.rsplitn(3, ": ");
            let (Some(value), Some(attr)) = (cells.next(), cells.next()) else { continue };
            match (attr, value) {
                ("eol", "lf") => return ("lf", "gitattributes"),
                ("eol", "crlf") => return ("crlf", "gitattributes"),
                ("text", value) => text_attr = value.to_owned(),
                _ => {}
            }
        }
    }
    if text_attr == "unset" {
        // `-text`: git leaves this file's line endings alone, so its settings say nothing about them.
        return ("lf", "default");
    }
    let config = |key: &str| git.run(&["config", "--get", key], None).map(|out| String::from_utf8_lossy(&out.stdout).trim().to_lowercase()).unwrap_or_default();
    if config("core.autocrlf") == "true" {
        return ("crlf", "git-config");
    }
    if matches!(text_attr.as_str(), "set" | "auto") && config("core.eol") == "crlf" {
        return ("crlf", "git-config");
    }
    ("lf", "default")
}

/// Settles the line ending of a file that has none yet (`eol` empty after `read_text`).
fn fill_eol(w: &Workdir, path: &Path, rel: &str, file: &mut TextFile) {
    if file.eol.is_empty() {
        let (eol, source) = default_eol(w, path, rel);
        file.eol = eol.to_owned();
        file.eol_source = source.to_owned();
    }
}

/// Turns the editor's `\n` line breaks back into the file's. With `mixed`, lines that are unchanged from `original`
/// (the file as it is on disk) keep their own line ending, and new or changed lines take the most common one —
/// `fallback` decides a tie.
fn restore_eols(text: &str, eol: &str, original: Option<&str>, fallback: impl FnOnce() -> &'static str) -> String {
    if eol != "mixed" {
        return if eol == "lf" { text.to_owned() } else { text.replace('\n', eol_chars(eol)) };
    }
    let Some(original) = original else {
        // The file is gone; there is nothing to keep.
        return text.replace('\n', eol_chars(fallback()));
    };
    let EolCounts { crlf, lf, cr } = eol_counts(original);
    let top = crlf.max(lf).max(cr);
    let common = match [(crlf, "crlf"), (lf, "lf"), (cr, "cr")].into_iter().filter(|(n, _)| *n == top).collect::<Vec<_>>()[..] {
        [(_, only)] => eol_chars(only),
        _ => eol_chars(fallback()),
    };
    // The line break after each line of the original, in order.
    let bytes = original.as_bytes();
    let mut breaks = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\r' if bytes.get(i + 1) == Some(&b'\n') => {
                breaks.push("\r\n");
                i += 1;
            }
            b'\r' => breaks.push("\r"),
            b'\n' => breaks.push("\n"),
            _ => {}
        }
        i += 1;
    }
    let same = diff::unchanged_lines(normalize_eol(original).as_bytes(), text.as_bytes());
    let mut out = String::with_capacity(text.len() + text.len() / 32);
    for (n, line) in text.split_inclusive('\n').enumerate() {
        match line.strip_suffix('\n') {
            Some(body) => {
                out.push_str(body);
                let kept = same.get(n).copied().flatten().and_then(|o| breaks.get(o as usize).copied());
                out.push_str(kept.unwrap_or(common));
            }
            None => out.push_str(line),
        }
    }
    out
}

/// The file on disk, decoded the way it was opened. `None` if it can't be read.
fn read_decoded(path: &Path, encoding: &str) -> Option<String> {
    if !std::fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let forced = (!encoding.is_empty()).then_some(encoding);
    Some(text::decode(&bytes, forced).text)
}

/// Encodes text, whose line endings are already the file's, back to bytes in the shape it was opened with (encoding,
/// BOM). Rejects characters that encoding can't represent.
fn encode_text(body: &str, label: &str, bom: bool) -> Api<Vec<u8>> {
    let label = if label.is_empty() { "UTF-8" } else { label };
    let encoding = encoder(label).ok_or_else(|| bad(format!("cannot save in this encoding: {label}")))?;
    let (encoded, _, lossy) = encoding.encode(body);
    if lossy {
        return Err(ApiError::new("encoding", format!("some characters cannot be written in {label}; nothing was saved")));
    }
    let mut bytes = Vec::with_capacity(encoded.len() + 3);
    if bom {
        bytes.extend_from_slice(BOM);
    }
    bytes.extend_from_slice(&encoded);
    Ok(bytes)
}

/// Whether text can be written back in this encoding. `None` for ones with no write path, like UTF-16.
fn encoder(name: &str) -> Option<&'static text::Encoding> {
    let encoding = text::Encoding::for_label(name.as_bytes())?;
    (encoding.output_encoding() == encoding).then_some(encoding)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WriteIn {
    path: String,
    text: String,
    #[serde(default)]
    encoding: String,
    #[serde(default)]
    eol: String,
    #[serde(default)]
    bom: bool,
    /// Stamp from when it was opened. If it differs from the current file, it changed externally.
    #[serde(default)]
    token: String,
    /// Overwrite with mine even if it changed externally.
    #[serde(default)]
    force: bool,
}

/// Writes a temp file in the same folder and renames it over. A crash midway leaves only the temp file; the original is intact.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().ok_or_else(|| std::io::Error::other("no parent folder"))?;
    // A short name of its own: the file's name in it could pass the length limit, and two saves at once (the editor and
    // a replace) would share one temporary file.
    static SEQ: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let permissions = std::fs::metadata(path).ok().map(|m| m.permissions());
    // Create exclusively so a pre-existing file or symlink is never overwritten, advancing `SEQ` past stale temp files.
    let (temp, mut file) = {
        let mut attempt = 0u32;
        loop {
            let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let candidate = dir.join(format!(".ctxcairn-{}-{seq}.tmp", std::process::id()));
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            // Made readable by the owner alone while the content goes in, when an original's permissions come after: a
            // private file's content is never in a file others can read.
            #[cfg(unix)]
            if permissions.is_some() {
                use std::os::unix::fs::OpenOptionsExt as _;
                options.mode(0o600);
            }
            match options.open(&candidate) {
                Ok(file) => break (candidate, file),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && attempt < 64 => attempt += 1,
                Err(e) => return Err(e),
            }
        }
    };
    let result = (|| {
        file.write_all(bytes)?;
        // Make sure the content reaches disk before renaming. Otherwise a power loss could leave an empty file.
        file.sync_all()?;
        drop(file);
        // The original's permissions (the executable bit, a private `0600`) are on the new file before it takes the
        // name, so it is never there with wider ones.
        if let Some(permissions) = permissions {
            let _ = std::fs::set_permissions(&temp, permissions);
        }
        std::fs::rename(&temp, path)
    })();
    if result.is_err() {
        // A read-only temporary file can't be removed on Windows until it is writable again.
        if let Ok(meta) = std::fs::metadata(&temp) {
            let mut writable = meta.permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            writable.set_readonly(false);
            let _ = std::fs::set_permissions(&temp, writable);
        }
        let _ = std::fs::remove_file(&temp);
    }
    result
}

/// Saves text, keeping the encoding, line endings, and BOM it was opened with.
pub fn text_write(w: &Workdir, input: WriteIn) -> Api<Value> {
    let path = inside(w, &input.path)?;
    // A file inside a linked folder Windows can't follow is saved where the folder link leads, without following a
    // file link at the leaf.
    let (rel, path) = follow_parent(w, &input.path, path)?;
    if std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) || ctxcairn_write::links::unfollowable(&path).is_some() {
        // Overwriting a link turns it into a regular file. Editing the file it points to would be surprising too.
        return Err(bad("symbolic links are not edited"));
    }
    if path.is_dir() {
        return Err(bad("is a folder"));
    }
    // A pipe, socket, or device would be replaced by a regular file.
    if std::fs::metadata(&path).is_ok_and(|m| !m.is_file()) {
        return Err(bad("not a regular file"));
    }
    let _writing = w.writing.lock().unwrap_or_else(|e| e.into_inner());
    let current = token_of(&path).map_err(|e| io(&input.path, e))?;
    if !input.force && current != input.token {
        return Err(ApiError::new("changed-on-disk", "the file changed on disk after it was opened; it was not overwritten"));
    }
    let original = (input.eol == "mixed").then(|| read_decoded(&path, &input.encoding)).flatten();
    let body = restore_eols(&input.text, &input.eol, original.as_deref(), || default_eol(w, &path, &rel).0);
    let bytes = encode_text(&body, &input.encoding, input.bom)?;
    write_atomic(&path, &bytes).map_err(|e| io(&input.path, e))?;
    json(serde_json::json!({ "token": token(&bytes), "size": bytes.len() }))
}

/// Look up an explicit document path even when the quick-open index was truncated.
pub fn document_path(w: &Workdir, input: PathIn) -> Api<Value> {
    for rel in [input.path.clone(), format!("{}.md", input.path)] {
        let path = inside(w, &rel)?;
        match path.symlink_metadata() {
            Ok(meta) if meta.is_file() || meta.is_symlink() => return json(rel),
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(io(&rel, e)),
        }
    }
    Ok(Value::Null)
}

/// File names for quick open — tracked and untracked. Ignored ones are left out.
pub fn file_names(w: &Workdir) -> Api<Value> {
    let Some(git) = w.git else {
        let (names, truncated) = crate::walk::names(&w.root, MAX_NAMES, std::time::Duration::from_secs(2));
        return json(serde_json::json!({ "names": names, "truncated": truncated }));
    };
    let out = git.run(&["ls-files", "-z", "--cached", "--others", "--exclude-standard"], None).map_err(classify)?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut names: Vec<&str> = text.split('\0').filter(|s| !s.is_empty()).collect();
    // Clean up entries deleted in staging but still in the index, and ones listed several times due to conflicts.
    names.sort_unstable();
    names.dedup();
    let truncated = names.len() > MAX_NAMES;
    names.truncate(MAX_NAMES);
    json(serde_json::json!({ "names": names, "truncated": truncated }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GrepIn {
    query: String,
    #[serde(default)]
    case_sensitive: bool,
    /// Search only under this folder. The whole tree if absent.
    #[serde(default)]
    dir: String,
    /// Also search the repositories inside (submodules and repositories of their own), each by its own rules.
    #[serde(default)]
    nested: bool,
}

fn grep(w: &Workdir, patterns: &[&str], case_sensitive: bool, dir: &str, pathspecs: &[&str], keep: &(dyn Fn(&str) -> bool + Sync)) -> Api<GrepResult> {
    if !dir.is_empty() {
        inside(w, dir)?;
    }
    // A folder named like a pattern (`[id]`, `*`) is that folder only.
    let dir_spec = format!(":(literal){dir}");
    let Some(git) = w.git else {
        // Without git, the only pathspecs used here (`:(icase)*.md` and the like) become an extension filter.
        let extensions: Vec<String> = pathspecs.iter().filter_map(|p| p.strip_prefix(":(icase)*.")).map(str::to_lowercase).collect();
        let options = crate::walk::GrepOptions { case_sensitive, dir: dir.trim_matches('/'), extensions: &extensions, max_bytes: MAX_EDIT_BYTES, max_hits: MAX_HITS, keep };
        return Ok(crate::walk::grep(&w.root, patterns, &options));
    };
    if !case_sensitive {
        // `git grep -i` folds case only, so the files git would search are listed and searched here, folding as every
        // search does (accents, widths, `ß` = `ss`).
        let mut args = vec!["ls-files", "-z", "--cached", "--others", "--exclude-standard", "--"];
        if !dir.is_empty() {
            args.push(&dir_spec);
        }
        args.extend(pathspecs.iter().copied());
        let out = git.run(&args, None).map_err(classify)?;
        let mut paths: Vec<String> = String::from_utf8_lossy(&out.stdout).split('\0').filter(|s| !s.is_empty()).map(str::to_owned).collect();
        // Conflicted files are listed once per stage.
        paths.sort_unstable();
        paths.dedup();
        // Folding reads each file whole, on several threads at once: very large files (data dumps, minified bundles)
        // are left out, as in a plain folder.
        let options = crate::walk::GrepOptions { case_sensitive, dir: "", extensions: &[], max_bytes: MAX_GREP_BYTES, max_hits: MAX_HITS, keep };
        return Ok(crate::walk::grep_paths(&w.root, &paths, patterns, &options));
    }
    let mut args = vec!["grep", "-n", "-I", "-z", "--untracked", "--no-color", "-F"];
    for pattern in patterns {
        args.push("-e");
        args.push(pattern);
    }
    args.push("--");
    if !dir.is_empty() {
        args.push(&dir_spec);
    }
    args.extend(pathspecs.iter().copied());
    let (code, out) = git.run_raw(&args, None).map_err(classify)?;
    // Exits with 1 when no line matches.
    if code != Some(0) && code != Some(1) {
        return Err(ApiError::new("git", out.stderr.trim().to_owned()));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut hits = Vec::new();
    let mut truncated = false;
    // With `-z` each line is `path\0line number\0content`. It splits correctly whatever characters the path has.
    for row in text.split('\n') {
        let mut parts = row.splitn(3, '\0');
        let (Some(path), Some(line), Some(content)) = (parts.next(), parts.next(), parts.next()) else { continue };
        if !keep(content) {
            continue;
        }
        if hits.len() >= MAX_HITS {
            truncated = true;
            break;
        }
        // Truncate so files with very long lines (minified JS) don't flood the screen.
        let shown: String = content.chars().take(300).collect();
        hits.push(GrepHit { path: path.to_owned(), line: line.parse().unwrap_or(0), text: shown });
    }
    Ok(GrepResult { hits, truncated })
}

/// Searches text in the working folder. Literal match (not a regex).
pub fn find(w: &Workdir, input: GrepIn) -> Api<Value> {
    if input.query.is_empty() {
        return json(GrepResult::default());
    }
    let dir = input.dir.trim_matches('/');
    // A folder inside a repository within is that repository's to search.
    let mut result = if !dir.is_empty() && crate::nested::containing(w, dir).is_some() {
        GrepResult::default()
    } else {
        grep(w, &[&input.query], input.case_sensitive, dir, &[], &|_| true)?
    };
    if !input.nested {
        return json(result);
    }
    for (repo, sub_dir) in nested_in(w, dir) {
        if result.truncated {
            break;
        }
        // A repository that can't be searched (git can't read it) is left out, not the whole search.
        let Ok(git) = Git::foreign(real(&w.root).join(&repo.path)) else { continue };
        let cache = crate::nested::Cache::default();
        let inner = Workdir { root: git.workdir().to_owned(), git: Some(&git), repo: None, writing: w.writing, oplog: None, nested: &cache };
        let Ok(found) = grep(&inner, &[&input.query], input.case_sensitive, &sub_dir, &[], &|_| true) else { continue };
        for hit in found.hits {
            if result.hits.len() >= MAX_HITS {
                result.truncated = true;
                break;
            }
            result.hits.push(GrepHit { path: format!("{}/{}", repo.path, hit.path), ..hit });
        }
        result.truncated |= found.truncated;
    }
    json(result)
}

/// The repositories inside to search for a search under `dir` (relative, `""` for all), each with the folder within
/// it to search (`""` for all of it). Other worktrees and submodules not checked out are left out.
fn nested_in(w: &Workdir, dir: &str) -> Vec<(crate::nested::NestedRepo, String)> {
    use crate::nested::NestedKind;
    crate::nested::list(w)
        .into_iter()
        .filter(|n| matches!(n.kind, NestedKind::Submodule | NestedKind::Repo))
        .filter_map(|n| {
            if dir.is_empty() || dir == n.path || n.path.starts_with(&format!("{dir}/")) {
                Some((n, String::new()))
            } else {
                let sub = dir.strip_prefix(&format!("{}/", n.path))?.to_owned();
                Some((n, sub))
            }
        })
        .collect()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NestedNamesIn {
    /// The repository inside, relative to the top.
    repo: String,
}

/// The file names of a repository inside, relative to the top (its path first), for quick open.
pub fn nested_file_names(w: &Workdir, input: NestedNamesIn) -> Api<Value> {
    use crate::nested::NestedKind;
    let rel = input.repo.trim_matches('/');
    let repo = crate::nested::list(w)
        .into_iter()
        .find(|n| n.path == rel && matches!(n.kind, NestedKind::Submodule | NestedKind::Repo))
        .ok_or_else(|| ApiError::new("not-found", format!("no repository inside at {rel}")))?;
    let git = Git::foreign(real(&w.root).join(&repo.path)).map_err(|e| ApiError::new("git", e.to_string()))?;
    let cache = crate::nested::Cache::default();
    let inner = Workdir { root: git.workdir().to_owned(), git: Some(&git), repo: None, writing: w.writing, oplog: None, nested: &cache };
    let mut listed = file_names(&inner)?;
    if let Some(names) = listed.get_mut("names").and_then(Value::as_array_mut) {
        for name in names.iter_mut() {
            if let Some(s) = name.as_str() {
                *name = Value::String(format!("{}/{s}", repo.path));
            }
        }
    }
    Ok(listed)
}

/// Places (byte ranges) where `query` occurs in the text. Literal match — not a regex. Case-insensitive search
/// compares folded text ([`crate::fold`]), as every search does.
pub(crate) fn find_matches(text: &str, query: &str, case_sensitive: bool) -> Vec<(usize, usize)> {
    crate::fold::Needle::new(query, case_sensitive).find(text)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplaceIn {
    query: String,
    replacement: String,
    #[serde(default)]
    case_sensitive: bool,
    /// Files to change. Pass the paths from the search results as is.
    paths: Vec<String>,
    /// If true, only count the places without replacing. Used to get the number shown in the confirm dialog.
    #[serde(default)]
    dry_run: bool,
}

/// Replaces text across files. Keeps each file's encoding, line endings, and BOM as opened, and overwrites via a temp file.
///
/// Files that can't be edited (binary, too large, mixed line endings, etc.) or written (read-only, etc.) are skipped with
/// the reason returned. Files already changed are not rolled back — each file is saved separately, and the result and the
/// operation log list everything changed.
pub fn replace_in_files(w: &Workdir, mut input: ReplaceIn) -> Api<Value> {
    if input.query.is_empty() {
        return Err(bad("the search text is empty"));
    }
    // A path given twice is one file: counted, and replaced, once (a replacement holding the text would grow again).
    let mut seen = HashSet::new();
    input.paths.retain(|p| seen.insert(p.clone()));
    // Text is edited with `\n` line breaks and written back with the file's own; a pasted `\r\n` would become `\r\r\n`.
    input.replacement = input.replacement.replace("\r\n", "\n").replace('\r', "\n");
    let _writing = (!input.dry_run).then(|| w.writing.lock().unwrap_or_else(|e| e.into_inner()));
    let mut files = Vec::new();
    let mut skipped = Vec::new();
    let mut total = 0usize;
    // Every path is checked before any file is written, so a bad one stops the whole request, not half of it.
    let checked: Vec<PathBuf> = input.paths.iter().map(|rel| inside(w, rel)).collect::<Api<_>>()?;
    // Files of repositories inside belong to them: changing them here would put them in this one's operation log.
    for rel in &input.paths {
        not_nested(w, rel)?;
    }
    for (rel, path) in input.paths.iter().zip(checked) {
        if std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
            skipped.push(ReplaceSkip { path: rel.clone(), reason: "symlink".to_owned() });
            continue;
        }
        let mut file = match read_text(&path, rel) {
            Ok(file) => file,
            Err(e) => {
                skipped.push(ReplaceSkip { path: rel.clone(), reason: e.code.to_owned() });
                continue;
            }
        };
        if !file.reason.is_empty() {
            skipped.push(ReplaceSkip { path: rel.clone(), reason: file.reason });
            continue;
        }
        let found = find_matches(&file.text, &input.query, input.case_sensitive);
        if found.is_empty() {
            continue;
        }
        if !input.dry_run {
            let mut changed = String::with_capacity(file.text.len());
            let mut last = 0;
            for (start, end) in &found {
                changed.push_str(&file.text[last..*start]);
                changed.push_str(&input.replacement);
                last = *end;
            }
            changed.push_str(&file.text[last..]);
            fill_eol(w, &path, rel, &mut file);
            let original = (file.eol == "mixed").then(|| read_decoded(&path, &file.encoding)).flatten();
            let body = restore_eols(&changed, &file.eol, original.as_deref(), || default_eol(w, &path, rel).0);
            let bytes = match encode_text(&body, &file.encoding, file.bom) {
                Ok(bytes) => bytes,
                Err(e) => {
                    // The replacement text can't be written in this file's encoding (CP949, etc.).
                    skipped.push(ReplaceSkip { path: rel.clone(), reason: e.code.to_owned() });
                    continue;
                }
            };
            if let Err(e) = write_atomic(&path, &bytes) {
                skipped.push(ReplaceSkip { path: rel.clone(), reason: io(rel, e).code.to_owned() });
                continue;
            }
        }
        total += found.len();
        files.push(ReplaceCount { path: rel.clone(), count: found.len() as u32 });
    }
    if !input.dry_run && !files.is_empty() {
        let paths: Vec<String> = files.iter().map(|f| f.path.clone()).collect();
        let summary = format!("{} → {} ({} in {} files)", input.query, input.replacement, total, files.len());
        log(w, "file-replace", &paths, summary);
    }
    json(ReplaceResult { files, skipped, total: total as u32 })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarksIn {
    path: String,
    /// Current text in the editor (line endings `\n`). If absent, the file on disk is read.
    #[serde(default)]
    text: Option<String>,
    /// The file's encoding. The last commit's content must be decoded with the same encoding for lines to match.
    #[serde(default)]
    encoding: String,
}

#[derive(Deserialize)]
pub struct TextDiffIn {
    path: String,
    /// Current text in the editor (line endings `\n`), unsaved edits included.
    text: String,
    /// The file's encoding, to decode the last commit's content the same way.
    #[serde(default)]
    encoding: String,
    #[serde(default)]
    context: u32,
    #[serde(default)]
    force: bool,
}

/// The editor's text against the last commit (HEAD) — what "Show Changes" shows from edit mode. Same base as
/// `line_marks`, so the diff shows exactly the lines marked beside the editor, unsaved edits included.
/// Line endings are compared as `\n` on both sides, the way the editor holds text.
pub fn text_diff(session: &Session, input: TextDiffIn) -> Api<Value> {
    let w = session.workdir()?;
    inside(&w, &input.path)?;
    not_nested(&w, &input.path)?;
    let repo = session.repo.to_thread_local();
    let base = repo
        .head_id()
        .ok()
        .and_then(|id| ctxcairn_read::blob::read(&repo, &ctxcairn_read::blob::Source::Commit(id.detach()), &input.path).ok())
        .map(|blob| blob.data);
    let old = match &base {
        // Binary stays as is, so the diff says so instead of comparing decoded noise.
        Some(bytes) if is_binary(bytes) => bytes.clone(),
        Some(bytes) => {
            let forced = (!input.encoding.is_empty()).then_some(input.encoding.as_str());
            normalize_eol(&text::decode(bytes, forced).text).into_bytes()
        }
        None => Vec::new(),
    };
    let mut dto = FileDiffDto {
        path: input.path.clone(),
        status: if base.is_some() { "M" } else { "A" }.to_owned(),
        ..Default::default()
    };
    crate::api::fill_diff(session, &mut dto, &old, input.text.as_bytes(), "edit:text", &input.path, input.context, input.force);
    json(dto)
}

#[derive(Deserialize)]
pub struct LocalPathIn {
    path: String,
}

/// Where a file of the working folder is on this computer — for showing it in the system's file manager.
/// Only paths inside the working folder that exist, so the app shell is never handed anything else to open.
pub fn local_path(w: &Workdir, input: LocalPathIn) -> Api<Value> {
    let full = inside(w, &input.path)?;
    std::fs::symlink_metadata(&full).map_err(|e| io(&input.path, e))?;
    json(full.to_string_lossy())
}

/// The other way round: the working-folder path of a file given by where it is on this computer, or `None` if it
/// isn't in the working folder (or is one of git's own files). Both are compared by their real paths, so letter
/// case, links, and `\\?\` prefixes on the way there don't matter.
pub fn path_inside(w: &Workdir, input: LocalPathIn) -> Api<Value> {
    let root = real(&workdir(w)?);
    let rel = real(Path::new(&input.path))
        .strip_prefix(&root)
        .ok()
        .filter(|rel| !rel.as_os_str().is_empty())
        .map(|rel| rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/"));
    json(rel.filter(|rel| inside(w, rel).is_ok()))
}

/// Uncommitted lines — compared with the last commit (HEAD), returns added lines, modified lines, and deletion spots.
/// Old content is not returned — marking only. Compared with HEAD regardless of staging.
pub fn line_marks(session: &Session, input: MarksIn) -> Api<Value> {
    let w = session.workdir()?;
    let path = inside(&w, &input.path)?;
    // This repository knows nothing of a file in another one: every line would show as added.
    if crate::nested::containing(&w, &input.path).is_some() {
        return json(LineMarks { state: "nested-repository".to_owned(), marks: Vec::new() });
    }
    let normalize = |bytes: &[u8]| {
        let forced = (!input.encoding.is_empty()).then_some(input.encoding.as_str());
        normalize_eol(&text::decode(bytes, forced).text)
    };
    let now = match input.text {
        Some(text) => text,
        None => {
            let meta = std::fs::metadata(&path).map_err(|e| io(&input.path, e))?;
            if !meta.is_file() || meta.len() > MAX_EDIT_BYTES {
                return json(LineMarks { state: "too-large".to_owned(), marks: Vec::new() });
            }
            let bytes = std::fs::read(&path).map_err(|e| io(&input.path, e))?;
            if is_binary(&bytes) {
                return json(LineMarks { state: "binary".to_owned(), marks: Vec::new() });
            }
            normalize(&bytes)
        }
    };
    // Content in the last commit. If there is no commit or the file isn't in it, it's a new file.
    let repo = session.repo.to_thread_local();
    let base = repo
        .head_id()
        .ok()
        .and_then(|id| ctxcairn_read::blob::read(&repo, &ctxcairn_read::blob::Source::Commit(id.detach()), &input.path).ok())
        .map(|blob| blob.data);
    let Some(base) = base else {
        return json(LineMarks { state: "new".to_owned(), marks: Vec::new() });
    };
    if is_binary(&base) {
        return json(LineMarks { state: "binary".to_owned(), marks: Vec::new() });
    }
    let old = normalize(&base);
    let found = diff::diff_lines(old.as_bytes(), now.as_bytes(), 0);
    let mut marks = Vec::new();
    for hunk in &found.hunks {
        let added: Vec<u32> = hunk.lines.iter().filter(|l| l.kind == diff::LineKind::Add).map(|l| l.new_no).collect();
        let deleted = hunk.lines.iter().any(|l| l.kind == diff::LineKind::Del);
        if added.is_empty() {
            // Deletion only — report the spot (the line before it). 0 if the top was deleted.
            if deleted {
                marks.push(LineMark { line: hunk.new_start, kind: "del".to_owned() });
            }
        } else {
            let kind = if deleted { "mod" } else { "add" };
            marks.extend(added.into_iter().map(|line| LineMark { line, kind: kind.to_owned() }));
        }
    }
    json(LineMarks { state: "tracked".to_owned(), marks })
}

/// Documents that point to this document — finds `[[name]]` and `(…file name)`.
pub fn backlinks(w: &Workdir, input: PathIn) -> Api<Value> {
    inside(w, &input.path)?;
    let file = Path::new(&input.path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let stem = Path::new(&input.path).file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if stem.is_empty() {
        return json(GrepResult::default());
    }
    // Names compare in composed form: a name read from a macOS disk may be decomposed (`하` as `ㅎ` + `ㅏ`) while the
    // links typed in notes are composed. Both forms are searched for, and lines are compared composed.
    use unicode_normalization::UnicodeNormalization;
    let (file, stem): (String, String) = (file.nfc().collect(), stem.nfc().collect());
    let wiki = format!("[[{stem}");
    let (wiki_nfd, file_nfd): (String, String) = (wiki.nfd().collect(), file.nfd().collect());
    let mut patterns = vec![wiki.as_str(), file.as_str()];
    if wiki_nfd != wiki {
        patterns.extend([wiki_nfd.as_str(), file_nfd.as_str()]);
    }
    // Lines where the name merely appears (not links) are left out, judged on the whole line: a link far along a long
    // line is still one, though the line is cut for the screen.
    let wiki_lower = wiki.to_lowercase();
    let file_lower = file.to_lowercase();
    let endings = [format!("{wiki_lower}]]"), format!("{wiki_lower}|"), format!("{wiki_lower}#"), format!("{file_lower})"), format!("{file_lower}#")];
    let is_link = move |line: &str| {
        let lower = line.nfc().collect::<String>().to_lowercase();
        endings.iter().any(|e| lower.contains(e.as_str()))
    };
    let mut found = grep(w, &patterns, false, "", &[":(icase)*.md", ":(icase)*.markdown", ":(icase)*.mdx", ":(icase)*.mkd"], &is_link)?;
    // Not itself.
    found.hits.retain(|hit| hit.path != input.path);
    json(found)
}

/// Number of history entries returned at once. To see more, call again with a larger `skip`.
const HISTORY_PAGE: usize = 100;

#[derive(Deserialize)]
pub struct HistoryIn {
    path: String,
    #[serde(default)]
    skip: usize,
}

/// Commits that changed this file, newest first. For a renamed file, history under its old name is followed too.
///
/// Uses `git log --follow`. git already does rename following, so it is left to git.
/// Each commit comes with its path at that time — older commits may have used another file name, so the diff is requested with that path.
pub fn file_history(session: &Session, input: HistoryIn) -> Api<Value> {
    inside(&session.workdir()?, &input.path)?;
    let w = session.workdir()?;
    not_nested(&w, &input.path)?;
    let git = w.runner()?;
    // `--skip` combined with `--follow` starts from the wrong commit (it skips before filtering).
    // So everything is fetched from the start and skipped here. Asking for one extra tells whether more follow.
    let count = format!("--max-count={}", input.skip.saturating_add(HISTORY_PAGE + 1));
    // A commit header starts with `\x1e` and fields are separated by `\x1f`. Splits correctly whatever characters subjects or names have.
    let args = [
        // Paths as they are (`문서/메모.md`), not quoted with octal escapes — they are passed back to git as given.
        "-c",
        "core.quotePath=false",
        "--literal-pathspecs",
        "log",
        "--follow",
        "-M",
        "--name-status",
        // Names NUL-separated and never quoted, whatever they hold (`"`, `\\`, tabs, newlines).
        "-z",
        "--no-color",
        "--date-order",
        &count,
        "--format=%x1e%H%x1f%an%x1f%at%x1f%s",
        "--",
        &input.path,
    ];
    let out = git.run(&args, None).map_err(classify)?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut commits = Vec::new();
    for record in text.split('\u{1e}').skip(1 + input.skip) {
        // `header\0`, then `M\0path\0` or `R100\0old path\0new path\0`. With `--follow`, only the one file's entry.
        let (head, rest) = record.split_once('\0').unwrap_or((record, ""));
        let mut cells = head.split('\u{1f}');
        let (Some(id), Some(author), Some(time), Some(subject)) = (cells.next(), cells.next(), cells.next(), cells.next()) else { continue };
        let mut parts = rest.trim_start_matches('\n').split('\0').filter(|p| !p.is_empty());
        let status = parts.next().unwrap_or_default();
        let (first, second) = (parts.next(), parts.next());
        let (path, old_path) = match (first, second) {
            (Some(old), Some(new)) => (new.to_owned(), Some(old.to_owned())),
            (Some(only), None) => (only.to_owned(), None),
            _ => (input.path.clone(), None),
        };
        commits.push(FileCommit {
            id: id.to_owned(),
            author: author.to_owned(),
            time: time.parse().unwrap_or(0),
            subject: subject.to_owned(),
            status: status.chars().next().map(String::from).unwrap_or_default(),
            path,
            old_path,
        });
    }
    let more = commits.len() > HISTORY_PAGE;
    commits.truncate(HISTORY_PAGE);
    json(FileHistory { commits, more })
}

fn log(w: &Workdir, kind: &str, paths: &[String], summary: String) {
    let before = w.git.map(Before::take).unwrap_or_default();
    record_in(w, kind, paths, before, false, summary, Extra::default());
}

#[derive(Deserialize)]
pub struct CreateIn {
    path: String,
    /// Create a folder instead of a file.
    #[serde(default)]
    dir: bool,
}

pub fn file_create(w: &Workdir, input: CreateIn) -> Api<Value> {
    // One change to the folder at a time: two renames onto one name could both find it free, and the second replace the first.
    let _writing = w.writing.lock().unwrap_or_else(|e| e.into_inner());
    let path = inside(w, &input.path)?;
    if input.path.trim_matches('/').is_empty() {
        return Err(bad("the name is empty"));
    }
    if std::fs::symlink_metadata(&path).is_ok() {
        return Err(bad(format!("already exists: {}", input.path)));
    }
    if input.dir {
        std::fs::create_dir_all(&path).map_err(|e| io(&input.path, e))?;
    } else {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| io(&input.path, e))?;
        }
        // If someone created it in the meantime, don't overwrite.
        std::fs::OpenOptions::new().write(true).create_new(true).open(&path).map_err(|e| io(&input.path, e))?;
    }
    log(w, "file-create", std::slice::from_ref(&input.path), input.path.clone());
    Ok(Value::Null)
}

#[derive(Deserialize)]
pub struct RenameIn {
    from: String,
    to: String,
}

/// Refuses a path that is another worktree, or a folder holding one. Trashing or renaming it here would leave git
/// pointing at a missing folder, without the worktree dialog's checks and without closing that worktree's session.
fn no_worktree_inside(w: &Workdir, full: &Path, rel: &str) -> Api<()> {
    // Through a linked folder (`alias -> .worktrees`, then `alias/wt`) the typed path differs from where it leads, so
    // that is checked too. Only the folders along the way are resolved: deleting or moving a link itself touches only it.
    let real = full.parent().zip(full.file_name()).and_then(|(dir, name)| dunce::canonicalize(dir).ok().map(|d| d.join(name)));
    let within = crate::nested::path_within;
    match nested_worktrees(w).iter().find(|w| within(w, full) || real.as_deref().is_some_and(|r| within(w, r))) {
        Some(w) => Err(ApiError::new(
            "holds-worktree",
            format!("{rel} holds the worktree {}; remove that worktree from the worktree list first", w.display()),
        )),
        None => Ok(()),
    }
}

/// Refuses a file of another repository inside this one, for features that ask this repository's git about it.
fn not_nested(w: &Workdir, rel: &str) -> Api<()> {
    if let Some(n) = crate::nested::containing(w, rel) {
        return Err(ApiError::new("nested-repository", format!("{rel} belongs to the repository {} inside this one", n.path)));
    }
    // Also check with linked parent folders resolved (`alias -> repo`, then `alias/file`).
    if let Ok(full) = inside(w, rel) {
        let root = real(&w.root);
        let resolved = full.parent().zip(full.file_name()).map(|(dir, name)| real(dir).join(name)).unwrap_or_else(|| full.clone());
        // No link on the way: `containing` above already answered, without resolving every repository's path.
        if resolved == full {
            return Ok(());
        }
        for n in crate::nested::list(w) {
            let repo_real = real(&root.join(&n.path));
            if crate::nested::path_within(&resolved, &repo_real) {
                return Err(ApiError::new("nested-repository", format!("{rel} belongs to the repository {} inside this one", n.path)));
            }
        }
    }
    Ok(())
}

/// Refuses a path that is a submodule, or a folder holding one. `.gitmodules` and the index record where it is, so
/// renaming, moving, or trashing it here would leave the repository pointing at a missing folder.
fn no_submodule_inside(w: &Workdir, full: &Path, rel: &str) -> Api<()> {
    let trimmed = rel.trim_matches('/');
    let root = real(&w.root);
    // Through a linked folder (`alias -> libs`, then `alias/foo`), resolve parents as `no_worktree_inside` does.
    let resolved = full.parent().zip(full.file_name()).and_then(|(dir, name)| dunce::canonicalize(dir).ok().map(|d| d.join(name)));
    let held = crate::nested::list(w).into_iter().find(|n| {
        if !matches!(n.kind, crate::nested::NestedKind::Submodule | crate::nested::NestedKind::SubmoduleMissing) {
            return false;
        }
        if crate::nested::rel_within(&n.path, trimmed) {
            return true;
        }
        let sub_real = real(&root.join(&n.path));
        let within = crate::nested::path_within;
        within(&sub_real, full) || resolved.as_deref().is_some_and(|r| within(&sub_real, r))
    });
    match held {
        Some(n) => Err(ApiError::new("holds-submodule", format!("{trimmed} holds the submodule {}; change submodules with git", n.path))),
        None => Ok(()),
    }
}

/// Whether two names are one directory entry, links not followed.
fn same_entry(a: &Path, b: &Path) -> bool {
    let (Ok(x), Ok(y)) = (std::fs::symlink_metadata(a), std::fs::symlink_metadata(b)) else { return false };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        x.dev() == y.dev() && x.ino() == y.ino()
    }
    #[cfg(not(unix))]
    {
        // Windows: names differing only in case are one entry unless the folder is case-sensitive. A link and a file
        // are never the same entry. Two links can't be told apart by what they hold — two made by one checkout share
        // target, size and timestamps — so the folder listing decides: two entries are listed under both names.
        x.file_type().is_symlink() == y.file_type().is_symlink()
            && x.len() == y.len()
            && x.modified().ok() == y.modified().ok()
            && x.created().ok() == y.created().ok()
            && if x.file_type().is_symlink() {
                !listed_apart(a, b)
            } else {
                a.canonicalize().ok().zip(b.canonicalize().ok()).is_some_and(|(a, b)| a == b)
            }
    }
}

/// Whether the folder of `a` lists `a` and `b` (names differing only in case) as two entries under their exact names.
/// A case-insensitive folder lists one entry under one of the names. If the folder can't be read they count as two,
/// which refuses the rename instead of risking replacing another entry.
#[cfg(any(not(unix), test))]
fn listed_apart(a: &Path, b: &Path) -> bool {
    let (Some(dir), Some(x), Some(y)) = (a.parent(), a.file_name(), b.file_name()) else { return true };
    if x == y {
        return false;
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return true };
    let names: Vec<_> = entries.filter_map(|e| e.ok().map(|e| e.file_name())).collect();
    names.iter().any(|n| n == x) && names.iter().any(|n| n == y)
}

/// Renames or moves to another folder. Never overwrites something that exists.
pub fn file_rename(w: &Workdir, input: RenameIn) -> Api<Value> {
    // One change to the folder at a time: two renames onto one name could both find it free, and the second replace the first.
    let _writing = w.writing.lock().unwrap_or_else(|e| e.into_inner());
    let from = inside(w, &input.from)?;
    let to = inside(w, &input.to)?;
    if input.from.trim_matches('/').is_empty() || input.to.trim_matches('/').is_empty() {
        return Err(bad("the name is empty"));
    }
    no_worktree_inside(w, &from, &input.from)?;
    no_submodule_inside(w, &from, &input.from)?;
    if std::fs::symlink_metadata(&from).is_err() {
        return Err(ApiError::new("not-found", format!("no such file: {}", input.from)));
    }
    // Changing only letter case is the same file, so it must not count as "already exists" (macOS, Windows).
    // Only that: the same folder and a name differing in case. A link and the file it points to resolve to one path
    // too, and renaming the link onto that name would replace the file with a link to itself.
    let parent = |p: &Path| p.parent().and_then(|d| dunce::canonicalize(d).ok());
    let case_only = from.file_name().zip(to.file_name()).is_some_and(|(a, b)| a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase())
        && parent(&from).is_some_and(|a| parent(&to).is_some_and(|b| a == b));
    // The same directory entry, not two that lead to one file: `foo` a link to `Foo` must not replace `Foo`.
    let same = case_only && same_entry(&from, &to);
    // `symlink_metadata`, not `exists`: a link pointing nowhere is still something rename would replace.
    if std::fs::symlink_metadata(&to).is_ok() && !same {
        return Err(bad(format!("already exists: {}", input.to)));
    }
    if to.starts_with(&from) && to != from {
        return Err(bad("a folder cannot be moved into itself"));
    }
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent).map_err(|e| io(&input.to, e))?;
    }
    std::fs::rename(&from, &to).map_err(|e| io(&input.from, e))?;
    // A repository inside may have moved with it.
    w.nested.clear();
    log(w, "file-rename", &[input.from.clone(), input.to.clone()], format!("{} → {}", input.from, input.to));
    Ok(Value::Null)
}

/// Moves to the trash. Never deletes outright — leaves a way to restore.
pub fn file_delete(w: &Workdir, input: PathIn) -> Api<Value> {
    // One change to the folder at a time: two renames onto one name could both find it free, and the second replace the first.
    let _writing = w.writing.lock().unwrap_or_else(|e| e.into_inner());
    let path = inside(w, &input.path)?;
    if input.path.trim_matches('/').is_empty() {
        return Err(bad("the working tree itself is not deleted"));
    }
    no_worktree_inside(w, &path, &input.path)?;
    no_submodule_inside(w, &path, &input.path)?;
    if std::fs::symlink_metadata(&path).is_err() {
        return Err(ApiError::new("not-found", format!("no such file: {}", input.path)));
    }
    to_trash(&path).map_err(|e| ApiError::new("io", format!("could not move to the trash: {e}")))?;
    w.nested.clear();
    log(w, "file-delete", std::slice::from_ref(&input.path), input.path.clone());
    Ok(Value::Null)
}

fn to_trash(path: &Path) -> Result<(), trash::Error> {
    #[cfg(target_os = "macos")]
    {
        // The default method asks Finder, which first shows an "allow to control Finder" prompt and, with no answer,
        // waits 2 minutes and fails. Move it directly with a system call instead.
        // With this method Finder's "Put Back" may not work — the file still sits in the trash.
        use trash::macos::{DeleteMethod, TrashContextExtMacos};
        let mut context = trash::TrashContext::default();
        context.set_delete_method(DeleteMethod::NsFileManager);
        context.delete(path)
    }
    #[cfg(not(target_os = "macos"))]
    trash::delete(path)
}

#[derive(Deserialize)]
pub struct UrlIn {
    url: String,
}

/// Opens an external URL in the OS browser. Accepts only `http`, `https`, and `mailto`.
pub fn open_external(input: UrlIn) -> Api<Value> {
    let url = input.url.trim();
    let lower = url.to_ascii_lowercase();
    let allowed = lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:");
    // No shell is involved, but anything that could be read as an option, and line breaks, are still blocked.
    if !allowed || url.chars().any(|c| c.is_control()) {
        return Err(bad("this address cannot be opened"));
    }
    #[cfg(target_os = "macos")]
    let mut command = std::process::Command::new("open");
    #[cfg(target_os = "windows")]
    let mut command = {
        let mut c = std::process::Command::new("rundll32");
        c.arg("url.dll,FileProtocolHandler");
        c
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = std::process::Command::new("xdg-open");
    command.arg(url).spawn().map_err(|e| ApiError::new("io", format!("could not open the browser: {e}")))?;
    Ok(Value::Null)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use crate::session::Manager;

    use super::{PathIn, is_binary, link_destination, link_info, listed_apart, normalize_target_in_root};

    #[test]
    fn names_listed_apart_are_two_entries() {
        let dir = std::env::temp_dir().join(format!("ctxcairn-listed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("foo"), "").unwrap();
        // A case-insensitive folder finds `FOO` too, but lists only `foo`.
        assert!(!listed_apart(&dir.join("foo"), &dir.join("FOO")));
        assert!(!listed_apart(&dir.join("foo"), &dir.join("foo")));
        if std::fs::write(dir.join("FOO"), "").is_ok() && std::fs::read_dir(&dir).unwrap().count() == 2 {
            assert!(listed_apart(&dir.join("foo"), &dir.join("FOO")));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn nul_bytes_and_pdfs_are_not_edited_as_text() {
        assert!(!is_binary("한글 텍스트\n".as_bytes()));
        assert!(is_binary(b"a\x00b"));
        assert!(is_binary(b"%PDF-1.7\n1 0 obj\n<< >>\nendobj\n"));
    }

    #[test]
    fn link_targets_resolve_inside_the_working_folder() {
        assert_eq!(link_destination("GEMINI.md", "AGENTS.md").as_deref(), Some("AGENTS.md"));
        assert_eq!(link_destination("docs/a/link.md", "../b/./x.md").as_deref(), Some("docs/b/x.md"));
        assert_eq!(link_destination("sub/link.md", "../AGENTS.md").as_deref(), Some("AGENTS.md"));
        assert_eq!(link_destination("here", ".").as_deref(), Some(""));
        assert_eq!(link_destination("sub/here", "..").as_deref(), Some(""));
        assert_eq!(link_destination("link.md", "../outside.md"), None);
        assert_eq!(link_destination("link.md", "/etc/passwd"), None);
    }

    #[test]
    fn normalize_target_stays_inside_root() {
        let root = if cfg!(windows) { PathBuf::from(r"C:\work\repo") } else { PathBuf::from("/work/repo") };
        assert_eq!(normalize_target_in_root(&root, "docs/link.md", "../real.md").as_deref(), Some("real.md"));
        assert_eq!(normalize_target_in_root(&root, "docs/link.md", "../../outside.md"), None);
        assert_eq!(normalize_target_in_root(&root, "link.md", ".git/config"), None);

        let inside_abs = root.join("sub").join("note.txt").to_string_lossy().into_owned();
        assert_eq!(normalize_target_in_root(&root, "link.md", &inside_abs).as_deref(), Some("sub/note.txt"));

        let outside_abs = if cfg!(windows) { r"C:\other\secret.txt" } else { "/other/secret.txt" };
        assert_eq!(normalize_target_in_root(&root, "link.md", outside_abs), None);
        if cfg!(windows) {
            assert_eq!(normalize_target_in_root(&root, "docs/link.md", r"..\sub\note.txt").as_deref(), Some("sub/note.txt"));
        }
    }

    #[test]
    fn link_info_inspects_symlinks_and_ordinary_files() {
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let base = std::env::temp_dir().join(format!("ctxcairn-link-info-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let repo_dir = base.join("repo");
        let outside = base.join("outside");
        std::fs::create_dir_all(repo_dir.join("sub")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let _cleanup = Cleanup(base);

        let git = ctxcairn_write::git::Git::new(&repo_dir);
        git.run(&["init", "-q"], None).unwrap();
        std::fs::write(repo_dir.join("real.txt"), "hello").unwrap();
        std::fs::write(outside.join("secret.txt"), "secret").unwrap();

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("real.txt", repo_dir.join("link.txt")).unwrap();
            std::os::unix::fs::symlink("sub", repo_dir.join("link-dir")).unwrap();
            std::os::unix::fs::symlink("../link.txt", repo_dir.join("sub/chain.md")).unwrap();
            std::os::unix::fs::symlink("missing.txt", repo_dir.join("broken.txt")).unwrap();
            std::os::unix::fs::symlink("nodir/x.md", repo_dir.join("broken-deep.md")).unwrap();
            std::os::unix::fs::symlink("gone-dir", repo_dir.join("broken-dir")).unwrap();
            std::os::unix::fs::symlink("broken.txt", repo_dir.join("chain-broken.txt")).unwrap();
            std::os::unix::fs::symlink(&outside.join("secret.txt"), repo_dir.join("out.txt")).unwrap();
            std::os::unix::fs::symlink("loop-b", repo_dir.join("loop-a")).unwrap();
            std::os::unix::fs::symlink("loop-a", repo_dir.join("loop-b")).unwrap();
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::{symlink_dir, symlink_file};
            if let Err(e) = symlink_file("real.txt", repo_dir.join("link.txt")) {
                if e.kind() == std::io::ErrorKind::PermissionDenied || e.raw_os_error() == Some(1314) {
                    return;
                }
                panic!("symlink_file failed: {e}");
            }
            symlink_dir("sub", repo_dir.join("link-dir")).unwrap();
            symlink_file(r"..\link.txt", repo_dir.join("sub/chain.md")).unwrap();
            symlink_file("missing.txt", repo_dir.join("broken.txt")).unwrap();
            symlink_file(r"nodir\x.md", repo_dir.join("broken-deep.md")).unwrap();
            symlink_dir("gone-dir", repo_dir.join("broken-dir")).unwrap();
            symlink_file("broken.txt", repo_dir.join("chain-broken.txt")).unwrap();
            symlink_file(outside.join("secret.txt"), repo_dir.join("out.txt")).unwrap();
            symlink_file("loop-b", repo_dir.join("loop-a")).unwrap();
            symlink_file("loop-a", repo_dir.join("loop-b")).unwrap();
        }

        let mgr = Manager::new(|_| {});
        let session = mgr.open(repo_dir.to_str().unwrap()).unwrap();

        assert!(link_info(&session.workdir().unwrap(), PathIn { path: "real.txt".into() }).unwrap().is_null());
        assert!(link_info(&session.workdir().unwrap(), PathIn { path: "gone.txt".into() }).unwrap().is_null());
        assert!(link_info(&session.workdir().unwrap(), PathIn { path: "gone/deeper.md".into() }).unwrap().is_null());

        let direct = link_info(&session.workdir().unwrap(), PathIn { path: "link.txt".into() }).unwrap();
        assert_eq!((direct["resolved"].as_str(), direct["exists"].as_bool(), direct["dir"].as_bool(), direct["size"].as_u64(), direct["reason"].as_str()), (Some("real.txt"), Some(true), Some(false), Some(5), Some("")));

        let dir_link = link_info(&session.workdir().unwrap(), PathIn { path: "link-dir".into() }).unwrap();
        assert_eq!((dir_link["resolved"].as_str(), dir_link["exists"].as_bool(), dir_link["dir"].as_bool(), dir_link["size"].is_null(), dir_link["reason"].as_str()), (Some("sub"), Some(true), Some(true), true, Some("")));

        let chained = link_info(&session.workdir().unwrap(), PathIn { path: "sub/chain.md".into() }).unwrap();
        assert_eq!((chained["resolved"].as_str(), chained["exists"].as_bool(), chained["reason"].as_str()), (Some("real.txt"), Some(true), Some("")));

        let broken = link_info(&session.workdir().unwrap(), PathIn { path: "broken.txt".into() }).unwrap();
        assert_eq!((broken["resolved"].as_str(), broken["exists"].as_bool(), broken["reason"].as_str()), (Some("missing.txt"), Some(false), Some("missing")));

        // Every way a link can lead nowhere is reported as "missing", never as an error.
        for (path, resolved) in [("broken-deep.md", "nodir/x.md"), ("broken-dir", "gone-dir"), ("chain-broken.txt", "missing.txt")] {
            let info = link_info(&session.workdir().unwrap(), PathIn { path: path.into() }).unwrap_or_else(|e| panic!("{path}: {e:?}"));
            assert_eq!((info["resolved"].as_str(), info["exists"].as_bool(), info["reason"].as_str()), (Some(resolved), Some(false), Some("missing")), "{path}");
        }
        // The folder listing keeps broken links as link entries instead of failing.
        let listed = super::dir_list(&session.workdir().unwrap(), PathIn { path: String::new() }).unwrap();
        for name in ["broken.txt", "broken-deep.md", "broken-dir", "chain-broken.txt"] {
            let entry = listed["entries"].as_array().unwrap().iter().find(|e| e["name"] == name).unwrap_or_else(|| panic!("{name} not listed"));
            assert_eq!((entry["symlink"].as_bool(), entry["dir"].as_bool()), (Some(true), Some(false)), "{name}");
        }

        let out = link_info(&session.workdir().unwrap(), PathIn { path: "out.txt".into() }).unwrap();
        assert_eq!((out["resolved"].as_str(), out["exists"].as_bool(), out["reason"].as_str()), (None, Some(false), Some("outside")));

        let looped = link_info(&session.workdir().unwrap(), PathIn { path: "loop-a".into() }).unwrap();
        assert_eq!((looped["exists"].as_bool(), looped["reason"].as_str()), (Some(false), Some("loop")));
    }
}
