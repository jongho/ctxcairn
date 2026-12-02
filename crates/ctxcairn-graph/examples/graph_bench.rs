//! Opens one repository and prints how long building the graph took.
//!
//!     cargo run --release -p ctxcairn-graph --example graph_bench -- <repo path> [runs]
//!
//! Measures, without the UI, the core's share of the "first graph of 100k commits in 500 ms" budget.
//! Each run reads history the way the app does: the first rows, then the rest in steps. It is then
//! repeated with the commit data the first run saved (in a temporary file), as a reopen would.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use ctxcairn_graph::{Known, Loader, View};

/// Commits read before the first rows are shown, and per step after that — the same numbers as the app.
const FIRST: usize = 5_000;
const STEP: usize = 50_000;

fn main() -> ctxcairn_graph::Result<()> {
    let mut args = std::env::args().skip(1);
    let path = args.next().unwrap_or_else(|| ".".to_owned());
    let runs: usize = args.next().and_then(|s| s.parse().ok()).unwrap_or(5);
    let saved = std::env::temp_dir().join(format!("ctxcairn-bench-{}.bin", std::process::id()));

    println!("no saved commit data:");
    let (best, last) = measure(&path, runs, None)?;
    let (loader, history, view) = last;
    let t = Instant::now();
    let known = loader.known(true);
    known.write(&saved)?;
    let save_ms = ms(t);
    let size = std::fs::metadata(&saved).map_or(0, |m| m.len());

    println!();
    println!("with saved commit data (saved in {save_ms:.1} ms, {:.1} MB):", size as f64 / 1e6);
    let (best_known, again) = measure(&path, runs, Some(&saved))?;
    let _ = std::fs::remove_file(&saved);
    let same = again.1.ids == history.ids && (0..view.len()).all(|r| again.2.layout.lane(r) == view.layout.lane(r));

    // Filter — a near-worst case that keeps only one of every two commits.
    let keep: Vec<bool> = (0..history.len()).map(|i| i % 2 == 0).collect();
    let t = Instant::now();
    let half = View::filtered(&history, &keep);
    let filter_ms = ms(t);

    println!();
    println!("commits   {}", history.len());
    println!("refs      {}", history.refs.len());
    println!("max lanes {}", view.layout.max_lanes);
    println!("edge data {} values", view.layout.edge_values());
    println!("best      first rows {:.1} ms · full {:.1} ms", best.0, best.1);
    println!("saved     first rows {:.1} ms · full {:.1} ms · same graph {same}", best_known.0, best_known.1);
    println!("filter    {filter_ms:.1} ms → {} rows, {} lanes", half.len(), half.layout.max_lanes);
    Ok(())
}

type Last = (Loader, ctxcairn_graph::History, View);

fn measure(path: &str, runs: usize, saved: Option<&Path>) -> ctxcairn_graph::Result<((f64, f64), Last)> {
    let mut best = (f64::MAX, f64::MAX);
    let mut last = None;
    for run in 1..=runs {
        let started = Instant::now();
        let repo = gix::discover(path)?;
        let known = saved.and_then(Known::read).unwrap_or_default();
        let read_ms = ms(started);
        let mut loader = Loader::new(repo, &HashSet::new(), Arc::new(known))?;
        let mut done = false;
        while !done && loader.len() < FIRST {
            done = loader.step(FIRST)?;
        }
        let (first, layout) = loader.snapshot();
        let _ = View::unfiltered(first.len(), layout);
        let first_ms = ms(started);
        let first_rows = first.len();
        while !done {
            done = loader.step(STEP)?;
        }
        let (history, layout) = loader.snapshot();
        let view = View::unfiltered(history.len(), layout);
        let total = ms(started);
        let h = history.timings;
        println!(
            "run {run}: first {first_rows} rows {first_ms:7.1} ms · full {total:8.1} ms  (saved data {read_ms:.1} · refs {:.1} · walk {:.1} · topo {:.1} · layout {:.1} · {} decoded)",
            h.refs_ms,
            h.walk_ms,
            h.topo_ms,
            h.layout_ms,
            loader.decoded()
        );
        best = (best.0.min(first_ms), best.1.min(total));
        last = Some((loader, history, view));
    }
    Ok((best, last.expect("runs >= 1")))
}

fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1000.0
}
