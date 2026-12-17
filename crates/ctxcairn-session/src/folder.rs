//! A folder git doesn't manage, open in folder mode: edit mode only, with no history, branches, or operation log.
//!
//! It is light: no graph is read and nothing is kept but the path. Edit-mode commands run on it through the same
//! [`Workdir`] a repository hands out, with git absent, so files are listed and searched by walking the folder
//! (`walk.rs`). When `git init` runs in it, the watcher sees `.git` appear and the UI reopens it as a repository.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak, mpsc};
use std::time::Duration;

use notify::Watcher;

use crate::dto::{Filter, Summary};
use crate::session::{Emit, Event, folder_itself, is_read, is_touch, listed_in};
use crate::workdir::Workdir;

/// At most this many folders are watched. Past it the rest are left out (`watch_limited`) and the explorer rereads
/// them when the window comes back or on refresh: on Linux every watched folder costs an inotify watch, and a plain
/// folder can be as large as a home folder.
pub(crate) const MAX_WATCHED: usize = 5000;

pub struct FolderSession {
    pub id: u32,
    /// As opened.
    pub path: PathBuf,
    pub name: String,
    pub writing: Mutex<()>,
    pub(crate) open_file: Mutex<Option<crate::files::OpenFile>>,
    watcher: Mutex<Option<notify::RecommendedWatcher>>,
    /// Some folders were left out of the watch because there were too many.
    pub watch_limited: AtomicBool,
    /// Repositories inside the folder (see `nested`).
    pub(crate) nested: crate::nested::Cache,
    /// Tells the watch's thread something it can't see for itself. Kept and let go with the watcher, so the thread
    /// still ends when the watch does.
    nudge: Mutex<Option<mpsc::Sender<Signal>>>,
}

impl FolderSession {
    pub(crate) fn new(id: u32, path: PathBuf) -> Self {
        let name = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
        Self {
            id,
            path,
            name,
            writing: Mutex::new(()),
            open_file: Mutex::new(None),
            watcher: Mutex::new(None),
            watch_limited: AtomicBool::new(false),
            nested: Default::default(),
            nudge: Mutex::new(None),
        }
    }

    /// The explorer changed the list of repositories inside: the watch leaves them out from now on.
    pub(crate) fn nested_noticed(&self) {
        if let Some(tx) = self.nudge.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            let _ = tx.send(Signal::Explored);
        }
    }

    pub(crate) fn workdir(&self) -> Workdir<'_> {
        Workdir { root: self.path.clone(), git: None, repo: None, writing: &self.writing, oplog: None, nested: &self.nested }
    }

    pub(crate) fn summary(&self) -> Summary {
        let path = self.path.display().to_string();
        Summary {
            session: self.id,
            kind: "folder".to_owned(),
            opened_from: None,
            generation: 0,
            path: path.clone(),
            name: self.name.clone(),
            common: String::new(),
            main: None,
            linked: false,
            repo_name: self.name.clone(),
            commits: None,
            loading: false,
            rows: None,
            max_lanes: None,
            refs: Vec::new(),
            filter: Filter::default(),
            browse: None,
            refs_ms: 0.0,
            walk_ms: 0.0,
            topo_ms: 0.0,
            layout_ms: 0.0,
            filter_ms: 0.0,
            total_ms: 0.0,
        }
    }

    /// Whether a repository has appeared at the top of the folder since it was opened.
    pub(crate) fn became_repo(&self) -> bool {
        self.path.join(".git").exists()
    }

    pub(crate) fn watch_enabled(&self) -> bool {
        self.watcher.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    }

    /// Turns the watcher on or off. Like a repository's working-folder watcher it reports files and folders coming,
    /// going, or being renamed (`FilesChanged`), and it also reports `.git` appearing at the top (`FolderBecameRepo`).
    /// Each folder `.gitignore` doesn't exclude is watched by itself, up to [`MAX_WATCHED`].
    pub(crate) fn set_watch(self: &Arc<Self>, enabled: bool, emit: Emit) {
        let mut slot = self.watcher.lock().unwrap_or_else(|e| e.into_inner());
        if !enabled {
            *slot = None;
            *self.nudge.lock().unwrap_or_else(|e| e.into_inner()) = None;
            return;
        }
        if slot.is_some() {
            return;
        }
        let root = crate::edit::real(&self.path);
        let (tx, rx) = mpsc::channel::<Signal>();
        *self.nudge.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx.clone());
        let top = root.clone();
        // Top folders of repositories inside, watched only to see their `.git` go.
        let tops: Arc<Mutex<HashSet<PathBuf>>> = Arc::default();
        let tops_seen = Arc::clone(&tops);
        let handler = move |event: notify::Result<notify::Event>| {
            let Ok(event) = event else { return };
            if is_read(&event.kind) {
                return;
            }
            let git = top.join(".git");
            if matches!(event.kind, notify::EventKind::Create(_) | notify::EventKind::Modify(notify::event::ModifyKind::Name(_)))
                && event.paths.contains(&git)
            {
                let _ = tx.send(Signal::BecameRepo);
                return;
            }
            // A `.git` coming or going below the top: a repository inside was made or removed.
            let made_or_gone = matches!(
                event.kind,
                notify::EventKind::Create(_) | notify::EventKind::Remove(_) | notify::EventKind::Modify(notify::event::ModifyKind::Name(_))
            );
            let repo_dirs: Vec<&Path> = event
                .paths
                .iter()
                .filter(|p| made_or_gone && p.file_name().is_some_and(|n| n.eq_ignore_ascii_case(".git")))
                .filter_map(|p| p.parent())
                .filter(|dir| *dir != top && !dir.components().any(|c| c.as_os_str().eq_ignore_ascii_case(".git")))
                .collect();
            if !repo_dirs.is_empty() {
                for dir in repo_dirs.iter().filter_map(|d| listed_in(&top, d)) {
                    let _ = tx.send(Signal::Dir(dir));
                }
                let _ = tx.send(Signal::Repos);
                return;
            }
            // Anything else in a repository's top folder belongs to that repository.
            let paths: Vec<&PathBuf> = {
                let tops = tops_seen.lock().unwrap_or_else(|e| e.into_inner());
                if tops.is_empty() {
                    event.paths.iter().collect()
                } else {
                    event.paths.iter().filter(|p| !p.parent().is_some_and(|d| tops.contains(d))).collect()
                }
            };
            if paths.is_empty() {
                return;
            }
            if paths.iter().all(|p| p.components().any(|c| c.as_os_str().eq_ignore_ascii_case(".git"))) {
                return;
            }
            if is_touch(&event.kind) && paths.iter().all(|p| p.is_dir()) {
                return;
            }
            let comes_or_goes = matches!(
                event.kind,
                notify::EventKind::Create(_) | notify::EventKind::Remove(_) | notify::EventKind::Modify(notify::event::ModifyKind::Name(_))
            );
            if !comes_or_goes {
                return;
            }
            for dir in paths.iter().filter_map(|p| listed_in(&top, p)) {
                let _ = tx.send(Signal::Dir(dir));
            }
            for dir in paths.iter().filter_map(|p| folder_itself(&top, p, &event.kind)) {
                let _ = tx.send(Signal::Dir(dir));
            }
            if matches!(event.kind, notify::EventKind::Remove(_) | notify::EventKind::Modify(notify::event::ModifyKind::Name(_))) {
                for path in &paths {
                    let _ = tx.send(Signal::Gone((*path).clone()));
                }
            }
            // A link to a folder is not followed: what it points to may be anywhere, outside the folder too.
            for path in paths.iter().filter(|p| p.symlink_metadata().is_ok_and(|m| m.is_dir())) {
                let _ = tx.send(Signal::NewFolder((*path).clone()));
            }
        };
        let Ok(mut watcher) = notify::recommended_watcher(handler) else { return };
        // Repositories inside are left out, as from a repository's working-folder watch: each has its own build output
        // and dependencies. The folder holding one is watched, so the repository coming or going is still seen.
        let mut nested = crate::nested::real_paths(&self.workdir());
        let (folders, limited) = crate::walk::folders(&root, MAX_WATCHED);
        if watcher.watch(&root, notify::RecursiveMode::NonRecursive).is_err() {
            return;
        }
        // The folders watched, so the limit counts each once and lets go of ones since deleted (their watch ends with them).
        let mut watched: HashSet<PathBuf> = HashSet::from([root.clone()]);
        // A folder the system won't watch (out of watches) means changes there go unseen: reported like the cap.
        let mut refused = false;
        for dir in folders.iter().filter(|d| **d != root && !nested.iter().any(|n| d.starts_with(n))) {
            if watcher.watch(dir, notify::RecursiveMode::NonRecursive).is_ok() {
                watched.insert(dir.clone());
            } else if dir.is_dir() {
                refused = true;
            }
        }
        let (initial_tops, tops_limited) = watch_tops(&mut watcher, &nested, &mut watched);
        *tops.lock().unwrap_or_else(|e| e.into_inner()) = initial_tops;
        self.watch_limited.store(limited || refused || tops_limited, Ordering::Relaxed);
        *slot = Some(watcher);
        drop(slot);

        let weak: Weak<Self> = Arc::downgrade(self);
        // Ends when the watcher, and the handler holding the sender with it, is dropped.
        std::thread::spawn(move || {
            const QUIET: Duration = Duration::from_millis(100);
            while let Ok(first) = rx.recv() {
                std::thread::sleep(QUIET);
                let mut dirs = std::collections::BTreeSet::new();
                let mut new_folders = Vec::new();
                let mut gone: Vec<PathBuf> = Vec::new();
                let mut became_repo = false;
                let mut repos = false;
                let mut explored = false;
                for signal in std::iter::once(first).chain(rx.try_iter()) {
                    match signal {
                        Signal::Dir(dir) => {
                            dirs.insert(dir);
                        }
                        Signal::NewFolder(path) => new_folders.push(path),
                        Signal::Gone(path) => gone.push(path),
                        Signal::Explored => explored = true,
                        Signal::BecameRepo => became_repo = true,
                        Signal::Repos => repos = true,
                    }
                }
                let Some(session) = weak.upgrade() else { break };
                if !session.watch_enabled() {
                    break;
                }
                if became_repo {
                    emit(Event::FolderBecameRepo { session: session.id });
                }
                // A repository moved in, or one inside moved away or removed: neither shows a `.git` event here, since
                // repositories inside aren't watched.
                repos |= new_folders.iter().any(|f| f.join(".git").exists() || !crate::nested::own_repos(f, &Default::default()).is_empty());
                repos |= !dirs.is_empty() && session.nested.has_gone(&root);
                if repos {
                    let prev_nested = std::mem::take(&mut nested);
                    session.nested.clear();
                    nested = crate::nested::real_paths(&session.workdir());
                    // Folders that lost their `.git` became ordinary folders: watch them if not ignored, or drop their top watch.
                    let mut unwatch_ignored = Vec::new();
                    for old in prev_nested {
                        if old.is_dir() && !nested.iter().any(|n| old.starts_with(n)) {
                            let rel = old.strip_prefix(&root).map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or_default();
                            if rel.is_empty() || !crate::walk::ignored(&root, std::slice::from_ref(&rel)).is_empty() {
                                unwatch_ignored.push(old);
                            } else {
                                new_folders.push(old);
                            }
                        }
                    }
                    // What is now inside a repository — or no longer exists — stops being watched. A repository's top
                    // folder stays watched for its `.git`.
                    let mut slot = session.watcher.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(watcher) = slot.as_mut() {
                        watched.retain(|d| {
                            // Gone, replaced by a link, or moved out of the folder: on Linux the watch would follow it there.
                            if !d.symlink_metadata().is_ok_and(|m| m.is_dir()) {
                                let _ = watcher.unwatch(d);
                                return false;
                            }
                            let drop_watch = nested.iter().any(|n| d.starts_with(n) && d != n) || unwatch_ignored.iter().any(|u| d == u);
                            if drop_watch {
                                let _ = watcher.unwatch(d);
                            }
                            !drop_watch
                        });
                    }
                    drop(slot);
                    emit(Event::NestedChanged { session: session.id });
                }
                // Repositories the explorer found deeper down join the list as it is (clearing it would drop them):
                // what is inside them stops being watched, and their tops are watched for their `.git`.
                if explored && !repos {
                    nested = crate::nested::real_paths(&session.workdir());
                    let mut slot = session.watcher.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(watcher) = slot.as_mut() {
                        watched.retain(|d| {
                            let inside = nested.iter().any(|n| d.starts_with(n) && d != n);
                            if inside {
                                let _ = watcher.unwatch(d);
                            }
                            !inside
                        });
                    }
                }
                let refresh_tops = repos || explored || !new_folders.is_empty();
                // A folder made (or moved in) after the watch started is watched too, with what it already holds.
                // Folders deleted or moved out are let go too, even when no new folder arrived. Only those at or below a
                // path that went are looked at: checking every watched folder on each save would cost thousands of
                // file system calls, a lot on a network drive.
                if !new_folders.is_empty() || (!repos && !gone.is_empty()) {
                    let mut slot = session.watcher.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(watcher) = slot.as_mut() {
                        watched.retain(|d| {
                            let here = !gone.iter().any(|g| d.starts_with(g)) || d.symlink_metadata().is_ok_and(|m| m.is_dir());
                            if !here {
                                let _ = watcher.unwatch(d);
                            }
                            here
                        });
                        for folder in new_folders {
                            let rel = folder.strip_prefix(&root).map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or_default();
                            if rel.is_empty() || !crate::walk::ignored(&root, std::slice::from_ref(&rel)).is_empty() {
                                continue;
                            }
                            for dir in crate::walk::folders_in(&root, &folder, MAX_WATCHED).0 {
                                if watched.contains(&dir) || nested.iter().any(|n| dir.starts_with(n)) {
                                    continue;
                                }
                                if watched.len() >= MAX_WATCHED {
                                    session.watch_limited.store(true, Ordering::Relaxed);
                                    break;
                                }
                                match watcher.watch(&dir, notify::RecursiveMode::NonRecursive) {
                                    Ok(()) => {
                                        watched.insert(dir);
                                    }
                                    // Out of system watches (inotify's limit): say so, as when the folder is too large.
                                    Err(_) => session.watch_limited.store(true, Ordering::Relaxed),
                                }
                            }
                        }
                    }
                }
                // After the folders above, so a repository inside a folder just moved in has its parent watched.
                if refresh_tops {
                    let mut slot = session.watcher.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(watcher) = slot.as_mut() {
                        let (next_tops, tops_limited) = watch_tops(watcher, &nested, &mut watched);
                        *tops.lock().unwrap_or_else(|e| e.into_inner()) = next_tops;
                        if tops_limited {
                            session.watch_limited.store(true, Ordering::Relaxed);
                        }
                    }
                }
                if !dirs.is_empty() {
                    emit(Event::FilesChanged { session: session.id, dirs: dirs.into_iter().collect() });
                }
            }
        });
    }
}

/// Watches the top folder of each repository inside whose parent is watched, so its `.git` going away is seen: nothing
/// else there is watched, and without it the folder would stay left out after it stopped being a repository.
/// Returns the watched top folders and whether the watch limit or a system watch error left any out.
fn watch_tops(watcher: &mut impl Watcher, nested: &[PathBuf], watched: &mut HashSet<PathBuf>) -> (HashSet<PathBuf>, bool) {
    let mut tops = HashSet::new();
    let mut limited = false;
    for top in nested {
        if !top.parent().is_some_and(|p| watched.contains(p)) {
            continue;
        }
        if watched.contains(top) {
            tops.insert(top.clone());
            continue;
        }
        if watched.len() >= MAX_WATCHED {
            limited = true;
            continue;
        }
        if watcher.watch(top, notify::RecursiveMode::NonRecursive).is_ok() {
            watched.insert(top.clone());
            tops.insert(top.clone());
        } else if top.is_dir() {
            limited = true;
        }
    }
    (tops, limited)
}

enum Signal {
    Dir(String),
    NewFolder(PathBuf),
    /// A path removed or moved: a folder watched at or below it may be gone.
    Gone(PathBuf),
    /// The explorer found repositories inside past the depth the list is first read to.
    Explored,
    BecameRepo,
    /// A repository inside came or went.
    Repos,
}

/// Whether neither `path` nor any folder above it is (or holds) a repository, so it opens in folder mode.
///
/// Only a missing repository counts. A repository that is there but can't be opened (someone else owns it, it is
/// damaged) is still a repository: opening it reports the problem instead of quietly showing a plain folder.
pub(crate) fn no_repository(path: &Path) -> bool {
    let real = crate::edit::real(path);
    !real.ancestors().any(|dir| dir.join(".git").exists() || bare_repository(dir))
}

/// A bare repository: the git folder itself, holding `HEAD`, `objects`, and `refs`.
fn bare_repository(dir: &Path) -> bool {
    dir.join("HEAD").is_file() && dir.join("objects").is_dir() && dir.join("refs").is_dir()
}
