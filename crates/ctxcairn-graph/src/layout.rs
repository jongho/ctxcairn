//! Assigns each commit a lane (vertical column) and builds the segments to draw for each row.
//!
//! Input is each commit's parent list in topological order (children first). It knows nothing
//! about repositories, so it can be tested with synthetic graphs.
//!
//! A row draws three things:
//! - `through` : lanes that just pass through this row (vertical line, top → bottom)
//! - `ins`     : lanes coming down from above into this commit's dot
//! - `outs`    : lanes leaving this commit's dot downward (one per parent)
//!
//! `ins` and `outs` are stored per row. `through` is not: in a wide history it holds hundreds of values
//! per row and would dwarf everything else. The lanes in use are saved every `SPAN` rows instead, and a
//! row's `through` is derived from the nearest saved set above it by replaying the `ins` and `outs` between.
//!
//! Edges that skip commits removed by a filter are drawn dashed. This is marked with the top
//! bit of the lane value (`DASHED`); use `lane_of` to get the lane number.

use std::sync::Arc;

use crate::Csr;

const NONE: u32 = u32::MAX;

/// A lane value with this bit set is dashed.
pub const DASHED: u16 = 0x8000;

pub fn lane_of(value: u16) -> u16 {
    value & !DASHED
}

/// Rows per chunk. Layouts are stored in chunks so a snapshot can share them with the layout still
/// growing behind it: copying a chunk list is cheap, while the edge data of a large history runs to
/// hundreds of millions of values.
pub const CHUNK: usize = 8192;

/// Rows between saved sets of lanes in use. `through` replays at most this many rows.
const SPAN: usize = 64;
const _: () = assert!(CHUNK.is_multiple_of(SPAN));

#[derive(Debug, Default, Clone)]
struct Chunk {
    lane: Vec<u16>,
    /// Row `k`: the lanes in use above chunk row `k * SPAN`, with the `DASHED` bit, in lane order.
    open: Csr<u16>,
    ins: Csr<u16>,
    outs: Csr<u16>,
}

#[derive(Debug, Clone)]
pub struct Layout {
    chunks: Vec<Arc<Chunk>>,
    /// Maximum number of lanes in use at once in any row. Sets the graph column width.
    pub max_lanes: u16,
}

/// Commits with `mainline[i]` true are pinned to lane 0.
/// Lane 0 is reserved for the mainline, so other branches cannot cut in and disturb its flow.
///
/// `dashed` has the same shape as `parents`; when true, the edge to that parent is dashed.
pub fn layout(parents: &Csr<u32>, mainline: &[bool], dashed: Option<&Csr<bool>>) -> Layout {
    let n = parents.len();
    let mut out = Layout::default();
    let mut lanes = Lanes::default();
    for (c, &is_main) in mainline.iter().enumerate().take(n) {
        let row = parents.row(c);
        let dash = dashed.map(|d| d.row(c));
        lanes.step(&mut out, c as u32, row.iter().enumerate().map(|(k, &p)| (p, dash.is_some_and(|d| d[k]))), is_main);
    }
    out
}

impl Default for Layout {
    fn default() -> Self {
        Self { chunks: Vec::new(), max_lanes: 1 }
    }
}

impl Layout {
    pub fn len(&self) -> usize {
        self.chunks.last().map_or(0, |c| (self.chunks.len() - 1) * CHUNK + c.lane.len())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn at(&self, r: usize) -> (&Chunk, usize) {
        (&self.chunks[r / CHUNK], r % CHUNK)
    }

    /// The lane of row `r`'s dot.
    pub fn lane(&self, r: usize) -> u16 {
        let (c, i) = self.at(r);
        c.lane[i]
    }

    /// Lanes that pass through row `r`, in lane order.
    pub fn through(&self, r: usize) -> Vec<u16> {
        let (c, i) = self.at(r);
        // state[l]: 0 = free, otherwise the lane's value plus one.
        let mut state = vec![0u32; self.max_lanes as usize];
        let set = |state: &mut Vec<u32>, value: u16, on: bool| {
            let l = lane_of(value) as usize;
            if l >= state.len() {
                state.resize(l + 1, 0);
            }
            state[l] = if on { value as u32 + 1 } else { 0 };
        };
        for &v in c.open.row(i / SPAN) {
            set(&mut state, v, true);
        }
        // A row frees the lanes coming into its dot and fills the lanes leaving it.
        for j in i - i % SPAN..i {
            for &v in c.ins.row(j) {
                set(&mut state, v, false);
            }
            for &v in c.outs.row(j) {
                set(&mut state, v, true);
            }
        }
        for &v in c.ins.row(i) {
            set(&mut state, v, false);
        }
        state.into_iter().filter(|&s| s != 0).map(|s| (s - 1) as u16).collect()
    }

    /// Lanes coming down into row `r`'s dot.
    pub fn ins(&self, r: usize) -> &[u16] {
        let (c, i) = self.at(r);
        c.ins.row(i)
    }

    /// Lanes leaving row `r`'s dot downward.
    pub fn outs(&self, r: usize) -> &[u16] {
        let (c, i) = self.at(r);
        c.outs.row(i)
    }

    /// Total number of stored edge values (saved lane sets, `ins`, and `outs`). Used to estimate memory size.
    pub fn edge_values(&self) -> usize {
        self.chunks.iter().map(|c| c.open.values() + c.ins.values() + c.outs.values()).sum()
    }

    /// Whether the next row starts a span and needs the lanes in use above it.
    fn wants_open(&self) -> bool {
        self.len().is_multiple_of(SPAN)
    }

    fn push(&mut self, lane: u16, open: &[u16], ins: &[u16], outs: &[u16]) {
        if self.chunks.last().is_none_or(|c| c.lane.len() == CHUNK) {
            self.chunks.push(Arc::new(Chunk::default()));
        }
        // Copies the last chunk only if a snapshot still shares it.
        let Some(last) = self.chunks.last_mut() else { return };
        let c = Arc::make_mut(last);
        if c.lane.len().is_multiple_of(SPAN) {
            c.open.push_row(open.iter().copied());
        }
        c.lane.push(lane);
        c.ins.push_row(ins.iter().copied());
        c.outs.push_row(outs.iter().copied());
    }

    /// Drops every row from `rows` on. `max_lanes` is left as is; the caller restores it with the lane state.
    pub fn truncate(&mut self, rows: usize) {
        if rows >= self.len() {
            return;
        }
        self.chunks.truncate(rows.div_ceil(CHUNK));
        if !rows.is_multiple_of(CHUNK)
            && let Some(last) = self.chunks.last_mut()
        {
            let c = Arc::make_mut(last);
            let keep = rows % CHUNK;
            c.lane.truncate(keep);
            c.open.truncate(keep.div_ceil(SPAN));
            c.ins.truncate(keep);
            c.outs.truncate(keep);
        }
    }
}

/// The lane state between two rows. Laying out row by row with this gives the same result as `layout`,
/// so a growing history can be laid out a piece at a time, and a copy taken between rows lets the
/// layout resume from there.
///
/// Commits are named by any `u32` key the caller picks (a row number, or a key that stays the same while
/// rows move), as long as a commit and the parent edges pointing at it use the same key. A parent that
/// has no row yet simply keeps its lane open below the last row.
#[derive(Debug, Clone)]
pub struct Lanes {
    /// lanes[l] = the commit that lane is waiting for. Lane 0 is kept free for the mainline.
    lanes: Vec<u32>,
    /// Whether the edge currently flowing in each lane is dashed.
    dash: Vec<bool>,
    ins: Vec<u16>,
    /// Lanes in use above the row, saved when the row starts a span.
    open: Vec<u16>,
    outs: Vec<u16>,
}

impl Default for Lanes {
    fn default() -> Self {
        Self { lanes: vec![NONE], dash: vec![false], ins: Vec::new(), open: Vec::new(), outs: Vec::new() }
    }
}

impl Lanes {
    /// Lays out one commit and appends its row to `out`. `parents` yields (parent key, dashed).
    pub fn step(&mut self, out: &mut Layout, key: u32, parents: impl Iterator<Item = (u32, bool)>, is_main: bool) {
        let Self { lanes, dash, ins, open, outs } = self;
        ins.clear();
        open.clear();
        outs.clear();

        let save = out.wants_open();
        for (l, &w) in lanes.iter().enumerate() {
            if w == NONE {
                continue;
            }
            let value = l as u16 | if dash[l] { DASHED } else { 0 };
            if w == key {
                ins.push(value);
            }
            if save {
                open.push(value);
            }
        }

        let my = if is_main {
            0
        } else if let Some(&l) = ins.first() {
            lane_of(l) as usize
        } else {
            alloc(lanes, dash)
        };
        for &l in ins.iter() {
            lanes[lane_of(l) as usize] = NONE;
        }

        for (k, (p, is_dashed)) in parents.enumerate() {
            let target = if k == 0 {
                // The first parent continues in the commit's own lane. Several lanes may end up
                // waiting for the same parent, but they converge on one dot at that parent's row — each
                // branch keeping its own line down to the fork point is the correct picture.
                lanes[my] = p;
                dash[my] = is_dashed;
                my
            } else if let Some(l) = lanes.iter().position(|&w| w == p) {
                // Join a line already heading to that parent. If any of them is solid, keep it solid.
                dash[l] &= is_dashed;
                l
            } else {
                let l = alloc(lanes, dash);
                lanes[l] = p;
                dash[l] = is_dashed;
                l
            };
            let value = target as u16 | if dash[target] { DASHED } else { 0 };
            // A lane already listed (the same parent twice) takes the latest style, which is what flows on below.
            match outs.iter_mut().find(|o| lane_of(**o) as usize == target) {
                Some(o) => *o = value,
                None => outs.push(value),
            }
        }

        let used = lanes.iter().rposition(|&w| w != NONE).map_or(0, |l| l + 1).max(my + 1);
        out.max_lanes = out.max_lanes.max(used as u16);
        lanes.truncate(used.max(1));
        dash.truncate(used.max(1));

        out.push(my as u16, open, ins, outs);
    }
}

/// Returns the leftmost free lane. Skips lane 0, which is reserved for the mainline.
fn alloc(lanes: &mut Vec<u32>, dash: &mut Vec<bool>) -> usize {
    match lanes.iter().skip(1).position(|&w| w == NONE) {
        Some(i) => i + 1,
        None => {
            lanes.push(NONE);
            dash.push(false);
            lanes.len() - 1
        }
    }
}

#[cfg(test)]
// Row numbers double as commit keys in these tests, so loops index by them.
#[allow(clippy::needless_range_loop)]
mod tests {
    use super::*;

    fn lanes(l: &Layout) -> Vec<u16> {
        (0..l.len()).map(|r| l.lane(r)).collect()
    }

    fn run(rows: &[&[u32]], main: &[usize]) -> Layout {
        let mut parents = Csr::default();
        for r in rows {
            parents.push_row(r.iter().copied());
        }
        let mut mainline = vec![false; rows.len()];
        for &m in main {
            mainline[m] = true;
        }
        layout(&parents, &mainline, None)
    }

    #[test]
    fn linear_history_stays_on_lane_zero() {
        let l = run(&[&[1], &[2], &[]], &[0, 1, 2]);
        assert_eq!(lanes(&l), vec![0, 0, 0]);
        assert_eq!(l.max_lanes, 1);
        assert_eq!(l.outs(0), &[0]);
        assert_eq!(l.ins(1), &[0]);
        assert!(l.outs(2).is_empty());
    }

    #[test]
    fn feature_branch_never_takes_the_main_lane() {
        // 0 is the feature tip (parent 2), 1 is the main tip (parent 2), 2 is the fork point.
        // Even if feature comes first, lane 0 belongs to main.
        let l = run(&[&[2], &[2], &[]], &[1, 2]);
        assert_eq!(lanes(&l), vec![1, 0, 0]);
        assert_eq!(l.through(1), &[1], "the feature line passes beside the main commit");
        assert_eq!(l.ins(2), &[0, 1], "the two lines meet at the fork point");
    }

    #[test]
    fn merge_opens_a_lane_for_the_second_parent() {
        // 0 = merge (parents 1, 2), 1 = main, 2 = feature, 3 = common ancestor.
        let l = run(&[&[1, 2], &[3], &[3], &[]], &[0, 1, 3]);
        assert_eq!(lanes(&l), vec![0, 0, 1, 0]);
        assert_eq!(l.outs(0), &[0, 1]);
        assert_eq!(l.max_lanes, 2);
    }

    #[test]
    fn octopus_merge_fans_out() {
        let l = run(&[&[1, 2, 3], &[4], &[4], &[4], &[]], &[0, 1, 4]);
        assert_eq!(l.outs(0), &[0, 1, 2]);
        assert_eq!(lanes(&l), vec![0, 0, 1, 2, 0]);
        assert_eq!(l.ins(4), &[0, 1, 2]);
    }

    #[test]
    fn orphan_branch_gets_its_own_lane_and_frees_it() {
        // 0 → 1 is an orphan branch (root 1), 2 → 3 is main.
        let l = run(&[&[1], &[], &[3], &[]], &[2, 3]);
        assert_eq!(lanes(&l), vec![1, 1, 0, 0]);
        assert!(l.through(2).is_empty(), "the orphan branch ends at its root");
    }

    /// Lays out like `Lanes::step`, keeping every row's pass-through lanes as they are, to check the derived ones against.
    fn reference_through(parents: &Csr<u32>, mainline: &[bool], dashed: &Csr<bool>) -> Vec<Vec<u16>> {
        let mut lanes = vec![NONE];
        let mut dash = vec![false];
        let mut rows = Vec::new();
        for c in 0..parents.len() {
            let key = c as u32;
            let mut through = Vec::new();
            let mut ins = Vec::new();
            for (l, &w) in lanes.iter().enumerate() {
                let flag = if dash[l] { DASHED } else { 0 };
                if w == key {
                    ins.push(l);
                } else if w != NONE {
                    through.push(l as u16 | flag);
                }
            }
            rows.push(through);
            let my = if mainline[c] { 0 } else { ins.first().copied().unwrap_or_else(|| alloc(&mut lanes, &mut dash)) };
            for &l in &ins {
                lanes[l] = NONE;
            }
            for (k, (&p, &d)) in parents.row(c).iter().zip(dashed.row(c)).enumerate() {
                if k == 0 {
                    lanes[my] = p;
                    dash[my] = d;
                } else if let Some(l) = lanes.iter().position(|&w| w == p) {
                    dash[l] &= d;
                } else {
                    let l = alloc(&mut lanes, &mut dash);
                    lanes[l] = p;
                    dash[l] = d;
                }
            }
            let used = lanes.iter().rposition(|&w| w != NONE).map_or(0, |l| l + 1).max(my + 1).max(1);
            lanes.truncate(used);
            dash.truncate(used);
        }
        rows
    }

    /// A random history: wide, with merges, octopus merges, repeated parents, roots, dashed edges, and a mainline.
    fn random_graph(n: usize, seed: u64) -> (Csr<u32>, Vec<bool>, Csr<bool>) {
        let mut x = seed;
        let mut next = move |m: u64| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x % m
        };
        let mut parents = Csr::default();
        let mut dashed = Csr::default();
        let mut mainline = vec![false; n];
        let mut main = 0;
        for c in 0..n {
            let mut row = Vec::new();
            if c == main && c + 1 < n {
                mainline[c] = true;
                main = c + 1 + next(3) as usize;
                row.push(main.min(n - 1) as u32);
            }
            let count = match next(20) {
                0 => 0,
                1 => 3,
                2..=5 => 2,
                _ => 1,
            };
            while row.len() < count && c + 1 < n {
                let far = if next(4) == 0 { 400 } else { 40 };
                row.push((c + 1 + next(far) as usize).min(n - 1) as u32);
            }
            if next(30) == 0 && !row.is_empty() {
                row.push(row[0]);
            }
            dashed.push_row(row.iter().map(|_| next(5) == 0));
            parents.push_row(row);
        }
        (parents, mainline, dashed)
    }

    #[test]
    fn through_is_derived_exactly_from_the_saved_lanes() {
        for seed in 1..=4 {
            let n = CHUNK + 3 * SPAN + 17;
            let (parents, mainline, dashed) = random_graph(n, seed * 0x9E37_79B9);
            let l = layout(&parents, &mainline, Some(&dashed));
            let want = reference_through(&parents, &mainline, &dashed);
            assert!(want.iter().map(Vec::len).max().unwrap() > 10, "the graph should be wide");
            for (r, w) in want.iter().enumerate() {
                assert_eq!(&l.through(r), w, "seed {seed}, row {r}");
            }
        }
    }

    #[test]
    fn truncating_and_resuming_keeps_through() {
        let n = 3 * SPAN + 5;
        let (parents, mainline, dashed) = random_graph(n, 7);
        let whole = layout(&parents, &mainline, Some(&dashed));
        for cut in [SPAN - 1, SPAN, SPAN + 1, 2 * SPAN + 3] {
            let mut out = Layout::default();
            let mut lanes = Lanes::default();
            let mut saved = None;
            for c in 0..n {
                if c == cut {
                    saved = Some((lanes.clone(), out.max_lanes));
                }
                let edges = parents.row(c).iter().copied().zip(dashed.row(c).iter().copied());
                lanes.step(&mut out, c as u32, edges, mainline[c]);
            }
            let (mut lanes, max_lanes) = saved.unwrap();
            out.truncate(cut);
            out.max_lanes = max_lanes;
            for c in cut..n {
                let edges = parents.row(c).iter().copied().zip(dashed.row(c).iter().copied());
                lanes.step(&mut out, c as u32, edges, mainline[c]);
            }
            for r in 0..n {
                assert_eq!(out.through(r), whole.through(r), "cut {cut}, row {r}");
            }
        }
    }

    #[test]
    fn freed_lane_is_reused() {
        // 0 attaches straight to main commit 1 and ends; after that, 2 forks off fresh.
        // The freed lane 1 is reused.
        let l = run(&[&[1], &[3], &[3], &[]], &[1, 3]);
        assert_eq!(lanes(&l), vec![1, 0, 1, 0]);
        assert_eq!(l.max_lanes, 2);
    }
}
