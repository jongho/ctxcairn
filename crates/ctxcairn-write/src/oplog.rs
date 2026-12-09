//! Operation log — records, one line each, what the app did to the repository.
//!
//! The basis for undo. Every write operation is recorded.
//! Accumulates as line-delimited JSON in the repository's `.git/ctxcairn/oplog.jsonl`.

use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Operation {
    /// Unix seconds.
    pub time: u64,
    /// `stage` · `unstage` · `discard` · `commit` · `amend` …
    pub kind: String,
    /// One human-readable line (path list, commit subject).
    pub summary: String,
    pub paths: Vec<String>,
    pub head_before: Option<String>,
    pub head_after: Option<String>,
    /// A non-undoable operation (discarding working-folder changes, etc.). The preview said so beforehand.
    pub irreversible: bool,

    // ── Below is used by undo. Missing fields take defaults. ──
    /// Full name of the branch HEAD pointed to (`refs/heads/x`). None for a detached HEAD.
    #[serde(default)]
    pub ref_before: Option<String>,
    #[serde(default)]
    pub ref_after: Option<String>,
    /// The index written as a tree (`git write-tree`). None during conflicts, since it can't be written.
    #[serde(default)]
    pub index_before: Option<String>,
    #[serde(default)]
    pub index_after: Option<String>,
    /// Target name of a branch operation. For a rename, `branch_to` is the new name.
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub branch_to: Option<String>,
    /// Commit the branch pointed to (for create, the one it came to point to).
    #[serde(default)]
    pub tip: Option<String>,
    /// The branch was created and switched to.
    #[serde(default)]
    pub switched: bool,
    /// The merge or rebase ended stopped on conflicts. What to undo isn't settled yet.
    #[serde(default)]
    pub partial: bool,
    /// Line number (0-based) of the operation an `undo` or `redo` record refers to.
    #[serde(default)]
    pub target: Option<u64>,
}

pub struct OpLog {
    path: PathBuf,
}

impl OpLog {
    /// `git_dir` is the repository's `.git` folder.
    pub fn new(git_dir: impl Into<PathBuf>) -> Self {
        Self { path: git_dir.into().join("ctxcairn").join("oplog.jsonl") }
    }

    pub fn now() -> u64 {
        SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
    }

    /// Failing to record doesn't turn an already finished operation into a failure. Only the result is returned.
    pub fn append(&self, operation: &Operation) -> std::io::Result<()> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut line = serde_json::to_string(operation).map_err(std::io::Error::other)?;
        line.push('\n');
        std::fs::OpenOptions::new().create(true).append(true).open(&self.path)?.write_all(line.as_bytes())
    }

    /// Oldest first. An unreadable line keeps its place as an `unreadable` entry: undo and redo point at entries by
    /// position, so dropping it would make every later one point at its neighbour.
    pub fn read(&self) -> Vec<Operation> {
        // Read as bytes: a stray invalid byte (a disk error, an editor) makes its own line unreadable, not the whole log.
        std::fs::read(&self.path)
            .map(|bytes| {
                bytes
                    .split(|&b| b == b'\n')
                    .filter(|l| !l.trim_ascii().is_empty())
                    // Strict per line: an invalid byte inside a path must not pass as a replacement character.
                    .map(|l| serde_json::from_slice(l).unwrap_or_else(|_| undo_mark(l)))
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// The kind of an entry whose line couldn't be read.
pub const UNREADABLE: &str = "unreadable";

/// A line that isn't strictly valid, kept if it is an undo or redo mark and `unreadable` otherwise.
///
/// Such a mark only says which entry was undone or redone; nothing in it is ever run. Losing it would offer an
/// operation already undone for undoing again. Its `kind` and `target` are still certain when a stray byte broke the
/// line elsewhere (its summary): they are ASCII and a number, so a bad byte inside them fails to parse instead of
/// reading as another value. Every other field of the mark is dropped.
fn undo_mark(line: &[u8]) -> Operation {
    match serde_json::from_str::<Operation>(&String::from_utf8_lossy(line)) {
        Ok(op) if (op.kind == "undo" || op.kind == "redo") && op.target.is_some() => {
            Operation { time: op.time, kind: op.kind, target: op.target, ..Default::default() }
        }
        _ => Operation { kind: UNREADABLE.to_owned(), ..Default::default() },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unreadable_line_keeps_its_place() {
        let dir = std::env::temp_dir().join(format!("ctxcairn-oplog-bad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("oplog.jsonl");
        let line = |kind: &str| serde_json::to_string(&Operation { kind: kind.to_owned(), ..Default::default() }).unwrap();
        std::fs::write(&path, format!("{}\nnot json\n{}\n", line("commit"), line("undo"))).unwrap();
        let ops = OpLog { path }.read();
        assert_eq!(ops.iter().map(|o| o.kind.as_str()).collect::<Vec<_>>(), ["commit", UNREADABLE, "undo"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_undo_mark_with_an_invalid_byte_keeps_its_target() {
        let dir = std::env::temp_dir().join(format!("ctxcairn-oplog-mark-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("oplog.jsonl");
        let mut bytes = serde_json::to_string(&Operation { kind: "commit".to_owned(), ..Default::default() }).unwrap().into_bytes();
        bytes.extend(br#"
{"time":1,"kind":"undo","summary":"un"#);
        bytes.extend([0xff]);
        bytes.extend(br#"do","paths":["a"],"head_before":null,"head_after":null,"irreversible":false,"target":0}
"#);
        std::fs::write(&path, bytes).unwrap();
        let ops = OpLog { path }.read();
        assert_eq!(ops.iter().map(|o| o.kind.as_str()).collect::<Vec<_>>(), ["commit", "undo"]);
        assert_eq!(ops[1].target, Some(0));
        assert!(ops[1].paths.is_empty() && ops[1].summary.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_invalid_byte_inside_a_value_makes_the_line_unreadable() {
        let dir = std::env::temp_dir().join(format!("ctxcairn-oplog-byte-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("oplog.jsonl");
        let mut bytes = br#"{"kind":"commit","branch":"ma"#.to_vec();
        bytes.extend([0xff, b'"', b'}', b'\n']);
        bytes.extend(serde_json::to_string(&Operation { kind: "stage".to_owned(), ..Default::default() }).unwrap().into_bytes());
        std::fs::write(&path, bytes).unwrap();
        let ops = OpLog { path }.read();
        assert_eq!(ops.iter().map(|o| o.kind.as_str()).collect::<Vec<_>>(), [UNREADABLE, "stage"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn appends_and_reads_back_in_order() {
        let dir = std::env::temp_dir().join(format!("ctxcairn-oplog-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let log = OpLog::new(&dir);
        assert!(log.read().is_empty());
        for kind in ["stage", "commit"] {
            log.append(&Operation {
                time: OpLog::now(),
                kind: kind.to_owned(),
                summary: "한 줄".to_owned(),
                paths: vec!["a.txt".to_owned()],
                head_before: None,
                head_after: Some("abc".to_owned()),
                ..Default::default()
            })
            .unwrap();
        }
        let kinds: Vec<String> = log.read().into_iter().map(|o| o.kind).collect();
        assert_eq!(kinds, ["stage", "commit"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
