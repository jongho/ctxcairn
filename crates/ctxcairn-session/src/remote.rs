//! Branches and remotes — create, switch, delete, rename; fetch, pull, push.
//!
//! All done with the git CLI. Commands talking to remotes can take long, so they report progress
//! and can be cancelled midway. The app doesn't handle credentials — the user's credential helper and
//! ssh-agent are used as they are.

use ctxcairn_write::{Cancel, Git, GitError, redact, status};
use serde::Deserialize;
use serde_json::Value;

use crate::api::{Api, ApiError, json};
use crate::dto::{AutoPullResult, BranchInfo, BranchList, EventDto, OpResult, RemoteInfo};
use crate::session::Session;
use crate::work::{Before, Extra, read_status, record, record_with, runner};

/// git couldn't take a lock file because another git command holds it.
pub(crate) fn lock_held(output: &str) -> bool {
    output.contains(".lock': File exists") || (output.contains("Unable to create '") && output.contains(".lock'"))
}

/// git refused the repository because its folder belongs to someone else — usual for a WSL folder opened from Windows
/// or a network share. git lifts that only for folders listed in `safe.directory`, a choice left to the user.
pub(crate) fn unsafe_repository(output: &str) -> bool {
    output.contains("detected dubious ownership")
}

/// The command git suggests for trusting the folder, as git wrote it.
pub(crate) fn safe_directory_command(output: &str) -> Option<String> {
    output.lines().map(str::trim).find(|line| line.starts_with("git config") && line.contains("safe.directory")).map(str::to_owned)
}

/// Classifies git failures by kind. The UI attaches friendly wording per kind and still shows git's original text.
pub(crate) fn classify(error: GitError) -> ApiError {
    let text = error.to_string();
    let code = match &error {
        GitError::Cancelled => "cancelled",
        GitError::Failed { output, .. } => {
            let has = |needle: &str| output.contains(needle);
            if unsafe_repository(output) {
                // Checked first: git says nothing else, and nothing else works until the folder is trusted.
                "unsafe-repository"
            } else if has("would be overwritten by checkout")
                || has("would be overwritten by merge")
                // What `reset --keep` says when it backs off (used by undo).
                || has("not uptodate. Cannot merge")
                || has("Could not reset index file")
                // What `git worktree remove` says when the worktree has changes.
                || has("contains modified or untracked files")
            {
                // Working changes collide with the switch or pull. git backs off without changing anything.
                "local-changes"
            } else if has("already used by worktree at")
                || has("is already checked out at")
                || has("used by worktree at")
                || has("checked out at '")
            {
                // The branch is checked out in another worktree, so git won't switch to or delete it here.
                "branch-in-worktree"
            } else if lock_held(output) {
                // Another git command (perhaps another worktree's) holds a lock in the shared git folder.
                "lock-held"
            } else if has("divergent branches") || has("Not possible to fast-forward") {
                // My commits and the remote's have diverged and no reconcile method is configured. The UI asks which.
                "pull-diverged"
            } else if has("[rejected]") || has("non-fast-forward") || has("fetch first") {
                "push-rejected"
            } else if has("Authentication failed")
                || has("could not read Username")
                || has("could not read Password")
                || has("terminal prompts disabled")
                || has("Permission denied (publickey")
            {
                "auth"
            } else {
                "git"
            }
        }
        GitError::Spawn(_) => "git",
    };
    ApiError::new(code, text)
}

/// Branches and remotes. Works on a bare repository too: worktrees are made from its branches.
pub fn branch_list(session: &Session) -> Api<BranchList> {
    let git = &crate::worktrees::runner(session);
    // A bare repository's HEAD names a branch that no worktree has checked out, so none is current.
    let bare = session.git.is_none();
    // Read in one go — git is not called per branch.
    let format = "--format=%(refname)%00%(refname:short)%00%(upstream:short)%00%(upstream:track)%00%(HEAD)";
    let out = git.run(&["for-each-ref", format, "refs/heads"], None).map_err(classify)?;
    // Read from files rather than with `%(worktreepath)`, which older git versions don't know.
    let elsewhere: Vec<(String, String)> = ctxcairn_graph::worktrees::list(&session.repo.to_thread_local())
        .into_iter()
        .filter(|w| !w.current)
        .filter_map(|w| Some((w.holds()?.to_owned(), w.path.display().to_string())))
        .collect();
    let branches = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let mut fields = line.split('\0');
            let (full, name, upstream, track, head) =
                (fields.next()?, fields.next()?, fields.next()?, fields.next()?, fields.next()?);
            // "[ahead 2, behind 1]" · "[gone]" · ""
            let number = |word: &str| {
                track.split(word).nth(1).and_then(|rest| {
                    rest.trim_start().split(|c: char| !c.is_ascii_digit()).next().and_then(|n| n.parse().ok())
                })
            };
            Some(BranchInfo {
                full_name: full.to_owned(),
                name: name.to_owned(),
                upstream: (!upstream.is_empty()).then(|| upstream.to_owned()),
                ahead: number("ahead").unwrap_or(0),
                behind: number("behind").unwrap_or(0),
                gone: track.contains("gone"),
                current: head == "*" && !bare,
                worktree: elsewhere.iter().find(|(name, _)| name == full).map(|(_, path)| path.clone()),
            })
        })
        .collect();
    let out = git.run(&["remote"], None).map_err(classify)?;
    let remotes = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|name| {
            let url = git
                .run(&["remote", "get-url", "--", name], None)
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
                .unwrap_or_default();
            RemoteInfo { name: name.to_owned(), url: redact(&url) }
        })
        .collect();
    Ok(BranchList { branches, remotes })
}

/// Collects the result after changing the repository. The graph is swapped right here too.
pub(crate) fn finish(session: &Session, output: String) -> Api<Value> {
    json(op_result(session, output)?)
}

fn op_result(session: &Session, output: String) -> Api<OpResult> {
    let _ = session.refresh_if_changed();
    Ok(OpResult {
        status: read_status(session)?.1,
        branches: branch_list(session)?,
        generation: session.snapshot().generation,
        output: redact(output.trim()),
    })
}

/// The commit a local branch points to. `None` if there is no such branch.
pub(crate) fn tip_of(git: &Git, name: &str) -> Option<String> {
    match git.run_raw(&["rev-parse", "--verify", "-q", &format!("refs/heads/{name}^{{commit}}")], None) {
        Ok((Some(0), out)) => Some(String::from_utf8_lossy(&out.stdout).trim().to_owned()),
        _ => None,
    }
}

/// Asks git whether this is a valid branch name. Names starting with `-` (read as options) are caught here too, and
/// two that git takes but nobody means: `@` (git reads it as `HEAD` everywhere else) and a name starting with `refs/`
/// (it would become `refs/heads/refs/…`).
pub(crate) fn valid_name(git: &Git, name: &str) -> Api<()> {
    let odd = name.starts_with('-') || name == "@" || name.starts_with("refs/");
    match git.run_raw(&["check-ref-format", "--branch", name], None) {
        Ok((Some(0), _)) if !odd => Ok(()),
        _ => Err(ApiError::new("bad-request", format!("not a valid branch name: {name}"))),
    }
}

#[derive(Deserialize)]
pub struct CreateIn {
    name: String,
    /// Commit to start from. Current HEAD if absent.
    at: Option<String>,
    /// Switch to it right after creating.
    #[serde(default)]
    switch: bool,
}

pub fn branch_create(session: &Session, input: CreateIn) -> Api<Value> {
    let git = runner(session)?;
    valid_name(git, &input.name)?;
    let _writing = session.writing.lock().unwrap_or_else(|e| e.into_inner());
    let before = Before::take(git);
    let mut args = if input.switch { vec!["switch", "-c", &input.name] } else { vec!["branch", &input.name] };
    if let Some(at) = &input.at {
        // A commit, never an option: `-D` or `--discard-changes` here would be taken as one.
        if at.starts_with('-') {
            return Err(ApiError::new("bad-request", format!("not a commit: {at}")));
        }
        args.push(at);
    }
    let out = git.run(&args, None).map_err(classify)?;
    // Record the commit it now points to, so undo can check it is "still as created".
    let extra = Extra { branch: Some(input.name.clone()), tip: tip_of(git, &input.name), switched: input.switch, ..Default::default() };
    record_with(session, "branch-create", &[], before, false, input.name.clone(), extra);
    finish(session, out.stderr)
}

#[derive(Deserialize)]
pub struct NameIn {
    name: String,
}

/// Switches to a branch. Given a remote branch like `origin/x`, goes to a local branch tracking it.
/// Working changes are carried along. If they collide with the target branch, git refuses and nothing changes.
pub fn branch_switch(session: &Session, input: NameIn) -> Api<Value> {
    let git = runner(session)?;
    if input.name.starts_with('-') {
        return Err(ApiError::new("bad-request", format!("not a branch name: {}", input.name)));
    }
    let _writing = session.writing.lock().unwrap_or_else(|e| e.into_inner());
    let before = Before::take(git);
    let is_local = git.run_raw(&["show-ref", "--verify", "-q", &format!("refs/heads/{}", input.name)], None)
        .is_ok_and(|(code, _)| code == Some(0));
    let is_remote = git.run_raw(&["show-ref", "--verify", "-q", &format!("refs/remotes/{}", input.name)], None)
        .is_ok_and(|(code, _)| code == Some(0));
    let out = if is_local {
        git.run(&["switch", &input.name], None)
    } else if is_remote {
        // If a local branch with the same name already exists, go there. Otherwise create a tracking branch.
        // The remote's own name may hold `/` (`team/origin`): the longest remote the name starts with is it.
        let remotes = git.run(&["remote"], None).map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
        let remote = remotes.lines().filter(|r| input.name.starts_with(&format!("{r}/"))).max_by_key(|r| r.len());
        let local = match remote {
            Some(r) => &input.name[r.len() + 1..],
            None => input.name.split_once('/').map_or(input.name.as_str(), |(_, rest)| rest),
        };
        let exists = git.run_raw(&["show-ref", "--verify", "-q", &format!("refs/heads/{local}")], None)
            .is_ok_and(|(code, _)| code == Some(0));
        if exists { git.run(&["switch", local], None) } else { git.run(&["switch", "--track", &input.name], None) }
    } else {
        return Err(ApiError::new("not-found", format!("no such branch: {}", input.name)));
    }
    .map_err(classify)?;
    record(session, "branch-switch", &[], before, false, input.name.clone());
    finish(session, out.stderr)
}

#[derive(Deserialize)]
pub struct DeleteIn {
    name: String,
    /// Delete even if not merged. Commits only on that branch become hard to find.
    #[serde(default)]
    force: bool,
}

pub fn branch_delete(session: &Session, input: DeleteIn) -> Api<Value> {
    let git = runner(session)?;
    valid_name(git, &input.name)?;
    let _writing = session.writing.lock().unwrap_or_else(|e| e.into_inner());
    let before = Before::take(git);
    // Record the commit it pointed to in the operation log so it can be restored.
    let tip = git
        .run(&["rev-parse", &format!("refs/heads/{}", input.name)], None)
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_default();
    let out = git.run(&["branch", if input.force { "-D" } else { "-d" }, &input.name], None).map_err(classify)?;
    let extra = Extra { branch: Some(input.name.clone()), tip: Some(tip.clone()).filter(|t| !t.is_empty()), ..Default::default() };
    record_with(session, "branch-delete", &[], before, false, format!("{} (was {tip})", input.name), extra);
    finish(session, out.stderr)
}

#[derive(Deserialize)]
pub struct RenameIn {
    name: String,
    to: String,
}

pub fn branch_rename(session: &Session, input: RenameIn) -> Api<Value> {
    let git = runner(session)?;
    valid_name(git, &input.name)?;
    valid_name(git, &input.to)?;
    let _writing = session.writing.lock().unwrap_or_else(|e| e.into_inner());
    let before = Before::take(git);
    let out = git.run(&["branch", "-m", &input.name, &input.to], None).map_err(classify)?;
    let extra = Extra { branch: Some(input.name.clone()), branch_to: Some(input.to.clone()), ..Default::default() };
    record_with(session, "branch-rename", &[], before, false, format!("{} → {}", input.name, input.to), extra);
    finish(session, out.stderr)
}

/// Extracts the stage and percentage from "Receiving objects:  45% (450/1000), 1.2 MiB".
pub(crate) fn parse_progress(line: &str) -> Option<(String, Option<u8>)> {
    let line = line.strip_prefix("remote: ").unwrap_or(line);
    let (phase, rest) = line.split_once(':')?;
    let percent = rest.split('%').next().and_then(|p| p.trim().parse::<u8>().ok()).filter(|p| *p <= 100);
    // A line without a percentage is plain text, not progress (error messages, etc.).
    percent.map(|p| (phase.trim().to_owned(), Some(p)))
}

/// Runs a command that talks to a remote. Only one runs at a time per repository.
/// Holds the repository's one remote-operation slot until dropped, so the slot is freed on every way out.
pub(crate) struct Job<'a> {
    session: &'a Session,
    pub(crate) cancel: Cancel,
}

impl<'a> Job<'a> {
    pub(crate) fn claim(session: &'a Session) -> Api<Self> {
        let mut job = session.job.lock().unwrap_or_else(|e| e.into_inner());
        if job.is_some() {
            return Err(ApiError::new("busy", "a remote operation is already running in this repository"));
        }
        let cancel = Cancel::default();
        *job = Some(cancel.clone());
        Ok(Self { session, cancel })
    }
}

impl Drop for Job<'_> {
    fn drop(&mut self) {
        *self.session.job.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

/// Fetch and push URLs of this repository's remotes, as git uses them (`insteadOf` applied): the hosts a remote
/// operation here may be given remembered answers for.
fn remote_urls(git: &Git) -> Vec<String> {
    let Ok(out) = git.run(&["remote", "-v"], None) else { return Vec::new() };
    // "<name>\t<url> (fetch)"
    let mut urls: Vec<String> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.split('\t').nth(1))
        .map(|rest| rest.rsplit_once(' ').map_or(rest, |(url, _)| url).to_owned())
        .collect();
    urls.sort();
    urls.dedup();
    urls
}

/// `held`: the caller holds `session.writing`. Otherwise it is taken here only around reading and recording the
/// index (`git write-tree` writes the index, so it would race staging for `index.lock`), not while the network is
/// waited on — a fetch must not keep staging waiting.
pub(crate) fn network(session: &Session, kind: &str, args: &[&str], irreversible: bool, held: bool) -> Api<Value> {
    let git = runner(session)?;
    let job = Job::claim(session)?;
    let cancel = job.cancel.clone();
    let writing = || (!held).then(|| session.writing.lock().unwrap_or_else(|e| e.into_inner()));
    let before = {
        let _writing = writing();
        Before::take(git)
    };
    // A submodule's remote isn't one of this repository's, so its questions are answered as before.
    let op = session.broker.as_ref().map(|broker| if kind == "submodule-update" { broker.begin() } else { broker.begin_for(&remote_urls(git)) });
    let tied;
    let git = match op {
        Some(op) => {
            let (key, value) = ctxcairn_write::askpass::Broker::op_env(op);
            tied = git.clone().with_envs(session.helper_envs.clone()).with_env(key, value);
            &tied
        }
        None => git,
    };
    let mut last: Option<(String, Option<u8>)> = None;
    let result = git.run_streaming(args, &cancel, &mut |line| {
        if let Some(progress) = parse_progress(line) {
            // Don't resend the same value. git prints the same percentage many times.
            if last.as_ref() != Some(&progress) {
                session.notify(EventDto::JobProgress { session: session.id, phase: progress.0.clone(), percent: progress.1 });
                last = Some(progress);
            }
        }
    });
    drop(job);
    // Ends this operation's questions and its record of what it used, whatever happens below.
    struct End<'a>(Option<(&'a ctxcairn_write::askpass::Broker, ctxcairn_write::askpass::Op)>);
    impl Drop for End<'_> {
        fn drop(&mut self) {
            if let Some((broker, op)) = self.0 {
                broker.end(op);
            }
        }
    }
    let _end = End(session.broker.as_ref().zip(op));
    if let (Some(broker), Some(op)) = (&session.broker, op) {
        // If the operation ended while the dialog is still open (cancelled), close it.
        broker.cancel_all(op);
    }
    let result = match result {
        // A pull that stopped on conflicts has merged (or is rebasing): the same state a merge leaves, recorded the
        // same way — partial, so "abort" is the undo — and the screens are refreshed to show the conflicts.
        // Only when a merge or rebase is in fact under way: the word alone can come from elsewhere (a hook's output).
        Err(e) if kind == "pull" && crate::merge::stopped_on_conflict(&e) && crate::merge::repo_state(session).kind != "none" => {
            {
                let _writing = writing();
                record_with(session, kind, &[], before, false, redact(&args.join(" ")), Extra { partial: true, ..Default::default() });
            }
            return finish(session, e.to_string());
        }
        other => other,
    };
    let out = result.map_err(|e| {
        let error = classify(e);
        // If a remembered answer was rejected, it was wrong. Forget it so we ask again next time.
        if error.code == "auth"
            && let (Some(broker), Some(op)) = (&session.broker, op)
        {
            broker.forget_used(op);
        }
        error
    })?;
    {
        let _writing = writing();
        record(session, kind, &[], before, irreversible, redact(&args.join(" ")));
    }
    // Drop the progress lines and return only the summary git left.
    let summary: Vec<&str> = out.stderr.lines().filter(|l| parse_progress(l).is_none()).collect();
    finish(session, summary.join("\n"))
}

#[derive(Deserialize)]
pub struct SubmoduleIn {
    /// Relative to the top.
    path: String,
}

/// Checks out a submodule recorded here but not checked out: `git submodule update --init` for that one alone, not
/// the submodules inside it. Asks for sign-in and can be cancelled as a fetch can.
pub fn submodule_update(session: &Session, input: SubmoduleIn) -> Api<Value> {
    use crate::nested::NestedKind;
    let rel = input.path.trim_matches('/');
    let found = crate::nested::list(&session.workdir()?).into_iter().find(|n| n.path == rel);
    match found {
        Some(n) if n.kind == NestedKind::SubmoduleMissing && n.registered => {}
        Some(n) if n.kind == NestedKind::SubmoduleMissing => {
            return Err(ApiError::new("submodule-unregistered", format!("{rel} isn't in .gitmodules, so git doesn't know where to get it")));
        }
        _ => return Err(ApiError::new("bad-request", format!("{rel} isn't a submodule waiting to be checked out"))),
    }
    let _writing = session.writing.lock().unwrap_or_else(|e| e.into_inner());
    let result = network(session, "submodule-update", &["--literal-pathspecs", "submodule", "update", "--init", "--progress", "--", rel], false, true);
    session.nested.clear();
    result
}

#[derive(Deserialize)]
pub struct FetchIn {
    /// Fetch from all remotes if absent.
    remote: Option<String>,
    /// Delete branches here that are gone from the remote.
    #[serde(default)]
    prune: bool,
}

pub fn fetch(session: &Session, input: FetchIn) -> Api<Value> {
    let mut args = vec!["fetch", "--progress"];
    if input.prune {
        args.push("--prune");
    }
    match &input.remote {
        Some(remote) if !remote.starts_with('-') => args.push(remote),
        Some(remote) => return Err(ApiError::new("bad-request", format!("not a remote name: {remote}"))),
        None => args.push("--all"),
    }
    network(session, "fetch", &args, false, false)
}

#[derive(Deserialize)]
pub struct PullIn {
    /// `merge` · `rebase`. Follows the user's git config if absent.
    mode: Option<String>,
}

/// Fetches from the current branch's upstream and integrates.
///
/// The integration method follows the user's git config. With no config and diverged branches, git
/// refuses (`pull-diverged`). The UI then asks for the method and calls again with `mode`.
pub fn pull(session: &Session, input: PullIn) -> Api<Value> {
    let _writing = session.writing.lock().unwrap_or_else(|e| e.into_inner());
    let mut args = vec!["pull", "--progress"];
    match input.mode.as_deref() {
        Some("merge") => args.push("--no-rebase"),
        Some("rebase") => args.push("--rebase"),
        Some(other) => return Err(ApiError::new("bad-request", format!("unknown mode: {other}"))),
        None => {}
    }
    network(session, "pull", &args, false, true)
}

#[derive(Deserialize)]
pub struct AutoPullIn {
    #[serde(default)]
    prepare: bool,
    /// The branch and upstream fetched before the UI sampled the latest unsaved edits.
    fetched: Option<(String, String)>,
    /// Files with unsaved edits in the app. Incoming changes to any of them hold the pull back, as working changes do.
    #[serde(default)]
    unsaved: Vec<String>,
}

/// How many overlapping files are reported. Enough to say which; the rest are counted by the caller if it matters.
const OVERLAP_LIMIT: usize = 50;

/// Auto Pull: fetches the current branch's upstream without asking for passwords, then fast-forwards when that is safe.
///
/// Whatever needs a decision is left to the user, with nothing changed and `held` saying why: a detached HEAD, a branch
/// with no upstream, a merge or rebase in progress, branches that have diverged, or incoming changes to files that are
/// changed here too. Only a remembered password is used; if git needs one that isn't remembered, it fails as `auth`.
/// The fetch itself isn't recorded — a round every minute would bury the operation log. A fast-forward is recorded as
/// `pull`, so it can be undone like a manual pull.
pub fn auto_pull(session: &Session, input: AutoPullIn) -> Api<Value> {
    let git = runner(session)?;
    let job = Job::claim(session)?;
    let (now, work) = read_status(session)?;
    let reason = if work.state.kind != "none" {
        Some("in-progress")
    } else if now.branch.is_none() {
        Some("detached")
    } else if now.upstream.is_none() {
        Some("no-upstream")
    } else {
        None
    };
    if let Some(reason) = reason {
        return held(session, reason, Vec::new());
    }
    let branch = now.branch.as_deref().unwrap_or_default();
    let remote = git
        .run(&["config", "--get", &format!("branch.{branch}.remote")], None)
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_default();
    let identity = (branch.to_owned(), now.upstream.clone().unwrap_or_default());
    if let Some(expected) = input.fetched {
        if expected != identity {
            return held(session, "in-progress", Vec::new());
        }
    } else if !remote.is_empty() && remote != "." {
        if remote.starts_with('-') {
            return Err(ApiError::new("bad-request", format!("not a remote name: {remote}")));
        }
        let (key, value) = ctxcairn_write::askpass::Broker::quiet_env();
        let mut quiet = git.clone().with_envs(session.helper_envs.clone()).with_env(key, value);
        let op = session.broker.as_ref().map(|broker| broker.begin_for(&remote_urls(git)));
        if let Some(op) = op {
            let (key, value) = ctxcairn_write::askpass::Broker::op_env(op);
            quiet = quiet.with_env(key, value);
        }
        let fetched = quiet.run_streaming(&["fetch", "--quiet", &remote], &job.cancel, &mut |_| {}).map_err(|e| {
            let error = classify(e);
            if error.code == "auth"
                && let (Some(broker), Some(op)) = (&session.broker, op)
            {
                broker.forget_used(op);
            }
            error
        });
        if let (Some(broker), Some(op)) = (&session.broker, op) {
            broker.end(op);
        }
        fetched?;
    }

    if input.prepare {
        return json(identity);
    }
    // From here to the fast-forward nothing else may write: the checks below hold only while nobody switches branches,
    // starts a merge, or commits in between. The fetch ran unlocked — it doesn't touch the branch or the files.
    let _writing = session.writing.lock().unwrap_or_else(|e| e.into_inner());
    let now = status::read(git).map_err(classify)?;
    if now.branch.as_deref() != Some(branch) || now.upstream.as_ref() != Some(&identity.1) {
        return held(session, if now.branch.is_none() { "detached" } else { "in-progress" }, Vec::new());
    }
    if crate::merge::repo_state(session).kind != "none" {
        return held(session, "in-progress", Vec::new());
    }
    if now.behind == 0 {
        return json(AutoPullResult { received: 0, held: None, files: Vec::new(), result: op_result(session, String::new())? });
    }
    if now.ahead > 0 {
        return held(session, "diverged", Vec::new());
    }
    // Files the fast-forward would change. `--no-renames` lists both sides of a rename.
    let out = git.run(&["diff", "--name-only", "-z", "--no-renames", "HEAD", "@{upstream}"], None).map_err(classify)?;
    let incoming: std::collections::HashSet<&str> =
        out.stdout.split(|b| *b == 0).filter(|p| !p.is_empty()).filter_map(|p| std::str::from_utf8(p).ok()).collect();
    let local = now
        .staged
        .iter()
        .chain(&now.unstaged)
        .chain(&now.untracked)
        .chain(&now.conflicted)
        .flat_map(|e| std::iter::once(e.path.as_str()).chain(e.old_path.as_deref()))
        .chain(input.unsaved.iter().map(String::as_str));
    let mut overlap: Vec<String> = local.filter(|p| incoming.contains(p)).map(str::to_owned).collect();
    overlap.sort();
    overlap.dedup();
    if !overlap.is_empty() {
        overlap.truncate(OVERLAP_LIMIT);
        return held(session, "overlap", overlap);
    }

    let before = Before::take(git);
    let out = git.run(&["merge", "--ff-only", "--no-stat", "@{upstream}"], None).map_err(classify)?;
    drop(job);
    record(session, "pull", &[], before, false, "merge --ff-only @{upstream} (Auto Pull)".to_owned());
    json(AutoPullResult { received: now.behind, held: None, files: Vec::new(), result: op_result(session, String::from_utf8_lossy(&out.stdout).into_owned())? })
}

fn held(session: &Session, reason: &str, files: Vec<String>) -> Api<Value> {
    json(AutoPullResult { received: 0, held: Some(reason.to_owned()), files, result: op_result(session, String::new())? })
}

#[derive(Deserialize)]
pub struct PushIn {
    /// Which remote to push a first-time branch to. If absent: the only remote if there's one, else `origin`.
    remote: Option<String>,
}

/// Pushes the current branch. **This cannot be undone** — recorded as such in the operation log.
pub fn push(session: &Session, input: PushIn) -> Api<Value> {
    let git = runner(session)?;
    let now = status::read(git).map_err(classify)?;
    let branch = now.branch.ok_or_else(|| ApiError::new("bad-request", "not on a branch (detached HEAD); cannot push"))?;
    if now.upstream.is_some() {
        return network(session, "push", &["push", "--progress"], true, false);
    }
    // First push of this branch. Set the upstream remote branch at the same time.
    let remotes = branch_list(session)?.remotes;
    let remote = match input.remote {
        Some(name) if remotes.iter().any(|r| r.name == name) => name,
        Some(name) => return Err(ApiError::new("bad-request", format!("no such remote: {name}"))),
        None if remotes.len() == 1 => remotes[0].name.clone(),
        None if remotes.iter().any(|r| r.name == "origin") => "origin".to_owned(),
        None => return Err(ApiError::new("bad-request", "a remote to push to must be given")),
    };
    network(session, "push", &["push", "--progress", "-u", &remote, &branch], true, false)
}

pub fn cancel_job(session: &Session) -> Api<Value> {
    let job = session.job.lock().unwrap_or_else(|e| e.into_inner()).clone();
    match job {
        Some(cancel) => {
            cancel.cancel();
            Ok(Value::Bool(true))
        }
        None => Ok(Value::Bool(false)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_lines_give_phase_and_percent() {
        assert_eq!(parse_progress("Receiving objects:  45% (450/1000), 1.2 MiB | 800 KiB/s"), Some(("Receiving objects".to_owned(), Some(45))));
        assert_eq!(parse_progress("remote: Counting objects: 100% (10/10), done."), Some(("Counting objects".to_owned(), Some(100))));
        assert_eq!(parse_progress("fatal: unable to access 'https://x/': refused"), None);
        assert_eq!(parse_progress("From /tmp/remote"), None);
    }

    #[test]
    fn failures_are_sorted_into_kinds() {
        let failed = |output: &str| GitError::Failed { args: "push".into(), code: Some(1), output: output.into() };
        assert_eq!(classify(failed(" ! [rejected]        main -> main (fetch first)")).code, "push-rejected");
        assert_eq!(classify(failed("fatal: Authentication failed for 'https://h/x.git/'")).code, "auth");
        assert_eq!(classify(failed("fatal: could not read Username for 'https://h': terminal prompts disabled")).code, "auth");
        assert_eq!(classify(failed("git@h: Permission denied (publickey).")).code, "auth");
        assert_eq!(classify(failed("hint: You have divergent branches and need to specify how to reconcile them.")).code, "pull-diverged");
        assert_eq!(classify(failed("error: Your local changes to the following files would be overwritten by checkout:")).code, "local-changes");
        assert_eq!(classify(failed("fatal: 'topic' is already used by worktree at '/tmp/wt'")).code, "branch-in-worktree");
        assert_eq!(classify(failed("fatal: 'topic' is already checked out at '/tmp/wt'")).code, "branch-in-worktree");
        assert_eq!(classify(failed("error: cannot delete branch 'topic' used by worktree at '/tmp/wt'")).code, "branch-in-worktree");
        assert_eq!(classify(failed("error: cannot delete branch 'topic' checked out at '/tmp/wt'")).code, "branch-in-worktree");
        assert_eq!(classify(failed("fatal: Unable to create '/tmp/r/.git/packed-refs.lock': File exists.")).code, "lock-held");
        assert_eq!(classify(failed("fatal: not a git repository")).code, "git");
        let dubious = "fatal: detected dubious ownership in repository at '//wsl.localhost/U/r'\n'//wsl.localhost/U/r' may refer to a non-local directory\nTo add an exception for this directory, call:\n\n\tgit config --global --add safe.directory '%(prefix)///wsl.localhost/U/r'\n";
        assert_eq!(classify(failed(dubious)).code, "unsafe-repository");
        assert_eq!(
            safe_directory_command(dubious).as_deref(),
            Some("git config --global --add safe.directory '%(prefix)///wsl.localhost/U/r'")
        );
        assert_eq!(classify(GitError::Cancelled).code, "cancelled");
    }
}

#[derive(Deserialize)]
pub struct RemoteIn {
    remote: String,
}

/// Clears stored credentials to switch accounts for that remote — both what the app remembered and what git's credential helper
/// (keychain, etc.) holds. The next use of that remote asks again.
pub fn auth_reset_remote(session: &Session, input: RemoteIn) -> Api<Value> {
    let git = runner(session)?;
    let url = git
        .run(&["remote", "get-url", "--", &input.remote], None)
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .map_err(classify)?;
    let Some((protocol, rest)) = url.split_once("://") else {
        // `git@host:path` (SSH) authenticates with a key. There's no stored password to clear.
        return Ok(Value::Bool(false));
    };
    let authority = rest.split('/').next().unwrap_or_default();
    let host = authority.rsplit('@').next().unwrap_or(authority);
    if let Some(broker) = &session.broker {
        broker.forget_site(&format!("{protocol}://{host}"));
    }
    // Telling git "this credential is wrong" makes the helper erase it. Without a helper nothing happens.
    let input = format!("protocol={protocol}\nhost={host}\n\n");
    let _ = git.run_raw(&["credential", "reject"], Some(input.as_bytes()));
    Ok(Value::Bool(true))
}
