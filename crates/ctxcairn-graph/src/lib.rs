//! Commit graph computation. Knows nothing about the UI or Tauri.
//!
//! Reads a repository into a history (`history`, a piece at a time with `loader`), then picks the commits to show and assigns lanes (`view`).
//! Sorting (`topo`) and lane assignment (`layout`) know nothing about repositories and are tested with synthetic graphs.

pub mod csr;
pub mod history;
pub mod layout;
pub mod loader;
pub mod topo;
pub mod view;
pub mod worktrees;

pub use csr::Csr;
pub use history::{History, RefInfo, RefKind, Timings};
pub use layout::{DASHED, Layout, Lanes, lane_of, layout};
pub use loader::{Known, Loader};
pub use view::View;
pub use worktrees::Worktree;

pub type Error = Box<dyn std::error::Error + Send + Sync + 'static>;
pub type Result<T> = std::result::Result<T, Error>;
