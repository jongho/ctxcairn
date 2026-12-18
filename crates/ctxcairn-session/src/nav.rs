//! Moving around the graph by its shape: to where two lines of history part, the nearest place one does, or the
//! nearest merge.
//!
//! Both read the history already loaded, so they answer at once and need no working folder. While older history is
//! still being read, an answer that lies further back is not found yet.

use serde::Deserialize;
use serde_json::Value;

use ctxcairn_graph::History;

use crate::api::{Api, ApiError, json};
use crate::session::Session;

#[derive(Deserialize)]
pub struct MergeBaseIn {
    id: String,
}

/// The newest commit both HEAD and `id` come from (`git merge-base HEAD id`), or null if they share none read so far.
pub fn merge_base(session: &Session, input: MergeBaseIn) -> Api<Value> {
    let snapshot = session.snapshot();
    let history = &snapshot.pack.history;
    let (Some(head), Some(at)) = (history.head, position(history, &input.id)?) else { return json(Value::Null) };
    json(base_of(history, head, at).map(|i| history.ids[i as usize].to_string()))
}

/// Of the commits both come from, the first in topological order: no other common one can be newer, since a
/// descendant comes before its ancestors.
fn base_of(history: &History, a: u32, b: u32) -> Option<u32> {
    let n = history.len();
    let mut seen = vec![0u8; n];
    for (start, bit) in [(a, 1u8), (b, 2u8)] {
        let mut stack = vec![start];
        while let Some(i) = stack.pop() {
            let mark = &mut seen[i as usize];
            if *mark & bit != 0 {
                continue;
            }
            *mark |= bit;
            stack.extend_from_slice(history.parents.row(i as usize));
        }
    }
    seen.iter().position(|&m| m == 3).map(|i| i as u32)
}

#[derive(Deserialize)]
pub struct ForkIn {
    id: String,
    /// Toward older commits, or newer.
    older: bool,
}

/// The nearest commit along `id`'s line where history parts: one with more than one child. Older follows first
/// parents; newer follows the child that continues the line (the one whose first parent this is, in the same lane
/// where there are several). Null when the line has no such commit, or none read so far.
pub fn fork(session: &Session, input: ForkIn) -> Api<Value> {
    let snapshot = session.snapshot();
    let history = &snapshot.pack.history;
    let Some(start) = position(history, &input.id)? else { return json(Value::Null) };
    let children = child_counts(history);
    let found = if input.older {
        older_fork(history, &children, start)
    } else {
        newer_fork(history, &snapshot.pack.layout, &children, start)
    };
    json(found.map(|i| history.ids[i as usize].to_string()))
}

fn child_counts(history: &History) -> Vec<u32> {
    let mut children = vec![0u32; history.len()];
    for i in 0..history.len() {
        for &p in history.parents.row(i) {
            children[p as usize] += 1;
        }
    }
    children
}

fn older_fork(history: &History, children: &[u32], start: u32) -> Option<u32> {
    let mut at = start;
    loop {
        at = *history.parents.row(at as usize).first()?;
        if children[at as usize] > 1 {
            return Some(at);
        }
    }
}

fn newer_fork(history: &History, layout: &ctxcairn_graph::Layout, children: &[u32], start: u32) -> Option<u32> {
    let up = LineUp::new(history, layout);
    let mut at = start;
    loop {
        at = up.next(at)?;
        if children[at as usize] > 1 {
            return Some(at);
        }
    }
}

/// Walking up a line: from a commit to the child that continues it.
struct LineUp<'a> {
    layout: &'a ctxcairn_graph::Layout,
    /// The children each commit is the first parent of: offset[i]..offset[i + 1] in `list`.
    offset: Vec<u32>,
    list: Vec<u32>,
}

impl<'a> LineUp<'a> {
    fn new(history: &History, layout: &'a ctxcairn_graph::Layout) -> Self {
        let n = history.len();
        let mut offset = vec![0u32; n + 1];
        for i in 0..n {
            if let Some(&p) = history.parents.row(i).first() {
                offset[p as usize + 1] += 1;
            }
        }
        for i in 0..n {
            offset[i + 1] += offset[i];
        }
        let mut fill = offset.clone();
        let mut list = vec![0u32; offset[n] as usize];
        for i in 0..n {
            if let Some(&p) = history.parents.row(i).first() {
                list[fill[p as usize] as usize] = i as u32;
                fill[p as usize] += 1;
            }
        }
        LineUp { layout, offset, list }
    }

    fn lane(&self, i: u32) -> Option<u32> {
        ((i as usize) < self.layout.len()).then(|| ctxcairn_graph::lane_of(self.layout.lane(i as usize)) as u32)
    }

    fn next(&self, at: u32) -> Option<u32> {
        self.list[self.offset[at as usize] as usize..self.offset[at as usize + 1] as usize]
            .iter()
            .copied()
            // The one in the same lane, then the nearest: children come before their parents, so they are above.
            .min_by_key(|&c| (self.lane(c) != self.lane(at), at - c))
    }
}

#[derive(Deserialize)]
pub struct MergeIn {
    id: String,
    /// Toward older commits, or newer.
    older: bool,
}

/// The nearest merge commit (more than one parent) along `id`'s line. Older follows first parents. Newer walks up
/// the line; where the line ends, it goes on to the merge that brought it in (the nearest commit with the line's
/// last commit as a second or later parent), so on a merged branch it answers "where did this go in?". Null when
/// there is none, or none read so far.
pub fn merge(session: &Session, input: MergeIn) -> Api<Value> {
    let snapshot = session.snapshot();
    let history = &snapshot.pack.history;
    let Some(start) = position(history, &input.id)? else { return json(Value::Null) };
    let found = if input.older { older_merge(history, start) } else { newer_merge(history, &snapshot.pack.layout, start) };
    json(found.map(|i| history.ids[i as usize].to_string()))
}

/// Counting parents not read yet, as the graph does when it draws a merge: a merge whose other parent lies beyond
/// what has been read is still one.
fn is_merge(history: &History, i: u32) -> bool {
    history.parent_count(i as usize) > 1
}

fn older_merge(history: &History, start: u32) -> Option<u32> {
    let mut at = start;
    loop {
        at = *history.parents.row(at as usize).first()?;
        if is_merge(history, at) {
            return Some(at);
        }
    }
}

fn newer_merge(history: &History, layout: &ctxcairn_graph::Layout, start: u32) -> Option<u32> {
    let up = LineUp::new(history, layout);
    let mut at = start;
    loop {
        match up.next(at) {
            Some(next) => {
                at = next;
                if is_merge(history, at) {
                    return Some(at);
                }
            }
            // The line's last commit: the nearest merge that takes it in as a later parent. Children come before
            // their parents, so it is above.
            None => {
                return (0..at).rev().find(|&c| history.parents.row(c as usize).iter().skip(1).any(|&p| p == at));
            }
        }
    }
}

fn position(history: &History, hex: &str) -> Api<Option<u32>> {
    let id = gix::ObjectId::from_hex(hex.as_bytes()).map_err(|_| ApiError::new("bad-request", format!("not a commit id: {hex}")))?;
    Ok(history.position(&id))
}
