//! Orders commits so that "children come before parents".
//!
//! Lane assignment only works if children are seen before their parents. Sorting by commit
//! time alone breaks on skewed clocks (a parent timestamped after its child), so this picks the
//! most recent commit among those whose children have all been emitted (same as `git log --date-order`).

use std::collections::BinaryHeap;

use crate::Csr;

/// `parents` holds indices in input order. Returns input indices arranged in the new order.
/// On equal times, the one earlier in the input comes first.
pub fn date_order(parents: &Csr<u32>, time: &[i64]) -> Vec<u32> {
    let n = parents.len();
    let mut children = vec![0u32; n];
    for i in 0..n {
        for &p in parents.row(i) {
            children[p as usize] += 1;
        }
    }

    // (time, reversed input order) — a max-heap, so the latest time and earliest input come out first.
    let mut ready: BinaryHeap<(i64, std::cmp::Reverse<u32>)> = (0..n)
        .filter(|&i| children[i] == 0)
        .map(|i| (time[i], std::cmp::Reverse(i as u32)))
        .collect();

    let mut order = Vec::with_capacity(n);
    while let Some((_, std::cmp::Reverse(i))) = ready.pop() {
        order.push(i);
        for &p in parents.row(i as usize) {
            let left = &mut children[p as usize];
            *left -= 1;
            if *left == 0 {
                ready.push((time[p as usize], std::cmp::Reverse(p)));
            }
        }
    }
    order
}

#[cfg(test)]
mod tests {
    use super::*;

    fn csr(rows: &[&[u32]]) -> Csr<u32> {
        let mut c = Csr::default();
        for r in rows {
            c.push_row(r.iter().copied());
        }
        c
    }

    #[test]
    fn child_comes_before_parent_even_with_clock_skew() {
        // A 0 → 1 → 2 chain where the parent (1) is timestamped later than the child (0).
        let parents = csr(&[&[1], &[2], &[]]);
        assert_eq!(date_order(&parents, &[10, 99, 5]), vec![0, 1, 2]);
    }

    #[test]
    fn newest_ready_commit_first() {
        // Two branches: 0→2, 1→2. 1 is more recent, so it comes first.
        let parents = csr(&[&[2], &[2], &[]]);
        assert_eq!(date_order(&parents, &[10, 20, 1]), vec![1, 0, 2]);
    }
}
