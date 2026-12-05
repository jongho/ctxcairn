//! Everything that changes the repository is left to the git CLI.
//!
//! Hooks, config, credentials, and line-ending conversion must behave exactly as in the user's terminal.
//! Reimplementing them would inevitably get one of them wrong. This crate only has the way to call git
//! and the operation log recording what was done.

pub mod askpass;
pub mod git;
pub mod links;
pub mod locate;
pub mod oplog;
pub mod status;

pub use askpass::Broker;
pub use git::{Cancel, Git, GitError, Output, no_console, redact};
pub use oplog::{OpLog, Operation};
pub use status::{Entry, Status};
