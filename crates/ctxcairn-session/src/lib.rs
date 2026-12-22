//! One session per open repository, and the entry point for commands the UI calls.
//!
//! The app shell (Tauri) and the dev bridge both call only `api::dispatch`. Command names,
//! arguments, and results are gathered in `dto`, from which the TypeScript types are generated.

pub mod api;
pub mod dto;
mod drafts;
mod edit;
mod files;
mod fold;
mod folder;
mod init;
mod merge;
mod nested;
mod nav;
mod patch;
pub mod preview;
mod query;
mod remote;
mod remotes;
mod connections;
mod browse;
mod repos;
mod session;
mod texts;
mod undo;
mod walk;
mod work;
mod workdir;
mod worktrees;

pub use api::{ApiError, dispatch};
pub use session::{Event, MAX_SESSIONS, Manager, Opened};

/// Unpacks the syntax set for highlighting ahead of time, so the first diff appears that much sooner.
pub fn warm_up() {
    std::thread::spawn(ctxcairn_read::highlight::warm_up);
}

/// If the app was invoked as git's password helper, does that job and exits. Called first thing in the app's `main`.
pub fn run_askpass_helper() {
    ctxcairn_write::askpass::maybe_run_helper();
}
