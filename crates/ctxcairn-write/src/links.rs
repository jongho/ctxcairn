//! Symbolic links Windows can't follow.
//!
//! A repository inside WSL opened from Windows (`\wsl.localhost\…`) shows its symbolic links to Windows as links, but
//! Windows can neither follow them nor read their target: opening one fails with "path not found". Git for Windows
//! can't read them either, so it lists every such link as changed. What Windows does report is the link's size, which
//! is the length of its target, as on Linux — and git still has the target it recorded.

use std::path::Path;

use crate::git::Git;

/// The size of a symbolic link Windows can't follow, or `None` for anything else (always `None` off Windows).
#[cfg(windows)]
pub fn unfollowable(path: &Path) -> Option<u64> {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    let meta = std::fs::symlink_metadata(path).ok()?;
    (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 && std::fs::metadata(path).is_err()).then_some(meta.len())
}

/// The size of a symbolic link Windows can't follow, or `None` for anything else (always `None` off Windows).
#[cfg(not(windows))]
pub fn unfollowable(_path: &Path) -> Option<u64> {
    None
}

/// The target git records for the link at `rel` (`/`-separated, relative to the working folder): the one in the
/// index. `None` if git has no link there.
pub fn recorded_target(git: &Git, rel: &str) -> Option<String> {
    let out = git.run(&["--literal-pathspecs", "ls-files", "--stage", "-z", "--", rel], None).ok()?;
    let listed = String::from_utf8_lossy(&out.stdout);
    // "<mode> <id> <stage>\t<path>"
    let (info, path) = listed.split('\0').next()?.split_once('\t')?;
    let mut fields = info.split(' ');
    let (mode, id) = (fields.next()?, fields.next()?);
    if mode != "120000" || path != rel {
        return None;
    }
    let blob = git.run(&["cat-file", "blob", id], None).ok()?;
    String::from_utf8(blob.stdout).ok()
}

#[cfg(test)]
mod tests {
    #[test]
    fn ordinary_files_and_folders_are_not_unfollowable_links() {
        let dir = std::env::temp_dir();
        assert_eq!(super::unfollowable(&dir), None);
        assert_eq!(super::unfollowable(&dir.join("no such file here")), None);
        assert_eq!(super::unfollowable(std::path::Path::new(env!("CARGO_MANIFEST_PATH"))), None);
    }

    /// Run with `CTXCAIRN_WSL_LINK` set to a symbolic link inside a WSL folder, seen from Windows.
    #[test]
    fn a_wsl_link_seen_from_windows_is_unfollowable() {
        let Ok(link) = std::env::var("CTXCAIRN_WSL_LINK") else { return };
        let size = super::unfollowable(std::path::Path::new(&link));
        assert!(size.is_some_and(|s| s > 0), "{link}: {size:?}");
    }
}
