//! Connections: the servers the user's repositories fetch from and push to, gathered from their remotes.
//!
//! A connection is a server reached one way — `https://github.com` or `ssh:github.com` — not a repository. Several
//! repositories' remotes share one. Nothing here is stored: the list is made again from the remotes each time, and
//! no hosting service's API is used. Checking a connection asks the server for one repository's default branch,
//! quietly: only remembered sign-ins are used, and no dialog opens.

use std::path::Path;
use std::time::Duration;

use ctxcairn_write::askpass::{Broker, site};
use ctxcairn_write::{Cancel, Git, redact};
use serde_json::Value;

use crate::api::{Api, ApiError, json};
use crate::dto::{ConnectionCheck, RepoRemote, RepoRemotes};
use crate::remote::classify;
use crate::session::Manager;

/// Repositories read at once.
const PARALLEL: usize = 6;
/// A check that hasn't heard back by then is taken as unreachable.
const CHECK_TIMEOUT: Duration = Duration::from_secs(20);

/// Each remote of the repository at `path`, with the address git uses (`insteadOf` applied).
fn remotes_of(path: &str) -> RepoRemotes {
    let dir = Path::new(path);
    let mut out = RepoRemotes { path: path.to_owned(), remotes: Vec::new() };
    if !dir.is_dir() || crate::folder::no_repository(dir) {
        return out;
    }
    let Ok(listed) = Git::new(dir).run(&["remote", "-v"], None) else { return out };
    // "<name>\t<url> (fetch)" and "(push)" lines.
    for line in String::from_utf8_lossy(&listed.stdout).lines() {
        let Some((name, rest)) = line.split_once('\t') else { continue };
        let Some((url, which)) = rest.rsplit_once(' ') else { continue };
        let push = which == "(push)";
        if let Some(r) = out.remotes.iter_mut().find(|r| r.name == name) {
            if push && site(url) != r.site {
                r.push_site = site(url);
            }
            continue;
        }
        out.remotes.push(RepoRemote {
            name: name.to_owned(),
            url: redact(url),
            site: site(url),
            push_site: None,
            protocol: crate::remotes::protocol(url).to_owned(),
        });
    }
    out
}

/// The remotes of each repository, for the Manage window's Remotes section.
pub(crate) fn repo_remotes(paths: Vec<String>) -> Vec<RepoRemotes> {
    let mut out = Vec::with_capacity(paths.len());
    for chunk in paths.chunks(PARALLEL) {
        let done: Vec<RepoRemotes> = std::thread::scope(|scope| {
            let handles: Vec<_> = chunk.iter().map(|p| scope.spawn(move || remotes_of(p))).collect();
            handles.into_iter().map(|h| h.join().unwrap_or_else(|_| RepoRemotes { path: String::new(), remotes: Vec::new() })).collect()
        });
        out.extend(done);
    }
    out
}

/// Sorts a failed check: no sign-in that works, the server out of reach, or something else.
fn status_of(code: &str, text: &str) -> &'static str {
    let has = |s: &str| text.contains(s);
    if code == "auth" || has("Authentication failed") || has("terminal prompts disabled") || has("could not read Username") {
        "auth"
    } else if code == "cancelled"
        || has("Could not resolve host")
        || has("Could not resolve hostname")
        || has("Connection refused")
        || has("Connection timed out")
        || has("timed out")
        || has("Network is unreachable")
        || has("No route to host")
        || has("unable to access")
        || has("Could not read from remote repository")
    {
        "unreachable"
    } else {
        "error"
    }
}

/// Asks the server behind a repository's remote for its default branch, without dialogs.
pub(crate) fn check(manager: &Manager, path: &str, remote: &str) -> Api<Value> {
    if remote.is_empty() || remote.starts_with('-') {
        return Err(ApiError::new("bad-request", format!("not a remote name: {remote}")));
    }
    let dir = Path::new(path);
    if !dir.is_dir() {
        return Err(ApiError::new("not-found", format!("no such folder: {path}")));
    }
    let plain = Git::new(dir);
    let url = plain
        .run(&["remote", "get-url", "--", remote], None)
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .map_err(classify)?;
    let mut op = None;
    let envs = match (manager.broker.as_ref(), std::env::current_exe()) {
        (Some(broker), Ok(exe)) => {
            // Remembered answers go only to this remote's host; nothing is asked (quiet).
            let id = broker.begin_for(std::slice::from_ref(&url));
            op = Some(id);
            let mut envs = broker.env(&manager.helper_or(exe));
            envs.push(Broker::op_env(id));
            envs.push(Broker::quiet_env());
            envs
        }
        _ => Vec::new(),
    };
    // No terminal or GUI prompt of git's own either: a check never waits for someone to type.
    let git = Git::new(dir).with_envs(envs).with_env("GIT_TERMINAL_PROMPT".into(), "0".into());
    let cancel = Cancel::default();
    let timer = {
        let cancel = cancel.clone();
        let (stop, stopped) = std::sync::mpsc::channel::<()>();
        std::thread::spawn(move || {
            if stopped.recv_timeout(CHECK_TIMEOUT).is_err() {
                cancel.cancel();
            }
        });
        stop
    };
    let result = git.run_streaming(&["ls-remote", "--symref", "--", remote, "HEAD"], &cancel, &mut |_| {});
    drop(timer);
    if let (Some(broker), Some(op)) = (&manager.broker, op) {
        broker.cancel_all(op);
        broker.end(op);
    }
    let checked = match result {
        Ok(out) => {
            // "ref: refs/heads/main\tHEAD"
            let text = String::from_utf8_lossy(&out.stdout).into_owned();
            let head = text
                .lines()
                .find_map(|l| l.strip_prefix("ref: refs/heads/").and_then(|r| r.split('\t').next()))
                .map(str::to_owned);
            ConnectionCheck { status: "ok".into(), head, message: None }
        }
        Err(e) => {
            let error = classify(e);
            let status = status_of(error.code, &error.message);
            ConnectionCheck { status: status.into(), head: None, message: Some(redact(&error.message)) }
        }
    };
    json(checked)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failures_are_sorted_into_what_the_user_can_do() {
        assert_eq!(status_of("auth", ""), "auth");
        assert_eq!(status_of("git", "fatal: could not read Username for 'https://h': terminal prompts disabled"), "auth");
        assert_eq!(status_of("git", "fatal: unable to access 'https://h/x/': Could not resolve host: h"), "unreachable");
        assert_eq!(status_of("git", "ssh: connect to host h port 22: Connection refused"), "unreachable");
        assert_eq!(status_of("cancelled", ""), "unreachable");
        assert_eq!(status_of("git", "fatal: repository 'x' not found"), "error");
    }
}
