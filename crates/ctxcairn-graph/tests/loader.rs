//! Reading history in steps, on small repositories built commit by commit with set timestamps.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;

use ctxcairn_graph::{History, Known, Layout, Loader, layout};

/// An empty repository in a temp folder, removed when the test ends.
struct Repo {
    dir: PathBuf,
    tree: String,
}

impl Repo {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("ctxcairn-loader-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut repo = Self { dir, tree: String::new() };
        repo.git(&["init", "-q", "-b", "main"], &[]);
        repo.tree = repo.git(&["mktree"], &[]);
        repo
    }

    fn git(&self, args: &[&str], env: &[(&str, String)]) -> String {
        let out = Command::new("git")
            .current_dir(&self.dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .env("GIT_AUTHOR_NAME", "Hana Kim")
            .env("GIT_AUTHOR_EMAIL", "hana@example.test")
            .env("GIT_COMMITTER_NAME", "Hana Kim")
            .env("GIT_COMMITTER_EMAIL", "hana@example.test")
            .envs(env.iter().map(|(k, v)| (*k, v.as_str())))
            .args(args)
            .stdin(std::process::Stdio::null())
            .output()
            .expect("git can be run");
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    /// A commit with the given parents and commit time (seconds).
    fn commit(&self, message: &str, parents: &[&str], time: i64) -> String {
        let mut args = vec!["commit-tree", self.tree.as_str(), "-m", message];
        for p in parents {
            args.extend(["-p", p]);
        }
        let date = format!("@{time} +0000");
        self.git(&args, &[("GIT_COMMITTER_DATE", date.clone()), ("GIT_AUTHOR_DATE", date)])
    }

    fn branch(&self, name: &str, id: &str) {
        self.git(&["update-ref", &format!("refs/heads/{name}"), id], &[]);
    }

    fn open(&self) -> gix::Repository {
        gix::open(&self.dir).unwrap()
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Each row: (dot lane, through, ins, outs).
type Rows = Vec<(u16, Vec<u16>, Vec<u16>, Vec<u16>)>;

fn lanes(l: &Layout) -> Rows {
    (0..l.len()).map(|r| (l.lane(r), l.through(r), l.ins(r).to_vec(), l.outs(r).to_vec())).collect()
}

/// Every parent read so far is on a lower row than its child.
fn assert_children_first(h: &History) {
    for c in 0..h.len() {
        for &p in h.parents.row(c) {
            assert!(p as usize > c, "row {c} has its parent on row {p}");
        }
    }
}

/// Reads in steps of `step` commits, checking every snapshot, and returns the last one.
fn load_in_steps(repo: &Repo, step: usize, known: Arc<Known>) -> (History, Layout, Loader) {
    let mut loader = Loader::new(repo.open(), &HashSet::new(), known).unwrap();
    let mut done = false;
    while !done {
        done = loader.step(step).unwrap();
        let (h, l) = loader.snapshot();
        assert_eq!(h.complete, done);
        assert_eq!(l.len(), h.len());
        assert_children_first(&h);
    }
    let (h, l) = loader.snapshot();
    (h, l, loader)
}

/// A history with branches, merges, an octopus merge, an orphan root, and a few commits whose clocks are wrong.
fn tangled(repo: &Repo) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    let mut seed = 7u64;
    let mut next = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize
    };
    for i in 0..160usize {
        let mut parents: Vec<String> = Vec::new();
        // Mostly a chain; now and then a commit branches off a few commits back.
        if i > 0 && i != 40 {
            let back = if i % 7 == 0 { next() % i.min(6) } else { 0 };
            parents.push(ids[i - 1 - back].clone());
        }
        if i > 10 && next() % 5 == 0 {
            let p = ids[next() % i].clone();
            if !parents.contains(&p) {
                parents.push(p);
            }
        }
        if i == 90 {
            for back in [3, 9, 27] {
                let p = ids[i - back].clone();
                if !parents.contains(&p) {
                    parents.push(p);
                }
            }
        }
        // Mostly increasing time; every 13th commit claims to be far older or newer than its parents.
        let mut time = 1_000_000 + i as i64 * 100;
        if i % 13 == 5 {
            time -= 9_000;
        }
        if i % 17 == 3 {
            time += 50_000;
        }
        let refs: Vec<&str> = parents.iter().map(String::as_str).collect();
        ids.push(repo.commit(&format!("c{i}"), &refs, time));
    }
    repo.branch("main", &ids[159]);
    for (k, at) in [150, 131, 99, 73, 39, 120].iter().enumerate() {
        repo.branch(&format!("b{k}"), &ids[*at]);
    }
    ids
}

/// Commits reachable from any ref, as git counts them.
fn reachable(repo: &Repo) -> usize {
    repo.git(&["rev-list", "--all"], &[]).lines().count()
}

#[test]
fn stepwise_reading_lays_out_exactly_like_reading_everything() {
    let repo = Repo::new("steps");
    tangled(&repo);
    let (whole, whole_layout) = History::load_with_layout(&repo.open(), &HashSet::new()).unwrap();
    assert_eq!(whole.len(), reachable(&repo));
    assert!(whole.len() > 100);
    assert!(whole.complete);
    assert_children_first(&whole);
    assert_eq!(lanes(&whole_layout), lanes(&layout(&whole.parents, &whole.mainline, None)));

    for step in [1, 3, 10, 64] {
        let (h, l, _) = load_in_steps(&repo, step, Arc::default());
        let got: HashSet<_> = h.ids.iter().collect();
        assert_eq!(got, whole.ids.iter().collect::<HashSet<_>>(), "step {step}");
        // The layout built a piece at a time is the layout of the finished order.
        assert_eq!(lanes(&l), lanes(&layout(&h.parents, &h.mainline, None)), "step {step}");
        assert_eq!(l.max_lanes, layout(&h.parents, &h.mainline, None).max_lanes, "step {step}");
        for (r, id) in h.ids.iter().enumerate() {
            assert_eq!(h.position(id), Some(r as u32));
        }
    }
}

#[test]
fn a_late_child_older_than_its_parent_moves_above_it() {
    // main: y → a. side: y → x → b, where x claims to be older than its parent y.
    // The walk reaches y through a long before it reaches x, so y is placed first and must move down.
    let repo = Repo::new("skew");
    let root = repo.commit("root", &[], 100);
    let y = repo.commit("y", &[&root], 500);
    let a = repo.commit("a", &[&y], 900);
    let x = repo.commit("x", &[&y], 200);
    let b = repo.commit("b", &[&x], 800);
    repo.branch("main", &a);
    repo.branch("side", &b);

    let mut loader = Loader::new(repo.open(), &HashSet::new(), Arc::default()).unwrap();
    let mut seen_y_before_x = false;
    while !loader.step(1).unwrap() {
        let (h, _) = loader.snapshot();
        assert_children_first(&h);
        let row = |id: &str| h.position(&gix::ObjectId::from_hex(id.as_bytes()).unwrap());
        if row(&y).is_some() && row(&x).is_none() {
            seen_y_before_x = true;
        }
    }
    assert!(seen_y_before_x, "the test should place y before x is read");
    let (h, l) = loader.snapshot();
    let row = |id: &str| h.position(&gix::ObjectId::from_hex(id.as_bytes()).unwrap()).unwrap();
    assert!(row(&x) < row(&y) && row(&b) < row(&x) && row(&y) < row(&root));
    assert_eq!(lanes(&l), lanes(&layout(&h.parents, &h.mainline, None)));
    assert!(h.mainline[row(&y) as usize] && !h.mainline[row(&x) as usize]);
}

#[test]
fn lines_to_parents_not_read_yet_run_past_the_last_row() {
    let repo = Repo::new("pending");
    let root = repo.commit("root", &[], 100);
    let old = repo.commit("old", &[&root], 200);
    let base = repo.commit("base", &[&root], 300);
    let mut tip = base.clone();
    for i in 0..5 {
        tip = repo.commit(&format!("m{i}"), &[&tip], 1000 + i);
    }
    let merge = repo.commit("merge", &[&tip, &old], 2000);
    repo.branch("main", &merge);

    let mut loader = Loader::new(repo.open(), &HashSet::new(), Arc::default()).unwrap();
    loader.step(3).unwrap();
    let (h, l) = loader.snapshot();
    assert!(!h.complete);
    assert_eq!(h.len(), 3);
    assert_eq!(h.parent_count(0), 2, "the merge counts the parent not read yet");
    assert_eq!(h.parents.row(0).len(), 1, "only parents already read are listed");
    assert_eq!(l.outs(0).len(), 2);
    assert!(!l.through(2).is_empty(), "the line to the old parent passes the last row");
}

#[test]
fn saved_commit_data_round_trips_and_skips_reading_objects() {
    let repo = Repo::new("known");
    tangled(&repo);
    let count = reachable(&repo);
    let (first, first_layout, loader) = load_in_steps(&repo, 50, Arc::default());
    assert_eq!(loader.decoded(), count);

    let file = repo.dir.join("..").join(format!("ctxcairn-loader-known-{}.bin", std::process::id()));
    loader.known(true).write(&file).unwrap();
    let known = Known::read(&file).unwrap();
    assert_eq!(known.len(), count);

    let (again, again_layout, loader) = load_in_steps(&repo, 50, Arc::new(known));
    assert_eq!(loader.decoded(), 0);
    assert_eq!(again.ids, first.ids);
    assert_eq!(lanes(&again_layout), lanes(&first_layout));

    // A damaged or cut-off file is ignored rather than trusted.
    let mut bytes = std::fs::read(&file).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 1;
    std::fs::write(&file, &bytes).unwrap();
    assert!(Known::read(&file).is_none());
    std::fs::write(&file, &bytes[..middle]).unwrap();
    assert!(Known::read(&file).is_none());
    let _ = std::fs::remove_file(&file);
}

#[test]
fn rewritten_history_reads_only_the_new_commits() {
    let repo = Repo::new("rewrite");
    let ids = tangled(&repo);
    let count = reachable(&repo);
    let (_, _, loader) = load_in_steps(&repo, 1000, Arc::default());
    let known = Arc::new(loader.known(true));

    // Rewrite the last three commits of a branch and move main onto a new commit on top of them.
    let base = &ids[120];
    let r1 = repo.commit("r1", &[base], 2_000_000);
    let r2 = repo.commit("r2", &[&r1], 2_000_100);
    let tip = repo.commit("tip", &[&r2, &ids[159]], 2_000_200);
    repo.branch("main", &tip);
    repo.branch("b5", &r2);

    let (h, l, loader) = load_in_steps(&repo, 7, known.clone());
    assert_eq!(loader.decoded(), 3);
    let (want, want_layout) = History::load_with_layout(&repo.open(), &HashSet::new()).unwrap();
    assert_eq!(h.ids.iter().collect::<HashSet<_>>(), want.ids.iter().collect::<HashSet<_>>());
    assert_eq!(lanes(&l), lanes(&layout(&h.parents, &h.mainline, None)));
    assert_eq!(l.max_lanes, want_layout.max_lanes);

    // Saving again keeps only what is reachable now.
    repo.branch("b5", &ids[120]);
    repo.branch("main", &ids[159]);
    let (_, _, loader) = load_in_steps(&repo, 1000, Arc::new(loader.known(true)));
    assert_eq!(loader.known(true).len(), count);
}

#[test]
fn hidden_refs_are_not_walked() {
    let repo = Repo::new("hidden");
    let root = repo.commit("root", &[], 100);
    let main = repo.commit("main", &[&root], 200);
    let side = repo.commit("side", &[&root], 300);
    repo.branch("main", &main);
    repo.branch("side", &side);
    repo.git(&["symbolic-ref", "HEAD", "refs/heads/main"], &[]);
    let hidden: HashSet<String> = ["refs/heads/side".to_owned()].into();
    let (h, _) = Loader::new(repo.open(), &hidden, Arc::default()).unwrap().finish().unwrap();
    let rows: HashMap<_, _> = h.ids.iter().enumerate().map(|(r, id)| (id.to_string(), r)).collect();
    assert_eq!(h.len(), 2);
    assert!(rows.contains_key(&main) && !rows.contains_key(&side));
    assert!(h.refs.iter().any(|r| r.full_name == "refs/heads/side" && r.hidden));
}
