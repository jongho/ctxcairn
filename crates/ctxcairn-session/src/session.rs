//! State of one repository — repository handle, graph snapshot, opened files.
//!
//! The graph is an **immutable snapshot**. On change, a new one is built and swapped in whole, bumping the generation.
//! The UI discards responses whose generation differs from what it knows. Row numbers change with the generation, so
//! the UI remembers its selection by commit id.
//!
//! History is read newest first. The first rows are read before `open` returns; the rest is read on a background
//! thread that swaps in a larger snapshot now and then and tells the UI with `RepoChanged`. Rows only get added
//! below what is shown, so the view stays put. Commit ids, times, and parents from a finished load are kept in the
//! app's cache folder (never in the repository), so the next open skips reading commit objects.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock, Weak, mpsc};
use std::time::{Duration, Instant};

use ctxcairn_graph::{History, Known, Layout, Loader, View};
use ctxcairn_read::changes::FileChange;
use ctxcairn_write::{Broker, Cancel, Git, OpLog};
use notify::Watcher;

use crate::dto::{EventDto, Filter};
use crate::folder::FolderSession;
use crate::files::{OpenDiff, OpenFile};
use crate::texts::Texts;

pub type Event = EventDto;
pub(crate) type Emit = Arc<dyn Fn(Event) + Send + Sync>;
type Result<T> = std::result::Result<T, ctxcairn_graph::Error>;

/// Commits read before the first rows are shown when a repository opens.
const FIRST_ROWS: usize = 5_000;
/// Commits read per background step.
const STEP: usize = 50_000;
/// A reload (after a commit, fetch, or hiding a branch) reads this long before showing anything, so a
/// medium-sized history is swapped in whole instead of shrinking for a moment.
const RELOAD_BUDGET: Duration = Duration::from_millis(1000);
/// How often the background load swaps in a larger snapshot at first. The interval grows to `PUBLISH_SLOWEST`,
/// since each snapshot copies the whole history read so far.
const PUBLISH_FIRST: Duration = Duration::from_millis(700);
const PUBLISH_SLOWEST: Duration = Duration::from_secs(4);
/// Smaller histories read quickly anyway, so their commit data isn't kept.
const KNOWN_MIN: usize = 10_000;

/// The history, its unfiltered layout, and its text index. Reused as is when only the filter changes.
pub struct Pack {
    pub history: History,
    pub layout: Layout,
    texts: OnceLock<Texts>,
    /// The latest earlier pack whose text index was built. Its text is reused for commits in both.
    seed: Mutex<Option<Arc<Pack>>>,
}

impl Pack {
    fn new(history: History, layout: Layout) -> Self {
        Self { history, layout, texts: OnceLock::new(), seed: Mutex::new(None) }
    }
}

pub struct Snapshot {
    pub generation: u64,
    pub pack: Arc<Pack>,
    /// Older history is still being read in the background.
    pub loading: bool,
    pub view: View,
    pub filter: Filter,
    pub layout_ms: f64,
    pub filter_ms: f64,
    pub total_ms: f64,
}

pub struct Session {
    pub id: u32,
    pub path: PathBuf,
    pub name: String,
    /// The common git folder. Sessions of one repository's worktrees share it.
    pub common: PathBuf,
    /// The main worktree's folder. None for a bare repository.
    pub main: Option<PathBuf>,
    /// A linked worktree, made by `git worktree add`.
    pub linked: bool,
    /// The main worktree's folder name (or the bare repository's), shown when a linked worktree is open.
    pub repo_name: String,
    pub repo: gix::ThreadSafeRepository,
    snapshot: RwLock<Arc<Snapshot>>,
    /// Held while a snapshot is built and swapped in, so a filter change and the background load can't
    /// overwrite each other's result.
    installing: Mutex<()>,
    /// Counts reloads begun. A reload installs only if none began after it, so a slow one reading older refs can't
    /// replace what a later one already showed.
    reload_seq: AtomicU64,
    hidden: Mutex<HashSet<String>>,
    generation: AtomicU64,
    fingerprint: Mutex<u64>,
    /// Commit data the next load starts from: the cache file at first, then what the last finished load read.
    known: Mutex<Arc<Known>>,
    /// Where commit data is cached between runs. None when there is no cache folder or the clone is shallow.
    cache_file: Option<PathBuf>,
    /// Set to stop the background load that is running, when a newer load replaces it.
    loading: Mutex<Option<Arc<AtomicBool>>>,
    this: Weak<Session>,
    pub open_file: Mutex<Option<OpenFile>>,
    pub open_diff: Mutex<Option<OpenDiff>>,
    /// Changed-file list of the last commit viewed. Avoids redoing the tree diff each time one file is picked.
    pub changes: Mutex<Option<(String, Arc<Vec<FileChange>>)>>,
    watcher: Mutex<Option<notify::RecommendedWatcher>>,
    /// `<common>/worktrees` is being watched. It only exists once a linked worktree has been added.
    worktrees_watched: AtomicBool,
    /// Working-folder watcher. Dropped when the user turns it off or the window is hidden.
    work_watcher: Mutex<Option<notify::RecommendedWatcher>>,
    /// The folders the working-folder watcher watches, and whether each is watched with everything inside it.
    work_plan: Arc<Mutex<Vec<(PathBuf, bool)>>>,
    /// Top folders of the repositories inside, each watched by itself (not what's in it) for its `.git` going away.
    work_tops: Arc<Mutex<Vec<PathBuf>>>,
    /// Repositories inside the working folder (see `nested`).
    pub(crate) nested: crate::nested::Cache,
    /// Present only with a working folder. Bare repositories have no write features.
    pub git: Option<Git>,
    pub oplog: OpLog,
    /// Only one write at a time — so there's no fight over `index.lock`.
    pub writing: Mutex<()>,
    /// The fetch, pull, or push currently running. Used to cancel it.
    pub job: Mutex<Option<Cancel>>,
    /// Broker that lets the app take the answer when git asks for a password.
    pub broker: Option<Broker>,
    /// Environment that points git at the credential helper — passed only to remote commands, never to local ones.
    pub(crate) helper_envs: Vec<(String, String)>,
    emit: OnceLock<Emit>,
}

impl Session {
    /// The working folder and what edit-mode commands need with it. A bare repository has none.
    pub(crate) fn workdir(&self) -> crate::api::Api<crate::workdir::Workdir<'_>> {
        Ok(crate::workdir::Workdir {
            root: crate::edit::session_root(self)?,
            git: self.git.as_ref(),
            repo: Some(&self.repo),
            writing: &self.writing,
            oplog: Some(&self.oplog),
            nested: &self.nested,
        })
    }

    fn open(id: u32, path: &str, broker: Option<&Broker>, helper: Option<PathBuf>, cache_dir: Option<PathBuf>, emit: Emit) -> Result<Arc<Self>> {
        let started = Instant::now();
        let repo = gix::discover(path)?;
        let cache_file = cache_dir.filter(|_| !repo.is_shallow().unwrap_or(true)).map(|dir| cache_file(&dir, &repo));
        let known = Arc::new(cache_file.as_deref().and_then(Known::read).unwrap_or_default());
        let mut loader = Loader::new(repo.clone(), &HashSet::new(), known.clone())?;
        let mut done = false;
        while !done && loader.len() < FIRST_ROWS {
            done = loader.step(FIRST_ROWS)?;
        }
        let fingerprint = loader.fingerprint();
        let (history, layout) = loader.snapshot();
        let t = Instant::now();
        let view = View::unfiltered(history.len(), layout.clone());
        let layout_ms = history.timings.layout_ms + ms(t);
        // The screen shows the working folder. For a bare repository, the repository folder itself.
        let shown = repo.workdir().unwrap_or(repo.path()).to_owned();
        // The program invoked as the helper is the app itself. Kept off local git commands (hooks, filters) and
        // attached only to remote operations in `remote.rs`.
        let helper_envs = match (broker, helper.map_or_else(std::env::current_exe, Ok)) {
            (Some(b), Ok(exe)) => b.env(&exe),
            _ => Vec::new(),
        };
        let git = repo.workdir().map(Git::new);
        let oplog = OpLog::new(repo.path());
        let name = shown.file_name().map_or_else(|| shown.display().to_string(), |n| n.to_string_lossy().into_owned());
        let worktrees = ctxcairn_graph::worktrees::list(&repo);
        let linked = worktrees.iter().any(|w| w.current && !w.main);
        let main_wt = worktrees.into_iter().find(|w| w.main);
        let common = main_wt.as_ref().map_or_else(|| repo.common_dir().to_owned(), |w| w.git_dir.clone());
        let main = main_wt.as_ref().filter(|w| !w.bare).map(|w| w.path.clone());
        let repo_name = main_wt.map_or_else(|| name.clone(), |w| w.name());
        let snapshot = Snapshot {
            generation: 1,
            pack: Arc::new(Pack::new(history, layout)),
            loading: !done,
            view,
            filter: Filter::default(),
            layout_ms,
            filter_ms: 0.0,
            total_ms: ms(started),
        };
        let emit_slot = OnceLock::new();
        let _ = emit_slot.set(emit);
        let session = Arc::new_cyclic(|this| Self {
            id,
            path: shown,
            name,
            common,
            main,
            linked,
            repo_name,
            repo: repo.into_sync(),
            snapshot: RwLock::new(Arc::new(snapshot)),
            installing: Mutex::new(()),
            reload_seq: AtomicU64::new(0),
            hidden: Mutex::new(HashSet::new()),
            generation: AtomicU64::new(1),
            fingerprint: Mutex::new(fingerprint),
            known: Mutex::new(known),
            cache_file,
            loading: Mutex::new(None),
            this: this.clone(),
            open_file: Mutex::new(None),
            open_diff: Mutex::new(None),
            changes: Mutex::new(None),
            watcher: Mutex::new(None),
            worktrees_watched: AtomicBool::new(false),
            work_watcher: Mutex::new(None),
            work_plan: Arc::new(Mutex::new(Vec::new())),
            work_tops: Arc::new(Mutex::new(Vec::new())),
            nested: Default::default(),
            git,
            oplog,
            writing: Mutex::new(()),
            job: Mutex::new(None),
            broker: broker.cloned(),
            helper_envs,
            emit: emit_slot,
        });
        session.continue_load(loader, done);
        Ok(session)
    }

    /// Lets go of every folder this session watches, now rather than when the last reference to it goes: a folder
    /// about to be deleted can't be while watched on Windows.
    pub(crate) fn stop_watchers(&self) {
        *self.watcher.lock().unwrap_or_else(|e| e.into_inner()) = None;
        *self.work_watcher.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.nested.stop_watching();
        // As set_work_watch(false) does: a watcher started again must not take the old plan as already in place.
        self.work_plan.lock().unwrap_or_else(|e| e.into_inner()).clear();
        self.work_tops.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    pub fn snapshot(&self) -> Arc<Snapshot> {
        self.snapshot.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Changes hidden refs and the filter and builds a new snapshot. If the hidden set is unchanged, history isn't reread.
    pub fn set_view(&self, hidden: HashSet<String>, filter: Filter) -> Result<Arc<Snapshot>> {
        let reload = {
            let mut current = self.hidden.lock().unwrap_or_else(|e| e.into_inner());
            let changed = *current != hidden;
            *current = hidden;
            changed
        };
        self.rebuild(reload, Some(filter))
    }

    /// Checks whether the repository changed externally and builds a new snapshot if so.
    /// Only refs are read to find out; history is reread only if they changed.
    pub(crate) fn refresh_if_changed(&self) -> Result<Option<Arc<Snapshot>>> {
        let hidden = self.hidden.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let known = self.known.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let loader = Loader::new(self.repo.to_thread_local(), &hidden, known)?;
        let before = {
            let mut last = self.fingerprint.lock().unwrap_or_else(|e| e.into_inner());
            if *last == loader.fingerprint() {
                return Ok(None); // a change unrelated to the graph, such as only the index changing
            }
            std::mem::replace(&mut *last, loader.fingerprint())
        };
        self.reload_or_forget(loader, None, before).map(Some)
    }

    /// Reloads; if that fails, puts the previous fingerprint back, so the next check sees the change again instead of
    /// taking it as already shown.
    fn reload_or_forget(&self, loader: Loader, filter: Option<Filter>, before: u64) -> Result<Arc<Snapshot>> {
        let now = loader.fingerprint();
        let result = self.reload(loader, filter);
        if result.is_err() {
            let mut last = self.fingerprint.lock().unwrap_or_else(|e| e.into_inner());
            if *last == now {
                *last = before;
            }
        }
        result
    }

    fn rebuild(&self, reload: bool, filter: Option<Filter>) -> Result<Arc<Snapshot>> {
        if reload {
            let hidden = self.hidden.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let known = self.known.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let loader = Loader::new(self.repo.to_thread_local(), &hidden, known)?;
            let before = std::mem::replace(&mut *self.fingerprint.lock().unwrap_or_else(|e| e.into_inner()), loader.fingerprint());
            return self.reload_or_forget(loader, filter, before);
        }
        let started = Instant::now();
        let _installing = self.installing.lock().unwrap_or_else(|e| e.into_inner());
        let current = self.snapshot();
        Ok(self.install(current.pack.clone(), current.loading, filter, started))
    }

    /// Reads history again: for up to `RELOAD_BUDGET` here, the rest in the background.
    fn reload(&self, mut loader: Loader, filter: Option<Filter>) -> Result<Arc<Snapshot>> {
        let started = Instant::now();
        let seq = self.reload_seq.fetch_add(1, Ordering::SeqCst) + 1;
        // Stop the load still running, if any, before it swaps in a snapshot of the old refs.
        if let Some(old) = self.loading.lock().unwrap_or_else(|e| e.into_inner()).take() {
            old.store(true, Ordering::SeqCst);
        }
        let mut done = false;
        while !done && (loader.len() < FIRST_ROWS || started.elapsed() < RELOAD_BUDGET) {
            done = loader.step(STEP)?;
        }
        let (history, layout) = loader.snapshot();
        let snapshot = {
            let _installing = self.installing.lock().unwrap_or_else(|e| e.into_inner());
            if self.reload_seq.load(Ordering::SeqCst) != seq {
                // A later reload has begun; what it read is newer, and it installs and goes on loading itself.
                // A filter asked for here still applies, to whatever is shown; the later one keeps it.
                let current = self.snapshot();
                return Ok(match filter {
                    Some(filter) => self.install(current.pack.clone(), current.loading, Some(filter), started),
                    None => current,
                });
            }
            let snapshot = self.install(Arc::new(Pack::new(history, layout)), !done, filter, started);
            // Still under the lock: a later reload can't install in between and then have its load cancelled by
            // this older one. (The thread started here takes the lock only when it publishes, after this returns.)
            self.continue_load(loader, done);
            snapshot
        };
        Ok(snapshot)
    }

    /// Reads the rest of the history on a background thread. When done, keeps what it read for the next load.
    fn continue_load(&self, mut loader: Loader, done: bool) {
        if done && !worth_keeping(&loader) {
            // Nothing left to read and nothing worth keeping — no thread needed. A load an earlier reload started
            // meanwhile still has to stop, or it would publish its older history over this one.
            if let Some(old) = self.loading.lock().unwrap_or_else(|e| e.into_inner()).take() {
                old.store(true, Ordering::SeqCst);
            }
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        // Two reloads in a row each start one: the earlier must stop, not go on beside it.
        if let Some(old) = self.loading.lock().unwrap_or_else(|e| e.into_inner()).replace(cancel.clone()) {
            old.store(true, Ordering::SeqCst);
        }
        let weak = self.this.clone();
        let hidden_none = self.hidden.lock().unwrap_or_else(|e| e.into_inner()).is_empty();
        let cache_file = self.cache_file.clone();
        let run = move || {
            let started = Instant::now();
            let mut published = Instant::now();
            let mut interval = PUBLISH_FIRST;
            let mut done = done;
            while !done {
                if cancel.load(Ordering::SeqCst) {
                    return;
                }
                let failed = match loader.step(STEP) {
                    Ok(d) => {
                        done = d;
                        false
                    }
                    Err(e) => {
                        eprintln!("ctxcairn: reading history stopped: {e}");
                        true
                    }
                };
                if done || failed || published.elapsed() >= interval {
                    let Some(session) = weak.upgrade() else { return };
                    let (history, layout) = loader.snapshot();
                    let pack = Arc::new(Pack::new(history, layout));
                    // A failed load shows what it read and stops saying it is loading.
                    let Some(snapshot) = session.install_unless(&cancel, pack, !done && !failed, started) else { return };
                    session.notify(Event::RepoChanged { session: session.id, generation: snapshot.generation });
                    if failed {
                        return;
                    }
                    published = Instant::now();
                    interval = (interval * 3 / 2).min(PUBLISH_SLOWEST);
                }
            }
            if cancel.load(Ordering::SeqCst) || !worth_keeping(&loader) {
                return;
            }
            // Keep the commit data for the next load, and save it for the next run. Only a full history
            // (nothing hidden) is saved, so a saved file always covers every branch.
            let known = Arc::new(loader.known(hidden_none));
            if let Some(session) = weak.upgrade() {
                *session.known.lock().unwrap_or_else(|e| e.into_inner()) = known.clone();
            }
            if let (Some(file), true) = (cache_file, hidden_none)
                && let Err(e) = known.write(&file)
            {
                eprintln!("ctxcairn: could not save commit data to {}: {e}", file.display());
            }
        };
        std::thread::spawn(run);
    }

    /// Swaps in a snapshot of `pack` unless `cancel` was set, keeping the current filter.
    fn install_unless(&self, cancel: &AtomicBool, pack: Arc<Pack>, loading: bool, started: Instant) -> Option<Arc<Snapshot>> {
        let _installing = self.installing.lock().unwrap_or_else(|e| e.into_inner());
        if cancel.load(Ordering::SeqCst) {
            return None;
        }
        Some(self.install(pack, loading, None, started))
    }

    /// Builds the view and swaps the snapshot in. The caller holds `installing`.
    fn install(&self, pack: Arc<Pack>, loading: bool, filter: Option<Filter>, started: Instant) -> Arc<Snapshot> {
        let current = self.snapshot();
        let filter = filter.unwrap_or_else(|| current.filter.clone());
        if !Arc::ptr_eq(&current.pack, &pack) {
            // Hand on the text index of the pack being replaced, so search and filters don't reread every commit.
            let seed = if current.pack.texts.get().is_some() {
                Some(current.pack.clone())
            } else {
                current.pack.seed.lock().unwrap_or_else(|e| e.into_inner()).clone()
            };
            *pack.seed.lock().unwrap_or_else(|e| e.into_inner()) = seed;
        }
        let t = Instant::now();
        let (view, filter_ms, layout_ms) = if filter.is_empty() {
            (View::unfiltered(pack.history.len(), pack.layout.clone()), 0.0, pack.history.timings.layout_ms + ms(t))
        } else {
            let keep = self.keep(&pack, &filter);
            let filter_ms = ms(t);
            let t = Instant::now();
            (View::filtered(&pack.history, &keep), filter_ms, ms(t))
        };
        let snapshot = Arc::new(Snapshot {
            generation: self.generation.fetch_add(1, Ordering::SeqCst) + 1,
            pack,
            loading,
            view,
            filter,
            layout_ms,
            filter_ms,
            total_ms: ms(started),
        });
        *self.snapshot.write().unwrap_or_else(|e| e.into_inner()) = snapshot.clone();
        snapshot
    }

    pub fn texts<'a>(&self, pack: &'a Pack) -> &'a Texts {
        pack.texts.get_or_init(|| {
            let seed = pack.seed.lock().unwrap_or_else(|e| e.into_inner()).take();
            let seed = seed.as_ref().and_then(|p| Some((&p.history, p.texts.get()?)));
            Texts::build(&self.repo, &pack.history, seed)
        })
    }

    fn keep(&self, pack: &Pack, filter: &Filter) -> Vec<bool> {
        let query = crate::query::Query::parse(&filter.text, filter.offset);
        // No index is built without a text condition — filtering by date, id, or merges needs none.
        let texts = query.needs_texts().then(|| self.texts(pack));
        let history = &pack.history;
        (0..history.len())
            .map(|i| {
                let time = history.time[i];
                filter.since.is_none_or(|s| time >= s) && filter.until.is_none_or(|u| time <= u) && query.matches(history, texts, i)
            })
            .collect()
    }

    /// Watches `.git`. Changes are batched and reread once — frequent refreshes mean slowness.
    ///
    /// Other worktrees' git folders (`<common>/worktrees/<id>/`) are watched too, but only the worktrees coming and
    /// going and three files in each matter here: `HEAD`, `locked` (lock and unlock), and `gitdir` (where the worktree
    /// is; `git worktree repair` rewrites it). Their index changes often and has nothing to do with this session.
    fn watch(self: &Arc<Self>, emit: Emit) {
        let repo = self.repo.to_thread_local();
        // gix leaves `<common>/worktrees/<id>/../..` in a linked worktree's common folder. Cleaned the same way as the
        // worktree list's paths, each folder has one spelling: its own git folder is then told apart from the others.
        let common_dir = ctxcairn_graph::worktrees::absolute(&repo.current_dir().join(repo.common_dir()));
        let own_dir = ctxcairn_graph::worktrees::absolute(&repo.current_dir().join(repo.git_dir()));
        let worktrees_dir = common_dir.join("worktrees");

        let (tx, rx) = mpsc::channel::<Change>();
        // Events name paths as watched (Linux) or fully resolved (macOS: `/tmp` is `/private/tmp`, linked folders).
        // Each folder is compared in both spellings; the resolved one is used only when it differs.
        let both = |p: PathBuf| {
            let real = crate::edit::real(&p);
            let real = (real != p).then_some(real);
            (p, real)
        };
        let others = both(worktrees_dir.clone());
        // A linked worktree's own git folder sits among the others but is this session's.
        let own = (own_dir != common_dir).then(|| both(own_dir.clone()));
        let objects = both(common_dir.join("objects"));
        let under = |p: &Path, (a, b): &(PathBuf, Option<PathBuf>)| p.starts_with(a) || b.as_ref().is_some_and(|b| p.starts_with(b));
        let rest_of = |p: &Path, (a, b): &(PathBuf, Option<PathBuf>)| {
            p.strip_prefix(a).ok().or_else(|| b.as_ref().and_then(|b| p.strip_prefix(b).ok())).map(|r| r.components().count())
        };
        let handler = move |event: notify::Result<notify::Event>| {
            let Ok(event) = event else { return };
            // Reads are not changes. Checking refs after an event opens them, which would otherwise set off another check.
            if is_read(&event.kind) {
                return;
            }
            let touched = is_touch(&event.kind);
            for p in &event.paths {
                // A folder touched by what happened inside it: whatever is watched in there is reported by itself.
                if touched && p.is_dir() {
                    continue;
                }
                let s = p.to_string_lossy();
                // Lock files and the object store are unrelated to the graph and noisy. Only the store itself: a branch or
                // remote can be named `objects` too (`refs/heads/objects/…`).
                if s.ends_with(".lock") || under(p, &objects) {
                    continue;
                }
                let change = if rest_of(p, &others) == Some(0) {
                    // The folder holding linked worktrees appeared or went away.
                    Change::Worktrees
                } else if under(p, &others) && !own.as_ref().is_some_and(|own| under(p, own)) {
                    match rest_of(p, &others) {
                        // A worktree was added or removed.
                        Some(1) => Change::Worktrees,
                        // Another worktree's `HEAD`, lock, or location — not `logs/HEAD` or anything deeper.
                        Some(2) if p.file_name().is_some_and(|n| n == "HEAD" || n == "locked" || n == "gitdir") => Change::Worktrees,
                        _ => continue,
                    }
                } else {
                    Change::Repo
                };
                let _ = tx.send(change);
            }
        };
        let Ok(mut watcher) = notify::recommended_watcher(handler) else { return };
        let _ = watcher.watch(&common_dir, notify::RecursiveMode::NonRecursive);
        let _ = watcher.watch(&common_dir.join("refs"), notify::RecursiveMode::Recursive);
        // A linked worktree keeps its own HEAD and index in `<common>/worktrees/<id>/`, apart from the shared refs.
        if own_dir != common_dir {
            let _ = watcher.watch(&own_dir, notify::RecursiveMode::NonRecursive);
        }
        *self.watcher.lock().unwrap_or_else(|e| e.into_inner()) = Some(watcher);
        self.watch_worktrees(&worktrees_dir);

        let weak: Weak<Self> = Arc::downgrade(self);
        std::thread::spawn(move || {
            // When the session closes and the watcher is dropped, the channel disconnects and the thread ends.
            while let Ok(first) = rx.recv() {
                std::thread::sleep(Duration::from_millis(250));
                let (mut repo, mut worktrees) = (first == Change::Repo, first == Change::Worktrees);
                while let Ok(next) = rx.try_recv() {
                    repo |= next == Change::Repo;
                    worktrees |= next == Change::Worktrees;
                }
                let Some(session) = weak.upgrade() else { break };
                if worktrees {
                    // The folder may have just been created by the first `git worktree add`.
                    session.watch_worktrees(&worktrees_dir);
                    // A worktree inside the working folder may have come or gone.
                    session.nested.clear();
                    session.replan_work_watch();
                    emit(Event::NestedChanged { session: session.id });
                }
                // Other worktrees' `HEAD`s are walked by the graph too, so either kind can change it.
                if let Ok(Some(snapshot)) = session.refresh_if_changed() {
                    emit(Event::RepoChanged { session: session.id, generation: snapshot.generation });
                }
                if repo {
                    // Even a change unrelated to the graph (index) may have changed the working-folder status.
                    emit(Event::WorkChanged { session: session.id });
                }
                if worktrees {
                    emit(Event::WorktreesChanged { session: session.id });
                }
            }
        });
    }

    /// Adds the watch on `<common>/worktrees` once the folder exists, and forgets it when the folder goes away.
    ///
    /// git deletes the folder with the last linked worktree, which ends the watch on it. Without forgetting, the
    /// folder made again by the next `git worktree add` would never be watched.
    fn watch_worktrees(&self, dir: &std::path::Path) {
        let watched = self.worktrees_watched.load(Ordering::SeqCst);
        if !dir.is_dir() {
            if watched {
                let mut slot = self.watcher.lock().unwrap_or_else(|e| e.into_inner());
                // The backend may have dropped the watch with the folder already, so failing here is expected.
                if let Some(watcher) = slot.as_mut() {
                    let _ = watcher.unwatch(dir);
                }
                self.worktrees_watched.store(false, Ordering::SeqCst);
            }
            return;
        }
        if watched {
            return;
        }
        let mut slot = self.watcher.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(watcher) = slot.as_mut()
            && watcher.watch(dir, notify::RecursiveMode::Recursive).is_ok()
        {
            self.worktrees_watched.store(true, Ordering::SeqCst);
        }
    }
}

/// What the working-folder watcher saw.
#[derive(Clone, Copy, PartialEq, Eq)]
enum WorkSignal {
    Changed,
    /// A folder came or went where only the folder itself is watched.
    Replan,
    /// A repository inside came or went: find them again, then replan.
    Repos,
}

/// Which folders the working-folder watcher watches, and whether each with everything inside it.
///
/// Normally that's the working folder alone, with everything inside. Repositories inside it (other worktrees,
/// submodules, repositories of their own) are left out entirely: filtering their events isn't enough, since a recursive
/// watch on Linux adds an inotify watch for every folder below it, and each brings its own build output and
/// dependencies. So a folder that holds one somewhere below is watched by itself, and its other subfolders are planned
/// the same way.
pub(crate) fn work_watch_plan(root: &std::path::Path, nested: &[PathBuf]) -> Vec<(PathBuf, bool)> {
    fn walk(dir: &std::path::Path, nested: &[PathBuf], out: &mut Vec<(PathBuf, bool)>) {
        if nested.iter().any(|n| n == dir) {
            return;
        }
        if !nested.iter().any(|n| n.starts_with(dir)) {
            out.push((dir.to_owned(), true));
            return;
        }
        out.push((dir.to_owned(), false));
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        let mut subdirs: Vec<PathBuf> = entries
            .flatten()
            // Links aren't followed (they could loop), and `.git` is the repository watcher's.
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()) && !e.file_name().eq_ignore_ascii_case(".git"))
            .map(|e| e.path())
            .collect();
        subdirs.sort();
        for sub in subdirs {
            walk(&sub, nested, out);
        }
    }
    let mut out = Vec::new();
    walk(root, nested, &mut out);
    out
}

/// The folder, relative to the working folder and `/`-separated (`""` for the top), whose listing a file or folder at
/// `path` appears in. None for the working folder itself, anything outside it, and anything inside a `.git`.
/// The explorer path of a folder that appeared, went away, or was renamed. Its own listing must be read fresh too: when a
/// folder is removed and made again under the same name (rebuilt output, a branch switch), files made in it right away
/// can come before the new folder is watched, and the explorer would keep showing what it listed before.
pub(crate) fn folder_itself(root: &std::path::Path, path: &std::path::Path, kind: &notify::EventKind) -> Option<String> {
    use notify::event::{CreateKind, ModifyKind, RemoveKind};
    let folder = matches!(
        kind,
        notify::EventKind::Create(CreateKind::Folder) | notify::EventKind::Remove(RemoveKind::Folder) | notify::EventKind::Modify(ModifyKind::Name(_))
    ) || path.is_dir();
    if !folder {
        return None;
    }
    let rel = path.strip_prefix(root).ok()?;
    let parts: Vec<_> = rel.components().map(|c| c.as_os_str().to_string_lossy()).collect();
    if parts.is_empty() || parts.iter().any(|p| p.eq_ignore_ascii_case(".git")) {
        return None;
    }
    Some(parts.join("/"))
}

pub(crate) fn listed_in(root: &std::path::Path, path: &std::path::Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let parts: Vec<_> = rel.components().map(|c| c.as_os_str().to_string_lossy()).collect();
    if parts.is_empty() || parts.iter().any(|p| p.eq_ignore_ascii_case(".git")) {
        return None;
    }
    Some(parts[..parts.len() - 1].join("/"))
}

/// What a repository-watcher event touched.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Change {
    /// This worktree's git folder or the shared refs.
    Repo,
    /// Another worktree's `HEAD`, lock, or location, or the set of worktrees.
    Worktrees,
}

impl Session {
    /// Starts or stops watching working-folder file changes.
    ///
    /// Not creating load comes first.
    /// - No periodic scanning. Only OS change notifications are used (no notifications, no work)
    /// - Bursts of notifications are batched into one (150 ms), with a minimum interval between checks
    /// - The UI is notified only when the status actually changed
    /// - If notifications keep coming with no change (ignored files like build output), the check interval grows up to 4 s
    ///
    /// Files and folders coming, going, or being renamed are reported on their own as `FilesChanged`, with the folders
    /// they are in, after a short batch (100 ms). That needs no `git status`, and it covers what the status never shows:
    /// empty folders and ignored files. The explorer rereads just those folders.
    pub(crate) fn set_work_watch(self: &Arc<Self>, enabled: bool, emit: Emit) {
        let mut slot = self.work_watcher.lock().unwrap_or_else(|e| e.into_inner());
        if !enabled {
            // Dropping the watcher disconnects the channel and ends the thread.
            *slot = None;
            self.work_plan.lock().unwrap_or_else(|e| e.into_inner()).clear();
            self.work_tops.lock().unwrap_or_else(|e| e.into_inner()).clear();
            return;
        }
        if slot.is_some() {
            return;
        }
        let Some(git) = self.git.clone() else { return };
        let (tx, rx) = mpsc::channel::<WorkSignal>();
        let (dir_tx, dir_rx) = mpsc::channel::<String>();
        let plan = self.work_plan.clone();
        let tops = self.work_tops.clone();
        // The spelling the watches are made with, so event paths can be made relative to it.
        let root = crate::edit::real(git.workdir());
        let handler = move |event: notify::Result<notify::Event>| {
            let Ok(event) = event else { return };
            // Reads are not changes. The app reading a file to show it, and `git status` reading the tree, would otherwise
            // each set off another status check.
            if is_read(&event.kind) {
                return;
            }
            // A `.git` coming or going below the top: a repository inside was made (`git init`, a clone) or removed. The
            // list of them is found again, the watch replanned, and the folder holding it reread for its badge.
            let made_or_gone = matches!(
                event.kind,
                notify::EventKind::Create(_)
                    | notify::EventKind::Remove(_)
                    | notify::EventKind::Modify(notify::event::ModifyKind::Name(_))
            );
            // A repository moved in shows only as its folder arriving: renamed in, or, moved from outside on Windows
            // and macOS, created.
            let moved_in = |p: &std::path::Path| {
                matches!(event.kind, notify::EventKind::Create(_) | notify::EventKind::Modify(notify::event::ModifyKind::Name(_))) && p.join(".git").exists()
            };
            let repo_dirs: Vec<&std::path::Path> = event
                .paths
                .iter()
                .filter(|_| made_or_gone)
                .filter_map(|p| if p.file_name().is_some_and(|n| n.eq_ignore_ascii_case(".git")) { p.parent() } else { moved_in(p).then_some(p.as_path()) })
                .filter(|dir| *dir != root && !dir.components().any(|c| c.as_os_str().eq_ignore_ascii_case(".git")))
                .collect();
            if !repo_dirs.is_empty() {
                for dir in repo_dirs.iter().filter_map(|d| listed_in(&root, d)) {
                    let _ = dir_tx.send(dir);
                }
                let _ = tx.send(WorkSignal::Repos);
                return;
            }
            // Changes inside `.git` are handled separately by the repository watcher.
            let outside_git = event.paths.iter().any(|p| !p.components().any(|c| c.as_os_str().eq_ignore_ascii_case(".git")));
            if !outside_git {
                return;
            }
            // The rest of what happens in a repository inside, at its top, is that repository's (its `.git` was seen above).
            {
                let tops = tops.lock().unwrap_or_else(|e| e.into_inner());
                if !tops.is_empty() && event.paths.iter().all(|p| p.parent().is_some_and(|d| tops.iter().any(|t| t == d))) {
                    return;
                }
            }
            // A folder touched by what happened inside it: whatever is watched in there is reported by itself, and a
            // nested worktree left out of the watch must stay out.
            if is_touch(&event.kind) && event.paths.iter().all(|p| p.is_dir()) {
                return;
            }
            // A folder appearing, going away, or being renamed where only the folder itself is watched (not what's
            // inside it) needs the plan redone: it may be a new folder to watch, or a worktree coming or going. A rename
            // or move arrives as `Modify(Name)`, with the old name, the new name, or both.
            let comes_or_goes = matches!(
                event.kind,
                notify::EventKind::Create(_)
                    | notify::EventKind::Remove(_)
                    | notify::EventKind::Modify(notify::event::ModifyKind::Name(_))
            );
            let replan = comes_or_goes && {
                let plan = plan.lock().unwrap_or_else(|e| e.into_inner());
                event.paths.iter().any(|p| plan.iter().any(|(dir, recursive)| !recursive && p.parent() == Some(dir.as_path())))
            };
            if comes_or_goes {
                for dir in event.paths.iter().filter_map(|p| listed_in(&root, p)) {
                    let _ = dir_tx.send(dir);
                }
                for dir in event.paths.iter().filter_map(|p| folder_itself(&root, p, &event.kind)) {
                    let _ = dir_tx.send(dir);
                }
            }
            let _ = tx.send(if replan { WorkSignal::Replan } else { WorkSignal::Changed });
        };
        let Ok(watcher) = notify::recommended_watcher(handler) else { return };
        *slot = Some(watcher);
        drop(slot);
        if !self.replan_work_watch() {
            // Not even the working folder could be watched; clear saved plans so a later enable starts fresh.
            *self.work_watcher.lock().unwrap_or_else(|e| e.into_inner()) = None;
            self.work_plan.lock().unwrap_or_else(|e| e.into_inner()).clear();
            self.work_tops.lock().unwrap_or_else(|e| e.into_inner()).clear();
            return;
        }

        let weak: Weak<Self> = Arc::downgrade(self);
        let files_emit = emit.clone();
        let files_weak = weak.clone();
        // Ends when the watcher, and the handler holding the sender with it, is dropped.
        std::thread::spawn(move || {
            const QUIET: Duration = Duration::from_millis(100);
            while let Ok(first) = dir_rx.recv() {
                std::thread::sleep(QUIET);
                let mut dirs = std::collections::BTreeSet::from([first]);
                dirs.extend(dir_rx.try_iter());
                let Some(session) = files_weak.upgrade() else { break };
                if !session.work_watch_enabled() {
                    break;
                }
                files_emit(Event::FilesChanged { session: session.id, dirs: dirs.into_iter().collect() });
            }
        });
        std::thread::spawn(move || {
            const QUIET: Duration = Duration::from_millis(150);
            const BASE: Duration = Duration::from_millis(500);
            const SLOWEST: Duration = Duration::from_secs(4);
            let mut interval = BASE;
            let mut last = work_fingerprint(&git).unwrap_or(0);
            let mut checked = Instant::now();
            while let Ok(first) = rx.recv() {
                std::thread::sleep(QUIET);
                let wait = interval.saturating_sub(checked.elapsed());
                if !wait.is_zero() {
                    std::thread::sleep(wait);
                }
                let mut replan = first == WorkSignal::Replan;
                let mut repos = first == WorkSignal::Repos;
                while let Ok(next) = rx.try_recv() {
                    replan |= next == WorkSignal::Replan;
                    repos |= next == WorkSignal::Repos;
                }
                let Some(session) = weak.upgrade() else { break };
                // If it was turned off in the meantime, don't check.
                if session.work_watcher.lock().unwrap_or_else(|e| e.into_inner()).is_none() {
                    break;
                }
                // A folder coming or going next to a repository inside may be that repository moving or going away.
                if replan || repos {
                    let before = session.nested.take();
                    session.replan_work_watch();
                    let after = session.workdir().ok().map(|w| crate::nested::list(&w));
                    if repos || (before.is_some() && before != after) {
                        emit(Event::NestedChanged { session: session.id });
                    }
                }
                // A status that couldn't be read this time (index locked by another git) says nothing: compare next time.
                let Some(now) = work_fingerprint(&git) else {
                    checked = Instant::now();
                    continue;
                };
                checked = Instant::now();
                if now == last {
                    interval = (interval * 2).min(SLOWEST);
                } else {
                    last = now;
                    interval = BASE;
                    emit(Event::WorkChanged { session: session.id });
                }
            }
        });
    }

    /// Points the working-folder watcher at the folders `work_watch_plan` picks, if it is on. Returns false when the
    /// working folder itself can't be watched.
    pub(crate) fn replan_work_watch(&self) -> bool {
        let mut slot = self.work_watcher.lock().unwrap_or_else(|e| e.into_inner());
        let (Some(watcher), Some(git)) = (slot.as_mut(), self.git.as_ref()) else { return true };
        // The same spelling as the nested repositories', so the plan can tell which folders hold them.
        let root = crate::edit::real(git.workdir());
        // Found before any watch is made: watching the whole folder first and taking repositories out after would
        // spend (on Linux) an inotify watch on every folder inside them, only to give them back.
        let nested = self.workdir().map(|w| crate::nested::real_paths(&w)).unwrap_or_default();
        let next = work_watch_plan(&root, &nested);
        // The plan lock is never held while (un)watching: the event handler takes it on notify's thread, which
        // `watch` itself may be waiting on.
        let old = self.work_plan.lock().unwrap_or_else(|e| e.into_inner()).clone();
        // Each repository inside is left out of the plan, its top folder too; that folder is watched by itself, so its
        // `.git` going away (`rm -rf sub/.git`) is seen and the folder joins the plan again.
        let next_tops: Vec<PathBuf> = nested.iter().filter(|n| **n != root && n.starts_with(&root)).cloned().collect();
        let old_tops = self.work_tops.lock().unwrap_or_else(|e| e.into_inner()).clone();
        // Unwatch everything being removed first (both plan entries and old nested tops), before adding new watches:
        // a folder whose `.git` just went away leaves `old_tops` and joins `next` in the same replan, so unwatching
        // `old_tops` afterward would tear down the watch `next` just registered.
        for entry in old.iter().filter(|e| !next.contains(e)) {
            let _ = watcher.unwatch(&entry.0);
        }
        for top in old_tops.iter().filter(|t| !next_tops.contains(t)) {
            let _ = watcher.unwatch(top);
        }
        // The root was watched already if it is kept as it was (always, when the plan is the same).
        let mut root_ok = old == next || old.iter().any(|e| e.0 == root && next.contains(e));
        for (dir, recursive) in next.iter().filter(|e| !old.contains(e)) {
            let mode = if *recursive { notify::RecursiveMode::Recursive } else { notify::RecursiveMode::NonRecursive };
            let ok = watcher.watch(dir, mode).is_ok();
            root_ok |= ok && *dir == root;
        }
        let mut kept = Vec::new();
        for top in next_tops {
            if old_tops.contains(&top) || watcher.watch(&top, notify::RecursiveMode::NonRecursive).is_ok() {
                kept.push(top);
            }
        }
        *self.work_plan.lock().unwrap_or_else(|e| e.into_inner()) = next;
        *self.work_tops.lock().unwrap_or_else(|e| e.into_inner()) = kept;
        root_ok
    }

    /// Sends an event to the UI.
    pub(crate) fn notify(&self, event: Event) {
        if let Some(emit) = self.emit.get() {
            emit(event);
        }
    }

    pub(crate) fn work_watch_enabled(&self) -> bool {
        self.work_watcher.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    }
}

/// Same value while the working-folder status is unchanged. The size and modification time of changed files are added
/// to the `git status` output — editing an already "modified" file again leaves the output the same but changes the diff.
fn work_fingerprint(git: &Git) -> Option<u64> {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let status = ctxcairn_write::status::read(git).ok()?;
    for entry in status.staged.iter().chain(&status.unstaged).chain(&status.untracked).chain(&status.conflicted).take(500) {
        // A submodule's flags change with commits and edits inside it, which its folder's size and time don't show.
        (&entry.path, entry.code, &entry.submodule).hash(&mut hasher);
        if let Ok(meta) = std::fs::metadata(git.workdir().join(&entry.path)) {
            (meta.len(), meta.modified().ok()).hash(&mut hasher);
        }
    }
    (status.staged.len(), status.unstaged.len(), status.untracked.len(), status.conflicted.len(), &status.head, &status.branch).hash(&mut hasher);
    Some(hasher.finish())
}

/// An event for opening or reading a file, which changes nothing. Closing a file opened for writing does count.
pub(crate) fn is_read(kind: &notify::EventKind) -> bool {
    use notify::event::{AccessKind, AccessMode};
    matches!(kind, notify::EventKind::Access(access) if !matches!(access, AccessKind::Close(AccessMode::Write)))
}

/// An event for a file or folder being written or having its details changed, but not coming, going, or renamed.
///
/// On a folder this only means something inside it changed: Windows reports a folder as modified when what's inside it
/// changes, even under a watch that leaves out what's inside.
pub(crate) fn is_touch(kind: &notify::EventKind) -> bool {
    matches!(kind, notify::EventKind::Modify(m) if !matches!(m, notify::event::ModifyKind::Name(_)))
}

/// Whether a finished load read enough commits from objects that keeping its commit data pays off. A small
/// history reads quickly anyway, and one with a commit-graph file (or mostly known already) reads few objects.
fn worth_keeping(loader: &Loader) -> bool {
    loader.len() >= KNOWN_MIN && loader.decoded() >= (loader.len() / 100).max(1000)
}

/// The cache file for a repository: named by a hash of its git folder's path, inside the app's cache folder.
fn cache_file(dir: &std::path::Path, repo: &gix::Repository) -> PathBuf {
    let path = repo.common_dir().canonicalize().unwrap_or_else(|_| repo.common_dir().to_owned());
    // FNV-1a: the name must stay the same across runs and Rust versions, which `DefaultHasher` doesn't promise.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in path.as_os_str().as_encoded_bytes() {
        h = (h ^ *b as u64).wrapping_mul(0x0100_0000_01b3);
    }
    dir.join(format!("{h:016x}.commits"))
}

fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1000.0
}

/// Open sessions. The app shell and the dev bridge each hold one.
pub struct Manager {
    sessions: RwLock<HashMap<u32, Arc<Session>>>,
    /// Folders open in folder mode. They share ids, the recently-used order, and the limit with `sessions`.
    folders: RwLock<HashMap<u32, Arc<FolderSession>>>,
    next: AtomicU32,
    emit: Emit,
    pub broker: Option<Broker>,
    helper: Mutex<Option<PathBuf>>,
    cache_dir: Mutex<Option<PathBuf>>,
    /// Where unsaved edits are kept between runs (`drafts`). None: they aren't kept.
    draft_dir: Mutex<Option<PathBuf>>,
    /// Most-recently-used order (last is most recent). When sessions exceed the limit, they are evicted from the front.
    recent: Mutex<Vec<u32>>,
    /// One open at a time: two opens of the same folder (a double click) would otherwise both miss the other's
    /// session and make two.
    opening: Mutex<()>,
    /// The clone currently running.
    pub(crate) clone_job: Mutex<Option<ctxcairn_write::Cancel>>,
}

/// Number of sessions kept open. Kept so switching repositories doesn't reread, but capped so memory isn't used without bound.
/// A session uses memory proportional to commit count (tens of MB for 50k commits).
pub const MAX_SESSIONS: usize = 6;

impl Manager {
    /// `emit` is called when the core has something to tell the UI (from watcher threads).
    pub fn new(emit: impl Fn(Event) + Send + Sync + 'static) -> Self {
        let emit: Emit = Arc::new(emit);
        let forward = emit.clone();
        // Even if the broker can't start (an environment where ports can't be opened), the app still launches. Only the password dialog is missing.
        let broker = Broker::start(move |prompt| {
            forward(Event::AuthPrompt {
                id: prompt.id,
                kind: prompt.kind.name().to_owned(),
                text: ctxcairn_write::redact(&prompt.text),
                target: prompt.target,
                user: prompt.user,
            });
        })
        .ok();
        Self {
            sessions: RwLock::new(HashMap::new()),
            folders: RwLock::new(HashMap::new()),
            next: AtomicU32::new(1),
            emit,
            broker,
            helper: Mutex::new(None),
            cache_dir: Mutex::new(None),
            draft_dir: Mutex::new(None),
            recent: Mutex::new(Vec::new()),
            opening: Mutex::new(()),
            clone_job: Mutex::new(None),
        }
    }

    /// Opens a repository. **If it is already open, that session is returned as is** — switching repositories doesn't
    /// reread history, and hidden refs and filters persist. External changes made in the meantime are caught up here.
    ///
    /// A folder that is no repository and lies in none opens in folder mode instead, and so does any folder when
    /// `as_folder` is set. Only a missing repository leads there: one that can't be opened is reported, never quietly
    /// shown as a plain folder. The second value is the folder asked for, relative to the repository's working folder,
    /// when a repository above it opened instead.
    pub fn open_any(&self, path: &str, as_folder: bool) -> Result<(Opened, Option<String>)> {
        let dir = std::path::Path::new(path);
        if !dir.is_dir() {
            return Err(format!("{path}: no such folder").into());
        }
        if as_folder || crate::folder::no_repository(dir) {
            return Ok((Opened::Folder(self.open_folder(dir)), None));
        }
        let session = self.open(path)?;
        // `git init` ran outside: the folder's session gives way to the repository's.
        for folder in self.find_folders(&session.path) {
            self.close(folder.id);
        }
        let asked = crate::edit::real(dir);
        let root = crate::edit::real(&session.path);
        let from = asked
            .strip_prefix(&root)
            .ok()
            .filter(|rel| !rel.as_os_str().is_empty())
            .map(|rel| rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/"));
        Ok((Opened::Repo(session), from))
    }

    fn open_folder(&self, dir: &std::path::Path) -> Arc<FolderSession> {
        let _opening = self.opening.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(folder) = self.find_folders(dir).into_iter().next() {
            self.touch(folder.id);
            return folder;
        }
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let folder = Arc::new(FolderSession::new(id, dir.to_owned()));
        self.folders.write().unwrap_or_else(|e| e.into_inner()).insert(id, folder.clone());
        self.touch(id);
        folder
    }

    /// The folder sessions showing this folder, compared with links resolved.
    pub(crate) fn find_folders(&self, path: &std::path::Path) -> Vec<Arc<FolderSession>> {
        let path = crate::edit::real(path);
        self.folders.read().unwrap_or_else(|e| e.into_inner()).values().filter(|f| crate::edit::real(&f.path) == path).cloned().collect()
    }

    pub(crate) fn get_folder(&self, id: u32) -> Option<Arc<FolderSession>> {
        self.folders.read().unwrap_or_else(|e| e.into_inner()).get(&id).cloned()
    }

    pub fn open(&self, path: &str) -> Result<Arc<Session>> {
        let _opening = self.opening.lock().unwrap_or_else(|e| e.into_inner());
        // Repositories are compared by working folder. A subfolder counts as the same repository, and so does the same
        // folder reached through a link: one folder never gets two sessions.
        let shown = gix::discover(path).map(|repo| repo.workdir().unwrap_or(repo.path()).to_owned()).ok();
        let cached = shown.and_then(|shown| self.find(&shown).into_iter().next());
        if let Some(session) = cached {
            let _ = session.refresh_if_changed();
            self.touch(session.id);
            return Ok(session);
        }
        let helper = self.helper.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let cache_dir = self.cache_dir.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let session = Session::open(id, path, self.broker.as_ref(), helper, cache_dir, self.emit.clone())?;
        session.watch(self.emit.clone());
        self.sessions.write().unwrap_or_else(|e| e.into_inner()).insert(session.id, session.clone());
        self.touch(session.id);
        Ok(session)
    }

    /// Moves the session just used to the end and, past the limit, evicts the least recently used one.
    fn touch(&self, id: u32) {
        let mut evicted = Vec::new();
        {
            let mut recent = self.recent.lock().unwrap_or_else(|e| e.into_inner());
            recent.retain(|x| *x != id);
            recent.push(id);
            while recent.len() > MAX_SESSIONS {
                // Switching between one repository's worktrees mustn't push other repositories out, so a linked worktree's
                // session whose repository has another session open goes first. Otherwise the least recently used one.
                let at = {
                    let sessions = self.sessions.read().unwrap_or_else(|e| e.into_inner());
                    let shared = |s: &Session| sessions.values().any(|o| o.id != s.id && o.common == s.common);
                    recent[..recent.len() - 1]
                        .iter()
                        .position(|id| sessions.get(id).is_some_and(|s| s.linked && shared(s)))
                        .unwrap_or(0)
                };
                let busy = |id: &u32| self.get(*id).is_some_and(|s| s.job.lock().unwrap_or_else(|e| e.into_inner()).is_some());
                // Sessions with a remote operation running are not evicted: the next idle one goes instead. If all are busy,
                // checked again on the next overflow.
                let at = if busy(&recent[at]) {
                    match recent[..recent.len() - 1].iter().position(|id| !busy(id)) {
                        Some(free) => free,
                        None => break,
                    }
                } else {
                    at
                };
                let old = recent.remove(at);
                evicted.push((
                    self.sessions.write().unwrap_or_else(|e| e.into_inner()).remove(&old),
                    self.folders.write().unwrap_or_else(|e| e.into_inner()).remove(&old),
                ));
            }
        }
        // Dropped after releasing `recent` and the session maps: dropping a session stops its watchers and may wait on their threads.
        let closed_paths: Vec<PathBuf> = evicted
            .iter()
            .filter_map(|(session, _)| {
                let s = session.as_ref()?;
                crate::browse::cancel_reads(s);
                Some(s.path.clone())
            })
            .collect();
        drop(evicted);
        for path in closed_paths {
            crate::browse::closed(self, &path);
        }
    }

    /// Paths of open repositories. Most recently used last.
    pub fn open_paths(&self) -> Vec<String> {
        let recent = self.recent.lock().unwrap_or_else(|e| e.into_inner()).clone();
        recent
            .iter()
            .filter_map(|id| self.get(*id).map(|s| s.path.clone()).or_else(|| self.get_folder(*id).map(|f| f.path.clone())))
            .map(|p| p.to_string_lossy().into_owned())
            .collect()
    }

    pub(crate) fn emit(&self, event: Event) {
        (self.emit)(event);
    }

    pub(crate) fn helper_or(&self, fallback: PathBuf) -> PathBuf {
        self.helper.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or(fallback)
    }

    /// Sets the helper program git calls when asking for a password. Defaults to the app itself.
    /// Applies to repositories opened afterwards.
    pub fn set_askpass_helper(&self, program: PathBuf) {
        *self.helper.lock().unwrap_or_else(|e| e.into_inner()) = Some(program);
    }

    /// Sets the folder where commit data of large repositories is cached between runs, so reopening one
    /// doesn't read every commit again. Nothing is ever written inside a repository. Applies to repositories opened afterwards.
    /// Where the app keeps what it can make again (graph caches, browsing copies). None until the app says.
    pub(crate) fn cache_dir(&self) -> Option<PathBuf> {
        self.cache_dir.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn set_cache_dir(&self, dir: PathBuf) {
        *self.cache_dir.lock().unwrap_or_else(|e| e.into_inner()) = Some(dir);
    }

    /// Sets the folder where unsaved edits are kept between runs, outside every repository (see `drafts`).
    pub fn set_draft_dir(&self, dir: PathBuf) {
        *self.draft_dir.lock().unwrap_or_else(|e| e.into_inner()) = Some(dir);
    }

    pub(crate) fn draft_dir(&self) -> Option<PathBuf> {
        self.draft_dir.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn get(&self, id: u32) -> Option<Arc<Session>> {
        self.sessions.read().unwrap_or_else(|e| e.into_inner()).get(&id).cloned()
    }

    /// Watches the open files inside repositories within this session's folder (see `nested::watch_open_files`).
    pub(crate) fn watch_open_files(&self, id: u32, paths: &[String]) -> crate::api::Api<()> {
        self.with_workdir(id, |w| crate::nested::watch_open_files(w, id, paths, self.emit.clone()))
    }

    /// Watches what repositories within this session's folder show (see `nested::watch_heads`).
    pub(crate) fn watch_nested_heads(&self, id: u32, paths: &[String]) -> crate::api::Api<()> {
        self.with_workdir(id, |w| crate::nested::watch_heads(w, id, paths, self.emit.clone()))
    }

    fn with_workdir(&self, id: u32, run: impl FnOnce(&crate::workdir::Workdir)) -> crate::api::Api<()> {
        if let Some(folder) = self.get_folder(id) {
            run(&folder.workdir());
            return Ok(());
        }
        let session = self.get(id).ok_or_else(|| crate::api::ApiError::new("not-found", "the repository session is closed or does not exist"))?;
        run(&session.workdir()?);
        Ok(())
    }

    /// Turns the working-folder watcher on or off. Returns whether it is on.
    pub fn set_work_watch(&self, id: u32, enabled: bool) -> Option<bool> {
        if let Some(folder) = self.get_folder(id) {
            folder.set_watch(enabled, self.emit.clone());
            return Some(folder.watch_enabled());
        }
        let session = self.get(id)?;
        session.set_work_watch(enabled, self.emit.clone());
        Some(session.work_watch_enabled())
    }

    /// The open sessions showing this working folder. Compared with links resolved: a session keeps the path it was
    /// opened with, while a worktree's path comes from git, which writes the real one. `open` keeps it to one session,
    /// but all are returned, so a caller about to delete the folder can't miss one.
    pub(crate) fn find(&self, path: &std::path::Path) -> Vec<Arc<Session>> {
        let path = crate::edit::real(path);
        self.sessions.read().unwrap_or_else(|e| e.into_inner()).values().filter(|s| crate::edit::real(&s.path) == path).cloned().collect()
    }

    pub fn close(&self, id: u32) {
        // Contents being fetched for a remote repository being browsed are no longer wanted.
        if let Some(session) = self.get(id) {
            crate::browse::cancel_reads(&session);
        }
        self.recent.lock().unwrap_or_else(|e| e.into_inner()).retain(|x| *x != id);
        // Dropped after the locks are let go: dropping a session stops its watchers, which can wait on their threads.
        let session = self.sessions.write().unwrap_or_else(|e| e.into_inner()).remove(&id);
        let folder = self.folders.write().unwrap_or_else(|e| e.into_inner()).remove(&id);
        let path = session.as_ref().map(|s| s.path.clone());
        drop((session, folder));
        if let Some(path) = path {
            crate::browse::closed(self, &path);
        }
    }
}

/// What `Manager::open_any` opened.
pub enum Opened {
    Repo(Arc<Session>),
    Folder(Arc<FolderSession>),
}

/// Whether `id` starts with `prefix`, a lowercase hex string. Compared digit by digit so a plain word costs nothing
/// per commit, even in a large history.
pub(crate) fn id_starts_with(id: &gix::ObjectId, prefix: &str) -> bool {
    let bytes = id.as_bytes();
    !prefix.is_empty()
        && prefix.len() <= bytes.len() * 2
        && prefix.bytes().enumerate().all(|(k, c)| {
            let nibble = if k % 2 == 0 { bytes[k / 2] >> 4 } else { bytes[k / 2] & 0xf };
            char::from_digit(u32::from(nibble), 16) == Some(c as char)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changed_paths_name_the_folder_that_lists_them() {
        let root = std::env::temp_dir().join("ctxcairn-listed");
        assert_eq!(listed_in(&root, &root.join("notes.md")), Some(String::new()));
        assert_eq!(listed_in(&root, &root.join("docs").join("new folder")), Some("docs".to_owned()));
        assert_eq!(listed_in(&root, &root.join("a").join("b").join("c.txt")), Some("a/b".to_owned()));
        // The working folder itself, anything outside it, and git's own folder aren't in the explorer.
        assert_eq!(listed_in(&root, &root), None);
        assert_eq!(listed_in(&root, &std::env::temp_dir().join("elsewhere.txt")), None);
        assert_eq!(listed_in(&root, &root.join(".git").join("index")), None);
        assert_eq!(listed_in(&root, &root.join(".GIT").join("config")), None);
        assert_eq!(listed_in(&root, &root.join("sub").join(".git").join("HEAD")), None);
    }

    #[test]
    fn a_folder_that_comes_or_goes_is_named_itself() {
        use notify::EventKind;
        use notify::event::{CreateKind, ModifyKind, RemoveKind, RenameMode};
        let root = std::env::temp_dir().join("ctxcairn-folder-itself");
        let made = EventKind::Create(CreateKind::Folder);
        assert_eq!(folder_itself(&root, &root.join("build").join("out"), &made), Some("build/out".to_owned()));
        assert_eq!(folder_itself(&root, &root.join("gone"), &EventKind::Remove(RemoveKind::Folder)), Some("gone".to_owned()));
        assert_eq!(folder_itself(&root, &root.join("old name"), &EventKind::Modify(ModifyKind::Name(RenameMode::From))), Some("old name".to_owned()));
        // A file made or removed lists nothing of its own, and the working folder and git's folder aren't in the explorer.
        assert_eq!(folder_itself(&root, &root.join("notes.md"), &EventKind::Create(CreateKind::File)), None);
        assert_eq!(folder_itself(&root, &root.join("notes.md"), &EventKind::Remove(RemoveKind::File)), None);
        assert_eq!(folder_itself(&root, &root, &made), None);
        assert_eq!(folder_itself(&root, &root.join(".git").join("refs"), &made), None);
    }

    #[test]
    fn work_watch_plan_leaves_nested_worktrees_out() {
        let root = std::env::temp_dir().join(format!("ctxcairn-plan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for dir in ["src/deep", ".worktrees/a/src", ".worktrees/b", "tools/wt/x", "tools/other", ".git/objects"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        // No worktrees inside: the folder alone, with everything in it, as before.
        assert_eq!(work_watch_plan(&root, &[]), vec![(root.clone(), true)]);

        let nested = [root.join(".worktrees/a"), root.join(".worktrees/b"), root.join("tools/wt")];
        let plan = work_watch_plan(&root, &nested);
        // Joined with `/` whatever the platform's separator, so the expected list reads the same everywhere.
        let rel = |p: &PathBuf| {
            p.strip_prefix(&root).unwrap().components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/")
        };
        let got: Vec<(String, bool)> = plan.iter().map(|(p, r)| (rel(p), *r)).collect();
        let want: Vec<(String, bool)> = [("", false), (".worktrees", false), ("src", true), ("tools", false), ("tools/other", true)]
            .iter()
            .map(|(p, r)| (p.to_string(), *r))
            .collect();
        assert_eq!(got, want);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
