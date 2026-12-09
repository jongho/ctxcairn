//! Reads history a piece at a time, newest first, so the top of the graph can be drawn long before
//! the whole history of a very large repository has been read.
//!
//! Commits are walked from every tip, most recent commit time first. After each step the commits read
//! so far are put in topological order and laid out, and `snapshot` turns that into a `History` and a
//! `Layout` that can be shown as is. Commits read in a later step are almost always older than
//! everything shown, so they go below it and the rows above keep their place and their lanes.
//!
//! Clock skew breaks that: a commit may turn up whose parent is already placed (a child timestamped
//! before its parent, reached late through another path). The order is then rebuilt from that parent's
//! row down, and the layout resumes from a saved lane state at or above it, so every snapshot is a valid
//! topological order and the finished one is the same as laying out everything at once.
//!
//! Each commit object is decoded once. Its time and parents can also come from a commit-graph file or
//! from `Known` — id, time, and parents saved from an earlier load — which skips the object entirely.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashSet};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use gix::ObjectId;
use gix::prelude::FindExt;

use crate::history::{Index, read_refs};
use crate::layout::Lanes;
use crate::{Csr, History, Layout, RefInfo, Result, Timings, topo};

const NONE: u32 = u32::MAX;
/// A lane state is saved before every this many rows, so a rebuild after clock skew resumes nearby.
const CHECKPOINT: usize = 8192;

const UNSEEN: u8 = 0;
const QUEUED: u8 = 1;
const WALKED: u8 = 2;

/// Time and parents of commits, by id, read earlier. Commit objects never change, so an entry stays true
/// for as long as the commit exists; rewritten history simply has new ids that aren't here.
///
/// Ids are kept sorted, so an id's index is found by binary search and no hash table has to be built.
/// Parents are indices into the same list.
#[derive(Debug, Default)]
pub struct Known {
    ids: Vec<ObjectId>,
    time: Vec<i64>,
    parents: Csr<u32>,
}

const MAGIC: &[u8; 16] = b"ctxcairn-commits";
const VERSION: u32 = 1;

impl Known {
    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    pub fn find(&self, id: &gix::oid) -> Option<u32> {
        self.ids.binary_search_by(|x| x.as_ref().cmp(id)).ok().map(|i| i as u32)
    }

    /// Builds from (id, time, parent ids) entries. Parents missing from the entries are dropped, so only
    /// entries whose parents are all present should be passed.
    fn build(mut entries: Vec<(ObjectId, i64, std::ops::Range<usize>)>, parent_ids: &[ObjectId]) -> Self {
        entries.sort_unstable_by_key(|e| e.0);
        entries.dedup_by(|a, b| a.0 == b.0);
        let ids: Vec<ObjectId> = entries.iter().map(|e| e.0).collect();
        let time = entries.iter().map(|e| e.1).collect();
        let mut parents = Csr::with_capacity(ids.len(), parent_ids.len());
        for e in &entries {
            let find = |p: &ObjectId| ids.binary_search(p).ok().map(|i| i as u32);
            parents.push_row(parent_ids[e.2.clone()].iter().filter_map(find));
        }
        Self { ids, time, parents }
    }

    /// Reads a file written by `write`. None if it is missing, from another version, or damaged in any way —
    /// the caller then just reads the repository.
    pub fn read(path: &Path) -> Option<Self> {
        let mut bytes = Vec::new();
        std::fs::File::open(path).ok()?.read_to_end(&mut bytes).ok()?;
        Self::decode(&bytes)
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        let body = bytes.get(..bytes.len().checked_sub(8)?)?;
        let sum = u64::from_le_bytes(bytes[body.len()..].try_into().ok()?);
        if checksum(body) != sum {
            return None;
        }
        let mut r = Reader(body);
        if r.take(16)? != MAGIC || r.u32()? != VERSION || r.u32()? != 20 {
            return None;
        }
        let n = r.u32()? as usize;
        let m = r.u32()? as usize;
        let ids: Vec<ObjectId> = r.take(n.checked_mul(20)?)?.as_chunks::<20>().0.iter().map(|c| ObjectId::from_bytes_or_panic(c)).collect();
        let time: Vec<i64> = r.take(n.checked_mul(8)?)?.as_chunks::<8>().0.iter().map(|c| i64::from_le_bytes(*c)).collect();
        let off: Vec<u32> = r.take(n.checked_add(1)?.checked_mul(4)?)?.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes(*c)).collect();
        let values: Vec<u32> = r.take(m.checked_mul(4)?)?.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes(*c)).collect();
        if !r.0.is_empty() || off[0] != 0 || off[n] as usize != m || off.windows(2).any(|w| w[0] > w[1]) {
            return None;
        }
        if values.iter().any(|&v| v as usize >= n) || ids.windows(2).any(|w| w[0] >= w[1]) {
            return None;
        }
        let mut parents = Csr::with_capacity(n, m);
        for w in off.windows(2) {
            parents.push_row(values[w[0] as usize..w[1] as usize].iter().copied());
        }
        Some(Self { ids, time, parents })
    }

    /// Writes to a temporary file next to `path` and renames it over, so a reader never sees half a file.
    pub fn write(&self, path: &Path) -> std::io::Result<()> {
        // The format holds 20-byte (SHA-1) ids. A SHA-256 repository isn't cached rather than written in a form that
        // reads back as nothing.
        if self.ids.first().is_some_and(|id| id.as_bytes().len() != 20) {
            return Ok(());
        }
        let n = self.ids.len();
        let mut out = Vec::with_capacity(32 + n * 32 + self.parents.values() * 4);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&VERSION.to_le_bytes());
        out.extend_from_slice(&20u32.to_le_bytes());
        out.extend_from_slice(&(n as u32).to_le_bytes());
        out.extend_from_slice(&(self.parents.values() as u32).to_le_bytes());
        for id in &self.ids {
            out.extend_from_slice(id.as_bytes());
        }
        for t in &self.time {
            out.extend_from_slice(&t.to_le_bytes());
        }
        let mut at = 0u32;
        out.extend_from_slice(&at.to_le_bytes());
        for i in 0..n {
            at += self.parents.row(i).len() as u32;
            out.extend_from_slice(&at.to_le_bytes());
        }
        for i in 0..n {
            for p in self.parents.row(i) {
                out.extend_from_slice(&p.to_le_bytes());
            }
        }
        let sum = checksum(&out);
        out.extend_from_slice(&sum.to_le_bytes());

        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // Worktrees of one repository share a cache file, and their sessions can finish loading together in one
        // process. A number per write keeps their temporary files apart; the rename then makes one of them win whole.
        static WRITES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = WRITES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let tmp = path.with_extension(format!("tmp{}-{n}", std::process::id()));
        let result = std::fs::File::create(&tmp).and_then(|mut f| f.write_all(&out)).and_then(|()| std::fs::rename(&tmp, path));
        if result.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        result
    }
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(head)
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
}


/// FNV-1a over 8-byte words. Only catches torn or damaged files; nothing here is adversarial.
fn checksum(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let (words, rest) = bytes.as_chunks::<8>();
    for w in words {
        h = (h ^ u64::from_le_bytes(*w)).wrapping_mul(0x0100_0000_01b3);
    }
    for &b in rest {
        h = (h ^ b as u64).wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// See the module documentation.
///
/// Every commit seen gets a key that never changes. Commits in `Known` use their index there as the
/// key; others are numbered after them. Order and layout work on keys, so rows can move without
/// renaming anything.
pub struct Loader {
    repo: gix::Repository,
    graph: Option<gix::commitgraph::Graph>,
    shallow: Option<HashSet<ObjectId>>,
    known: Arc<Known>,
    buf: Vec<u8>,

    refs: Vec<RefInfo>,
    head_id: Option<ObjectId>,
    head_ref: Option<String>,

    /// Commits not in `known`, by id. Their key is `known.len()` + their index in `new_ids`.
    keys: gix::hashtable::HashMap<ObjectId, u32>,
    new_ids: Vec<ObjectId>,
    new_time: Vec<i64>,
    /// Parent keys of each new commit: a range of `new_parents`. Empty until the commit is decoded.
    new_range: Vec<(u32, u32)>,
    new_parents: Vec<u32>,

    state: Vec<u8>,
    /// (time, enqueue order, key) — newest first, ties in the order commits were found, which doesn't
    /// depend on where their data came from.
    queue: BinaryHeap<(i64, Reverse<u32>, u32)>,
    queued: u32,
    /// Walked since the last `arrange`, in walk order.
    fresh: Vec<u32>,
    /// Row from which the order must be rebuilt at the next `arrange`.
    dirty: usize,
    /// How many commits were decoded from objects (not from `known`). Says whether saving `Known` again pays off.
    decoded: usize,

    /// Row → key, and key → row (`NONE` until placed).
    order: Vec<u32>,
    pos: Vec<u32>,
    mainline: Vec<bool>,
    /// The next commit on main's first-parent chain whose parents aren't known yet.
    main_next: Option<u32>,
    /// Key → index in the subset being sorted. Kept all `NONE` between uses.
    local: Vec<u32>,

    lanes: Lanes,
    layout: Layout,
    /// Lane state and `max_lanes` before row `i * CHECKPOINT`.
    checkpoints: Vec<(Lanes, u16)>,

    timings: Timings,
}

impl Loader {
    /// Reads refs and gets ready to walk. Refs whose full name is in `hidden` are not walked.
    /// `known` supplies commits read before; pass `Known::default()` for none.
    pub fn new(repo: gix::Repository, hidden: &HashSet<String>, known: Arc<Known>) -> Result<Self> {
        let started = Instant::now();
        let (refs, head_id, head_ref, tips) = read_refs(&repo, hidden)?;
        let graph = repo.commit_graph_if_enabled().ok().flatten();
        let shallow = repo.shallow_commits().ok().flatten().map(|c| c.iter().copied().collect::<HashSet<_>>());
        let n = known.len();
        let mut this = Self {
            repo,
            graph,
            shallow,
            known,
            buf: Vec::new(),
            refs,
            head_id,
            head_ref,
            keys: Default::default(),
            new_ids: Vec::new(),
            new_time: Vec::new(),
            new_range: Vec::new(),
            new_parents: Vec::new(),
            state: vec![UNSEEN; n],
            queue: BinaryHeap::new(),
            queued: 0,
            fresh: Vec::new(),
            dirty: usize::MAX,
            decoded: 0,
            order: Vec::new(),
            pos: vec![NONE; n],
            mainline: vec![false; n],
            main_next: None,
            local: vec![NONE; n],
            lanes: Lanes::default(),
            layout: Layout::default(),
            checkpoints: Vec::new(),
            timings: Timings::default(),
        };
        for id in tips {
            let key = this.key_of(id);
            this.enqueue(key)?;
        }
        let main_tip = ["refs/heads/main", "refs/heads/master"]
            .iter()
            .find_map(|n| this.refs.iter().find(|r| r.full_name == *n && !r.hidden))
            .map(|r| r.target)
            .or(this.head_id);
        if let Some(id) = main_tip {
            let key = this.key_of(id);
            this.mainline[key as usize] = true;
            this.main_next = Some(key);
        }
        this.timings.refs_ms = ms(started);
        Ok(this)
    }

    /// Same value while refs and HEAD are unchanged, without walking anything.
    pub fn fingerprint(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        fingerprint(&self.refs, self.head_ref.as_deref(), self.head_id).hash(&mut hasher);
        // Deepening or unshallowing a clone moves no ref, but shows history that was cut off before.
        if let Some(shallow) = &self.shallow {
            let mut ids: Vec<&ObjectId> = shallow.iter().collect();
            ids.sort();
            ids.hash(&mut hasher);
        }
        hasher.finish()
    }

    /// Whether the whole history has been read.
    pub fn is_done(&self) -> bool {
        self.queue.is_empty()
    }

    /// Commits read so far.
    pub fn len(&self) -> usize {
        self.order.len()
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    /// Commits whose data came from objects rather than from `known`.
    pub fn decoded(&self) -> usize {
        self.decoded
    }

    pub fn is_shallow(&self) -> bool {
        self.shallow.is_some()
    }

    /// Walks up to `count` more commits and places them. Returns whether the history is complete.
    pub fn step(&mut self, count: usize) -> Result<bool> {
        let t = Instant::now();
        let mut parents = Vec::new();
        for _ in 0..count {
            let Some((_, _, key)) = self.queue.pop() else { break };
            self.state[key as usize] = WALKED;
            self.fresh.push(key);
            parents.clear();
            parents.extend_from_slice(self.parents_of(key));
            for &p in &parents {
                match self.state[p as usize] {
                    UNSEEN => self.enqueue(p)?,
                    // A parent already placed — its child turned up late (clock skew). Rebuild from its row.
                    WALKED if self.pos[p as usize] != NONE => self.dirty = self.dirty.min(self.pos[p as usize] as usize),
                    _ => {}
                }
            }
            if self.main_next == Some(key) {
                self.follow_mainline(key);
            }
        }
        self.timings.walk_ms += ms(t);
        self.arrange();
        Ok(self.is_done())
    }

    /// Reads everything that is left.
    pub fn finish(mut self) -> Result<(History, Layout)> {
        while !self.step(usize::MAX)? {}
        Ok(self.snapshot())
    }

    fn follow_mainline(&mut self, mut key: u32) {
        self.main_next = None;
        loop {
            let Some(&p) = self.parents_of(key).first() else { return };
            self.mainline[p as usize] = true;
            if self.pos[p as usize] != NONE {
                self.dirty = self.dirty.min(self.pos[p as usize] as usize);
            }
            if self.state[p as usize] != WALKED {
                self.main_next = Some(p);
                return;
            }
            key = p;
        }
    }

    fn key_of(&mut self, id: ObjectId) -> u32 {
        if let Some(k) = self.known.find(&id) {
            return k;
        }
        let next = (self.known.len() + self.new_ids.len()) as u32;
        let key = *self.keys.entry(id).or_insert(next);
        if key == next {
            self.new_ids.push(id);
            self.new_time.push(0);
            self.new_range.push((0, 0));
            self.state.push(UNSEEN);
            self.pos.push(NONE);
            self.mainline.push(false);
            self.local.push(NONE);
        }
        key
    }

    fn id(&self, key: u32) -> ObjectId {
        let n = self.known.len();
        if (key as usize) < n { self.known.ids[key as usize] } else { self.new_ids[key as usize - n] }
    }

    fn time(&self, key: u32) -> i64 {
        let n = self.known.len();
        if (key as usize) < n { self.known.time[key as usize] } else { self.new_time[key as usize - n] }
    }

    fn parents_of(&self, key: u32) -> &[u32] {
        let n = self.known.len();
        if (key as usize) < n {
            self.known.parents.row(key as usize)
        } else {
            let (start, len) = self.new_range[key as usize - n];
            &self.new_parents[start as usize..(start + len) as usize]
        }
    }

    /// Reads a commit's time and parents (unless `known` has them) and queues it.
    fn enqueue(&mut self, key: u32) -> Result<()> {
        if self.state[key as usize] != UNSEEN {
            return Ok(());
        }
        let n = self.known.len();
        if key as usize >= n {
            self.decode(key)?;
        }
        self.state[key as usize] = QUEUED;
        self.queue.push((self.time(key), Reverse(self.queued), key));
        self.queued += 1;
        Ok(())
    }

    fn decode(&mut self, key: u32) -> Result<()> {
        let id = self.id(key);
        let mut parent_ids: smallvec_lite::Parents = Default::default();
        let time;
        if self.shallow.as_ref().is_some_and(|s| s.contains(&id)) {
            // A shallow clone's boundary: its parents aren't in the repository, so it is a root here.
            time = self.read_object(id, &mut parent_ids)?;
            parent_ids.clear();
        } else if let Some(t) = self.graph.as_ref().and_then(|g| read_graph(g, &id, &mut parent_ids)) {
            time = t;
        } else {
            time = self.read_object(id, &mut parent_ids)?;
        }
        let start = self.new_parents.len() as u32;
        for p in parent_ids.iter() {
            let pk = self.key_of(*p);
            self.new_parents.push(pk);
        }
        let i = key as usize - self.known.len();
        self.new_time[i] = time;
        self.new_range[i] = (start, parent_ids.len() as u32);
        Ok(())
    }

    /// Decodes only the commit header up to the committer — the message is never needed here.
    fn read_object(&mut self, id: ObjectId, parents: &mut smallvec_lite::Parents) -> Result<i64> {
        use gix::objs::commit::ref_iter::Token;
        self.decoded += 1;
        let iter = self.repo.objects.find_commit_iter(&id, &mut self.buf)?;
        for token in iter {
            match token? {
                Token::Tree { .. } | Token::Author { .. } => {}
                Token::Parent { id } => parents.push(id),
                Token::Committer { signature } => return Ok(signature.seconds()),
                _ => break,
            }
        }
        Ok(0)
    }

    /// Puts the commits walked since last time into the order and lays them out.
    fn arrange(&mut self) {
        let t = Instant::now();
        let from = self.dirty.min(self.order.len());
        self.dirty = usize::MAX;
        if from == self.order.len() && self.fresh.is_empty() {
            return;
        }

        // The commits from `from` down, plus the new ones, sorted again among themselves. Nothing among
        // them has a parent above `from`: placed commits had none, and `from` is at or above every
        // placed parent of a new commit.
        let mut tail: Vec<u32> = self.order.drain(from..).collect();
        tail.append(&mut self.fresh);
        for (i, &k) in tail.iter().enumerate() {
            self.pos[k as usize] = NONE;
            self.local[k as usize] = i as u32;
        }
        let mut sub: Csr<u32> = Csr::with_capacity(tail.len(), tail.len());
        for &k in &tail {
            let local = &self.local;
            sub.push_row(self.parents_of(k).iter().map(|&p| local[p as usize]).filter(|&l| l != NONE));
        }
        let time: Vec<i64> = tail.iter().map(|&k| self.time(k)).collect();
        for &i in &topo::date_order(&sub, &time) {
            let k = tail[i as usize];
            self.pos[k as usize] = self.order.len() as u32;
            self.order.push(k);
        }
        for &k in &tail {
            self.local[k as usize] = NONE;
        }
        self.timings.topo_ms += ms(t);

        let t = Instant::now();
        let check = from / CHECKPOINT;
        if check < self.checkpoints.len() {
            let (lanes, max_lanes) = self.checkpoints[check].clone();
            self.lanes = lanes;
            self.layout.max_lanes = max_lanes;
            self.layout.truncate(check * CHECKPOINT);
            self.checkpoints.truncate(check + 1);
        }
        for r in self.layout.len()..self.order.len() {
            if r % CHECKPOINT == 0 && self.checkpoints.len() == r / CHECKPOINT {
                self.checkpoints.push((self.lanes.clone(), self.layout.max_lanes));
            }
            let key = self.order[r];
            let n = self.known.len();
            let parents = if (key as usize) < n {
                self.known.parents.row(key as usize)
            } else {
                let (start, len) = self.new_range[key as usize - n];
                &self.new_parents[start as usize..(start + len) as usize]
            };
            self.lanes.step(&mut self.layout, key, parents.iter().map(|&p| (p, false)), self.mainline[key as usize]);
        }
        self.timings.layout_ms += ms(t);
    }

    /// What has been read so far, as a history and its full (unfiltered) layout. Parents not read yet are
    /// left out of `History::parents`; in the layout their lines run on past the last row.
    pub fn snapshot(&self) -> (History, Layout) {
        let order = &self.order;
        let ids: Vec<ObjectId> = order.iter().map(|&k| self.id(k)).collect();
        let time: Vec<i64> = order.iter().map(|&k| self.time(k)).collect();
        let mut parents: Csr<u32> = Csr::with_capacity(order.len(), order.len() + order.len() / 8);
        let mut degree = Vec::with_capacity(order.len());
        for &k in order {
            let row = self.parents_of(k);
            degree.push(row.len().min(u8::MAX as usize) as u8);
            parents.push_row(row.iter().map(|&p| self.pos[p as usize]).filter(|&p| p != NONE));
        }
        let mainline = order.iter().map(|&k| self.mainline[k as usize]).collect();
        let index = Index { known: self.known.clone(), keys: self.keys.clone(), pos: self.pos.clone() };
        let history = History::assemble(
            ids,
            time,
            parents,
            degree,
            self.refs.clone(),
            self.head_id,
            self.head_ref.clone(),
            mainline,
            self.timings,
            self.is_done(),
            self.is_shallow(),
            index,
        );
        (history, self.layout.clone())
    }

    /// Every commit whose time and parents are known so far, for the next load to start from.
    /// With `reachable_only`, commits from `known` that this load never reached are dropped, so the
    /// saved data doesn't keep commits that were rewritten away.
    pub fn known(&self, reachable_only: bool) -> Known {
        // In a shallow clone the boundary commits are kept without their parents. Remembered that way, a later
        // `fetch --unshallow` (or `--deepen`) would still end the history there, so nothing is remembered.
        if self.is_shallow() {
            return Known::default();
        }
        let total = self.known.len() + self.new_ids.len();
        let mut entries: Vec<(ObjectId, i64, std::ops::Range<usize>)> = Vec::with_capacity(total);
        let mut parent_ids = Vec::with_capacity(total + total / 8);
        for key in 0..total as u32 {
            let state = self.state[key as usize];
            let keep = if (key as usize) < self.known.len() { !reachable_only || state != UNSEEN } else { state != UNSEEN };
            if !keep {
                continue;
            }
            let start = parent_ids.len();
            let parents = self.parents_of(key);
            // A parent that was never decoded has no time yet, so the commit can't be complete without it.
            if parents.iter().any(|&p| self.state[p as usize] == UNSEEN && p as usize >= self.known.len()) {
                continue;
            }
            parent_ids.extend(parents.iter().map(|&p| self.id(p)));
            entries.push((self.id(key), self.time(key), start..parent_ids.len()));
        }
        // Entries whose parents were dropped above would come back with too few parents. Drop them too,
        // repeating until nothing changes (rare: only commits right at the walk's frontier).
        loop {
            let present: gix::hashtable::HashSet<ObjectId> = entries.iter().map(|e| e.0).collect();
            let before = entries.len();
            entries.retain(|e| parent_ids[e.2.clone()].iter().all(|p| present.contains(p)));
            if entries.len() == before {
                break;
            }
        }
        Known::build(entries, &parent_ids)
    }
}

fn read_graph(graph: &gix::commitgraph::Graph, id: &ObjectId, parents: &mut smallvec_lite::Parents) -> Option<i64> {
    let commit = graph.commit_by_id(id)?;
    let time = commit.committer_timestamp() as i64;
    for p in commit.iter_parents() {
        parents.push(graph.id_at(p.ok()?).to_owned());
    }
    Some(time)
}

pub(crate) fn fingerprint(refs: &[RefInfo], head_ref: Option<&str>, head: Option<ObjectId>) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for r in refs {
        // Where a branch is checked out shows in the branch list, so moving it counts as a change too.
        (&r.full_name, r.target.as_bytes(), r.hidden, &r.worktree).hash(&mut hasher);
    }
    head_ref.hash(&mut hasher);
    head.hash(&mut hasher);
    hasher.finish()
}

/// A short parent list without a heap allocation for the usual one or two parents.
mod smallvec_lite {
    use gix::ObjectId;

    #[derive(Default)]
    pub struct Parents {
        inline: [Option<ObjectId>; 2],
        len: usize,
        rest: Vec<ObjectId>,
    }

    impl Parents {
        pub fn push(&mut self, id: ObjectId) {
            if self.len < 2 {
                self.inline[self.len] = Some(id);
            } else {
                self.rest.push(id);
            }
            self.len += 1;
        }

        pub fn clear(&mut self) {
            self.inline = [None, None];
            self.rest.clear();
            self.len = 0;
        }

        pub fn len(&self) -> usize {
            self.len
        }

        pub fn iter(&self) -> impl Iterator<Item = &ObjectId> {
            self.inline.iter().flatten().chain(self.rest.iter())
        }
    }
}

fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1000.0
}
