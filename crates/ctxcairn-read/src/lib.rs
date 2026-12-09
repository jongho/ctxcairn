//! Reads what is "viewed" in a repository — commit details, changed files, line diffs, file contents.
//!
//! Everything is read-only and done with gitoxide only. Nothing that changes the repository lives here.

pub mod blob;
pub mod changes;
pub mod commit;
pub mod diff;
pub mod font;
pub mod highlight;
pub mod htmldoc;
pub mod inspect;
pub mod markdown;
pub mod pretty;
pub mod text;

pub type Error = Box<dyn std::error::Error + Send + Sync + 'static>;
pub type Result<T> = std::result::Result<T, Error>;
