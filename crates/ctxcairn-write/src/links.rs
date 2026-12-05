//! Symbolic links Windows can't follow.
//!
//! A repository inside WSL opened from Windows (`\wsl.localhost\…`) shows its symbolic links to Windows as links, but
//! Windows can neither follow them nor read their target: opening one fails with "path not found". Git for Windows
//! can't read them either, so it lists every such link as changed. What Windows does report is the link's size, which
//! is the length of its target, as on Linux — and git still has the target it recorded.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::git::Git;

/// The size of a symbolic link Windows can't follow, or `None` for anything else (always `None` off Windows).
#[cfg(windows)]
pub fn unfollowable(path: &Path) -> Option<u64> {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    let meta = std::fs::symlink_metadata(path).ok()?;
    // Native broken symlinks and NTFS junctions have length 0 or allow `read_link`; WSL links have non-zero target
    // length and fail both `metadata` and `read_link` when seen from Windows.
    if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
        || meta.len() == 0
        || std::fs::metadata(path).is_ok()
        || std::fs::read_link(path).is_ok()
    {
        return None;
    }
    Some(meta.len())
}

/// The size of a symbolic link Windows can't follow, or `None` for anything else (always `None` off Windows).
#[cfg(not(windows))]
pub fn unfollowable(_path: &Path) -> Option<u64> {
    None
}

/// Targets git records for the given links (`/`-separated, relative to the working folder) in a single batch.
pub fn recorded_targets(git: &Git, rels: &[&str]) -> HashMap<String, String> {
    if rels.is_empty() {
        return HashMap::new();
    }
    let wanted: HashSet<&str> = rels.iter().copied().collect();
    let mut entries: Vec<(String, String)> = Vec::new();
    for chunk in rels.chunks(200) {
        let mut args = vec!["--literal-pathspecs", "ls-files", "--stage", "-z", "--"];
        args.extend(chunk.iter().copied());
        let Ok(out) = git.run(&args, None) else { continue };
        for record in out.stdout.split(|&b| b == 0) {
            let line = String::from_utf8_lossy(record);
            // "<mode> <id> <stage>\t<path>"
            let Some((info, path)) = line.split_once('\t') else { continue };
            let mut fields = info.split(' ');
            let (Some(mode), Some(id)) = (fields.next(), fields.next()) else { continue };
            if mode == "120000" && wanted.contains(path) {
                entries.push((path.to_owned(), id.to_owned()));
            }
        }
    }
    if entries.is_empty() {
        return HashMap::new();
    }
    let ids: String = entries.iter().map(|(_, id)| format!("{id}\n")).collect();
    let Ok(out) = git.run(&["cat-file", "--batch"], Some(ids.as_bytes())) else {
        return HashMap::new();
    };
    let mut targets = HashMap::new();
    let mut rest = out.stdout.as_slice();
    for (path, _) in entries {
        let Some(nl) = rest.iter().position(|&b| b == b'\n') else { break };
        let header = String::from_utf8_lossy(&rest[..nl]);
        let header = header.trim_end_matches('\r');
        rest = &rest[nl + 1..];
        let mut parts = header.split(' ');
        let (_oid, kind, size) = (parts.next(), parts.next(), parts.next());
        if kind == Some("missing") {
            continue;
        }
        let Some(size) = size.and_then(|s| s.parse::<usize>().ok()) else { break };
        if rest.len() < size {
            break;
        }
        if kind == Some("blob")
            && let Ok(text) = std::str::from_utf8(&rest[..size])
        {
            targets.insert(path, text.to_owned());
        }
        rest = &rest[size..];
        if rest.starts_with(b"\r\n") {
            rest = &rest[2..];
        } else if rest.starts_with(b"\n") {
            rest = &rest[1..];
        }
    }
    targets
}

/// The target git records for the link at `rel` (`/`-separated, relative to the working folder): the one in the
/// index. `None` if git has no link there.
pub fn recorded_target(git: &Git, rel: &str) -> Option<String> {
    recorded_targets(git, &[rel]).remove(rel)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use crate::git::Git;

    #[test]
    fn ordinary_files_and_folders_are_not_unfollowable_links() {
        let dir = std::env::temp_dir();
        assert_eq!(super::unfollowable(&dir), None);
        assert_eq!(super::unfollowable(&dir.join("no such file here")), None);
        assert_eq!(super::unfollowable(std::path::Path::new(env!("CARGO_MANIFEST_PATH"))), None);
    }

    #[test]
    fn recorded_targets_fetches_multiple_links_in_one_batch() {
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let dir = std::env::temp_dir().join(format!("ctxcairn-links-batch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let _cleanup = Cleanup(dir.clone());
        let git = Git::new(&dir);
        git.run(&["init", "-q"], None).unwrap();

        let a_oid = String::from_utf8(git.run(&["hash-object", "-w", "--stdin"], Some(b"docs/a.md")).unwrap().stdout)
            .unwrap()
            .trim()
            .to_owned();
        let b_oid = String::from_utf8(git.run(&["hash-object", "-w", "--stdin"], Some(b"../b.md")).unwrap().stdout)
            .unwrap()
            .trim()
            .to_owned();
        git.run(&["update-index", "--add", "--cacheinfo", &format!("120000,{a_oid},link-a")], None).unwrap();
        git.run(&["update-index", "--add", "--cacheinfo", &format!("120000,{b_oid},sub/link-b")], None).unwrap();

        let got = super::recorded_targets(&git, &["link-a", "sub/link-b", "missing"]);
        assert_eq!(got.get("link-a").map(String::as_str), Some("docs/a.md"));
        assert_eq!(got.get("sub/link-b").map(String::as_str), Some("../b.md"));
        assert!(!got.contains_key("missing"));
        assert_eq!(super::recorded_target(&git, "link-a").as_deref(), Some("docs/a.md"));
    }

    /// Run with `CTXCAIRN_WSL_LINK` set to a symbolic link inside a WSL folder, seen from Windows.
    #[test]
    fn a_wsl_link_seen_from_windows_is_unfollowable() {
        let Ok(link) = std::env::var("CTXCAIRN_WSL_LINK") else { return };
        let size = super::unfollowable(std::path::Path::new(&link));
        assert!(size.is_some_and(|s| s > 0), "{link}: {size:?}");
    }
}
