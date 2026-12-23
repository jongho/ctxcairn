//! Briefly holds opened files and diffs, so they aren't reread every time lines are requested while scrolling.

use ctxcairn_read::blob::{self, Kind, Source};
use ctxcairn_read::diff::FileDiff;
use ctxcairn_read::font;
use ctxcairn_read::highlight::{self, Highlighter};
use ctxcairn_read::inspect;
use ctxcairn_read::text::{self, LineIndex};

use crate::dto::FileKey;

pub struct OpenFile {
    pub key: FileKey,
    pub kind: Kind,
    pub size: u64,
    pub raw: Vec<u8>,
    pub text: String,
    pub index: LineIndex,
    pub encoding: &'static str,
    pub guessed: bool,
    pub had_errors: bool,
    pub highlighter: Option<Highlighter>,
    pub binary: Option<inspect::BinaryInfo>,
    /// A font's names and coverage, and the MIME type `raw` is loaded as.
    pub font: Option<(font::Info, &'static str)>,
}

impl OpenFile {
    pub fn load(repo: &gix::Repository, key: &FileKey) -> ctxcairn_read::Result<Self> {
        let source = match &key.commit {
            Some(id) => Source::Commit(gix::ObjectId::from_hex(id.as_bytes())?),
            None => Source::Worktree,
        };
        let blob = blob::read(repo, &source, &key.path)?;
        Ok(Self::from_blob(key, blob))
    }

    /// A file of a plain folder (folder mode), as it is now. There is no history to read from.
    pub fn load_folder(root: &std::path::Path, key: &FileKey) -> ctxcairn_read::Result<Self> {
        Ok(Self::from_blob(key, blob::read_worktree(root, &key.path)?))
    }

    /// Reads `name` in `root` but shows it as `key.path`, whose extension decides what kind of file it is.
    pub fn load_named(root: &std::path::Path, name: &str, key: &FileKey) -> ctxcairn_read::Result<Self> {
        let mut blob = blob::read_worktree(root, name)?;
        if blob.kind != Kind::TooLarge {
            blob.kind = blob::classify(&key.path, &blob.data);
        }
        Ok(Self::from_blob(key, blob))
    }

    fn from_blob(key: &FileKey, blob: blob::Blob) -> Self {
        let mut file = Self {
            key: key.clone(),
            kind: blob.kind.clone(),
            size: blob.size,
            raw: Vec::new(),
            text: String::new(),
            index: LineIndex::default(),
            encoding: "",
            guessed: false,
            had_errors: false,
            highlighter: None,
            binary: None,
            font: None,
        };
        match blob.kind {
            Kind::Text => {
                let decoded = text::decode(&blob.data, key.encoding.as_deref());
                file.index = LineIndex::new(&decoded.text);
                if decoded.text.len() <= highlight::MAX_TEXT_BYTES && !file.index.is_empty() {
                    file.highlighter = Highlighter::for_path(&key.path, file.index.line(&decoded.text, 0));
                }
                file.text = decoded.text;
                file.encoding = decoded.encoding;
                file.guessed = decoded.guessed;
                file.had_errors = decoded.had_errors;
            }
            Kind::Binary => {
                file.binary = Some(inspect::inspect(&blob.data));
            }
            // An Apple icon is shown through the largest PNG it holds. Without one it gets the binary info card.
            Kind::Image { mime: blob::MIME_ICNS } => match blob::icns_png(&blob.data) {
                Some(png) if png.len() <= blob::MAX_IMAGE_BYTES => {
                    file.raw = png.to_vec();
                    file.kind = Kind::Image { mime: "image/png" };
                }
                _ => file.binary = Some(inspect::inspect(&blob.data)),
            },
            Kind::Image { .. } => {
                if blob.data.len() <= blob::MAX_IMAGE_BYTES {
                    file.raw = blob.data;
                } else {
                    file.binary = Some(inspect::inspect(&blob.data));
                }
            }
            // The info card stays as well: it fills the footer, and stands in when the document can't be drawn.
            Kind::Pdf => {
                file.binary = Some(inspect::inspect(&blob.data));
                if blob.data.len() <= blob::MAX_PDF_BYTES {
                    file.raw = blob.data;
                }
            }
            // Like a PDF, the info card stays for the footer and for a document the view can't draw.
            Kind::Document(_) => {
                file.binary = Some(inspect::inspect(&blob.data));
                if blob.data.len() <= blob::MAX_PDF_BYTES {
                    file.raw = blob.data;
                }
            }
            // Like a PDF, the info card stays for the footer and for a font the webview refuses.
            Kind::Font(format) => {
                file.binary = Some(inspect::inspect(&blob.data));
                if let Some(info) = font::info(format, &blob.data) {
                    let loadable = (blob.data.len() <= font::MAX_FONT_BYTES).then(|| font::loadable(format, &blob.data)).flatten();
                    let mime = match loadable {
                        Some((bytes, mime)) => {
                            file.raw = bytes;
                            mime
                        }
                        None => "",
                    };
                    file.font = Some((info, mime));
                }
            }
            Kind::TooLarge if !blob.data.is_empty() => {
                file.binary = Some(inspect::inspect(&blob.data));
            }
            _ => {}
        }
        file
    }
}

/// The last diff viewed. Kept so a follow-up syntax highlighting request doesn't recompute it.
pub struct OpenDiff {
    pub commit: String,
    pub path: String,
    pub context: u32,
    pub old: String,
    pub new: String,
    pub diff: FileDiff,
}
