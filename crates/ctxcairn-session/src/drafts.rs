//! Unsaved edits kept between runs (drafts), so closing the app or a crash doesn't lose them while the file itself is
//! only written when the user saves.
//!
//! Each draft is one file in the app's own data folder, never inside a repository: a first line of JSON saying which
//! file it belongs to and how it was read, then the edited text as is. Listing reads only the first lines.
//! All drafts together are kept under `LIMIT`; past it the ones changed longest ago go first, except the files open now.

use std::collections::HashSet;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::api::{Api, ApiError, json};
use crate::dto::{Draft, DraftSaved, DraftUsage};
use crate::session::Manager;
use crate::workdir::Workdir;

/// All drafts together. A draft is at most the largest editable file (5 MB), so one never fills it alone.
const LIMIT: u64 = 100 * 1024 * 1024;
const EXT: &str = "draft";

static DRAFT_LOCK: Mutex<()> = Mutex::new(());
static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// The first line of a draft file.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Head {
    /// Working folder (real path) and the file in it. Checked on reading, so a hash collision can't mix files up.
    root: String,
    path: String,
    /// Stamp of the file when editing started (`TextFile::token`). If the file differs now, it changed outside.
    base: String,
    encoding: String,
    eol: String,
    bom: bool,
    /// A line-ending conversion waiting for the save. Empty if none.
    #[serde(default)]
    convert: String,
    /// Milliseconds since 1970.
    saved_at: u64,
}

fn root_of(w: &Workdir) -> Api<String> {
    Ok(crate::edit::real(&w.root).to_string_lossy().into_owned())
}

/// FNV-1a. Stable across Rust versions and runs, unlike the standard hasher, so a draft's name never changes.
fn fnv(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3))
}

fn file_of(dir: &Path, root: &str, path: &str) -> PathBuf {
    dir.join(format!("{:016x}-{:016x}.{EXT}", fnv(root), fnv(path)))
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or_default()
}

fn io(e: std::io::Error) -> ApiError {
    ApiError::new("io", format!("drafts: {e}"))
}

fn read_head(file: &Path) -> Option<Head> {
    let mut line = String::new();
    std::io::BufReader::new(std::fs::File::open(file).ok()?).read_line(&mut line).ok()?;
    serde_json::from_str(&line).ok()
}

/// Draft files with their size and when they were last written.
fn all(dir: &Path) -> Vec<(PathBuf, u64, SystemTime)> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == EXT))
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            Some((e.path(), meta.len(), meta.modified().unwrap_or(UNIX_EPOCH)))
        })
        .collect()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveIn {
    path: String,
    text: String,
    base: String,
    encoding: String,
    eol: String,
    bom: bool,
    #[serde(default)]
    convert: Option<String>,
    /// Files open in tabs now. Their drafts are never removed to make room.
    #[serde(default)]
    keep: Vec<String>,
}

fn private_dir(dir: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.recursive(true).create(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if !dir.symlink_metadata()?.is_dir() {
            return Err(std::io::Error::other("Not a draft directory"));
        }
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn create_private(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.write(true).create_new(true).open(path)
}

/// The largest draft kept.
const MAX_DRAFT_BYTES: usize = 32 * 1024 * 1024;

/// Keeps (or replaces) the draft of one file. Written to a temporary file and renamed, so a crash never leaves half of one.
pub fn save(manager: &Manager, w: &Workdir, input: SaveIn) -> Api<Value> {
    let dir = manager.draft_dir().ok_or_else(|| ApiError::new("io", "Draft storage is unavailable"))?;
    // The path must be one the editor could open. Drafts are never kept for anything outside the working folder.
    crate::edit::inside(w, &input.path)?;
    // Far past what the editor opens (5 MB); a draft that size is more likely pasted by mistake than worth keeping.
    if input.text.len() > MAX_DRAFT_BYTES {
        return Err(ApiError::new("bad-request", "too large to keep as a draft"));
    }
    let root = root_of(w)?;
    let _guard = DRAFT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    private_dir(&dir).map_err(io)?;
    let head = Head {
        root: root.clone(),
        path: input.path.clone(),
        base: input.base,
        encoding: input.encoding,
        eol: input.eol,
        bom: input.bom,
        convert: input.convert.unwrap_or_default(),
        saved_at: now_ms(),
    };
    let target = file_of(&dir, &root, &input.path);
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let temp = dir.join(format!("{:016x}-{:016x}.{}-{seq}.tmp", fnv(&root), fnv(&input.path), std::process::id()));
    let result: Api<()> = (|| {
        {
            let mut out = create_private(&temp).map_err(io)?;
            let line = serde_json::to_string(&head).map_err(|e| ApiError::new("io", e.to_string()))?;
            out.write_all(line.as_bytes()).map_err(io)?;
            out.write_all(b"\n").map_err(io)?;
            out.write_all(input.text.as_bytes()).map_err(io)?;
            out.sync_all().map_err(io)?;
        }
        std::fs::rename(&temp, &target).map_err(io)
    })();
    if let Err(err) = result {
        let _ = std::fs::remove_file(&temp);
        return Err(err);
    }
    let keep: HashSet<PathBuf> =
        input.keep.iter().map(|p| file_of(&dir, &root, p)).chain(std::iter::once(target)).collect();
    json(DraftSaved { evicted: trim(&dir, &keep) })
}

/// Removes the drafts changed longest ago until all fit in `LIMIT`. Drafts in `keep` stay even if that isn't enough.
fn trim(dir: &Path, keep: &HashSet<PathBuf>) -> u32 {
    let mut files = all(dir);
    let mut total: u64 = files.iter().map(|(_, size, _)| size).sum();
    if total <= LIMIT {
        return 0;
    }
    files.sort_by_key(|(_, _, when)| *when);
    let mut removed = 0;
    for (file, size, _) in files {
        if total <= LIMIT {
            break;
        }
        if keep.contains(&file) {
            continue;
        }
        if std::fs::remove_file(&file).is_ok() {
            total -= size;
            removed += 1;
        }
    }
    removed
}

#[derive(Deserialize)]
pub struct PathIn {
    path: String,
}

/// The draft of one file, if there is one.
pub fn read(manager: &Manager, w: &Workdir, input: PathIn) -> Api<Value> {
    let Some(dir) = manager.draft_dir() else { return Ok(Value::Null) };
    let root = root_of(w)?;
    let file = file_of(&dir, &root, &input.path);
    let Ok(bytes) = std::fs::read(&file) else { return Ok(Value::Null) };
    let Some(split) = bytes.iter().position(|&b| b == b'\n') else { return Ok(Value::Null) };
    let Ok(head) = serde_json::from_slice::<Head>(&bytes[..split]) else { return Ok(Value::Null) };
    if head.root != root || head.path != input.path {
        return Ok(Value::Null);
    }
    json(Draft {
        path: head.path,
        text: String::from_utf8_lossy(&bytes[split + 1..]).into_owned(),
        base: head.base,
        encoding: head.encoding,
        eol: head.eol,
        bom: head.bom,
        convert: head.convert,
        saved_at: head.saved_at,
    })
}

/// Forgets the draft of one file — after saving it, or when the edits are thrown away.
pub fn drop(manager: &Manager, w: &Workdir, input: PathIn) -> Api<Value> {
    let Some(dir) = manager.draft_dir() else { return Ok(Value::Null) };
    let root = root_of(w)?;
    let _guard = DRAFT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    match std::fs::remove_file(file_of(&dir, &root, &input.path)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(io(e)),
        _ => Ok(Value::Null),
    }
}

/// Files in this working folder that have a draft, so they can be reopened even if their tabs weren't kept.
pub fn paths(manager: &Manager, w: &Workdir) -> Api<Value> {
    let Some(dir) = manager.draft_dir() else { return json(Vec::<String>::new()) };
    let root = root_of(w)?;
    let prefix = format!("{:016x}-", fnv(&root));
    let mut found: Vec<String> = all(&dir)
        .into_iter()
        .filter(|(file, _, _)| file.file_name().is_some_and(|n| n.to_string_lossy().starts_with(&prefix)))
        .filter_map(|(file, _, _)| read_head(&file))
        .filter(|head| head.root == root)
        .map(|head| head.path)
        .collect();
    found.sort();
    json(found)
}

/// Moves drafts kept for another working folder that holds the same files to this one: a subfolder opened on its own
/// earlier (folder mode) and now opened as part of its repository, or the other way round. Otherwise unsaved edits
/// would wait under a folder the user may never open in that way again. A draft already kept here wins.
pub(crate) fn rebase(manager: &Manager, w: &Workdir) {
    let Some(dir) = manager.draft_dir() else { return };
    if !dir.exists() || private_dir(&dir).is_err() { return; }
    let Ok(root) = root_of(w) else { return };
    let here = Path::new(&root);
    let _guard = DRAFT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    for (file, _, _) in all(&dir) {
        let Some(head) = read_head(&file) else { continue };
        let theirs = Path::new(&head.root);
        if theirs == here {
            continue;
        }
        let slashed = |rel: &Path| rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/");
        // Kept for a folder inside this one: the path gains that folder's place. Kept for a folder above this one: only
        // the files in this one come along, without it.
        let path = if let Ok(rel) = theirs.strip_prefix(here) {
            format!("{}/{}", slashed(rel), head.path)
        } else if let Ok(rel) = here.strip_prefix(theirs) {
            let Some(path) = head.path.strip_prefix(&format!("{}/", slashed(rel))) else { continue };
            path.to_owned()
        } else {
            continue;
        };
        // Only within one repository's files: a folder below that holds a repository or worktree of its own is not
        // the same working folder seen from higher up.
        let (deep, shallow) = if theirs.starts_with(here) { (theirs, here) } else { (here, theirs) };
        if deep.ancestors().take_while(|d| *d != shallow).any(|d| d.join(".git").exists()) {
            continue;
        }
        let target = file_of(&dir, &root, &path);
        if target.exists() {
            continue;
        }
        let Ok(bytes) = std::fs::read(&file) else { continue };
        let Some(newline) = bytes.iter().position(|b| *b == b'\n') else { continue };
        let moved = Head { root: root.clone(), path, ..head };
        let Ok(line) = serde_json::to_string(&moved) else { continue };
        let mut out = line.into_bytes();
        out.extend_from_slice(&bytes[newline..]);
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let temp = dir.join(format!("rebase-{}-{seq}.tmp", std::process::id()));
        // On disk before the original goes, as `save` does: a power loss must not leave neither.
        let written = create_private(&temp).and_then(|mut f| {
            f.write_all(&out)?;
            f.sync_all()
        });
        if written.and_then(|()| std::fs::rename(&temp, &target)).is_ok() {
            let _ = std::fs::remove_file(&file);
        } else {
            let _ = std::fs::remove_file(&temp);
        }
    }
}

/// How much the drafts of every repository take, for Settings.
pub fn usage(manager: &Manager) -> Api<Value> {
    let files = manager.draft_dir().map(|dir| all(&dir)).unwrap_or_default();
    json(DraftUsage { bytes: files.iter().map(|(_, size, _)| size).sum(), count: files.len() as u32, limit: LIMIT })
}

/// Forgets every draft of every repository.
pub fn clear(manager: &Manager) -> Api<Value> {
    if let Some(dir) = manager.draft_dir() {
        let _guard = DRAFT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        for (file, _, _) in all(&dir) {
            std::fs::remove_file(file).map_err(io)?;
        }
    }
    Ok(Value::Null)
}
