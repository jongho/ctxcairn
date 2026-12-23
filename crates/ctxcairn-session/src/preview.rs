//! One file shown read-only, without a repository or an open folder — what the preview app needs from the core.
//!
//! The file is read through the same code as in edit mode, with its folder as the working folder. Only the commands
//! listed in `dispatch` exist here and they answer for that one file, so a preview window can neither change a file nor
//! read another one — except the images of a Markdown or HTML document, which may lie in its folder or below it.
//! No watcher, password broker, or git is started.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::api::{self, Api, ApiError};
use crate::folder::FolderSession;

pub struct Preview {
    folder: FolderSession,
    path: PathBuf,
    /// As shown, and in the requests' `path`.
    name: String,
    /// In the folder.
    real_name: String,
}

impl Preview {
    /// Links are resolved first, so a link to a file in another folder opens too. It keeps the link's name, the one the
    /// person opened, unless only the target's name has the extension that says what the file is.
    pub fn open(path: &Path) -> Result<Self, ApiError> {
        let shown = path.display();
        let real = dunce::canonicalize(path).map_err(|e| {
            let code = if e.kind() == std::io::ErrorKind::NotFound { "not-found" } else { "io" };
            ApiError::new(code, format!("{shown}: {e}"))
        })?;
        // A pipe or device would block or never end, and a folder has nothing to show.
        if !real.is_file() {
            return Err(ApiError::new("bad-request", format!("{shown}: not a file")));
        }
        let (Some(dir), Some(real_name)) = (real.parent(), real.file_name().and_then(|n| n.to_str())) else {
            return Err(ApiError::new("bad-request", format!("{shown}: the name can't be read")));
        };
        let real_name = real_name.to_owned();
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| Path::new(n).extension().is_some() || Path::new(&real_name).extension().is_none())
            .map_or_else(|| real_name.clone(), str::to_owned);
        Ok(Self { folder: FolderSession::new(0, dir.to_owned()), name, real_name, path: real })
    }

    /// The file's real path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn dispatch(&self, command: &str, input: Value) -> Api<Value> {
        let other = || ApiError::new("bad-request", "a preview shows only the file it was opened with");
        match command {
            "file_open" | "file_lines" | "file_tokens" | "file_search" => {
                let file = &input["file"];
                let path = file["path"].as_str().filter(|_| file["commit"].is_null()).ok_or_else(other)?;
                if path == self.name {
                    return api::view_file(&self.folder, Some(&self.real_name), command, input);
                }
                if command == "file_open" && self.is_document() {
                    // `inside` keeps it in the folder, through links too.
                    return api::view_image(&self.folder, path);
                }
                Err(other())
            }
            "md_render" | "text_view" => {
                // Unsaved text to show instead of the file exists only where there is an editor.
                if input["path"].as_str() != Some(&self.name) || !input["text"].is_null() {
                    return Err(other());
                }
                let w = self.folder.workdir();
                if command == "md_render" {
                    return crate::edit::md_render_as(&w, &self.real_name, &self.name);
                }
                crate::edit::text_view_as(&w, &self.real_name, Some(&self.name), input["pretty"] == true)
            }
            _ => Err(ApiError::new("read-only", format!("not available in a preview: {command}"))),
        }
    }

    /// Markdown or HTML, which are shown rendered with their images.
    fn is_document(&self) -> bool {
        let extension = Path::new(&self.name).extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
        matches!(extension.as_str(), "md" | "markdown" | "mdx" | "html" | "htm" | "xhtml")
    }
}

/// Opens a web or mail address in the browser, as the main app does. Any other address is refused.
pub fn open_external(args: Value) -> Result<(), ApiError> {
    let input = serde_json::from_value(args).map_err(|e| ApiError::new("bad-request", format!("invalid arguments: {e}")))?;
    crate::edit::open_external(input).map(|_| ())
}

/// See `ctxcairn_read::text::set_languages`. Process-wide, so it needs no open file.
pub fn set_languages(tags: &[String]) {
    ctxcairn_read::text::set_languages(tags);
}
