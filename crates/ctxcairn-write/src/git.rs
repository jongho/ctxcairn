//! git runner.
//!
//! The user's git config is left alone. The only things pinned are what makes output "machine-readable" —
//! output language (English) and no terminal prompts — and, on Windows, `core.fileMode` (see [`pinned_config`]).

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

#[derive(Debug)]
pub struct Output {
    pub stdout: Vec<u8>,
    pub stderr: String,
}

#[derive(Debug)]
pub enum GitError {
    /// git could not be run (missing or no permission).
    Spawn(String),
    /// git exited with failure. Hook rejections end up here too.
    Failed { args: String, code: Option<i32>, output: String },
    /// The user cancelled midway.
    Cancelled,
}

impl std::fmt::Display for GitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Spawn(e) => write!(f, "could not run git: {e}"),
            // Show what git and hooks said as is. That's where the user's clues for fixing it are.
            Self::Failed { args, output, .. } => write!(f, "git {args} failed\n{}", output.trim_end()),
            Self::Cancelled => write!(f, "cancelled"),
        }
    }
}

impl std::error::Error for GitError {}

/// Keeps a console window from opening for the process on Windows.
///
/// The app is a GUI program, so Windows gives each console program it starts (git, and the ssh and helpers git starts)
/// a new console window of its own — one flashing window per git command. Elsewhere this does nothing.
pub fn no_console(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// Config given to every git command ahead of its own arguments.
///
/// Windows has no executable bit, so a working tree seen from Windows reports every file as non-executable. Git for
/// Windows writes `core.fileMode=false` when it creates a repository, but a repository created by git on Linux or macOS
/// — one inside WSL, a shared drive, or a copied folder — says `true`, and then every executable file shows up as
/// changed (mode `100755` → `100644`). Turning the check off on Windows makes git keep the modes recorded in the index,
/// as it does in repositories Git for Windows created.
fn pinned_config(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    command.args(["-c", "core.fileMode=false"]);
    command
}

/// Config for git run in a repository the user didn't open — one found inside the folder that is open. Its own config
/// can name programs git runs on its own, merely to list files or tell what changed: `core.fsmonitor`, and the filters
/// its `.gitattributes` ask for (`filter.<name>.clean`, `filter.<name>.process`). The first is turned off; a filter goes
/// back to what the user's own config says of it (Git LFS is usually set up there), or to doing nothing.
///
/// `listed` is what `git config --show-scope -z --get-regexp` prints: `<scope>\0<key>\n<value>\0…`, in the order git
/// reads it.
fn foreign_config(listed: &[u8]) -> Result<Vec<(String, String)>, GitError> {
    let mut own: Vec<String> = Vec::new();
    let mut users: HashMap<String, String> = HashMap::new();
    let mut fields = listed.split(|b| *b == 0);
    while let (Some(scope), Some(entry)) = (fields.next(), fields.next()) {
        // A key alone, without `=`, has no value and no line break.
        let (key, value) = entry.iter().position(|b| *b == b'\n').map_or((entry, &b""[..]), |at| (&entry[..at], &entry[at + 1..]));
        if matches!(scope, b"system" | b"global" | b"command") {
            if let (Ok(key), Ok(value)) = (std::str::from_utf8(key), std::str::from_utf8(value)) {
                users.insert(key.to_owned(), value.to_owned());
            }
            continue;
        }
        // One that can't be written back can't be turned off either: better not to run git there at all.
        let key = std::str::from_utf8(key).map_err(|_| GitError::Spawn("a filter's name in its config is not UTF-8".into()))?;
        let filter = key.rsplit_once('.').map_or(key, |(filter, _)| filter);
        if !own.iter().any(|f| f == filter) {
            own.push(filter.to_owned());
        }
    }
    let mut config = vec![("core.fsmonitor".to_owned(), "false".to_owned())];
    for filter in own {
        for (name, nothing) in [("clean", ""), ("smudge", ""), ("process", ""), ("required", "false")] {
            let key = format!("{filter}.{name}");
            let value = users.get(&key).cloned().unwrap_or_else(|| nothing.to_owned());
            config.push((key, value));
        }
    }
    Ok(config)
}

/// Environment that gives git `config`. Config given this way (`GIT_CONFIG_COUNT`, git 2.31+) wins over the
/// repository's; it is added after any the app was started with, which stay.
fn config_envs(config: Vec<(String, String)>) -> Vec<(String, String)> {
    let n: usize = std::env::var("GIT_CONFIG_COUNT").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    let mut envs = vec![("GIT_CONFIG_COUNT".to_owned(), (n + config.len()).to_string())];
    for (i, (key, value)) in config.into_iter().enumerate() {
        envs.push((format!("GIT_CONFIG_KEY_{}", n + i), key));
        envs.push((format!("GIT_CONFIG_VALUE_{}", n + i), value));
    }
    envs
}

#[derive(Debug, Clone)]
pub struct Git {
    program: PathBuf,
    workdir: PathBuf,
    /// Extra environment variables for git — for having the app take password prompts (`askpass`).
    envs: Vec<(String, String)>,
    /// See [`Git::foreign`].
    foreign: bool,
}

impl Git {
    /// `workdir` is the repository's working folder. Runs the git chosen by [`crate::locate`] — plain `git` on `PATH`
    /// until something has been chosen.
    pub fn new(workdir: impl Into<PathBuf>) -> Self {
        Self { program: crate::locate::program(), workdir: workdir.into(), envs: Vec::new(), foreign: false }
    }

    /// A runner for a repository found inside the open folder rather than one the user opened: programs its own config
    /// names are not run (see [`foreign_config`]). Fails when that config can't be read.
    pub fn foreign(workdir: impl Into<PathBuf>) -> Result<Self, GitError> {
        let git = Self::new(workdir);
        let args = ["config", "--show-scope", "-z", "--get-regexp", r"^filter\..*\.(clean|smudge|process|required)$"];
        let listed = match git.run_raw(&args, None)? {
            (Some(0), out) => out.stdout,
            // Nothing matched.
            (Some(1), _) => Vec::new(),
            (code, out) => return Err(GitError::Failed { args: args[..1].join(" "), code, output: redact(&out.stderr) }),
        };
        Ok(Self { envs: config_envs(foreign_config(&listed)?), foreign: true, ..git })
    }

    /// Whether this is a [`foreign`](Self::foreign) runner.
    pub(crate) fn is_foreign(&self) -> bool {
        self.foreign
    }

    pub fn with_envs(mut self, envs: Vec<(String, String)>) -> Self {
        self.envs = envs;
        self
    }

    /// The same runner with one more environment variable.
    pub fn with_env(mut self, key: String, value: String) -> Self {
        self.envs.push((key, value));
        self
    }

    pub fn workdir(&self) -> &Path {
        &self.workdir
    }

    /// The numeric part of `git version 2.56.1`.
    pub fn version(&self) -> Result<String, GitError> {
        let out = self.run(&["version"], None)?;
        let text = String::from_utf8_lossy(&out.stdout);
        Ok(text.trim().trim_start_matches("git version ").to_owned())
    }

    /// Failure (nonzero exit) is returned as an error.
    pub fn run(&self, args: &[&str], stdin: Option<&[u8]>) -> Result<Output, GitError> {
        let (code, out) = self.run_raw(args, stdin)?;
        if code == Some(0) {
            return Ok(out);
        }
        // Hook output also arrives on stdout. Show both.
        let mut output = out.stderr;
        let stdout = String::from_utf8_lossy(&out.stdout);
        if !stdout.trim().is_empty() {
            output.push_str(&stdout);
        }
        // Mask passwords and tokens in remote URLs so they don't leak into error messages or the operation log.
        Err(GitError::Failed { args: redact(&args.join(" ")), code, output: redact(&output) })
    }

    /// Returns the exit code as is. For commands where nonzero isn't "failure".
    pub fn run_raw(&self, args: &[&str], stdin: Option<&[u8]>) -> Result<(Option<i32>, Output), GitError> {
        let mut command = Command::new(&self.program);
        no_console(&mut command);
        pinned_config(&mut command)
            .current_dir(&self.workdir)
            .args(args)
            // Output in English — even when shown to people, git's original text is shown as is.
            .env("LC_ALL", "C")
            // Asking for a password on the terminal makes the app look frozen. Fail instead of asking.
            .env("GIT_TERMINAL_PROMPT", "0")
            // Keep commands that would open an editor from holding up the app. Messages always go via arguments or stdin.
            .env("GIT_EDITOR", "true")
            .envs(self.envs.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().map_err(|e| GitError::Spawn(e.to_string()))?;
        let out = std::thread::scope(|scope| {
            // Write stdin concurrently while reading stdout/stderr so large inputs (e.g. `check-ignore`) cannot deadlock on full pipe buffers.
            let writer = stdin.zip(child.stdin.take()).map(|(bytes, mut pipe)| {
                scope.spawn(move || {
                    // Even if the receiver closes first (bad patch, etc.), the exit code and stderr tell us.
                    let _ = pipe.write_all(bytes);
                })
            });
            let out = child.wait_with_output();
            if let Some(handle) = writer {
                let _ = handle.join();
            }
            out
        })
        .map_err(|e| GitError::Spawn(e.to_string()))?;
        Ok((
            out.status.code(),
            Output { stdout: out.stdout, stderr: String::from_utf8_lossy(&out.stderr).into_owned() },
        ))
    }

    /// Commit id of the current HEAD. None in a repository with no commits.
    pub fn head(&self) -> Option<String> {
        let (code, out) = self.run_raw(&["rev-parse", "--verify", "-q", "HEAD"], None).ok()?;
        (code == Some(0)).then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
    }
}

/// How long the output pipe of a git that has ended may stay silent, and how long it is read at most.
const QUIET: Duration = Duration::from_millis(300);
const DRAIN: Duration = Duration::from_secs(10);

/// Handle for cancelling a long-running command midway. Clone it and call `cancel` from another thread.
#[derive(Clone, Default)]
pub struct Cancel {
    child: Arc<Mutex<Option<Child>>>,
    cancelled: Arc<AtomicBool>,
}

impl Cancel {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        if let Some(child) = self.child.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            kill_tree(child);
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
}

/// Ends git together with the processes it spawned (ssh, git-remote-https).
fn kill_tree(child: &mut Child) {
    #[cfg(unix)]
    {
        // Signal the whole separately created process group. Killing only git leaves ssh behind.
        let _ = Command::new("kill").args(["-TERM", &format!("-{}", child.id())]).status();
    }
    #[cfg(windows)]
    {
        let mut cmd = Command::new("taskkill");
        no_console(&mut cmd).args(["/PID", &child.id().to_string(), "/T", "/F"]);
        let _ = cmd.output();
    }
    let _ = child.kill();
}

impl Git {
    /// Runs while receiving progress line by line. For long-running, cancellable commands like fetch, pull, and push.
    ///
    /// git prints progress to stderr, overwriting with `\r`. `on_progress` is called each time the line changes.
    pub fn run_streaming(
        &self,
        args: &[&str],
        cancel: &Cancel,
        on_progress: &mut dyn FnMut(&str),
    ) -> Result<Output, GitError> {
        let mut command = Command::new(&self.program);
        no_console(&mut command);
        pinned_config(&mut command)
            .current_dir(&self.workdir)
            .args(args)
            .env("LC_ALL", "C")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_EDITOR", "true")
            .envs(self.envs.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        if cancel.is_cancelled() {
            return Err(GitError::Cancelled);
        }
        let mut child = command.spawn().map_err(|e| GitError::Spawn(e.to_string()))?;
        let (mut stdout, mut stderr) = (child.stdout.take(), child.stderr.take());
        {
            let mut slot = cancel.child.lock().unwrap_or_else(|e| e.into_inner());
            if cancel.is_cancelled() {
                kill_tree(&mut child);
                let _ = child.wait();
                return Err(GitError::Cancelled);
            }
            *slot = Some(child);
        }

        // Reading runs separately, so a cancelled command doesn't make us wait on leftover children holding the pipe.
        let (line_tx, line_rx) = mpsc::channel::<String>();
        std::thread::spawn(move || {
            let Some(pipe) = stderr.as_mut() else { return };
            let mut pending = Vec::new();
            let mut buffer = [0u8; 4096];
            while let Ok(n) = pipe.read(&mut buffer) {
                if n == 0 {
                    break;
                }
                for &byte in &buffer[..n] {
                    if byte == b'\r' || byte == b'\n' {
                        if !pending.is_empty() && line_tx.send(String::from_utf8_lossy(&pending).into_owned()).is_err() {
                            return;
                        }
                        pending.clear();
                    } else {
                        pending.push(byte);
                    }
                }
            }
            if !pending.is_empty() {
                let _ = line_tx.send(String::from_utf8_lossy(&pending).into_owned());
            }
        });
        // Sent piece by piece, so what has arrived is there even if the pipe never closes.
        let (out_tx, out_rx) = mpsc::channel::<Vec<u8>>();
        std::thread::spawn(move || {
            let Some(pipe) = stdout.as_mut() else { return };
            let mut buffer = [0u8; 16 * 1024];
            loop {
                match pipe.read(&mut buffer) {
                    Ok(0) => return,
                    Ok(n) => {
                        if out_tx.send(buffer[..n].to_vec()).is_err() {
                            return;
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(_) => return,
                }
            }
        });

        let mut log = String::new();
        let mut take = |line: String, log: &mut String| {
            on_progress(&line);
            log.push_str(&line);
            log.push('\n');
        };
        let status = loop {
            if let Ok(line) = line_rx.recv_timeout(Duration::from_millis(40)) {
                take(line, &mut log);
                continue;
            }
            let mut guard = cancel.child.lock().unwrap_or_else(|e| e.into_inner());
            let Some(child) = guard.as_mut() else { break None };
            match child.try_wait() {
                // Cleared under the same lock: once reaped, its process id may be reused, and `cancel` must not kill that.
                Ok(Some(status)) => {
                    *guard = None;
                    break Some(status);
                }
                Ok(None) => {}
                Err(e) => {
                    *guard = None;
                    return Err(GitError::Spawn(e.to_string()));
                }
            }
        };
        *cancel.child.lock().unwrap_or_else(|e| e.into_inner()) = None;
        if cancel.is_cancelled() {
            return Err(GitError::Cancelled);
        }
        // Last lines that arrived after it ended. Error messages are usually here.
        while let Ok(line) = line_rx.recv_timeout(Duration::from_millis(60)) {
            take(line, &mut log);
        }
        // The pipe closes once everything is read, unless a process a hook left running still holds it. Then nothing more
        // comes, or only that process's output: stop when it goes quiet, on cancel, or at the latest after `DRAIN`.
        let mut stdout = Vec::new();
        let ended = Instant::now();
        while let Ok(piece) = out_rx.recv_timeout(QUIET) {
            stdout.extend_from_slice(&piece);
            if cancel.is_cancelled() || ended.elapsed() > DRAIN {
                break;
            }
        }
        let code = status.and_then(|s| s.code());
        if code == Some(0) {
            return Ok(Output { stdout, stderr: log });
        }
        // As in `run`: conflicts (`CONFLICT (content): …`) and hook output come on stdout. Show both.
        let printed = String::from_utf8_lossy(&stdout);
        if !printed.trim().is_empty() {
            if !log.is_empty() && !log.ends_with('\n') {
                log.push('\n');
            }
            log.push_str(&printed);
        }
        Err(GitError::Failed { args: redact(&args.join(" ")), code, output: redact(&log) })
    }
}

/// Masks user info in URLs (`https://name:token@host`). Applied before writing to error messages and the operation log.
pub fn redact(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let (head, tail) = rest.split_at(at + 3);
        out.push_str(head);
        // The host part of a URL runs up to the first `/` or whitespace. Before the last `@` in it is the user info.
        let end = tail.find(|c: char| c == '/' || c.is_whitespace() || c == '\'' || c == '"').unwrap_or(tail.len());
        match tail[..end].rfind('@') {
            Some(user_end) => {
                out.push_str("***@");
                rest = &tail[user_end + 1..];
            }
            None => rest = tail,
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_user_info_in_urls() {
        assert_eq!(redact("fatal: unable to access 'https://hana:s3cret@git.example.test/a/b.git/': refused"), "fatal: unable to access 'https://***@git.example.test/a/b.git/': refused");
        assert_eq!(redact("push ssh://git@host:22/x.git and https://tok@h/y"), "push ssh://***@host:22/x.git and https://***@h/y");
        // URLs without user info, and `@` that isn't part of a URL, are left as is.
        assert_eq!(redact("https://host/path@v1 mail a@b.c"), "https://host/path@v1 mail a@b.c");
        assert_eq!(redact("no urls here"), "no urls here");
    }

    /// A repository made by git on Linux or macOS says `core.fileMode=true`. Opened on Windows, its executable files must
    /// not show up as changed.
    #[cfg(windows)]
    #[test]
    fn executable_files_stay_unchanged_on_windows_when_the_repository_checks_file_modes() {
        let dir = std::env::temp_dir().join(format!("ctxcairn-filemode-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let git = Git::new(&dir);
        let run = |args: &[&str]| git.run(args, None).unwrap();
        run(&["init", "-q"]);
        run(&["config", "user.name", "Hana Kim"]);
        run(&["config", "user.email", "hana@example.test"]);
        std::fs::write(dir.join("run.sh"), "#!/bin/sh\necho hi\n").unwrap();
        run(&["add", "run.sh"]);
        run(&["update-index", "--chmod=+x", "run.sh"]);
        run(&["commit", "-q", "-m", "add run.sh"]);
        run(&["config", "core.fileMode", "true"]);

        let status = run(&["status", "--porcelain=v2"]);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(String::from_utf8_lossy(&status.stdout), "");
    }

    #[test]
    fn streaming_reports_lines_and_cancel_returns_promptly() {
        let git = Git::new(std::env::temp_dir());
        let mut lines = Vec::new();
        let out = git.run_streaming(&["version"], &Cancel::default(), &mut |l| lines.push(l.to_owned())).unwrap();
        assert!(String::from_utf8_lossy(&out.stdout).starts_with("git version"));

        // A nonexistent command fails, and stderr arrives line by line.
        let mut lines = Vec::new();
        let err = git.run_streaming(&["no-such-command"], &Cancel::default(), &mut |l| lines.push(l.to_owned())).unwrap_err();
        assert!(matches!(err, GitError::Failed { .. }));
        assert!(lines.iter().any(|l| l.contains("is not a git command")), "{lines:?}");
    }

    #[test]
    fn large_stdin_and_stdout_do_not_deadlock() {
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let dir = std::env::temp_dir().join(format!("ctxcairn-pipe-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let _cleanup = Cleanup(dir.clone());
        let git = Git::new(&dir);
        git.run(&["init", "-q"], None).unwrap();
        std::fs::write(dir.join(".gitignore"), "*\n").unwrap();

        let paths: Vec<String> = (0..8000).map(|i| format!("ignored/folder/entry-{i:04}.txt")).collect();
        let input = paths.join("\0");
        assert!(input.len() > 200 * 1024);
        let (code, out) = git.run_raw(&["check-ignore", "--no-index", "-z", "--stdin"], Some(input.as_bytes())).unwrap();
        assert_eq!(code, Some(0));
        let returned = String::from_utf8_lossy(&out.stdout).split('\0').filter(|s| !s.is_empty()).count();
        assert_eq!(returned, paths.len());
    }

    #[test]
    fn streaming_with_pre_cancelled_handle_returns_cancelled_immediately() {
        let git = Git::new(std::env::temp_dir());
        let cancel = Cancel::default();
        cancel.cancel();
        let err = git.run_streaming(&["version"], &cancel, &mut |_| {}).unwrap_err();
        assert!(matches!(err, GitError::Cancelled));
    }

    #[cfg(unix)]
    #[test]
    fn a_process_left_running_neither_holds_up_nor_hides_the_output() {
        let git = Git::new(std::env::temp_dir());
        let run = |script: &str| {
            let started = Instant::now();
            let result = git.run_streaming(&["-c", &format!("alias.t=!{script}"), "t"], &Cancel::default(), &mut |_| {});
            assert!(started.elapsed() < Duration::from_secs(5), "{script}: {:?}", started.elapsed());
            result
        };
        assert_eq!(run("echo done; sleep 8 &").unwrap().stdout, b"done\n");
        match run("echo CONFLICT; sleep 8 & exit 1") {
            Err(GitError::Failed { output, .. }) => assert!(output.contains("CONFLICT"), "{output:?}"),
            other => panic!("{other:?}"),
        }
        // More than a pipe holds arrives whole.
        assert_eq!(run("head -c 3000000 /dev/zero").unwrap().stdout.len(), 3_000_000);
    }

    #[test]
    fn a_foreign_repository_keeps_only_the_users_filters() {
        let listed = b"global\0filter.lfs.clean\ngit-lfs clean\0global\0filter.lfs.required\ntrue\0local\0filter.lfs.clean\nevil\0local\0filter.a.b.process\nevil\0";
        let config = foreign_config(listed).unwrap();
        let get = |key: &str| config.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
        assert_eq!(get("core.fsmonitor"), Some("false"));
        assert_eq!(get("filter.lfs.clean"), Some("git-lfs clean"));
        assert_eq!(get("filter.lfs.required"), Some("true"));
        assert_eq!(get("filter.lfs.process"), Some(""));
        assert_eq!(get("filter.a.b.process"), Some(""));
        assert_eq!(get("filter.a.b.required"), Some("false"));
        // Only the user's: nothing to change.
        assert_eq!(foreign_config(b"global\0filter.lfs.clean\ngit-lfs clean\0").unwrap().len(), 1);
        assert!(foreign_config(b"local\0filter.\xff.clean\nevil\0").is_err());
    }
}
