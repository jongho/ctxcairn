//! Reads file contents at a point in time and decides how the file should be shown.

use std::io::Read as _;
use std::path::{Component, Path};

use gix::ObjectId;

use crate::Result;

/// Files larger than this are not read; only their size is reported. A limit to protect memory.
pub const MAX_BYTES: u64 = 256 * 1024 * 1024;
/// Size limit for images passed on for preview.
pub const MAX_IMAGE_BYTES: usize = 16 * 1024 * 1024;

/// When to read the file from.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Source {
    Commit(ObjectId),
    Worktree,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    Text,
    Binary,
    Image { mime: &'static str },
    /// Git LFS pointer. The real content is not in the repository.
    LfsPointer { size: u64 },
    TooLarge,
}

pub struct Blob {
    pub kind: Kind,
    pub size: u64,
    /// Empty when `TooLarge`.
    pub data: Vec<u8>,
}

pub fn read(repo: &gix::Repository, source: &Source, path: &str) -> Result<Blob> {
    let data = match source {
        Source::Commit(id) => {
            let tree = repo.find_object(*id)?.try_into_commit()?.tree()?;
            let entry = tree.lookup_entry_by_path(path)?.ok_or_else(|| format!("{path}: not in this commit"))?;
            if entry.mode().is_commit() {
                return Err(format!("{path}: is a submodule").into());
            }
            let header = repo.find_header(entry.object_id())?;
            if header.size() > MAX_BYTES {
                return Ok(Blob { kind: Kind::TooLarge, size: header.size(), data: Vec::new() });
            }
            entry.object()?.detach().data
        }
        Source::Worktree => {
            let root = repo.workdir().ok_or("the repository has no working tree")?;
            let full = root.join(safe_relative(path)?);
            let real_root = root.canonicalize()?;
            let real = full.canonicalize()?;
            if !real.starts_with(&real_root) {
                return Err(format!("{path}: leaves the working tree through a symbolic link").into());
            }
            let size = std::fs::metadata(&real)?.len();
            if size > MAX_BYTES {
                // Read a small header sample so large binaries can still be identified without loading the whole file.
                let mut sample = Vec::new();
                if let Ok(file) = std::fs::File::open(&real) {
                    let _ = std::io::Read::take(file, 65_536).read_to_end(&mut sample);
                }
                return Ok(Blob { kind: Kind::TooLarge, size, data: sample });
            }
            std::fs::read(&real)?
        }
    };
    Ok(Blob { kind: classify(path, &data), size: data.len() as u64, data })
}

/// Rejects paths that point outside the repository (`..`, absolute paths). Paths come from the UI, so they are not trusted.
fn safe_relative(path: &str) -> Result<&Path> {
    let p = Path::new(path);
    if !path.is_empty() && p.components().all(|c| matches!(c, Component::Normal(name) if !name.eq_ignore_ascii_case(".git"))) {
        Ok(p)
    } else {
        Err(format!("{path}: not a relative path inside the repository").into())
    }
}

pub fn classify(path: &str, data: &[u8]) -> Kind {
    if let Some(size) = lfs_pointer_size(data) {
        return Kind::LfsPointer { size };
    }
    let extension = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    let mime = match extension.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        "bmp" => Some("image/bmp"),
        "ico" => Some("image/x-icon"),
        _ => None,
    };
    match mime {
        Some(mime) => Kind::Image { mime },
        None if crate::diff::is_binary(data) => Kind::Binary,
        None => Kind::Text,
    }
}

/// An LFS pointer is short text in a fixed format. The real size is read from the `size` line.
fn lfs_pointer_size(data: &[u8]) -> Option<u64> {
    if data.len() > 1024 || !data.starts_with(b"version https://git-lfs.github.com/spec/v1\n") {
        return None;
    }
    std::str::from_utf8(data).ok()?.lines().find_map(|l| l.strip_prefix("size ")?.trim().parse().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_by_content_and_extension() {
        assert_eq!(classify("a.rs", b"fn main() {}\n"), Kind::Text);
        assert_eq!(classify("a.bin", b"\x00\x01\x02"), Kind::Binary);
        assert_eq!(classify("logo.PNG", b"\x89PNG\r\n"), Kind::Image { mime: "image/png" });
        let pointer = b"version https://git-lfs.github.com/spec/v1\noid sha256:abc\nsize 12345\n";
        assert_eq!(classify("big.psd", pointer), Kind::LfsPointer { size: 12345 });
    }

    #[test]
    fn paths_escaping_the_repository_are_rejected() {
        assert!(safe_relative("src/main.rs").is_ok());
        assert!(safe_relative("../secret").is_err());
        assert!(safe_relative("/etc/passwd").is_err());
        assert!(safe_relative("a/../../b").is_err());
        assert!(safe_relative(".git/config").is_err());
        assert!(safe_relative(".GIT/HEAD").is_err());
        assert!(safe_relative("").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn worktree_symlinks_outside_the_repository_are_rejected() {
        let base = std::env::temp_dir().join(format!("ctxcairn-blob-esc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let work = base.join("repo");
        let outside = base.join("outside");
        std::fs::create_dir_all(&work).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("secret.txt"), "secret\n").unwrap();
        std::os::unix::fs::symlink(outside.join("secret.txt"), work.join("escape.txt")).unwrap();
        let repo = gix::init(&work).unwrap();
        assert!(read(&repo, &Source::Worktree, "escape.txt").is_err());
        let _ = std::fs::remove_dir_all(&base);
    }
}
