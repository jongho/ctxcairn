//! Working-folder status — what is staged and what isn't.
//!
//! Reads `git status --porcelain=v2 -z`. The design calls for reading via gitoxide, but
//! status alone is left to git: ignore rules, submodules, line-ending conversion, and fsmonitor are intertwined, and
//! if it differs from git by even one character the whole staging screen becomes untrustworthy.

use std::collections::HashSet;

use crate::git::{Git, GitError};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub path: String,
    /// Old path if renamed.
    pub old_path: Option<String>,
    /// `A` added · `M` modified · `D` deleted · `R` renamed · `C` copied · `T` type changed · `?` untracked · `U` conflicted
    pub code: char,
    /// For a submodule (gitlink, mode 160000), the `sub` field of the porcelain v2 record: `S` followed by `C` (the commit
    /// it points to changed), `M` (tracked files inside changed), and `U` (untracked files inside), each `.` if not.
    pub submodule: Option<String>,
    /// An untracked folder holding a repository of its own. With `--untracked-files=all` git lists every untracked file
    /// on its own and stops only at such a folder, which it gives as one entry ending in `/`. Staging it would record
    /// the folder as a gitlink, and `git clean -f` leaves it alone, so neither may be done to it.
    pub nested_repo: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Status {
    /// Branch name. None for a detached HEAD.
    pub branch: Option<String>,
    /// HEAD commit. None if there are no commits.
    pub head: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub staged: Vec<Entry>,
    pub unstaged: Vec<Entry>,
    pub untracked: Vec<Entry>,
    pub conflicted: Vec<Entry>,
}

pub fn read(git: &Git) -> Result<Status, GitError> {
    // Keep merely viewing status from rewriting the index — no lock fights with other git commands.
    let mut args = vec!["--no-optional-locks", "status", "--porcelain=v2", "-z", "--branch", "--untracked-files=all"];
    if git.is_foreign() {
        // For changes inside its submodules git starts another git there, which reads their config and none of what
        // this one was given. Whether they are at another commit is still told.
        args.push("--ignore-submodules=dirty");
    }
    let out = git.run(&args, None)?;
    let mut status = parse(&out.stdout);
    let unread = unread_links(git, &out.stdout);
    if !unread.is_empty() {
        status.unstaged.retain(|e| !unread.contains(&e.path));
    }
    Ok(status)
}

/// Ignored files and folders in the working tree (`--ignored=matching` keeps large ignored directories as one entry).
pub fn ignored(git: &Git) -> Result<Vec<String>, GitError> {
    let out = git.run(&["--no-optional-locks", "status", "--porcelain=v2", "-z", "--ignored=matching"], None)?;
    Ok(parse_ignored(&out.stdout))
}

fn parse_ignored(raw: &[u8]) -> Vec<String> {
    let mut paths: Vec<String> = raw
        .split(|&b| b == 0)
        .filter_map(|r| String::from_utf8_lossy(r).strip_prefix("! ").filter(|p| !p.is_empty()).map(str::to_owned))
        .collect();
    paths.sort();
    paths.dedup();
    paths
}

/// Links git lists as changed only because Windows can't read them (see [`crate::links`]): tracked links whose size on
/// disk is still the length of the target git recorded. A link changed to another target of the same length goes
/// unseen — nothing Windows reports tells the two apart.
fn unread_links(git: &Git, raw: &[u8]) -> HashSet<String> {
    let mut found = Vec::new();
    let mut records = raw.split(|&b| b == 0);
    while let Some(record) = records.next() {
        let record = String::from_utf8_lossy(record);
        match record.as_bytes().first() {
            // "1 XY sub mH mI mW hH hI path": a link in the index (mI) changed in the working folder (Y).
            Some(b'1') => {
                let fields: Vec<&str> = record.splitn(9, ' ').collect();
                if fields.len() == 9
                    && fields[4] == "120000"
                    && matches!(fields[1].as_bytes().get(1), Some(b'M' | b'T'))
                    && let Some(size) = crate::links::unfollowable(&git.workdir().join(fields[8]))
                {
                    found.push((fields[8].to_owned(), fields[7].to_owned(), size));
                }
            }
            // "2 XY sub mH mI mW hH hI score path" is followed by the old path separately.
            Some(b'2') => {
                let fields: Vec<&str> = record.splitn(10, ' ').collect();
                let _old = records.next();
                if fields.len() == 10
                    && fields[4] == "120000"
                    && matches!(fields[1].as_bytes().get(1), Some(b'M' | b'T'))
                    && let Some(size) = crate::links::unfollowable(&git.workdir().join(fields[9]))
                {
                    found.push((fields[9].to_owned(), fields[7].to_owned(), size));
                }
            }
            _ => {}
        }
    }
    if found.is_empty() {
        return HashSet::new();
    }
    let ids: String = found.iter().map(|(_, id, _)| format!("{id}\n")).collect();
    let Ok(out) = git.run(&["cat-file", "--batch-check"], Some(ids.as_bytes())) else { return HashSet::new() };
    // One "<id> blob <size>" line per id, in order.
    let sizes = String::from_utf8_lossy(&out.stdout).lines().map(|l| l.rsplit(' ').next().and_then(|s| s.parse::<u64>().ok())).collect::<Vec<_>>();
    found.into_iter().zip(sizes).filter(|((_, _, size), recorded)| *recorded == Some(*size)).map(|((path, _, _), _)| path).collect()
}

pub fn parse(raw: &[u8]) -> Status {
    let mut status = Status::default();
    let mut records = raw.split(|&b| b == 0).map(|r| String::from_utf8_lossy(r).into_owned());
    while let Some(record) = records.next() {
        if let Some(header) = record.strip_prefix("# ") {
            let (key, value) = header.split_once(' ').unwrap_or((header, ""));
            match key {
                "branch.oid" => status.head = (value != "(initial)").then(|| value.to_owned()),
                "branch.head" => status.branch = (value != "(detached)").then(|| value.to_owned()),
                "branch.upstream" => status.upstream = Some(value.to_owned()),
                "branch.ab" => {
                    let mut parts = value.split(' ');
                    status.ahead = parts.next().and_then(|a| a.trim_start_matches('+').parse().ok()).unwrap_or(0);
                    status.behind = parts.next().and_then(|b| b.trim_start_matches('-').parse().ok()).unwrap_or(0);
                }
                _ => {}
            }
            continue;
        }
        let kind = record.chars().next();
        match kind {
            // "1 XY sub mH mI mW hH hI path" — the path may contain spaces, so split off only the first 8 fields.
            Some('1') => {
                let fields: Vec<&str> = record.splitn(9, ' ').collect();
                if fields.len() == 9 {
                    push(&mut status, fields[1], fields[2], fields[8].to_owned(), None);
                }
            }
            // "2 XY sub mH mI mW hH hI score path" is followed by the old path separately.
            Some('2') => {
                let fields: Vec<&str> = record.splitn(10, ' ').collect();
                let old = records.next();
                if fields.len() == 10 {
                    push(&mut status, fields[1], fields[2], fields[9].to_owned(), old);
                }
            }
            Some('u') => {
                let fields: Vec<&str> = record.splitn(11, ' ').collect();
                if fields.len() == 11 {
                    status.conflicted.push(Entry {
                        path: fields[10].to_owned(),
                        old_path: None,
                        code: 'U',
                        submodule: fields[2].starts_with('S').then(|| fields[2].to_owned()),
                        nested_repo: false,
                    });
                }
            }
            // `? path`; a record cut short (`?` alone) is skipped rather than sliced past its end.
            Some('?') => {
                if let Some(path) = record.strip_prefix("? ").filter(|p| !p.is_empty()) {
                    status.untracked.push(Entry {
                        path: path.to_owned(),
                        old_path: None,
                        code: '?',
                        submodule: None,
                        nested_repo: path.ends_with('/'),
                    });
                }
            }
            _ => {}
        }
    }
    status
}

/// In `XY`, X is the staged change and Y the working-folder change. `.` means unchanged.
/// `sub` is `N...` for anything but a submodule.
fn push(status: &mut Status, xy: &str, sub: &str, path: String, old_path: Option<String>) {
    let mut codes = xy.chars();
    let (x, y) = (codes.next().unwrap_or('.'), codes.next().unwrap_or('.'));
    let submodule = sub.starts_with('S').then(|| sub.to_owned());
    if x != '.' {
        // The old path of a rename concerns the staged side.
        status.staged.push(Entry {
            path: path.clone(),
            old_path: old_path.clone().filter(|_| x == 'R' || x == 'C'),
            code: x,
            submodule: submodule.clone(),
            nested_repo: false,
        });
    }
    if y != '.' {
        status.unstaged.push(Entry { path, old_path: old_path.filter(|_| y == 'R' || y == 'C'), code: y, submodule, nested_repo: false });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_headers_and_every_record_kind() {
        let raw = b"# branch.oid 1234abcd\0# branch.head main\0# branch.upstream origin/main\0# branch.ab +2 -1\0\
1 M. N... 100644 100644 100644 aaa bbb staged.txt\0\
1 .M N... 100644 100644 100644 aaa aaa with space.txt\0\
1 MM N... 100644 100644 100644 aaa bbb both.txt\0\
2 R. N... 100644 100644 100644 aaa aaa R100 new name.txt\0old name.txt\0\
1 .D N... 100644 100644 000000 aaa aaa gone.txt\0\
u UU N... 100644 100644 100644 100644 a b c fight.txt\0\
? \xed\x95\x9c\xea\xb8\x80.txt\0";
        let s = parse(raw);
        assert_eq!((s.branch.as_deref(), s.head.as_deref()), (Some("main"), Some("1234abcd")));
        assert_eq!((s.upstream.as_deref(), s.ahead, s.behind), (Some("origin/main"), 2, 1));
        let names = |list: &[Entry]| list.iter().map(|e| format!("{}{}", e.code, e.path)).collect::<Vec<_>>();
        assert_eq!(names(&s.staged), ["Mstaged.txt", "Mboth.txt", "Rnew name.txt"]);
        assert_eq!(names(&s.unstaged), ["Mwith space.txt", "Mboth.txt", "Dgone.txt"]);
        assert_eq!(s.staged[2].old_path.as_deref(), Some("old name.txt"));
        assert_eq!(names(&s.conflicted), ["Ufight.txt"]);
        assert_eq!(names(&s.untracked), ["?한글.txt"]);
    }

    #[test]
    fn submodules_and_nested_repositories() {
        let raw = b"1 .M SCM. 160000 160000 160000 aaa aaa libs/foo\0\
1 M. N... 100644 100644 100644 aaa bbb plain.txt\0\
? vendor/other/\0\
? notes.txt\0";
        let s = parse(raw);
        assert_eq!(s.unstaged[0].submodule.as_deref(), Some("SCM."));
        assert_eq!(s.staged[0].submodule, None);
        assert_eq!(s.untracked.iter().map(|e| (e.path.as_str(), e.nested_repo)).collect::<Vec<_>>(), [("vendor/other/", true), ("notes.txt", false)]);
    }

    #[test]
    fn repository_without_commits_or_branch() {
        let s = parse(b"# branch.oid (initial)\0# branch.head (detached)\0");
        assert_eq!((s.head, s.branch), (None, None));
    }

    #[test]
    fn parses_ignored_entries() {
        let raw = b"! target/\0! .env\0? untracked.txt\0! .env\0";
        assert_eq!(parse_ignored(raw), [".env", "target/"]);
    }
}
