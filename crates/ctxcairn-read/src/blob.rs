//! Reads file contents at a point in time and decides how the file should be shown.

use std::io::Read as _;
use std::path::{Component, Path};

use gix::ObjectId;

use crate::Result;

/// Files larger than this are not read; only their size is reported. A limit to protect memory.
pub const MAX_BYTES: u64 = 256 * 1024 * 1024;
/// Size limit for images passed on for preview.
pub const MAX_IMAGE_BYTES: usize = 16 * 1024 * 1024;
/// Size limit for PDFs passed on for preview. They travel to the view as a `data:` URL, a third larger again.
pub const MAX_PDF_BYTES: usize = 32 * 1024 * 1024;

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
    /// A PDF document, drawn page by page in the view.
    Pdf,
    /// A font file, shown as type samples.
    Font(crate::font::Format),
    /// A word-processor document (Word, Hangul), drawn page by page in the view.
    Document(DocFormat),
    /// Git LFS pointer. The real content is not in the repository.
    LfsPointer { size: u64 },
    TooLarge,
}

/// Word-processor formats the view can draw. HWP and HWPX are drawn by rhwp, DOCX by docx-preview.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocFormat {
    Docx,
    Hwp,
    Hwpx,
}

impl DocFormat {
    /// The name the view gets as the file kind.
    pub fn kind(self) -> &'static str {
        match self {
            DocFormat::Docx => "docx",
            DocFormat::Hwp => "hwp",
            DocFormat::Hwpx => "hwpx",
        }
    }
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
        Source::Worktree => return read_worktree(repo.workdir().ok_or("the repository has no working tree")?, path),
    };
    Ok(Blob { kind: classify(path, &data), size: data.len() as u64, data })
}

/// Reads a file of a working folder as it is now — a repository's, or a plain folder's that git doesn't manage.
pub fn read_worktree(root: &Path, path: &str) -> Result<Blob> {
    let data = {
        let full = root.join(safe_relative(path)?);
        let real_root = root.canonicalize()?;
        let real = full.canonicalize()?;
        if !real.starts_with(&real_root) {
            return Err(format!("{path}: leaves the working tree through a symbolic link").into());
        }
        // A link inside the folder (`l -> .git`) must not reach what the typed path may not name.
        if real.strip_prefix(&real_root).is_ok_and(|rest| rest.components().any(|c| c.as_os_str().eq_ignore_ascii_case(".git"))) {
            return Err(format!("{path}: paths inside `.git` are not handled").into());
        }
        let meta = std::fs::metadata(&real)?;
        // A named pipe or device would block the read forever.
        if !meta.is_file() {
            return Err(format!("{path}: not a regular file").into());
        }
        let size = meta.len();
        if size > MAX_BYTES {
            // Read a small header sample so large binaries can still be identified without loading the whole file.
            let mut sample = Vec::new();
            if let Ok(file) = std::fs::File::open(&real) {
                let _ = std::io::Read::take(file, 65_536).read_to_end(&mut sample);
            }
            return Ok(Blob { kind: Kind::TooLarge, size, data: sample });
        }
        std::fs::read(&real)?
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
        "avif" => Some("image/avif"),
        // Most webviews can't decode HEIF; the view decodes it with libheif and draws the result.
        "heic" => Some(MIME_HEIC),
        "heif" => Some(MIME_HEIF),
        // Shown through `<img>`, where an SVG's scripts don't run and nothing outside it is loaded.
        "svg" => Some(MIME_SVG),
        // The webview can't draw this one: [`icns_png`] takes out a PNG it holds.
        "icns" => Some(MIME_ICNS),
        _ => None,
    };
    match mime {
        Some(mime) => Kind::Image { mime },
        None if let Some(format) = doc_format(&extension, data) => Kind::Document(format),
        None if let Some(format) = crate::font::format(&extension, data) => Kind::Font(format),
        // Known by its header, so a PDF saved under another extension (an Illustrator `.ai` file) is shown too.
        None if data.starts_with(b"%PDF-") => Kind::Pdf,
        None if crate::diff::is_binary(data) => Kind::Binary,
        None => Kind::Text,
    }
}

pub const MIME_SVG: &str = "image/svg+xml";
pub const MIME_HEIC: &str = "image/heic";
pub const MIME_HEIF: &str = "image/heif";

const ZIP_MAGIC: &[u8] = b"PK\x03\x04";
const OLE_MAGIC: &[u8] = b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1";

/// A document format, told by its header together with its extension. HWPX keeps its type in a stored `mimetype`
/// entry at the start of the zip, so it is found under any name. DOCX is a plain zip and old HWP shares its OLE
/// container with `.doc` and `.xls`, so those two also need the extension.
fn doc_format(extension: &str, data: &[u8]) -> Option<DocFormat> {
    if data.starts_with(ZIP_MAGIC) {
        let head = &data[..data.len().min(4096)];
        if head.windows(19).any(|w| w == b"application/hwp+zip") {
            return Some(DocFormat::Hwpx);
        }
        return match extension {
            "docx" => Some(DocFormat::Docx),
            "hwpx" => Some(DocFormat::Hwpx),
            _ => None,
        };
    }
    (extension == "hwp" && data.starts_with(OLE_MAGIC)).then_some(DocFormat::Hwp)
}
pub const MIME_ICNS: &str = "image/x-icns";

/// The largest PNG image inside an Apple icon (`.icns`) file, if any.
///
/// The file is `icns`, its total length, then entries of a 4-byte type, a big-endian length that includes this 8-byte
/// header, and the data. Entries from 128 px up are usually PNG; older ones (and some newer ones) hold raw pixels or
/// JPEG 2000, which the webview can't draw, so only PNG entries are considered.
pub fn icns_png(data: &[u8]) -> Option<&[u8]> {
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";
    if data.get(..4)? != b"icns" {
        return None;
    }
    let end = (u32::from_be_bytes(data.get(4..8)?.try_into().ok()?) as usize).min(data.len());
    let mut at = 8;
    let mut best: Option<(u32, &[u8])> = None;
    while at + 8 <= end {
        let len = u32::from_be_bytes(data[at + 4..at + 8].try_into().ok()?) as usize;
        let Some(next) = at.checked_add(len) else { break };
        if len < 8 || next > end {
            break;
        }
        let body = &data[at + 8..next];
        // The width is the first field of IHDR, the chunk that always comes right after the signature.
        if body.starts_with(PNG)
            && let Some(width) = body.get(16..20).map(|w| u32::from_be_bytes(w.try_into().unwrap_or_default()))
            && best.is_none_or(|(w, _)| width > w)
        {
            best = Some((width, body));
        }
        at = next;
    }
    best.map(|(_, png)| png)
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
    fn classify_documents() {
        let hwpx = b"PK\x03\x04\x0a\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x13\x00\x00\x00\x13\x00\x00\x00\x08\x00\x00\x00mimetypeapplication/hwp+zip";
        assert_eq!(classify("report.hwpx", hwpx), Kind::Document(DocFormat::Hwpx));
        // HWPX is known by its `mimetype` entry under any name.
        assert_eq!(classify("report.zip", hwpx), Kind::Document(DocFormat::Hwpx));
        assert_eq!(classify("Letter.DOCX", b"PK\x03\x04\x14\x00"), Kind::Document(DocFormat::Docx));
        // Another zip is not a document.
        assert_eq!(classify("pack.zip", b"PK\x03\x04\x14\x00"), Kind::Binary);
        let ole = b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1\x00\x00";
        assert_eq!(classify("form.hwp", ole), Kind::Document(DocFormat::Hwp));
        // `.doc` and `.xls` share the OLE container.
        assert_eq!(classify("old.doc", ole), Kind::Binary);
        assert_eq!(classify("fake.docx", b"\x00\x01\x02"), Kind::Binary);
        assert_eq!(classify("fake.hwp", b"\x00\x01\x02"), Kind::Binary);
    }

    #[test]
    fn classify_by_content_and_extension() {
        assert_eq!(classify("a.rs", b"fn main() {}\n"), Kind::Text);
        assert_eq!(classify("a.bin", b"\x00\x01\x02"), Kind::Binary);
        assert_eq!(classify("logo.PNG", b"\x89PNG\r\n"), Kind::Image { mime: "image/png" });
        assert_eq!(classify("a.svg", b"<svg/>"), Kind::Image { mime: MIME_SVG });
        assert_eq!(classify("a.avif", b"\x00\x00\x00\x1cftypavif"), Kind::Image { mime: "image/avif" });
        assert_eq!(classify("app.icns", b"icns\x00\x00\x00\x08"), Kind::Image { mime: MIME_ICNS });
        assert_eq!(classify("doc.PDF", b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n"), Kind::Pdf);
        assert_eq!(classify("art.ai", b"%PDF-1.5\n"), Kind::Pdf);
        assert_eq!(classify("fake.pdf", b"\x00\x01\x02"), Kind::Binary);
        assert_eq!(classify("photo.HEIC", b"\x00\x00\x00\x18ftypheic"), Kind::Image { mime: MIME_HEIC });
        assert_eq!(classify("photo.heif", b"\x00\x00\x00\x18ftypmif1"), Kind::Image { mime: MIME_HEIF });
        assert_eq!(classify("a.TTF", b"\x00\x01\x00\x00\x00\x0e"), Kind::Font(crate::font::Format::TrueType));
        assert_eq!(classify("a.woff2", b"wOF2\x00\x01\x00\x00"), Kind::Font(crate::font::Format::Woff2));
        assert_eq!(classify("a.bin", b"\x00\x01\x00\x00\x00\x0e"), Kind::Binary);
        let pointer = b"version https://git-lfs.github.com/spec/v1\noid sha256:abc\nsize 12345\n";
        assert_eq!(classify("big.psd", pointer), Kind::LfsPointer { size: 12345 });
    }

    #[test]
    fn icns_yields_its_largest_png() {
        let png = |width: u32| {
            let mut p = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR".to_vec();
            p.extend_from_slice(&width.to_be_bytes());
            p.extend_from_slice(&width.to_be_bytes());
            p
        };
        let entry = |kind: &[u8], body: &[u8]| {
            let mut e = kind.to_vec();
            e.extend_from_slice(&(body.len() as u32 + 8).to_be_bytes());
            e.extend_from_slice(body);
            e
        };
        let mut body = entry(b"is32", &[0; 20]);
        body.extend(entry(b"ic09", &png(512)));
        body.extend(entry(b"ic07", &png(128)));
        let mut icns = b"icns".to_vec();
        icns.extend_from_slice(&(body.len() as u32 + 8).to_be_bytes());
        icns.extend(body);
        assert_eq!(icns_png(&icns), Some(&png(512)[..]));
        // No PNG entry, a cut-off entry, or not an icns file at all.
        assert_eq!(icns_png(&[b"icns\x00\x00\x00\x24".as_slice(), &entry(b"is32", &[0; 20])].concat()), None);
        // A last entry cut short is skipped; the complete ones before it still count.
        assert_eq!(icns_png(&icns[..icns.len() - 4]), Some(&png(512)[..]));
        assert_eq!(icns_png(b"\x89PNG"), None);
        // The app's own icon.
        let real = include_bytes!("../../../src-tauri/icons/icon.icns");
        let found = icns_png(real).expect("the app icon holds PNG entries");
        assert!(found.starts_with(b"\x89PNG") && u32::from_be_bytes(found[16..20].try_into().unwrap()) >= 256);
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
