//! git comparison — compares our results with what `git` produces for the same input. Any difference fails.
//!
//! The main safeguard against behaving differently from Git. Runs over every commit in the fixture repository.

#[path = "../../../fixtures/support.rs"]
mod support;

use ctxcairn_read::changes::{Status, changed_files};
use ctxcairn_read::diff;

fn commits(f: &support::Fixture) -> Vec<String> {
    f.git_text(&["rev-list", "--all"]).lines().map(str::to_owned).collect()
}

#[test]
fn changed_files_match_git_diff_tree() {
    let f = support::Fixture::new("names");
    let repo = gix::open(&f.dir).unwrap();
    let all = commits(&f);
    assert!(all.len() >= 10, "not enough commits in the fixture repository: {}", all.len());
    for commit in &all {
        // Compare with the first parent (merges too). Root commits are compared with an empty tree.
        let parents = f.git_text(&["rev-list", "--parents", "-n", "1", commit]);
        let first_parent = parents.split_whitespace().nth(1);
        let empty_tree = f.git_text(&["hash-object", "-t", "tree", "/dev/null"]);
        let base = first_parent.unwrap_or(empty_tree.trim());
        let expected: Vec<String> = f
            .git_text(&["diff-tree", "-r", "-M", "--name-status", "-z", base, commit])
            .split('\0')
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        // -z output is "status\0path\0", and a rename is "R100\0old\0new\0".
        let mut want: Vec<(char, String, Option<String>)> = Vec::new();
        let mut i = 0;
        while i < expected.len() {
            let letter = expected[i].chars().next().unwrap();
            if letter == 'R' || letter == 'C' {
                want.push((letter, expected[i + 2].clone(), Some(expected[i + 1].clone())));
                i += 3;
            } else {
                want.push((letter, expected[i + 1].clone(), None));
                i += 2;
            }
        }
        want.sort_by(|a, b| a.1.cmp(&b.1));

        let got: Vec<(char, String, Option<String>)> =
            changed_files(&repo, gix::ObjectId::from_hex(commit.as_bytes()).unwrap())
                .unwrap()
                .into_iter()
                .map(|c| {
                    let letter = match c.status {
                        Status::Added => 'A',
                        Status::Modified => 'M',
                        Status::Deleted => 'D',
                        Status::Renamed => 'R',
                        Status::Copied => 'C',
                    };
                    (letter, c.path, c.old_path)
                })
                .collect();
        assert_eq!(got, want, "changed-file list of commit {commit} differs from git");
    }
}

/// Extracts one file's hunks from `git diff` output. The function name after the `@@` line is stripped.
fn git_hunks(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut in_hunks = false;
    for line in raw.split_inclusive(|&b| b == b'\n') {
        if line.starts_with(b"@@ ") {
            in_hunks = true;
            let end = line[3..].windows(3).position(|w| w == b" @@").map(|p| p + 6).unwrap_or(line.len());
            out.extend_from_slice(&line[..end]);
            out.push(b'\n');
        } else if in_hunks {
            out.extend_from_slice(line);
        }
    }
    out
}

#[test]
fn hunks_match_git_diff_for_every_commit_and_file() {
    let f = support::Fixture::new("hunks");
    let repo = gix::open(&f.dir).unwrap();
    let mut compared = 0;
    for commit in commits(&f) {
        let id = gix::ObjectId::from_hex(commit.as_bytes()).unwrap();
        for change in changed_files(&repo, id).unwrap() {
            let read = |id: Option<gix::ObjectId>| id.map_or_else(Vec::new, |id| repo.find_object(id).unwrap().detach().data);
            let (old, new) = (read(change.old_id), read(change.new_id));
            if diff::is_binary(&old) || diff::is_binary(&new) {
                continue;
            }
            let ours = diff::diff_lines(&old, &new, 3);
            let mut got = Vec::new();
            ours.write_hunks(&old, &new, &mut got);

            // Compare the two content ids directly, so only hunks are checked regardless of path or rename.
            let zero = "0".repeat(40);
            let a = change.old_id.map_or(zero.clone(), |i| i.to_string());
            let b = change.new_id.map_or(zero, |i| i.to_string());
            let want = if a == b {
                Vec::new()
            } else {
                // Exits with 1 when they differ, so the `git()` helper is not used.
                let out = std::process::Command::new("git")
                    .current_dir(&f.dir)
                    .env("GIT_CONFIG_GLOBAL", "/dev/null")
                    .env("GIT_CONFIG_SYSTEM", "/dev/null")
                    .args(["diff", "--no-color", "--histogram", "-U3", "--no-index", "--"])
                    .args([blob_file(&f, "a", &old), blob_file(&f, "b", &new)])
                    .output()
                    .unwrap();
                git_hunks(&out.stdout)
            };
            assert_eq!(
                String::from_utf8_lossy(&got),
                String::from_utf8_lossy(&want),
                "hunks of commit {commit} file {} differ from git",
                change.path
            );
            compared += 1;
        }
    }
    assert!(compared >= 15, "too few files compared: {compared}");
}

fn blob_file(f: &support::Fixture, name: &str, data: &[u8]) -> std::path::PathBuf {
    let path = f.dir.join(".git").join(format!("ctxcairn-test-{name}"));
    std::fs::write(&path, data).unwrap();
    path
}
