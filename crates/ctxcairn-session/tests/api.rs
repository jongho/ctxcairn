//! Runs the command dispatch end to end on a fixture repository, exactly as the UI calls it.

#[path = "../../../fixtures/support.rs"]
mod support;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ctxcairn_session::{Event, Manager, dispatch};
use serde_json::{Value, json};

struct Opened {
    fixture: support::Fixture,
    manager: Manager,
    events: Arc<Mutex<Vec<Event>>>,
    session: u64,
    summary: Value,
}

fn open(tag: &str) -> Opened {
    open_with(tag, |_| {})
}

/// Opens the fixture after `prepare` has changed it, so the session reads the change from the start.
fn open_with(tag: &str, prepare: impl FnOnce(&support::Fixture)) -> Opened {
    let fixture = support::Fixture::new(tag);
    prepare(&fixture);
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    let manager = Manager::new(move |e| sink.lock().unwrap().push(e));
    let summary = dispatch(&manager, "open_repo", json!({ "path": fixture.dir })).unwrap();
    let session = summary["session"].as_u64().unwrap();
    Opened { fixture, manager, events, session, summary }
}

impl Opened {
    fn call(&self, command: &str, mut input: Value) -> Result<Value, ctxcairn_session::ApiError> {
        input["session"] = json!(self.session);
        dispatch(&self.manager, command, input)
    }

    fn id_of(&self, subject: &str) -> String {
        self.fixture.git_text(&["log", "--all", "--format=%H", "--fixed-strings", "--grep", subject]).trim().to_owned()
    }

    fn file(&self, subject: &str, path: &str) -> Value {
        json!({ "commit": self.id_of(subject), "path": path, "encoding": null })
    }
}

#[test]
fn graph_lists_every_commit_children_first() {
    let o = open("graph");
    let expected: Vec<String> = o.fixture.git_text(&["rev-list", "--all"]).lines().map(str::to_owned).collect();
    assert_eq!(o.summary["commits"], expected.len());
    assert_eq!(o.summary["rows"], expected.len());

    let rows = o.call("graph_rows", json!({ "generation": o.summary["generation"], "offset": 0, "limit": 100 })).unwrap();
    let ids: Vec<&str> = rows["rows"].as_array().unwrap().iter().map(|r| r["id"].as_str().unwrap()).collect();
    let mut sorted_got: Vec<&str> = ids.clone();
    let mut sorted_want: Vec<&str> = expected.iter().map(String::as_str).collect();
    sorted_got.sort();
    sorted_want.sort();
    assert_eq!(sorted_got, sorted_want);

    // Every parent is on a lower row than its child.
    for line in o.fixture.git_text(&["rev-list", "--all", "--parents"]).lines() {
        let mut parts = line.split_whitespace();
        let child_id = parts.next().unwrap();
        let child = ids.iter().position(|i| *i == child_id).unwrap();
        for parent in parts {
            assert!(ids.iter().position(|i| *i == parent).unwrap() > child, "{line}");
        }
    }

    // main's first-parent chain is lane 0.
    for id in o.fixture.git_text(&["rev-list", "--first-parent", "main"]).lines() {
        let row = rows["rows"].as_array().unwrap().iter().find(|r| r["id"] == id).unwrap();
        assert_eq!(row["lane"], 0, "{id}");
    }

    let names: Vec<&str> = o.summary["refs"].as_array().unwrap().iter().map(|r| r["name"].as_str().unwrap()).collect();
    for want in ["main", "feature/rename", "pages", "origin/main", "v0.1.0", "v0.2.0"] {
        assert!(names.contains(&want), "{want} is missing from the ref list: {names:?}");
    }
    let head = rows["rows"].as_array().unwrap().iter().find(|r| r["head"] == true).unwrap_or_else(|| panic!("no HEAD row: {}", rows["rows"]));
    assert!(head["refs"].as_array().unwrap().iter().any(|r| r["name"] == "main" && r["head"] == true));
}

#[test]
fn stale_generation_is_refused() {
    let o = open("stale");
    let err = o.call("graph_rows", json!({ "generation": 999, "offset": 0, "limit": 10 })).unwrap_err();
    assert_eq!(err.code, "stale");
}

#[test]
fn filter_relays_the_graph_and_marks_skipped_edges() {
    let o = open("filter");
    let s = o.call("set_view", json!({ "hidden": [], "filter": { "text": "TOPIC" } })).unwrap();
    // topic a · b · c and an octopus merge. Case-insensitive.
    assert_eq!(s["rows"], 4);
    assert!(s["generation"].as_u64().unwrap() > o.summary["generation"].as_u64().unwrap());
    let rows = o.call("graph_rows", json!({ "generation": s["generation"], "offset": 0, "limit": 10 })).unwrap();
    let rows = rows["rows"].as_array().unwrap();
    assert_eq!(rows[0]["subject"], "Octopus merge of three topics");
    // The merge's first parent (main side) was filtered out. Edges to topic b · c stay solid.
    let outs: Vec<u64> = rows[0]["outs"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap()).collect();
    assert!(outs.iter().any(|v| v & 0x8000 == 0), "{outs:?}");

    // Filtering by date only makes skipping edges dashed.
    let first = o.fixture.git_text(&["log", "--all", "--reverse", "--format=%ct"]).lines().next().unwrap().parse::<i64>().unwrap();
    let s = o.call("set_view", json!({ "hidden": [], "filter": { "until": first + 3600 } })).unwrap();
    assert_eq!(s["rows"], 2);

    let s = o.call("set_view", json!({ "hidden": [], "filter": { "text": "nobody" } })).unwrap();
    assert_eq!(s["rows"], 0);

    // The start of a commit id matches too, in either case.
    let head = o.fixture.git_text(&["rev-parse", "HEAD"]);
    let s = o.call("set_view", json!({ "hidden": [], "filter": { "text": head.trim()[..7].to_uppercase() } })).unwrap();
    assert_eq!(s["rows"], 1);

    let s = o.call("set_view", json!({ "hidden": [], "filter": {} })).unwrap();
    assert_eq!(s["rows"], o.summary["commits"]);
}

#[test]
fn search_and_filter_match_decomposed_hangul() {
    // The same name and subject as typed (composed, NFC), but stored decomposed (NFD), as macOS tools often write
    // them. "김하나" and "검색 테스트" written as separate Hangul jamo.
    let name = "\u{1100}\u{1175}\u{11B7}\u{1112}\u{1161}\u{1102}\u{1161}";
    let subject = "\u{1100}\u{1165}\u{11B7}\u{1109}\u{1162}\u{11A8} \u{1110}\u{1166}\u{1109}\u{1173}\u{1110}\u{1173}";
    let author = format!("{name} <hana@example.test>");
    let o = open_with("nfd", |f| {
        f.git(&["commit", "-q", "--allow-empty", "-m", subject, "--author", &author]);
    });
    let s = o.call("set_view", json!({ "hidden": [], "filter": {} })).unwrap();

    let hits = o.call("search", json!({ "generation": s["generation"], "query": "김하나" })).unwrap();
    assert_eq!(hits["rows"].as_array().unwrap().len(), 1, "the author typed composed finds the decomposed one");
    let hits = o.call("search", json!({ "generation": s["generation"], "query": "검색" })).unwrap();
    assert_eq!(hits["rows"].as_array().unwrap().len(), 1, "the same goes for the subject");

    let s = o.call("set_view", json!({ "hidden": [], "filter": { "text": "김하나" } })).unwrap();
    assert_eq!(s["rows"], 1);
}

#[test]
fn dashed_edge_when_a_commit_between_is_filtered_out() {
    let o = open("dashed");
    // Keep only "첫 커밋" and "main: grow" — the "Edit lines" in between drops out.
    let s = o.call("set_view", json!({ "hidden": ["refs/heads/pages"], "filter": { "text": "커밋" } })).unwrap();
    assert_eq!(s["rows"], 1);
    // Keep only the three commits containing "file". The merges between the top commit and the other two drop out.
    let s = o.call("set_view", json!({ "hidden": [], "filter": { "text": "file" } })).unwrap();
    assert_eq!(s["rows"], 3);
    let rows = o.call("graph_rows", json!({ "generation": s["generation"], "offset": 0, "limit": 50 })).unwrap();
    let any_dashed = rows["rows"].as_array().unwrap().iter().any(|r| {
        ["through", "ins", "outs"].iter().any(|k| r[k].as_array().unwrap().iter().any(|v| v.as_u64().unwrap() & 0x8000 != 0))
    });
    assert!(any_dashed, "none of the skipping edges is dashed");
}

#[test]
fn hiding_a_ref_removes_only_its_commits() {
    let o = open("hide");
    let s = o.call("set_view", json!({ "hidden": ["refs/heads/pages"], "filter": {} })).unwrap();
    assert_eq!(s["commits"].as_u64().unwrap(), o.summary["commits"].as_u64().unwrap() - 1);
    let pages = s["refs"].as_array().unwrap().iter().find(|r| r["name"] == "pages").unwrap();
    assert_eq!(pages["hidden"], true, "hidden refs must stay in the list so they can be shown again");
}

#[test]
fn hiding_the_current_branch_hides_it_too() {
    // "Show only this branch" hides every other ref. If the current branch (HEAD) is among the hidden, it must not be drawn.
    let o = open("only");
    let head = o.fixture.git_text(&["symbolic-ref", "HEAD"]).trim().to_string();
    assert_ne!(head, "refs/heads/pages");
    let others: Vec<String> = o.summary["refs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["fullName"].as_str().unwrap().to_string())
        .filter(|name| name != "refs/heads/pages")
        .collect();
    assert!(others.contains(&head), "{others:?}");
    let s = o.call("set_view", json!({ "hidden": others, "filter": {} })).unwrap();
    let expected: u64 = o.fixture.git_text(&["rev-list", "--count", "refs/heads/pages"]).trim().parse().unwrap();
    assert_eq!(s["commits"].as_u64().unwrap(), expected);

    // Hiding everything gives an empty graph. Not an error.
    let all: Vec<&str> = o.summary["refs"].as_array().unwrap().iter().map(|r| r["fullName"].as_str().unwrap()).collect();
    let s = o.call("set_view", json!({ "hidden": all, "filter": {} })).unwrap();
    assert_eq!(s["commits"], 0);
}

#[test]
fn search_and_locate() {
    let o = open("search");
    let g = &o.summary["generation"];
    let hits = o.call("search", json!({ "generation": g, "query": "rename" })).unwrap();
    assert_eq!(hits["rows"].as_array().unwrap().len(), 2, "{hits}");
    let id = o.id_of("Octopus merge");
    let by_id = o.call("search", json!({ "generation": g, "query": &id[..10] })).unwrap();
    assert_eq!(by_id["rows"].as_array().unwrap().len(), 1);
    let located = o.call("locate", json!({ "ids": [id, "0000000000000000000000000000000000000000"] })).unwrap();
    assert_eq!(located["rows"][0], by_id["rows"][0]);
    assert_eq!(located["rows"][1], Value::Null);
}

#[test]
fn commit_detail_and_changed_files() {
    let o = open("detail");
    let id = o.id_of("Rename numbers.txt");
    let d = o.call("commit_detail", json!({ "id": id })).unwrap();
    assert_eq!(d["author"]["name"], "Hana Kim");
    assert_eq!(d["committer"]["email"], "duri@example.test");
    assert_eq!(d["author"]["offset"], 9 * 3600);
    assert_eq!(d["parents"].as_array().unwrap().len(), 1);
    assert!(d["refs"].as_array().unwrap().iter().any(|r| r["name"] == "feature/rename"));

    let files = o.call("commit_files", json!({ "id": id })).unwrap();
    assert_eq!(files["total"], 2);
    let renamed = files["files"].as_array().unwrap().iter().find(|f| f["status"] == "R").unwrap();
    assert_eq!((renamed["path"].as_str(), renamed["oldPath"].as_str()), (Some("digits.txt"), Some("numbers.txt")));
    assert_eq!((renamed["added"].as_u64(), renamed["removed"].as_u64()), (Some(1), Some(0)));

    let files = o.call("commit_files", json!({ "id": o.id_of("Delete a file") })).unwrap();
    let binary = files["files"].as_array().unwrap().iter().find(|f| f["path"] == "blob.bin").unwrap();
    assert_eq!(binary["binary"], true);
}

#[test]
fn file_diff_keeps_line_endings_out_of_the_text_but_flags_missing_newline() {
    let o = open("diff");
    let id = o.id_of("Edit lines, CRLF");
    let d = o.call("file_diff", json!({ "id": id, "path": "crlf.txt" })).unwrap();
    let lines = d["hunks"][0]["lines"].as_array().unwrap();
    let texts: Vec<(&str, &str)> = lines.iter().map(|l| (l["k"].as_str().unwrap(), l["t"].as_str().unwrap())).collect();
    assert_eq!(texts, vec![(" ", "alpha"), ("-", "beta"), ("+", "BETA"), (" ", "gamma")]);
    assert_eq!((d["added"].as_u64(), d["removed"].as_u64()), (Some(1), Some(1)));

    let d = o.call("file_diff", json!({ "id": id, "path": "no-eol.txt" })).unwrap();
    let lines = d["hunks"][0]["lines"].as_array().unwrap();
    assert_eq!(lines[0]["noEol"], true, "the old last line had no trailing newline");
    assert_eq!(lines.last().unwrap()["noEol"], true);

    // Widening the context makes the hunk the whole file.
    let d = o.call("file_diff", json!({ "id": id, "path": "numbers.txt", "context": 100 })).unwrap();
    assert_eq!(d["hunks"][0]["lines"].as_array().unwrap().len(), 12);

    let d = o.call("file_diff", json!({ "id": o.id_of("Delete a file"), "path": "blob.bin" })).unwrap();
    assert_eq!(d["binary"], true);
    assert_eq!(d["hunks"].as_array().unwrap().len(), 0);
}

#[test]
fn diff_tokens_line_up_with_diff_lines() {
    let o = open("tokens");
    let id = o.id_of("main: grow main.rs");
    let d = o.call("file_diff", json!({ "id": id, "path": "main.rs" })).unwrap();
    assert_eq!(d["language"], "Rust");
    let t = o.call("diff_tokens", json!({ "id": id, "path": "main.rs" })).unwrap();
    let lines = d["hunks"][0]["lines"].as_array().unwrap();
    let tokens = t["hunks"][0].as_array().unwrap();
    assert_eq!(lines.len(), tokens.len());
    for (line, token) in lines.iter().zip(tokens) {
        let total: u64 = token.as_array().unwrap().chunks(2).map(|c| c[0].as_u64().unwrap()).sum();
        assert_eq!(total as usize, line["t"].as_str().unwrap().encode_utf16().count(), "{line}");
    }
    // Requests made after viewing another diff are discarded.
    let err = o.call("diff_tokens", json!({ "id": id, "path": "empty.txt" })).unwrap_err();
    assert_eq!(err.code, "stale");
}

#[test]
fn file_viewer_reads_every_kind() {
    let o = open("files");
    let legacy = o.file("Rename numbers.txt", "legacy.c");
    let info = o.call("file_open", json!({ "file": legacy })).unwrap();
    assert_eq!((info["kind"].as_str(), info["encoding"].as_str()), (Some("text"), Some("EUC-KR")));
    assert_eq!((info["guessed"].as_bool(), info["lines"].as_u64(), info["language"].as_str()), (Some(true), Some(2), Some("C")));
    let lines = o.call("file_lines", json!({ "file": legacy, "start": 0, "count": 50 })).unwrap();
    assert_eq!(lines["lines"][0]["t"], "// 주석: 사용자 정의 테이블");
    let tokens = o.call("file_tokens", json!({ "file": legacy, "start": 0, "count": 50 })).unwrap();
    assert_eq!(tokens["tokens"].as_array().unwrap().len(), 2);
    let found = o.call("file_search", json!({ "file": legacy, "query": "VALUE" })).unwrap();
    assert_eq!(found["lines"], json!([1]));

    let forced = json!({ "commit": legacy["commit"], "path": "legacy.c", "encoding": "utf-8" });
    let info = o.call("file_open", json!({ "file": forced })).unwrap();
    assert_eq!((info["encoding"].as_str(), info["hadErrors"].as_bool()), (Some("UTF-8"), Some(true)));

    let head = "Delete a file";
    assert_eq!(o.call("file_open", json!({ "file": o.file(head, "blob.bin") })).unwrap()["kind"], "binary");
    let lfs = o.call("file_open", json!({ "file": o.file(head, "big.psd") })).unwrap();
    assert_eq!((lfs["kind"].as_str(), lfs["lfsSize"].as_u64()), (Some("lfs"), Some(123_456_789)));
    let korean = o.call("file_lines", json!({ "file": o.file(head, "문서/읽어보기.md"), "start": 0, "count": 1 })).unwrap();
    assert_eq!(korean["lines"][0]["t"], "# 한글 경로");

    // Working-folder files. Paths pointing outside the repository are rejected.
    let work = json!({ "commit": null, "path": "main.rs", "encoding": null });
    assert_eq!(o.call("file_open", json!({ "file": work })).unwrap()["lines"], 7);
    let escape = json!({ "commit": null, "path": "../outside", "encoding": null });
    assert!(o.call("file_open", json!({ "file": escape })).is_err());
    let missing = o.call("file_open", json!({ "file": o.file(head, "nope.txt") })).unwrap_err();
    assert_eq!(missing.code, "git");
}

#[test]
fn long_lines_are_cut_and_huge_files_do_not_stall() {
    let o = open("big");
    // Put a file with one 1 MB line and a file with 200k lines in the working folder.
    std::fs::write(o.fixture.dir.join("one-line.js"), "x".repeat(1024 * 1024)).unwrap();
    std::fs::write(o.fixture.dir.join("many.txt"), "line\n".repeat(200_000)).unwrap();
    let started = Instant::now();
    let one = json!({ "commit": null, "path": "one-line.js", "encoding": null });
    let lines = o.call("file_lines", json!({ "file": one, "start": 0, "count": 10 })).unwrap();
    assert_eq!(lines["lines"][0]["t"].as_str().unwrap().len(), 5000);
    assert_eq!(lines["lines"][0]["cut"], 1024 * 1024 - 5000);
    let many = json!({ "commit": null, "path": "many.txt", "encoding": null });
    assert_eq!(o.call("file_open", json!({ "file": many })).unwrap()["lines"], 200_000);
    let tail = o.call("file_lines", json!({ "file": many, "start": 199_990, "count": 100 })).unwrap();
    assert_eq!(tail["lines"].as_array().unwrap().len(), 10);
    assert!(started.elapsed() < Duration::from_secs(2), "{:?}", started.elapsed());
}

#[test]
fn outside_commit_raises_repo_changed_and_keeps_ids_locatable() {
    let o = open("watch");
    let before = o.id_of("Octopus merge");
    std::fs::write(o.fixture.dir.join("new.txt"), "x\n").unwrap();
    o.fixture.git(&["add", "new.txt"]);
    o.fixture.git(&["-c", "commit.gpgsign=false", "commit", "-q", "-m", "밖에서 한 커밋"]);

    let deadline = Instant::now() + Duration::from_secs(5);
    let generation = loop {
        let graph_changed = o.events.lock().unwrap().iter().rev().find_map(|e| match e {
            Event::RepoChanged { generation, .. } => Some(*generation),
            _ => None,
        });
        if let Some(generation) = graph_changed {
            break generation;
        }
        assert!(Instant::now() < deadline, "repo-changed didn't arrive within 5 s");
        std::thread::sleep(Duration::from_millis(50));
    };
    let s = o.call("summary", json!({})).unwrap();
    assert_eq!(s["generation"], generation);
    assert_eq!(s["commits"].as_u64().unwrap(), o.summary["commits"].as_u64().unwrap() + 1);
    // The commit being viewed only moved down one row and can still be found.
    let located = o.call("locate", json!({ "ids": [before] })).unwrap();
    assert!(located["rows"][0].is_u64());

    // Index-only changes don't swap the graph. Only a working-folder status change event arrives.
    std::thread::sleep(Duration::from_millis(600));
    let count = |want_graph: bool| {
        o.events.lock().unwrap().iter().filter(|e| matches!(e, Event::RepoChanged { .. }) == want_graph).count()
    };
    let (graph_before, work_before) = (count(true), count(false));
    std::fs::write(o.fixture.dir.join("staged.txt"), "y\n").unwrap();
    o.fixture.git(&["add", "staged.txt"]);
    std::thread::sleep(Duration::from_millis(900));
    assert_eq!(count(true), graph_before);
    assert!(count(false) > work_before, "the index changed but work-changed didn't arrive");
}

/// A linked worktree keeps its own `HEAD` and index in `.git/worktrees/<id>/`, apart from the shared refs.
#[test]
fn linked_worktree_head_change_raises_repo_changed() {
    let fixture = support::Fixture::new("linked-worktree");
    let wt = fixture.dir.join("linked");
    fixture.git(&["worktree", "add", "-q", "--detach", wt.to_str().unwrap(), "main"]);
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    let manager = Manager::new(move |e| sink.lock().unwrap().push(e));
    let summary = dispatch(&manager, "open_repo", json!({ "path": wt })).unwrap();
    assert_eq!(summary["path"].as_str().map(std::path::Path::new), Some(wt.as_path()));

    // Moving only this worktree's detached HEAD touches no shared ref.
    fixture.git(&["-C", wt.to_str().unwrap(), "switch", "-q", "--detach", "main~1"]);

    let wait_for = |want: fn(&Event) -> bool, what: &str| {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !events.lock().unwrap().iter().any(want) {
            assert!(Instant::now() < deadline, "{what} didn't arrive within 5 s");
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    wait_for(|e| matches!(e, Event::RepoChanged { .. }), "repo-changed after the worktree's HEAD moved");

    // Staging in the worktree writes only its own index.
    events.lock().unwrap().clear();
    std::fs::write(wt.join("staged-in-linked.txt"), "y\n").unwrap();
    fixture.git(&["-C", wt.to_str().unwrap(), "add", "staged-in-linked.txt"]);
    wait_for(|e| matches!(e, Event::WorkChanged { .. }), "work-changed after the worktree's index changed");
}

/// git deletes `<common>/worktrees` with the last linked worktree. When a worktree is added again, the folder is
/// watched again: locking it afterwards, which writes only `<common>/worktrees/<id>/locked`, is still noticed.
#[test]
fn worktrees_folder_is_watched_again_after_the_last_worktree_goes() {
    let o = open("worktrees-rewatch");
    let wt = o.fixture.dir.join("again");
    let wt_arg = wt.to_str().unwrap();
    // Waits for the change, then lets any late batch of the same change pass, so it isn't taken for the next one.
    let changed = |what: &str| {
        wait_for(&o.events, |e| matches!(e, Event::WorktreesChanged { .. }), what);
        std::thread::sleep(Duration::from_millis(600));
        o.events.lock().unwrap().clear();
    };

    o.fixture.git(&["worktree", "add", "-q", "-b", "wt/again", wt_arg]);
    changed("worktrees-changed after the first add");
    o.fixture.git(&["worktree", "remove", wt_arg]);
    changed("worktrees-changed after removing the last worktree");
    assert!(!o.fixture.dir.join(".git/worktrees").exists(), "git kept the empty worktrees folder");

    o.fixture.git(&["worktree", "add", "-q", wt_arg, "wt/again"]);
    changed("worktrees-changed after adding again");
    o.fixture.git(&["worktree", "lock", wt_arg]);
    changed("worktrees-changed after locking");
    assert!(o.call("worktrees", json!({})).unwrap()[1]["locked"].is_string());
}

/// From a linked worktree's session, the other worktrees' git folders sit next to its own. Staging in another worktree
/// writes only that worktree's index and must not look like a change here; staging here still does.
#[test]
fn another_worktrees_index_is_not_this_sessions_change() {
    let fixture = support::Fixture::new("linked-others");
    let mine = fixture.dir.join("mine");
    let other = fixture.dir.join("other");
    fixture.git(&["worktree", "add", "-q", "--detach", mine.to_str().unwrap()]);
    fixture.git(&["worktree", "add", "-q", "--detach", other.to_str().unwrap()]);
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    let manager = Manager::new(move |e| sink.lock().unwrap().push(e));
    dispatch(&manager, "open_repo", json!({ "path": mine })).unwrap();
    let work = |events: &Mutex<Vec<Event>>| events.lock().unwrap().iter().filter(|e| matches!(e, Event::WorkChanged { .. })).count();

    std::fs::write(other.join("staged-elsewhere.txt"), "y\n").unwrap();
    fixture.git(&["-C", other.to_str().unwrap(), "add", "staged-elsewhere.txt"]);
    std::thread::sleep(Duration::from_millis(900));
    assert_eq!(work(&events), 0, "another worktree's index raised work-changed");

    std::fs::write(mine.join("staged-here.txt"), "y\n").unwrap();
    fixture.git(&["-C", mine.to_str().unwrap(), "add", "staged-here.txt"]);
    wait_for(&events, |e| matches!(e, Event::WorkChanged { .. }), "work-changed after this worktree's index changed");
}

/// Waits until an event matching `want` has arrived.
fn wait_for(events: &Mutex<Vec<Event>>, want: impl Fn(&Event) -> bool, what: &str) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !events.lock().unwrap().iter().any(&want) {
        assert!(Instant::now() < deadline, "{what} didn't arrive within 5 s");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn worktrees_are_listed_drawn_and_hideable() {
    let o = open("worktrees");
    let wt = o.fixture.dir.join("linked");
    let wt_arg = wt.to_str().unwrap();
    o.fixture.git(&["worktree", "add", "-q", wt_arg, "topic/a"]);
    // A commit only the linked worktree's detached HEAD reaches.
    o.fixture.git(&["-C", wt_arg, "switch", "-q", "--detach"]);
    std::fs::write(wt.join("only-here.txt"), "x\n").unwrap();
    o.fixture.git(&["-C", wt_arg, "add", "only-here.txt"]);
    o.fixture.git(&["-C", wt_arg, "-c", "commit.gpgsign=false", "commit", "-q", "-m", "Only on the linked worktree"]);
    std::fs::write(wt.join("dirty.txt"), "y\n").unwrap();
    let only = o.fixture.git_text(&["-C", wt_arg, "rev-parse", "HEAD"]).trim().to_owned();

    // Listed: main first and current, then the linked one with its change count.
    let list = o.call("worktrees", json!({})).unwrap();
    let list = list.as_array().unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!((list[0]["main"].as_bool(), list[0]["current"].as_bool(), list[0]["branch"].as_str()), (Some(true), Some(true), Some("main")));
    assert_eq!(list[0]["changes"], Value::Null);
    assert_eq!(list[1]["path"].as_str().map(std::path::Path::new), Some(wt.as_path()));
    assert_eq!((list[1]["name"].as_str(), list[1]["branch"].as_str()), (Some("linked"), None));
    assert_eq!((list[1]["nested"].as_bool(), list[1]["hidden"].as_bool()), (Some(true), Some(false)));
    assert_eq!(list[1]["changes"], 1);

    // Drawn: the commit only the other worktree's HEAD reaches is in the graph, with a worktree badge.
    let want = o.summary["commits"].as_u64().unwrap() + 1;
    let deadline = Instant::now() + Duration::from_secs(5);
    let s = loop {
        let s = o.call("summary", json!({})).unwrap();
        if s["commits"] == want {
            break s;
        }
        assert!(Instant::now() < deadline, "the other worktree's commit wasn't drawn within 5 s: {}", s["commits"]);
        std::thread::sleep(Duration::from_millis(50));
    };
    let badge = s["refs"].as_array().unwrap().iter().find(|r| r["kind"] == "worktree").expect("a worktree ref").clone();
    assert_eq!((badge["name"].as_str(), badge["target"].as_str()), (Some("linked"), Some(only.as_str())));
    let row = o.call("locate", json!({ "ids": [only] })).unwrap()["rows"][0].as_u64().unwrap();
    let rows = o.call("graph_rows", json!({ "generation": s["generation"], "offset": row, "limit": 1 })).unwrap();
    assert!(rows["rows"][0]["refs"].as_array().unwrap().iter().any(|r| r["kind"] == "worktree" && r["name"] == "linked"));

    // Hideable like a branch: the commit leaves the graph.
    let hidden = o.call("set_view", json!({ "hidden": [badge["fullName"]] })).unwrap();
    assert_eq!(hidden["commits"], o.summary["commits"]);
    assert_eq!(o.call("worktrees", json!({})).unwrap()[1]["hidden"], true);
}

#[test]
fn branches_checked_out_elsewhere_are_marked_and_refused() {
    let o = open("worktree-branch");
    let wt = o.fixture.dir.join("linked");
    o.fixture.git(&["worktree", "add", "-q", wt.to_str().unwrap(), "topic/a"]);

    let list = o.call("branches", json!({})).unwrap();
    let by_name = |name: &str| list["branches"].as_array().unwrap().iter().find(|b| b["name"] == name).unwrap().clone();
    assert_eq!(by_name("topic/a")["worktree"].as_str().map(std::path::Path::new), Some(wt.as_path()));
    assert_eq!(by_name("topic/b")["worktree"], Value::Null);
    // The current branch is checked out here, not elsewhere.
    assert_eq!(by_name("main")["worktree"], Value::Null);
    // The graph learns of the new worktree from the watcher.
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let refs = o.call("summary", json!({})).unwrap()["refs"].clone();
        let topic = refs.as_array().unwrap().iter().find(|r| r["fullName"] == "refs/heads/topic/a").unwrap().clone();
        if topic["worktree"].as_str().map(std::path::Path::new) == Some(wt.as_path()) {
            break;
        }
        assert!(Instant::now() < deadline, "topic/a wasn't marked within 5 s: {topic}");
        std::thread::sleep(Duration::from_millis(50));
    }

    assert_eq!(o.call("branch_switch", json!({ "name": "topic/a" })).unwrap_err().code, "branch-in-worktree");
    assert_eq!(o.call("branch_delete", json!({ "name": "topic/a", "force": true })).unwrap_err().code, "branch-in-worktree");
}

#[test]
fn other_worktrees_head_changes_reach_the_main_session_but_their_index_does_not() {
    let o = open("worktree-watch");
    let wt = o.fixture.dir.join("linked");
    let wt_arg = wt.to_str().unwrap();
    // Added after the session opened: `<common>/worktrees` didn't exist yet.
    o.fixture.git(&["worktree", "add", "-q", wt_arg, "topic/a"]);
    wait_for(&o.events, |e| matches!(e, Event::WorktreesChanged { .. }), "worktrees-changed after adding a worktree");

    // Their index: nothing for this session.
    std::thread::sleep(Duration::from_millis(600));
    o.events.lock().unwrap().clear();
    std::fs::write(wt.join("staged.txt"), "y\n").unwrap();
    o.fixture.git(&["-C", wt_arg, "add", "staged.txt"]);
    std::thread::sleep(Duration::from_millis(900));
    assert!(o.events.lock().unwrap().is_empty(), "another worktree's index raised {:?}", o.events.lock().unwrap());

    // Their HEAD: the worktree list and the branch markers change.
    o.fixture.git(&["-C", wt_arg, "switch", "-q", "topic/b"]);
    wait_for(&o.events, |e| matches!(e, Event::WorktreesChanged { .. }), "worktrees-changed after another worktree switched");
    wait_for(&o.events, |e| matches!(e, Event::RepoChanged { .. }), "repo-changed after a branch moved to another worktree");
    let refs = o.call("summary", json!({})).unwrap()["refs"].clone();
    let marked = |name: &str| refs.as_array().unwrap().iter().find(|r| r["fullName"] == name).unwrap()["worktree"].is_string();
    assert!(marked("refs/heads/topic/b") && !marked("refs/heads/topic/a"));
}

#[test]
fn worktrees_are_suggested_added_and_removed() {
    let o = open("worktree-add");
    let parent = o.fixture.dir.parent().unwrap();
    let name = o.fixture.dir.file_name().unwrap().to_string_lossy().into_owned();

    // Next to the repository when asked, one folder deep, numbered when taken.
    let suggested = o.call("worktree_suggest", json!({ "branch": "feature/x y", "location": "sibling" })).unwrap();
    assert_eq!(suggested.as_str().map(std::path::Path::new), Some(parent.join(format!("{name}-feature-x-y")).as_path()));
    let taken = parent.join(format!("{name}-taken"));
    std::fs::create_dir_all(&taken).unwrap();
    let numbered = o.call("worktree_suggest", json!({ "branch": "taken", "location": "sibling" })).unwrap();
    assert_eq!(numbered.as_str().map(std::path::Path::new), Some(parent.join(format!("{name}-taken-2")).as_path()));
    std::fs::remove_dir_all(&taken).unwrap();

    // Added with a new branch inside the fixture, so it is cleaned up with it.
    let wt = o.fixture.dir.join("added");
    let wt_str = wt.to_str().unwrap();
    let added = o.call("worktree_add", json!({ "path": wt_str, "newBranch": "wt/new", "start": "topic/a" })).unwrap();
    assert_eq!(added.as_str(), Some(wt_str));
    assert_eq!(o.fixture.git_text(&["-C", wt_str, "branch", "--show-current"]).trim(), "wt/new");
    let summary = o.call("summary", json!({})).unwrap();
    assert_eq!(summary["main"].as_str().map(std::path::Path::new), Some(o.fixture.dir.as_path()));
    assert_eq!(summary["repoName"].as_str(), Some(name.as_str()));

    // The linked worktree's own session knows its family.
    let linked = dispatch(&o.manager, "open_repo", json!({ "path": wt_str })).unwrap();
    assert_eq!(linked["main"], summary["main"]);
    assert_eq!(linked["common"], summary["common"]);
    assert_eq!(linked["name"].as_str(), Some("added"));

    // A change and a commit only this worktree has show in the preview.
    std::fs::write(wt.join("loose.txt"), "x\n").unwrap();
    o.fixture.git(&["-C", wt_str, "commit", "-q", "--allow-empty", "-m", "Only on wt/new"]);
    let preview = o.call("worktree_remove_preview", json!({ "path": wt_str })).unwrap();
    assert_eq!((preview["branch"].as_str(), preview["unique"].as_u64()), (Some("wt/new"), Some(1)));
    assert_eq!((preview["changes"][0].as_str(), preview["changesTotal"].as_u64()), (Some("loose.txt"), Some(1)));

    // The branch with its own commit is kept even when asked to delete it, and a locked worktree stays. Neither refusal
    // closes the worktree's own session.
    let alive = || dispatch(&o.manager, "summary", json!({ "session": linked["session"] })).is_ok();
    assert_eq!(o.call("worktree_remove", json!({ "path": wt_str, "force": true, "deleteBranch": true })).unwrap_err().code, "bad-request");
    assert!(alive(), "a refused removal closed the worktree's session");
    o.call("worktree_lock", json!({ "path": wt_str, "lock": true })).unwrap();
    assert_eq!(o.call("worktree_remove", json!({ "path": wt_str, "force": true })).unwrap_err().code, "bad-request");
    assert!(alive(), "a refused removal closed the worktree's session");
    o.call("worktree_lock", json!({ "path": wt_str, "lock": false })).unwrap();
    // Changes stop a plain removal, also before the worktree's session is closed.
    assert_eq!(o.call("worktree_remove", json!({ "path": wt_str })).unwrap_err().code, "local-changes");
    assert!(alive(), "a refused removal closed the worktree's session");
    let removal = json!({ "path": wt_str, "force": true, "token": preview["token"] });
    std::fs::write(wt.join("loose.txt"), "y\n").unwrap();
    assert_eq!(o.call("worktree_remove", removal.clone()).unwrap_err().code, "preview-changed");
    assert!(alive());
    std::fs::write(wt.join("loose.txt"), "x\n").unwrap();
    let list = o.call("worktree_remove", removal).unwrap();
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert!(!wt.exists());
    // Its session was closed with it.
    assert_eq!(dispatch(&o.manager, "summary", json!({ "session": linked["session"] })).unwrap_err().code, "not-found");
    assert!(o.fixture.git_text(&["branch", "--list", "wt/new"]).contains("wt/new"));

    // A worktree on a branch with nothing of its own can take the branch with it, and undo brings the branch back.
    o.call("worktree_add", json!({ "path": wt_str, "branch": "topic/b" })).unwrap();
    let list = o.call("worktree_remove", json!({ "path": wt_str, "deleteBranch": true })).unwrap();
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert!(o.fixture.git_text(&["branch", "--list", "topic/b"]).is_empty());
    o.call("op_undo", json!({})).unwrap();
    assert!(o.fixture.git_text(&["branch", "--list", "topic/b"]).contains("topic/b"));

    // Neither the main worktree nor the one being viewed can be removed from here.
    let main = o.fixture.dir.to_str().unwrap();
    assert_eq!(o.call("worktree_remove", json!({ "path": main })).unwrap_err().code, "bad-request");
}

/// Switching between one repository's worktrees evicts those worktrees' sessions, not another repository's.
#[test]
fn worktree_sessions_are_evicted_before_other_repositories() {
    let other = open("evict-other");
    let family = support::Fixture::new("evict-family");
    let main = dispatch(&other.manager, "open_repo", json!({ "path": family.dir })).unwrap();
    let mut linked = Vec::new();
    for i in 0..ctxcairn_session::MAX_SESSIONS {
        let wt = family.dir.join(format!("wt{i}"));
        family.git(&["worktree", "add", "-q", "--detach", wt.to_str().unwrap()]);
        linked.push(dispatch(&other.manager, "open_repo", json!({ "path": wt })).unwrap());
    }
    let alive = |s: &Value| dispatch(&other.manager, "summary", json!({ "session": s["session"] })).is_ok();
    assert!(alive(&other.summary), "the other repository was evicted");
    assert!(alive(&main) && alive(linked.last().unwrap()));
    assert!(!alive(&linked[0]), "the oldest linked worktree should have gone first");
}

#[test]
fn worktrees_are_locked_unlocked_and_pruned() {
    let o = open("worktree-prune");
    let parent = o.fixture.dir.parent().unwrap();
    let base = parent.join(format!("ctxcairn-wt-base-{}", std::process::id()));
    // A base folder from settings replaces "next to the repository".
    let name = o.fixture.dir.file_name().unwrap().to_string_lossy().into_owned();
    let suggested = o.call("worktree_suggest", json!({ "branch": "x", "base": base })).unwrap();
    assert_eq!(suggested.as_str().map(std::path::Path::new), Some(base.join(format!("{name}-x")).as_path()));
    assert_eq!(o.call("worktree_suggest", json!({ "branch": "x", "base": "relative/dir" })).unwrap_err().code, "bad-request");

    let wt = o.fixture.dir.join("gone");
    let wt_str = wt.to_str().unwrap();
    o.call("worktree_add", json!({ "path": wt_str, "detach": true })).unwrap();
    let list = o.call("worktree_lock", json!({ "path": wt_str, "lock": true, "reason": "on a removable disk" })).unwrap();
    assert_eq!(list[1]["locked"].as_str(), Some("on a removable disk"));
    assert_eq!(o.call("worktree_lock", json!({ "path": o.fixture.dir, "lock": true })).unwrap_err().code, "bad-request");

    // Its folder disappears outside the app. Locked, it isn't pruned.
    std::fs::remove_dir_all(&wt).unwrap();
    assert_eq!(o.call("worktree_prune", json!({ "dryRun": true })).unwrap(), json!([]));
    let list = o.call("worktree_lock", json!({ "path": wt_str, "lock": false })).unwrap();
    assert_eq!((list[1]["locked"].is_null(), list[1]["prunable"].as_bool()), (true, Some(true)));

    // A dry run says what would go and changes nothing; then it goes.
    let report = o.call("worktree_prune", json!({ "dryRun": true })).unwrap();
    assert_eq!(report.as_array().unwrap().len(), 1, "{report}");
    assert_eq!(o.call("worktrees", json!({})).unwrap().as_array().unwrap().len(), 2);
    o.call("worktree_prune", json!({})).unwrap();
    assert_eq!(o.call("worktrees", json!({})).unwrap().as_array().unwrap().len(), 1);
}

/// Worktrees go to `.worktrees/` inside the repository by default, which git is told to ignore.
#[test]
fn worktrees_inside_the_repository_are_ignored_and_tidied_up() {
    let o = open("worktree-inside");
    let inside = o.fixture.dir.join(".worktrees");
    let suggested = o.call("worktree_suggest", json!({ "branch": "feature/x" })).unwrap();
    assert_eq!(suggested.as_str().map(std::path::Path::new), Some(inside.join("feature-x").as_path()));
    let sibling = o.call("worktree_suggest", json!({ "branch": "feature/x", "location": "sibling" })).unwrap();
    assert!(!std::path::Path::new(sibling.as_str().unwrap()).starts_with(&o.fixture.dir));

    // A CRLF `.gitignore` with a blank line, as checked out on Windows, doesn't count as ignoring the folder.
    std::fs::write(o.fixture.dir.join(".gitignore"), "*.tmp\r\n\r\n*.bak\r\n").unwrap();
    let a = inside.join("a");
    let b = inside.join("b");
    o.call("worktree_add", json!({ "path": a, "newBranch": "wt/a" })).unwrap();
    o.call("worktree_add", json!({ "path": b, "newBranch": "wt/b" })).unwrap();
    // One rule, added once, in the repository's own exclude file; the main worktree doesn't see the folder.
    let exclude = std::fs::read_to_string(o.fixture.dir.join(".git/info/exclude")).unwrap();
    assert_eq!(exclude.matches("/.worktrees/").count(), 1, "{exclude}");
    let status = o.call("status", json!({})).unwrap();
    assert!(status["untracked"].as_array().unwrap().iter().all(|e| !e["path"].as_str().unwrap().starts_with(".worktrees")));

    // Removing the last one takes the empty folder with it.
    o.call("worktree_remove", json!({ "path": a })).unwrap();
    assert!(inside.exists());
    o.call("worktree_remove", json!({ "path": b })).unwrap();
    assert!(!inside.exists());
}

/// Moving a repository with its worktrees inside breaks their absolute links. The folder is found again in
/// `.worktrees/` and repaired, not pruned.
#[test]
fn worktrees_moved_with_the_repository_can_be_repaired() {
    let fixture = support::Fixture::new("worktree-moved");
    let wt = fixture.dir.join(".worktrees/inner");
    fixture.git(&["worktree", "add", "-q", "-b", "wt/inner", wt.to_str().unwrap()]);
    // Moved back when done, so the fixture cleans up after itself.
    struct Moved(std::path::PathBuf, std::path::PathBuf);
    impl Drop for Moved {
        fn drop(&mut self) {
            let _ = std::fs::rename(&self.1, &self.0);
        }
    }
    let moved = Moved(fixture.dir.clone(), fixture.dir.with_file_name(format!("{}-moved", fixture.dir.file_name().unwrap().to_string_lossy())));
    std::fs::rename(&moved.0, &moved.1).unwrap();

    let manager = Manager::new(|_| {});
    let s = dispatch(&manager, "open_repo", json!({ "path": moved.1 })).unwrap();
    let call = |command: &str, mut input: Value| {
        input["session"] = s["session"].clone();
        dispatch(&manager, command, input)
    };
    let list = call("worktrees", json!({})).unwrap();
    let broken = &list[1];
    assert_eq!(broken["prunable"], true);
    let new_place = moved.1.join(".worktrees/inner");
    assert_eq!(broken["movedTo"].as_str().map(std::path::Path::new), Some(new_place.as_path()));

    let list = call("worktree_repair", json!({ "path": broken["path"] })).unwrap();
    assert_eq!((list[1]["prunable"].as_bool(), list[1]["movedTo"].is_null()), (Some(false), true));
    assert_eq!(list[1]["path"].as_str().map(std::path::Path::new), Some(new_place.as_path()));
    // Repair rewrites only the worktree's `gitdir` file. The watcher sees it, and the graph's ref for that worktree
    // follows to the new place without anything else asking.
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let s = call("summary", json!({})).unwrap();
        let refs = s["refs"].as_array().unwrap();
        if refs.iter().any(|r| r["worktree"].as_str().map(std::path::Path::new) == Some(new_place.as_path())) {
            break;
        }
        assert!(Instant::now() < deadline, "the graph kept the old worktree path: {}", s["refs"]);
        std::thread::sleep(Duration::from_millis(50));
    }
    // The worktree works again on its own.
    assert!(dispatch(&manager, "open_repo", json!({ "path": new_place })).is_ok());
}

#[test]
fn two_sessions_do_not_mix() {
    let a = open("mix-a");
    let other = support::Fixture::new("mix-b");
    other.git(&["checkout", "-q", "pages"]);
    other.git(&["branch", "-q", "-D", "main", "feature/rename", "topic/a", "topic/b", "topic/c"]);
    other.git(&["tag", "-d", "v0.1.0", "v0.2.0"]);
    other.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    let b = dispatch(&a.manager, "open_repo", json!({ "path": other.dir })).unwrap();
    assert_ne!(b["session"], a.summary["session"]);
    assert_eq!(b["commits"], 1);
    let rows = dispatch(&a.manager, "graph_rows", json!({ "session": b["session"], "generation": b["generation"], "offset": 0, "limit": 5 })).unwrap();
    assert_eq!(rows["rows"].as_array().unwrap().len(), 1);
    assert_eq!(a.call("summary", json!({})).unwrap()["commits"], a.summary["commits"]);
    dispatch(&a.manager, "close_repo", json!({ "session": b["session"] })).unwrap();
    let err = dispatch(&a.manager, "summary", json!({ "session": b["session"] })).unwrap_err();
    assert_eq!(err.code, "not-found");
}

#[test]
fn images_come_back_as_data_urls() {
    let o = open("image");
    // 1×1 transparent PNG.
    let png: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x01,
        0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41,
        0x54, 0x78, 0x9C, 0x62, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49,
        0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];
    std::fs::write(o.fixture.dir.join("pixel.png"), png).unwrap();
    let file = json!({ "commit": null, "path": "pixel.png", "encoding": null });
    let info = o.call("file_open", json!({ "file": file })).unwrap();
    assert_eq!(info["kind"], "image");
    assert_eq!(info["size"], png.len());
    let url = info["image"].as_str().unwrap();
    assert!(url.starts_with("data:image/png;base64,iVBORw0KGgo"), "{}", &url[..40]);

    // Same for a committed image.
    o.fixture.git(&["add", "pixel.png"]);
    o.fixture.git(&["commit", "-q", "-m", "그림 추가"]);
    let head = o.fixture.git_text(&["rev-parse", "HEAD"]);
    let file = json!({ "commit": head.trim(), "path": "pixel.png", "encoding": null });
    assert_eq!(o.call("file_open", json!({ "file": file })).unwrap()["kind"], "image");
    // In the changed-file list it shows as binary.
    let files = o.call("commit_files", json!({ "id": head.trim() })).unwrap();
    assert_eq!(files["files"][0]["binary"], true);
}

#[test]
fn pdfs_come_back_as_data_urls_with_their_info() {
    let o = open("pdf");
    let pdf = b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n1 0 obj\n<< /Type /Catalog >>\nendobj\n%%EOF\n";
    std::fs::write(o.fixture.dir.join("doc.pdf"), pdf).unwrap();
    let file = json!({ "commit": null, "path": "doc.pdf", "encoding": null });
    let info = o.call("file_open", json!({ "file": file })).unwrap();
    assert_eq!(info["kind"], "pdf");
    assert!(info["image"].as_str().unwrap().starts_with("data:application/pdf;base64,JVBERi0xLjc"));
    // The info card comes along for the footer and for when the document can't be drawn.
    assert_eq!(info["binary"]["mediaType"], "application/pdf");
}

#[test]
fn word_processor_documents_come_back_as_data_urls() {
    let o = open("documents");
    let ole = b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1\x00\x00\x00\x00";
    std::fs::write(o.fixture.dir.join("form.hwp"), ole).unwrap();
    std::fs::write(o.fixture.dir.join("old.doc"), ole).unwrap();
    std::fs::write(o.fixture.dir.join("letter.docx"), b"PK\x03\x04\x14\x00\x00\x00").unwrap();
    for (path, kind) in [("form.hwp", "hwp"), ("letter.docx", "docx"), ("old.doc", "binary")] {
        let file = json!({ "commit": null, "path": path, "encoding": null });
        let info = o.call("file_open", json!({ "file": file })).unwrap();
        assert_eq!(info["kind"], kind, "{path}");
        if kind != "binary" {
            assert!(info["image"].as_str().unwrap().starts_with("data:application/octet-stream;base64,"), "{path}");
            // The info card comes along for the footer and for when the document can't be drawn.
            assert!(info["binary"].is_object(), "{path}");
        }
    }
}

#[test]
fn heif_pictures_come_back_as_images() {
    let o = open("heif");
    std::fs::write(o.fixture.dir.join("photo.heic"), b"\x00\x00\x00\x18ftypheic\x00\x00\x00\x00").unwrap();
    let file = json!({ "commit": null, "path": "photo.heic", "encoding": null });
    let info = o.call("file_open", json!({ "file": file })).unwrap();
    assert_eq!(info["kind"], "image");
    assert!(info["image"].as_str().unwrap().starts_with("data:image/heic;base64,"));
}

#[test]
fn a_hundred_megabyte_file_opens_without_stalling() {
    let o = open("huge");
    // 100 bytes per line × 1M lines = 100 MB.
    let line = format!("{}\n", "x".repeat(99));
    let mut content = String::with_capacity(100 * 1024 * 1024);
    for _ in 0..1_000_000 {
        content.push_str(&line);
    }
    std::fs::write(o.fixture.dir.join("huge.log"), &content).unwrap();
    drop(content);
    let file = json!({ "commit": null, "path": "huge.log", "encoding": null });
    let started = Instant::now();
    let info = o.call("file_open", json!({ "file": file })).unwrap();
    let opened = started.elapsed();
    assert_eq!((info["kind"].as_str(), info["lines"].as_u64()), (Some("text"), Some(1_000_000)));
    assert_eq!(info["language"], Value::Null, "no syntax highlighting at this size");

    // Once open, any range comes back immediately.
    let started = Instant::now();
    let tail = o.call("file_lines", json!({ "file": file, "start": 999_900, "count": 200 })).unwrap();
    assert_eq!(tail["lines"].as_array().unwrap().len(), 100);
    let found = o.call("file_search", json!({ "file": file, "query": "no-such-text" })).unwrap();
    assert!(found["lines"].as_array().unwrap().is_empty());
    eprintln!("100MB file: open {opened:?}, tail page + full search {:?}", started.elapsed());
    assert!(opened < Duration::from_secs(5), "opening took {opened:?}");
}

#[test]
fn a_commit_touching_five_thousand_files_lists_quickly() {
    let o = open("wide");
    let dir = o.fixture.dir.join("wide");
    for d in 0..50 {
        let sub = dir.join(format!("d{d:02}"));
        std::fs::create_dir_all(&sub).unwrap();
        for f in 0..100 {
            std::fs::write(sub.join(format!("f{f:03}.txt")), format!("{d} {f}\nsecond line\n")).unwrap();
        }
    }
    o.fixture.git(&["add", "wide"]);
    o.fixture.git(&["commit", "-q", "-m", "파일 5천 개"]);
    let head = o.fixture.git_text(&["rev-parse", "HEAD"]);
    let started = Instant::now();
    let files = o.call("commit_files", json!({ "id": head.trim() })).unwrap();
    let took = started.elapsed();
    eprintln!("5,000-file commit: list in {took:?}");
    assert_eq!(files["total"], 5000);
    // Only up to the limit. The total is reported separately.
    assert_eq!(files["files"].as_array().unwrap().len(), 3000);
    assert!(took < Duration::from_millis(1500), "listing took {took:?}");
    // Line counts are computed only within the set time — the front ones counted, the rest uncounted.
    assert!(files["files"][0]["added"].is_u64());
    assert!(files["files"][2999]["added"].is_null());
    // The diff of any one of those files comes back immediately.
    let d = o.call("file_diff", json!({ "id": head.trim(), "path": "wide/d49/f099.txt" })).unwrap();
    assert_eq!(d["added"], 2);
}

/// A bare repository has no working folder, but its branches are listed so worktrees can be made from them. Its
/// HEAD branch isn't checked out anywhere, so it counts as free, not current.
#[test]
fn bare_repositories_list_branches_for_new_worktrees() {
    let fixture = support::Fixture::new("worktree-bare");
    let bare = fixture.dir.with_file_name(format!("{}-bare.git", fixture.dir.file_name().unwrap().to_string_lossy()));
    let wt = fixture.dir.with_file_name(format!("{}-bare-main", fixture.dir.file_name().unwrap().to_string_lossy()));
    struct Cleanup(Vec<std::path::PathBuf>);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            for dir in &self.0 {
                let _ = std::fs::remove_dir_all(dir);
            }
        }
    }
    let _cleanup = Cleanup(vec![bare.clone(), wt.clone()]);
    fixture.git(&["clone", "-q", "--bare", ".", bare.to_str().unwrap()]);
    let head = fixture.git_text(&["--git-dir", bare.to_str().unwrap(), "symbolic-ref", "--short", "HEAD"]).trim().to_owned();

    let manager = Manager::new(|_| {});
    let s = dispatch(&manager, "open_repo", json!({ "path": bare })).unwrap();
    let call = |command: &str, mut input: Value| {
        input["session"] = s["session"].clone();
        dispatch(&manager, command, input)
    };
    assert_eq!(call("status", json!({})).unwrap_err().code, "no-worktree");
    let list = call("branches", json!({})).unwrap();
    let branches = list["branches"].as_array().unwrap();
    assert!(branches.iter().any(|b| b["name"] == head.as_str()), "{list}");
    assert!(branches.iter().all(|b| b["current"] == false), "{list}");

    call("worktree_add", json!({ "path": wt, "branch": head })).unwrap();
    let list = call("branches", json!({})).unwrap();
    let taken = list["branches"].as_array().unwrap().iter().find(|b| b["name"] == head.as_str()).unwrap();
    assert_eq!(taken["worktree"].as_str().map(std::path::Path::new), Some(wt.as_path()), "{list}");
}

/// A worktree folder whose `.git` file is gone is prunable. Its changes aren't counted: `git status` there would walk
/// up and report the repository around it.
#[test]
fn a_prunable_folder_inside_the_repository_has_no_change_count() {
    let o = open("worktree-unlinked");
    let wt = o.fixture.dir.join(".worktrees/unlinked");
    o.fixture.git(&["worktree", "add", "-q", "--detach", wt.to_str().unwrap()]);
    std::fs::write(o.fixture.dir.join("changed-in-main.txt"), "x\n").unwrap();
    std::fs::remove_file(wt.join(".git")).unwrap();
    let list = o.call("worktrees", json!({})).unwrap();
    assert_eq!((list[1]["prunable"].as_bool(), &list[1]["changes"]), (Some(true), &Value::Null), "{list}");
}

/// While another worktree is mid-rebase its `HEAD` is detached, but git still holds the branch there. It is marked as
/// checked out in that worktree, so the UI offers to open the worktree instead of a switch git would refuse.
#[test]
fn a_branch_held_by_a_rebase_elsewhere_is_marked_as_checked_out() {
    let o = open("worktree-rebasing");
    let wt = o.fixture.dir.join("rebasing");
    let wt_arg = wt.to_str().unwrap();
    o.fixture.git(&["worktree", "add", "-q", wt_arg, "topic/a"]);
    // What an interactive rebase stopped partway leaves behind.
    let git_dir = o.fixture.git_text(&["-C", wt_arg, "rev-parse", "--absolute-git-dir"]).trim().to_owned();
    o.fixture.git(&["-C", wt_arg, "switch", "-q", "--detach"]);
    std::fs::create_dir_all(std::path::Path::new(&git_dir).join("rebase-merge")).unwrap();
    std::fs::write(std::path::Path::new(&git_dir).join("rebase-merge/head-name"), "refs/heads/topic/a\n").unwrap();
    let refused = std::process::Command::new("git").args(["-C", o.fixture.dir.to_str().unwrap(), "switch", "-q", "topic/a"]).output().unwrap();
    assert!(!refused.status.success(), "git switched to a branch held by a rebase");

    let list = o.call("branches", json!({})).unwrap();
    let held = list["branches"].as_array().unwrap().iter().find(|b| b["name"] == "topic/a").unwrap();
    assert_eq!(held["worktree"].as_str().map(std::path::Path::new), Some(wt.as_path()), "{list}");
    // The worktree itself still shows as detached.
    assert!(o.call("worktrees", json!({})).unwrap()[1]["branch"].is_null());
}

/// A session keeps the path it was opened with, while git writes a worktree's real path. Through a symbolic link, one
/// folder still gets one session, that session is found and closed when its worktree is removed, and a worktree added
/// under the real spelling of `.worktrees/` still gets the ignore rule.
#[cfg(unix)]
#[test]
fn worktrees_are_matched_through_a_linked_folder() {
    let o = open("worktree-linked-path");
    let name = o.fixture.dir.file_name().unwrap().to_string_lossy().into_owned();
    let link_of = |suffix: &str| o.fixture.dir.with_file_name(format!("{name}-{suffix}"));
    struct Unlink(Vec<std::path::PathBuf>);
    impl Drop for Unlink {
        fn drop(&mut self) {
            for link in &self.0 {
                let _ = std::fs::remove_file(link);
            }
        }
    }

    // Opened through a link to the worktree, found again by the real path the worktree list gives.
    let wt = o.fixture.dir.join("linked-target");
    o.fixture.git(&["worktree", "add", "-q", "--detach", wt.to_str().unwrap()]);
    let wt_link = link_of("wt-link");
    let _ = std::fs::remove_file(&wt_link);
    std::os::unix::fs::symlink(&wt, &wt_link).unwrap();
    let main_link = link_of("link");
    let _ = std::fs::remove_file(&main_link);
    std::os::unix::fs::symlink(&o.fixture.dir, &main_link).unwrap();
    let _unlink = Unlink(vec![wt_link.clone(), main_link.clone()]);

    let other = dispatch(&o.manager, "open_repo", json!({ "path": wt_link })).unwrap();
    // The same folder by its real path is the same session.
    assert_eq!(dispatch(&o.manager, "open_repo", json!({ "path": wt })).unwrap()["session"], other["session"]);
    assert_eq!(dispatch(&o.manager, "open_repo", json!({ "path": main_link })).unwrap()["session"], o.summary["session"]);
    o.call("worktree_remove", json!({ "path": wt })).unwrap();
    assert_eq!(dispatch(&o.manager, "summary", json!({ "session": other["session"] })).unwrap_err().code, "not-found");

    // The repository opened only through a link; the new worktree's path typed in its real spelling.
    let manager = Manager::new(|_| {});
    let s = dispatch(&manager, "open_repo", json!({ "path": main_link })).unwrap();
    assert_eq!(s["path"].as_str().map(std::path::Path::new), Some(main_link.as_path()));
    let real_inside = o.fixture.dir.canonicalize().unwrap().join(".worktrees/real-spelling");
    dispatch(&manager, "worktree_add", json!({ "session": s["session"], "path": real_inside, "newBranch": "wt/real" })).unwrap();
    let exclude = std::fs::read_to_string(o.fixture.dir.join(".git/info/exclude")).unwrap();
    assert!(exclude.contains("/.worktrees/"), "{exclude}");
}

#[test]
fn worktrees_start_at_tags_and_follow_remote_branches() {
    let o = open("wt-tag-remote");
    let at = |path: &str, rev: &str| o.fixture.git_text(&["-C", path, "rev-parse", rev]).trim().to_owned();
    o.fixture.git(&["tag", "-a", "v1", "-m", "v1", "topic/a"]);
    // A tag: no branch, at the tag's commit.
    let tagged = o.fixture.dir.join("tagged");
    let tagged = tagged.to_str().unwrap();
    o.call("worktree_add", json!({ "path": tagged, "detach": true, "start": "refs/tags/v1" })).unwrap();
    assert_eq!(o.fixture.git_text(&["-C", tagged, "branch", "--show-current"]).trim(), "");
    assert_eq!(at(tagged, "HEAD"), at(o.fixture.dir.to_str().unwrap(), "topic/a"));
    // A remote branch: a new local branch following it, even with automatic tracking turned off.
    o.fixture.git(&["remote", "add", "origin", "https://example.test/repo.git"]);
    o.fixture.git(&["update-ref", "refs/remotes/origin/topic/b", "topic/b"]);
    o.fixture.git(&["config", "branch.autoSetupMerge", "false"]);
    let remote = o.fixture.dir.join("remote");
    let remote = remote.to_str().unwrap();
    o.call("worktree_add", json!({ "path": remote, "newBranch": "rb", "start": "refs/remotes/origin/topic/b", "track": true })).unwrap();
    assert_eq!(o.fixture.git_text(&["-C", remote, "branch", "--show-current"]).trim(), "rb");
    assert_eq!(o.fixture.git_text(&["-C", remote, "rev-parse", "--abbrev-ref", "@{upstream}"]).trim(), "origin/topic/b");
}

#[test]
fn unshallowing_shows_the_history_that_was_cut_off() {
    let source = support::Fixture::new("shallow-source");
    let full: u64 = source.git_text(&["rev-list", "--count", "main"]).trim().parse().unwrap();
    assert!(full > 2);
    let dir = source.dir.with_file_name(format!("{}-clone", source.dir.file_name().unwrap().to_string_lossy()));
    let _ = std::fs::remove_dir_all(&dir);
    let url = format!("file://{}", source.dir.display());
    source.git(&["clone", "-q", "--depth", "1", "--branch", "main", "--single-branch", "--no-tags", &url, dir.to_str().unwrap()]);

    let manager = Manager::new(|_| {});
    let s = dispatch(&manager, "open_repo", json!({ "path": dir })).unwrap();
    assert_eq!(s["commits"], 1);
    let out = std::process::Command::new("git").args(["-C", dir.to_str().unwrap(), "fetch", "-q", "--no-tags", "--unshallow"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    // No ref moved; only `.git/shallow` went away. The watcher must still see the longer history.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let now = dispatch(&manager, "summary", json!({ "session": s["session"] })).unwrap();
        if now["commits"] == full {
            break;
        }
        assert!(Instant::now() < deadline, "still {} commits after unshallowing, expected {full}", now["commits"]);
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = std::fs::remove_dir_all(&dir);
}
