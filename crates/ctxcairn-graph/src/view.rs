//! The commits chosen from the history for display, laid out as a graph.
//!
//! Filtering happens here, not by the UI hiding rows — lanes must be reassigned on the filtered
//! subgraph so that lines don't break and no empty lanes are left behind.

use crate::{Csr, History, Layout, layout};

const NONE: u32 = u32::MAX;
/// Maximum number of "nearest kept ancestors" a removed commit passes on. Overlapping merges
/// can make the ancestor set grow without bound, so it is capped. Edges beyond the cap are not drawn.
const MAX_INHERITED: usize = 8;

pub struct View {
    /// Visible row → history index.
    pub rows: Vec<u32>,
    pub layout: Layout,
    /// History index → visible row. `u32::MAX` if filtered out.
    pos: Vec<u32>,
}

impl View {
    /// Everything, no filter.
    pub fn full(history: &History) -> Self {
        Self::unfiltered(history.len(), layout(&history.parents, &history.mainline, None))
    }

    /// Everything, no filter, with a layout built already (by the loader).
    pub fn unfiltered(rows: usize, layout: Layout) -> Self {
        Self { rows: (0..rows as u32).collect(), layout, pos: (0..rows as u32).collect() }
    }

    /// Keeps only commits with `keep[i]` true. Edges that skip removed commits become dashed.
    pub fn filtered(history: &History, keep: &[bool]) -> Self {
        let n = history.len();
        // For each removed commit, find its "nearest kept ancestors". Parents come later, so scan from the end.
        let mut inherited: Vec<Vec<u32>> = vec![Vec::new(); n];
        for c in (0..n).rev() {
            if keep[c] {
                continue;
            }
            let mut found: Vec<u32> = Vec::new();
            for &p in history.parents.row(c) {
                let candidates: &[u32] =
                    if keep[p as usize] { std::slice::from_ref(&p) } else { &inherited[p as usize] };
                for &a in candidates {
                    // Preserve order — first-parent ancestors must come first so main stays in lane 0.
                    if found.len() < MAX_INHERITED && !found.contains(&a) {
                        found.push(a);
                    }
                }
            }
            inherited[c] = found;
        }

        let mut pos = vec![NONE; n];
        let mut rows = Vec::new();
        for c in 0..n {
            if keep[c] {
                pos[c] = rows.len() as u32;
                rows.push(c as u32);
            }
        }

        let mut parents: Csr<u32> = Csr::with_capacity(rows.len(), rows.len());
        let mut dashed: Csr<bool> = Csr::with_capacity(rows.len(), rows.len());
        let mut edges: Vec<(u32, bool)> = Vec::new();
        for &c in &rows {
            edges.clear();
            for &p in history.parents.row(c as usize) {
                if keep[p as usize] {
                    // Direct edges come before skipping edges.
                    match edges.iter_mut().find(|(t, _)| *t == pos[p as usize]) {
                        Some(e) => e.1 = false,
                        None => edges.push((pos[p as usize], false)),
                    }
                } else {
                    for &a in &inherited[p as usize] {
                        if !edges.iter().any(|(t, _)| *t == pos[a as usize]) {
                            edges.push((pos[a as usize], true));
                        }
                    }
                }
            }
            parents.push_row(edges.iter().map(|e| e.0));
            dashed.push_row(edges.iter().map(|e| e.1));
        }
        let mainline: Vec<bool> = rows.iter().map(|&c| history.mainline[c as usize]).collect();
        Self { layout: layout(&parents, &mainline, Some(&dashed)), rows, pos }
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Which screen row a history index is on. None if filtered out.
    pub fn row_of(&self, history_index: u32) -> Option<u32> {
        self.pos.get(history_index as usize).copied().filter(|&p| p != NONE)
    }
}
