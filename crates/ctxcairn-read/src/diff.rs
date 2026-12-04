//! Line diff between two file contents.
//!
//! **Points into the original bytes as-is.** Lines are not decoded into strings but kept as ranges
//! within the old and new contents. Line endings (CRLF) and "no newline at end of file" must not be lost so a
//! patch can be rebuilt from this model — hunk and line staging hand that patch to `git apply`.

use std::ops::Range;

use gix::diff::blob::{Algorithm, InternedInput, diff_with_slider_heuristics};

/// A NUL near the start means binary. Same rule as git (first 8000 bytes).
pub fn is_binary(bytes: &[u8]) -> bool {
    memchr::memchr(0, &bytes[..bytes.len().min(8000)]).is_some()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    Context,
    Add,
    Del,
}

#[derive(Debug, Clone)]
pub struct Line {
    pub kind: LineKind,
    /// 1-based. 0 if the line does not exist on that side.
    pub old_no: u32,
    pub new_no: u32,
    /// Range within the old content for context and deleted lines, the new content for added lines. Includes the line ending.
    pub range: Range<usize>,
}

#[derive(Debug, Clone)]
pub struct Hunk {
    pub old_start: u32,
    pub old_len: u32,
    pub new_start: u32,
    pub new_len: u32,
    pub lines: Vec<Line>,
}

#[derive(Debug, Clone, Default)]
pub struct FileDiff {
    pub hunks: Vec<Hunk>,
    pub added: u32,
    pub removed: u32,
    pub old_lines: u32,
    pub new_lines: u32,
}

/// Line start offsets. The last element is the content length (line i is `starts[i]..starts[i+1]`).
pub fn line_starts(bytes: &[u8]) -> Vec<usize> {
    let mut starts = Vec::with_capacity(bytes.len() / 32 + 2);
    starts.push(0);
    starts.extend(memchr::memchr_iter(b'\n', bytes).map(|i| i + 1));
    if *starts.last().expect("contains a NUL byte") != bytes.len() {
        starts.push(bytes.len());
    }
    starts
}

/// For each line of `new`, the 0-based line of `old` it is unchanged from, or `None` if it was added or changed.
/// Lines are compared with their line endings, so normalize both sides first to ignore those.
pub fn unchanged_lines(old: &[u8], new: &[u8]) -> Vec<Option<u32>> {
    let input = InternedInput::new(old, new);
    let diff = diff_with_slider_heuristics(Algorithm::Histogram, &input);
    let count = input.after.len();
    let mut out = vec![None; count];
    let (mut o, mut n) = (0u32, 0u32);
    for hunk in diff.hunks() {
        while n < hunk.after.start {
            out[n as usize] = Some(o);
            o += 1;
            n += 1;
        }
        o = hunk.before.end;
        n = hunk.after.end;
    }
    while (n as usize) < count {
        out[n as usize] = Some(o);
        o += 1;
        n += 1;
    }
    out
}

/// `context` is the number of lines shown around each change. With `u32::MAX` the whole file is one hunk.
pub fn diff_lines(old: &[u8], new: &[u8], context: u32) -> FileDiff {
    let old_starts = line_starts(old);
    let new_starts = line_starts(new);
    let old_n = (old_starts.len() - 1) as u32;
    let new_n = (new_starts.len() - 1) as u32;

    let input = InternedInput::new(old, new);
    // histogram produces hunks that read well. Post-processing uses the same "slider" rules as git.
    let diff = diff_with_slider_heuristics(Algorithm::Histogram, &input);
    let changes: Vec<(Range<u32>, Range<u32>)> = diff.hunks().map(|h| (h.before, h.after)).collect();

    let mut out = FileDiff {
        added: changes.iter().map(|c| c.1.len() as u32).sum(),
        removed: changes.iter().map(|c| c.0.len() as u32).sum(),
        old_lines: old_n,
        new_lines: new_n,
        ..Default::default()
    };

    let mut i = 0;
    while i < changes.len() {
        // Changes whose context overlaps are merged into one hunk.
        let mut j = i;
        while j + 1 < changes.len()
            && changes[j + 1].0.start.saturating_sub(changes[j].0.end) <= context.saturating_mul(2)
        {
            j += 1;
        }
        let old_from = changes[i].0.start.saturating_sub(context);
        let old_to = changes[j].0.end.saturating_add(context).min(old_n);
        let new_from = changes[i].1.start.saturating_sub(context);
        let mut lines = Vec::new();
        let (mut o, mut n) = (old_from, new_from);
        let context_line = |o: u32, n: u32| Line {
            kind: LineKind::Context,
            old_no: o + 1,
            new_no: n + 1,
            range: old_starts[o as usize]..old_starts[o as usize + 1],
        };
        for (before, after) in &changes[i..=j] {
            while o < before.start {
                lines.push(context_line(o, n));
                o += 1;
                n += 1;
            }
            for d in before.clone() {
                lines.push(Line {
                    kind: LineKind::Del,
                    old_no: d + 1,
                    new_no: 0,
                    range: old_starts[d as usize]..old_starts[d as usize + 1],
                });
            }
            for a in after.clone() {
                lines.push(Line {
                    kind: LineKind::Add,
                    old_no: 0,
                    new_no: a + 1,
                    range: new_starts[a as usize]..new_starts[a as usize + 1],
                });
            }
            o = before.end;
            n = after.end;
        }
        while o < old_to {
            lines.push(context_line(o, n));
            o += 1;
            n += 1;
        }
        out.hunks.push(Hunk {
            // For a zero-length side, write the number of "the line before", like git does.
            old_start: if o == old_from { old_from } else { old_from + 1 },
            old_len: o - old_from,
            new_start: if n == new_from { new_from } else { new_from + 1 },
            new_len: n - new_from,
            lines,
        });
        i = j + 1;
    }
    out
}

impl FileDiff {
    /// Writes the hunks in the unified format `git apply` accepts. The caller adds the file header (`---`/`+++`).
    pub fn write_hunks(&self, old: &[u8], new: &[u8], out: &mut Vec<u8>) {
        for hunk in &self.hunks {
            let side = |start: u32, len: u32| if len == 1 { format!("{start}") } else { format!("{start},{len}") };
            out.extend_from_slice(
                format!("@@ -{} +{} @@\n", side(hunk.old_start, hunk.old_len), side(hunk.new_start, hunk.new_len))
                    .as_bytes(),
            );
            for line in &hunk.lines {
                let (sign, source) = match line.kind {
                    LineKind::Context => (b' ', old),
                    LineKind::Del => (b'-', old),
                    LineKind::Add => (b'+', new),
                };
                let bytes = &source[line.range.clone()];
                out.push(sign);
                out.extend_from_slice(bytes);
                if bytes.last() != Some(&b'\n') {
                    out.extend_from_slice(b"\n\\ No newline at end of file\n");
                }
            }
        }
    }
}

/// Order in which a hunk's lines are written into a patch.
///
/// A block of n deletions followed by n additions is "n modified lines". Deletions and additions are
/// paired and interleaved, so that picking just one of them puts the modified line in place —
/// written in block order, the unpicked deletions become context and push the modified line to the end of the block.
fn pairing_order(lines: &[Line]) -> Vec<usize> {
    let mut order = Vec::with_capacity(lines.len());
    let mut i = 0;
    while i < lines.len() {
        let mut d = i;
        while d < lines.len() && lines[d].kind == LineKind::Del {
            d += 1;
        }
        let mut a = d;
        while a < lines.len() && lines[a].kind == LineKind::Add {
            a += 1;
        }
        if d > i && a - d == d - i {
            for k in 0..d - i {
                order.extend([i + k, d + k]);
            }
            i = a;
        } else {
            // Unpaired blocks and context lines stay in their original order.
            order.push(i);
            i += 1;
        }
    }
    order
}

/// Which side the patch is applied to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// Apply to the old content, adding only the selected changes — staging.
    Forward,
    /// Apply to the new content, removing only the selected changes (`git apply --reverse`) — unstaging, discarding changes.
    Reverse,
}

impl FileDiff {
    /// Writes the hunks of a patch containing only the selected lines. If nothing is selected, writes nothing and returns false.
    ///
    /// Unselected changes are treated as if they never happened. Lines must match the content the patch is applied to, so
    /// - forward: unselected deletions stay as context, unselected additions are dropped
    /// - reverse: unselected additions stay as context, unselected deletions are dropped
    pub fn write_partial(
        &self,
        old: &[u8],
        new: &[u8],
        selected: &dyn Fn(usize, usize) -> bool,
        direction: Direction,
        out: &mut Vec<u8>,
    ) -> bool {
        // How much earlier hunks changed the line count. The start line on the non-applied side is computed from this.
        let mut shift: i64 = 0;
        let mut any = false;
        for (h, hunk) in self.hunks.iter().enumerate() {
            let mut body: Vec<(u8, &[u8])> = Vec::with_capacity(hunk.lines.len());
            let mut changed = false;
            for l in pairing_order(&hunk.lines) {
                let line = &hunk.lines[l];
                let picked = line.kind != LineKind::Context && selected(h, l);
                changed |= picked;
                let bytes = match line.kind {
                    LineKind::Add => &new[line.range.clone()],
                    _ => &old[line.range.clone()],
                };
                match (line.kind, picked, direction) {
                    (LineKind::Context, ..) => body.push((b' ', bytes)),
                    (LineKind::Del, true, _) => body.push((b'-', bytes)),
                    (LineKind::Add, true, _) => body.push((b'+', bytes)),
                    (LineKind::Del, false, Direction::Forward) | (LineKind::Add, false, Direction::Reverse) => {
                        body.push((b' ', bytes));
                    }
                    (LineKind::Add, false, Direction::Forward) | (LineKind::Del, false, Direction::Reverse) => {}
                }
            }
            if !changed {
                continue;
            }
            any = true;
            let old_len = body.iter().filter(|(sign, _)| *sign != b'+').count() as i64;
            let new_len = body.iter().filter(|(sign, _)| *sign != b'-').count() as i64;
            // First line the hunk points to (0-based). A zero-length side has "the line before" in its header.
            let first = |start: u32, len: u32| i64::from(if len == 0 { start } else { start - 1 });
            let (old_first, new_first) = match direction {
                // Lines on the applied side match the original hunk. Only the other side shifts by the earlier hunks.
                Direction::Forward => {
                    let o = first(hunk.old_start, hunk.old_len);
                    (o, o + shift)
                }
                Direction::Reverse => {
                    let n = first(hunk.new_start, hunk.new_len);
                    (n - shift, n)
                }
            };
            shift += new_len - old_len;
            let side = |first: i64, len: i64| match len {
                0 => format!("{first},0"),
                1 => format!("{}", first + 1),
                _ => format!("{},{len}", first + 1),
            };
            out.extend_from_slice(format!("@@ -{} +{} @@\n", side(old_first, old_len), side(new_first, new_len)).as_bytes());
            for (sign, bytes) in body {
                out.push(sign);
                out.extend_from_slice(bytes);
                if bytes.last() != Some(&b'\n') {
                    out.extend_from_slice(b"\n\\ No newline at end of file\n");
                }
            }
        }
        any
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn partial(old: &str, new: &str, picks: &[(usize, usize)], direction: Direction) -> String {
        let d = diff_lines(old.as_bytes(), new.as_bytes(), 3);
        let mut out = Vec::new();
        d.write_partial(old.as_bytes(), new.as_bytes(), &|h, l| picks.contains(&(h, l)), direction, &mut out);
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn forward_keeps_unpicked_deletions_as_context_and_drops_unpicked_additions() {
        // a b c → a B C. Lines: 0 context a, 1 -b, 2 -c, 3 +B, 4 +C. Pick only "b → B".
        let p = partial("a\nb\nc\n", "a\nB\nC\n", &[(0, 1), (0, 3)], Direction::Forward);
        // The modified line lands in place (B where b was). c stays as context.
        assert_eq!(p, "@@ -1,3 +1,3 @@\n a\n-b\n+B\n c\n");
    }

    #[test]
    fn reverse_keeps_unpicked_additions_as_context_and_drops_unpicked_deletions() {
        // In the same diff, revert only "+C" — a patch applied to the new content (a B C).
        let p = partial("a\nb\nc\n", "a\nB\nC\n", &[(0, 4)], Direction::Reverse);
        assert_eq!(p, "@@ -1,2 +1,3 @@\n a\n B\n+C\n");
    }

    #[test]
    fn later_hunks_shift_by_what_earlier_picked_hunks_changed() {
        let old = "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n12\n";
        let new = "1\nA\nB\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\nZ\n12\n";
        // Picking only the later of two hunks: the earlier hunk's additions (2 lines) never happened, so nothing shifts.
        let only_second = partial(old, new, &[(1, 3)], Direction::Forward);
        assert_eq!(only_second, "@@ -9,4 +9,5 @@\n 9\n 10\n 11\n+Z\n 12\n");
        // Picking both shifts the later hunk's new line numbers by 2.
        let both = partial(old, new, &[(0, 1), (0, 2), (1, 3)], Direction::Forward);
        assert!(both.ends_with("@@ -9,4 +11,5 @@\n 9\n 10\n 11\n+Z\n 12\n"), "{both}");
        // Reverting only the first in reverse leaves the later hunk untouched.
        let undo_first = partial(old, new, &[(0, 1), (0, 2)], Direction::Reverse);
        assert_eq!(undo_first, "@@ -1,4 +1,6 @@\n 1\n+A\n+B\n 2\n 3\n 4\n");
    }

    #[test]
    fn nothing_picked_writes_nothing() {
        assert_eq!(partial("a\n", "b\n", &[], Direction::Forward), "");
        // Picking a context line is not a change.
        assert_eq!(partial("a\nb\n", "a\nc\n", &[(0, 0)], Direction::Forward), "");
    }

    #[test]
    fn picking_everything_equals_the_full_patch() {
        let (old, new) = ("a\r\nb\r\nc", "a\r\nB\r\nc\r\nd\r\n");
        let full = patch(old, new, 3);
        let all = partial(old, new, &[(0, 0), (0, 1), (0, 2), (0, 3), (0, 4), (0, 5), (0, 6)], Direction::Forward);
        // The order lines are written in may differ (paired and interleaved). The applied result must match.
        assert_eq!(apply(old, &all), new);
        assert_eq!(apply(old, &full), new);
    }

    /// Applies a patch to the old content. Test-only, so it trusts only the old start line in each hunk header.
    fn apply(old: &str, patch: &str) -> String {
        let old_lines: Vec<&str> = old.split_inclusive('\n').collect();
        let mut out = String::new();
        let mut at = 0;
        let mut lines = patch.split_inclusive('\n').peekable();
        while let Some(line) = lines.next() {
            if let Some(header) = line.strip_prefix("@@ -") {
                let start: usize = header.split([',', ' ']).next().unwrap().parse().unwrap();
                let first = start.saturating_sub(1);
                out.extend(old_lines[at..first].iter().copied());
                at = first;
                continue;
            }
            let (sign, mut text) = line.split_at(1);
            let owned;
            if lines.peek().is_some_and(|next| next.starts_with('\\')) {
                lines.next();
                owned = text.trim_end_matches('\n').to_owned();
                text = &owned;
            }
            match sign {
                " " => {
                    out.push_str(text);
                    at += 1;
                }
                "-" => at += 1,
                "+" => out.push_str(text),
                _ => {}
            }
        }
        out.extend(old_lines[at..].iter().copied());
        out
    }

    #[test]
    fn one_line_of_a_modified_block_lands_in_place() {
        // In four five six → FOUR FIVE SIX, pick only "five → FIVE".
        let old = "a\nfour\nfive\nsix\nz\n";
        let new = "a\nFOUR\nFIVE\nSIX\nz\n";
        let p = partial(old, new, &[(0, 2), (0, 5)], Direction::Forward);
        assert_eq!(apply(old, &p), "a\nfour\nFIVE\nsix\nz\n");
        // Picking only an addition inserts it right after the old line.
        let p = partial(old, new, &[(0, 5)], Direction::Forward);
        assert_eq!(apply(old, &p), "a\nfour\nfive\nFIVE\nsix\nz\n");
    }

    fn patch(old: &str, new: &str, context: u32) -> String {
        let d = diff_lines(old.as_bytes(), new.as_bytes(), context);
        let mut out = Vec::new();
        d.write_hunks(old.as_bytes(), new.as_bytes(), &mut out);
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn single_change_with_context() {
        let p = patch("a\nb\nc\nd\ne\n", "a\nb\nX\nd\ne\n", 1);
        assert_eq!(p, "@@ -2,3 +2,3 @@\n b\n-c\n+X\n d\n");
    }

    #[test]
    fn far_changes_split_into_two_hunks_and_near_ones_merge() {
        let old = "1\n2\n3\n4\n5\n6\n7\n8\n9\n";
        assert_eq!(diff_lines(old.as_bytes(), b"A\n2\n3\n4\n5\n6\n7\n8\nB\n", 1).hunks.len(), 2);
        assert_eq!(diff_lines(old.as_bytes(), b"A\n2\n3\nB\n5\n6\n7\n8\n9\n", 1).hunks.len(), 1);
    }

    #[test]
    fn missing_final_newline_is_marked() {
        let p = patch("a\nb", "a\nc\n", 3);
        assert_eq!(p, "@@ -1,2 +1,2 @@\n a\n-b\n\\ No newline at end of file\n+c\n");
    }

    #[test]
    fn crlf_bytes_survive() {
        let p = patch("a\r\nb\r\n", "a\r\nc\r\n", 0);
        assert_eq!(p, "@@ -2 +2 @@\n-b\r\n+c\r\n");
    }

    #[test]
    fn added_file_starts_at_zero() {
        let p = patch("", "x\ny\n", 3);
        assert_eq!(p, "@@ -0,0 +1,2 @@\n+x\n+y\n");
    }

    #[test]
    fn whole_file_context() {
        let d = diff_lines(b"1\n2\n3\n4\n5\n6\n7\n8\n9\n", b"1\n2\n3\n4\n5\n6\n7\n8\nX\n", u32::MAX);
        assert_eq!(d.hunks.len(), 1);
        assert_eq!(d.hunks[0].lines.len(), 10);
        assert_eq!((d.added, d.removed), (1, 1));
    }
}
