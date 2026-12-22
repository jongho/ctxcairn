//! This repository's remotes: the list with their addresses, and adding, renaming, changing addresses, and removing.
//!
//! Changing a remote is a change to the repository's settings, not to its commits, so none of it is undone in the app:
//! each is recorded in the operation log as irreversible. Renaming and removing also move or delete the remote's
//! branches (`refs/remotes/<name>/…`), which setting the old values back would not restore.
//!
//! Addresses leave here masked (`redact`). An address may hold a password or token (`https://name:token@host/…`),
//! allowed as git allows it; it never reaches the screen, the log, or an error.

use std::collections::HashMap;

use ctxcairn_write::{Git, redact};
use serde::Deserialize;
use serde_json::Value;

use crate::api::{Api, ApiError, json};
use crate::dto::{RemoteDetail, RemoteDetails, RemoteSetting};
use crate::remote::{Job, classify, finish, network, valid_name};
use crate::session::Session;
use crate::work::{Before, record};

/// Values of the config keys matching `pattern`, in the order git lists them.
fn config_values(git: &Git, pattern: &str) -> Vec<(String, String)> {
    // `-z`: "key\nvalue\0" per entry, so values may hold anything.
    let Ok((Some(0), out)) = git.run_raw(&["config", "-z", "--get-regexp", pattern], None) else { return Vec::new() };
    String::from_utf8_lossy(&out.stdout)
        .split('\0')
        .filter(|e| !e.is_empty())
        .filter_map(|e| e.split_once('\n').map(|(k, v)| (k.to_owned(), v.to_owned())).or_else(|| Some((e.to_owned(), String::new()))))
        .collect()
}

/// The remote named in a `remote.<name>.<key>` or `branch.<name>.<key>` key: everything between the first and last dot.
fn middle<'a>(key: &'a str, prefix: &str, suffix: &str) -> Option<&'a str> {
    key.strip_prefix(prefix)?.strip_suffix(suffix)
}

/// How an address reaches its server: `https`, `http`, `ssh`, `git`, `local` (a path or `file://`), or `other`.
pub(crate) fn protocol(url: &str) -> &'static str {
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("https://") {
        "https"
    } else if lower.starts_with("http://") {
        "http"
    } else if lower.starts_with("ssh://") || lower.starts_with("git+ssh://") || lower.starts_with("ssh+git://") {
        "ssh"
    } else if lower.starts_with("git://") {
        "git"
    } else if lower.starts_with("file://") || url.starts_with('/') || url.starts_with('.') || url.starts_with('\\') || is_drive(url) {
        "local"
    } else if lower.contains("://") {
        "other"
    } else if let Some((host, _)) = url.split_once(':')
        && !host.is_empty()
        && !host.contains('/')
    {
        // scp-like `user@host:path` — a colon before any slash.
        "ssh"
    } else {
        "local"
    }
}

/// `C:\…` or `C:/…`, which would otherwise read as `host:path`.
fn is_drive(url: &str) -> bool {
    let b = url.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/')
}

/// The user info (`name:token`) of a URL address, if it has any.
fn user_info(url: &str) -> Option<&str> {
    let (_, rest) = url.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    authority.rfind('@').map(|at| &authority[..at])
}

/// The scheme and `host:port` (without user info) of a URL address, lowercased.
fn url_origin(url: &str) -> Option<(String, String)> {
    let (scheme, rest) = url.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    if host_port.is_empty() {
        return None;
    }
    Some((scheme.to_ascii_lowercase(), host_port.to_ascii_lowercase()))
}

pub fn remote_list(session: &Session) -> Api<Value> {
    let git = &crate::worktrees::runner(session);
    let names: Vec<String> = git
        .run(&["remote"], None)
        .map_err(classify)?
        .stdout
        .split(|b| *b == b'\n')
        .map(|l| String::from_utf8_lossy(l).trim().to_owned())
        .filter(|l| !l.is_empty())
        .collect();
    let mut urls: HashMap<String, String> = HashMap::new();
    let mut push_urls: HashMap<String, Vec<String>> = HashMap::new();
    let mut settings: HashMap<String, Vec<(String, String)>> = HashMap::new();
    let all = config_values(git, r"^remote\.");
    for (key, value) in all {
        if let Some(name) = middle(&key, "remote.", ".url") {
            // The first is the one git fetches from.
            urls.entry(name.to_owned()).or_insert(value);
        } else if let Some(name) = middle(&key, "remote.", ".pushurl") {
            push_urls.entry(name.to_owned()).or_default().push(value);
        } else if let Some(name) = names.iter().filter(|n| key.starts_with(&format!("remote.{n}."))).max_by_key(|n| n.len()) {
            // The rest (refspecs, tag and prune options, proxy, …), shown as they are, masked.
            let rest = key[format!("remote.{name}.").len()..].to_owned();
            settings.entry(name.clone()).or_default().push((rest, redact(&value)));
        }
    }
    let mut tracking: HashMap<String, Vec<String>> = HashMap::new();
    for (key, value) in config_values(git, r"^branch\..*\.remote$") {
        if let Some(branch) = middle(&key, "branch.", ".remote") {
            tracking.entry(value).or_default().push(branch.to_owned());
        }
    }
    // The remote branches, and the default one each remote's `HEAD` names.
    let refs = git.run(&["for-each-ref", "--format=%(refname)%00%(symref)", "refs/remotes"], None).map_err(classify)?;
    let mut branches: HashMap<&str, u32> = HashMap::new();
    let mut heads: HashMap<&str, String> = HashMap::new();
    let listed = String::from_utf8_lossy(&refs.stdout).into_owned();
    for line in listed.lines() {
        let (full, symref) = line.split_once('\0').unwrap_or((line, ""));
        // The remote's own name may hold `/`: the longest one the ref starts with is it.
        let Some(name) = names.iter().filter(|n| full.starts_with(&format!("refs/remotes/{n}/"))).max_by_key(|n| n.len()) else { continue };
        let rest = &full[format!("refs/remotes/{name}/").len()..];
        if rest == "HEAD" {
            if let Some(target) = symref.strip_prefix(&format!("refs/remotes/{name}/")) {
                heads.insert(name, target.to_owned());
            }
        } else {
            *branches.entry(name).or_default() += 1;
        }
    }
    let remotes = names
        .iter()
        .map(|name| {
            let url = urls.get(name).cloned().unwrap_or_default();
            let pushes = push_urls.get(name).cloned().unwrap_or_default();
            let mut tracked = tracking.get(name).cloned().unwrap_or_default();
            tracked.sort();
            RemoteDetail {
                name: name.clone(),
                url: redact(&url),
                protocol: protocol(&url).to_owned(),
                user_info: user_info(&url).is_some(),
                push_url: pushes.first().map(|p| redact(p)),
                push_protocol: pushes.first().map(|p| protocol(p).to_owned()),
                push_urls: pushes.len() as u32,
                head: heads.get(name.as_str()).cloned(),
                branches: branches.get(name.as_str()).copied().unwrap_or(0),
                tracking: tracked,
                settings: settings.get(name).cloned().unwrap_or_default().into_iter().map(|(key, value)| RemoteSetting { key, value }).collect(),
                all_push_urls: pushes.iter().map(|p| redact(p)).collect(),
            }
        })
        .collect();
    // When anything was last fetched here.
    let fetched_at = git
        .run(&["rev-parse", "--git-path", "FETCH_HEAD"], None)
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .and_then(|p| {
            let path = std::path::Path::new(&p);
            let path = if path.is_absolute() { path.to_path_buf() } else { git.workdir().join(path) };
            std::fs::metadata(path).ok()?.modified().ok()
        })
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64);
    json(RemoteDetails { remotes, fetched_at })
}

/// A remote name git accepts, that can't be read as an option.
fn valid_remote_name(git: &Git, name: &str) -> Api<()> {
    let ok = !name.is_empty()
        && !name.starts_with('-')
        && matches!(git.run_raw(&["check-ref-format", &format!("refs/remotes/{name}/x")], None), Ok((Some(0), _)));
    if ok { Ok(()) } else { Err(ApiError::new("bad-request", format!("not a valid remote name: {name}"))) }
}

/// An address that can't be read as an option and doesn't run a program (`ext::…` and other `<helper>::` forms).
pub(crate) fn valid_url(url: &str) -> Api<()> {
    let helper = url.split_once("::").is_some_and(|(scheme, _)| {
        !scheme.is_empty() && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    });
    if url.is_empty() || url.starts_with('-') || helper || url.chars().any(char::is_control) {
        return Err(ApiError::new("bad-request", format!("not an address git can use: {}", redact(url))));
    }
    Ok(())
}

/// The screen only ever saw the masked address. If what comes back still holds the mask (`***@`), the user changed
/// another part: put the user info it hid back only when scheme and host:port still match.
fn unmask(new: &str, old: Option<&str>) -> Api<String> {
    if !new.contains("***@") {
        return Ok(new.to_owned());
    }
    let Some(old_url) = old else {
        return Err(ApiError::new("bad-request", "the address holds a masked part (***) to replace"));
    };
    let Some(info) = user_info(old_url) else {
        return Err(ApiError::new("bad-request", "the address holds a masked part (***) to replace"));
    };
    match (url_origin(old_url), url_origin(new)) {
        (Some(old_o), Some(new_o)) if old_o == new_o => Ok(new.replacen("***@", &format!("{info}@"), 1)),
        _ => Err(ApiError::new("bad-request", "the address changed server or protocol; enter the credentials again")),
    }
}

/// Runs one settings change: one at a time with remote operations (`Job`) and with other changes here (`writing`),
/// recorded as irreversible.
fn change(session: &Session, kind: &str, summary: &str, run: impl FnOnce(&Git) -> Api<String>) -> Api<Value> {
    let git = &crate::worktrees::runner(session);
    let _job = Job::claim(session)?;
    let _writing = session.writing.lock().unwrap_or_else(|e| e.into_inner());
    let before = Before::take(git);
    let output = run(git)?;
    record(session, kind, &[], before, true, redact(summary));
    finish(session, output)
}

fn configured(git: &Git, key: &str) -> Option<String> {
    match git.run_raw(&["config", "--get", key], None) {
        Ok((Some(0), out)) => Some(String::from_utf8_lossy(&out.stdout).trim_end_matches('\n').to_owned()),
        _ => None,
    }
}

#[derive(Deserialize)]
pub struct AddIn {
    name: String,
    url: String,
}

/// Adds a remote. Fetching from it is a separate step (`fetch` with this remote), so it goes through the sign-in,
/// progress, and cancel path with the new address already known.
pub fn remote_add(session: &Session, input: AddIn) -> Api<Value> {
    let url = input.url.trim();
    let git = &crate::worktrees::runner(session);
    valid_remote_name(git, &input.name)?;
    valid_url(url)?;
    if url.contains("***@") {
        return Err(ApiError::new("bad-request", "the address holds a masked part (***) to replace"));
    }
    change(session, "remote-add", &format!("{} {url}", input.name), |git| {
        let out = git.run(&["remote", "add", "--", &input.name, url], None).map_err(classify)?;
        Ok(out.stderr)
    })
}

#[derive(Deserialize)]
pub struct RenameIn {
    name: String,
    to: String,
}

/// Renames a remote. Its branches and the branches tracking it follow.
pub fn remote_rename(session: &Session, input: RenameIn) -> Api<Value> {
    let git = &crate::worktrees::runner(session);
    valid_remote_name(git, &input.to)?;
    if input.name.starts_with('-') {
        return Err(ApiError::new("bad-request", format!("not a remote name: {}", input.name)));
    }
    change(session, "remote-rename", &format!("{} → {}", input.name, input.to), |git| {
        let out = git.run(&["remote", "rename", "--", &input.name, &input.to], None).map_err(classify)?;
        Ok(out.stderr)
    })
}

#[derive(Deserialize)]
pub struct SetUrlIn {
    name: String,
    /// Empty with `push`: push to the fetch address again (the separate push address goes).
    url: String,
    /// The push address rather than the fetch address.
    #[serde(default)]
    push: bool,
}

/// Changes a remote's fetch address, or sets or clears its separate push address.
pub fn remote_set_url(session: &Session, input: SetUrlIn) -> Api<Value> {
    if input.name.starts_with('-') || input.name.is_empty() {
        return Err(ApiError::new("bad-request", format!("not a remote name: {}", input.name)));
    }
    let url = input.url.trim();
    let key = format!("remote.{}.{}", input.name, if input.push { "pushurl" } else { "url" });
    if input.push && url.is_empty() {
        return change(session, "remote-set-url", &format!("{} push -", input.name), |git| {
            match git.run_raw(&["config", "--unset-all", &key], None) {
                // 5: there was none to unset.
                Ok((Some(0 | 5), _)) => Ok(String::new()),
                Ok(_) | Err(_) => Err(ApiError::new("git", format!("could not clear the push address of {}", input.name))),
            }
        });
    }
    valid_url(url)?;
    change(session, "remote-set-url", &format!("{}{} {url}", input.name, if input.push { " push" } else { "" }), |git| {
        if configured(git, &format!("remote.{}.url", input.name)).is_none() {
            return Err(ApiError::new("not-found", format!("no such remote: {}", input.name)));
        }
        let url = unmask(url, configured(git, &key).as_deref())?;
        let mut args = vec!["remote", "set-url"];
        if input.push {
            // Replaces every push address with this one, or adds it when there is none.
            let had = configured(git, &key).is_some();
            if had {
                git.run(&["config", "--unset-all", &key], None).map_err(classify)?;
            }
            args.push("--add");
            args.push("--push");
        }
        args.extend(["--", &input.name, &url]);
        let out = git.run(&args, None).map_err(classify)?;
        Ok(out.stderr)
    })
}

#[derive(Deserialize)]
pub struct NameIn {
    name: String,
}

/// Removes a remote, with its branches here. Local branches tracking it stop tracking anything.
pub fn remote_remove(session: &Session, input: NameIn) -> Api<Value> {
    if input.name.starts_with('-') || input.name.is_empty() {
        return Err(ApiError::new("bad-request", format!("not a remote name: {}", input.name)));
    }
    change(session, "remote-remove", &input.name, |git| {
        let out = git.run(&["remote", "remove", "--", &input.name], None).map_err(classify)?;
        Ok(out.stderr)
    })
}

/// Points the remote's default branch (`<name>/HEAD`) at the one the server names now. Asks the server.
pub fn remote_set_head(session: &Session, input: NameIn) -> Api<Value> {
    if input.name.starts_with('-') || input.name.is_empty() {
        return Err(ApiError::new("bad-request", format!("not a remote name: {}", input.name)));
    }
    network(session, "remote-set-head", &["remote", "set-head", &input.name, "--auto"], false, false)
}

#[derive(Deserialize)]
pub struct UpstreamIn {
    branch: String,
    /// A remote branch (`origin/main`), or none to stop tracking.
    upstream: Option<String>,
}

/// Sets or clears the remote branch a local branch tracks.
pub fn branch_set_upstream(session: &Session, input: UpstreamIn) -> Api<Value> {
    let git = &crate::worktrees::runner(session);
    valid_name(git, &input.branch)?;
    if input.upstream.as_deref().is_some_and(|u| u.is_empty() || u.starts_with('-')) {
        return Err(ApiError::new("bad-request", "not a remote branch"));
    }
    let summary = format!("{} → {}", input.branch, input.upstream.as_deref().unwrap_or("-"));
    change(session, "branch-upstream", &summary, |git| {
        let set;
        let args: Vec<&str> = match &input.upstream {
            Some(up) => {
                set = format!("--set-upstream-to=refs/remotes/{up}");
                vec!["branch", &set, &input.branch]
            }
            None => vec!["branch", "--unset-upstream", &input.branch],
        };
        let out = git.run(&args, None).map_err(classify)?;
        Ok(out.stderr)
    })
}

#[derive(Deserialize)]
pub struct RemoteRefIn {
    remote: String,
    /// A branch or tag name, without `refs/…`.
    name: String,
    #[serde(default)]
    tag: bool,
}

fn full_ref(git: &Git, input: &RemoteRefIn) -> Api<String> {
    if input.remote.is_empty() || input.remote.starts_with('-') {
        return Err(ApiError::new("bad-request", format!("not a remote name: {}", input.remote)));
    }
    let full = format!("refs/{}/{}", if input.tag { "tags" } else { "heads" }, input.name);
    match git.run_raw(&["check-ref-format", &full], None) {
        Ok((Some(0), _)) if !input.name.starts_with('-') => Ok(full),
        _ => Err(ApiError::new("bad-request", format!("not a valid name: {}", input.name))),
    }
}

/// Deletes a branch or tag on the remote. **This cannot be undone** from here.
pub fn remote_ref_delete(session: &Session, input: RemoteRefIn) -> Api<Value> {
    let full = full_ref(&crate::worktrees::runner(session), &input)?;
    network(session, "push-delete", &["push", "--progress", &input.remote, "--delete", &full], true, false)
}

#[derive(Deserialize)]
pub struct PushToIn {
    #[serde(flatten)]
    target: RemoteRefIn,
    /// For a branch: track the remote branch too (`-u`).
    #[serde(default)]
    upstream: bool,
}

/// Pushes one branch or tag to the remote named. **This cannot be undone** — recorded as such.
pub fn push_to(session: &Session, input: PushToIn) -> Api<Value> {
    let full = full_ref(&crate::worktrees::runner(session), &input.target)?;
    let spec = format!("{full}:{full}");
    let mut args = vec!["push", "--progress"];
    if input.upstream && !input.target.tag {
        args.push("-u");
    }
    args.extend([input.target.remote.as_str(), spec.as_str()]);
    network(session, "push", &args, true, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_sorted_by_how_they_reach_the_server() {
        assert_eq!(protocol("https://github.com/a/b.git"), "https");
        assert_eq!(protocol("HTTP://h/x"), "http");
        assert_eq!(protocol("ssh://git@h:22/x"), "ssh");
        assert_eq!(protocol("git@github.com:a/b.git"), "ssh");
        assert_eq!(protocol("myalias:repo.git"), "ssh");
        assert_eq!(protocol("git://h/x"), "git");
        assert_eq!(protocol("/srv/git/x.git"), "local");
        assert_eq!(protocol("../x.git"), "local");
        assert_eq!(protocol("C:\\repos\\x"), "local");
        assert_eq!(protocol("file:///srv/x"), "local");
    }

    #[test]
    fn programs_and_options_are_not_addresses() {
        assert!(valid_url("ext::sh -c touch% /tmp/x").is_err());
        assert!(valid_url("fd::3").is_err());
        assert!(valid_url("--upload-pack=x").is_err());
        assert!(valid_url("").is_err());
        assert!(valid_url("https://h/x\nmore").is_err());
        assert!(valid_url("https://h/x.git").is_ok());
        assert!(valid_url("git@h:x.git").is_ok());
        assert!(valid_url("/srv/x.git").is_ok());
    }

    #[test]
    fn a_masked_address_keeps_the_user_info_it_hid() {
        let old = Some("https://me:tok@h/old.git");
        assert_eq!(unmask("https://***@h/new.git", old).unwrap(), "https://me:tok@h/new.git");
        assert_eq!(unmask("https://***@H/new.git", old).unwrap(), "https://me:tok@H/new.git");
        assert_eq!(unmask("https://h/new.git", old).unwrap(), "https://h/new.git");
        assert!(unmask("https://***@h/new.git", Some("https://h/old.git")).is_err());
        assert!(unmask("https://***@evil.example/new.git", old).is_err());
        assert!(unmask("http://***@h/new.git", old).is_err());
        assert!(unmask("https://***@h:8443/new.git", old).is_err());
        assert_eq!(user_info("https://me:tok@h:8443/x"), Some("me:tok"));
        assert_eq!(user_info("https://h/x@y"), None);
    }
}
