//! Finding the git program.
//!
//! Order: the path set in the app's settings, then `PATH`, then the places installers usually put git.
//! The last step matters for apps started from the macOS Finder or Dock, which get a short system `PATH`
//! without Homebrew's folders even when the user's terminal has them.
//!
//! A candidate counts only if `git version` runs and answers. The program found is what every [`Git`]
//! created afterwards runs.
//!
//! [`Git`]: crate::Git

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::RwLock;

/// The program [`crate::Git`] runs. `None` until [`use_program`] is called, meaning plain `git` looked up on `PATH`.
static PROGRAM: RwLock<Option<PathBuf>> = RwLock::new(None);

/// The program to run for git.
pub fn program() -> PathBuf {
    PROGRAM.read().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_else(|| PathBuf::from(GIT))
}

/// Makes every [`crate::Git`] created from now on run `path`.
pub fn use_program(path: PathBuf) {
    *PROGRAM.write().unwrap_or_else(|e| e.into_inner()) = Some(path);
}

#[cfg(windows)]
const GIT: &str = "git.exe";
#[cfg(not(windows))]
const GIT: &str = "git";

/// Where the git in use came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The path set in the app's settings.
    Custom,
    /// Found on `PATH`.
    Path,
    /// Found in a usual install location that isn't on `PATH`.
    Common,
}

#[derive(Debug, Clone)]
pub struct Found {
    pub path: PathBuf,
    /// The numeric part of `git version 2.47.1`.
    pub version: String,
    pub source: Source,
}

#[derive(Debug, Clone, Default)]
pub struct Located {
    /// None if git is nowhere to be found.
    pub found: Option<Found>,
    /// Why the path set in settings couldn't be used. None if none was set or it works.
    pub custom_error: Option<String>,
}

/// Finds git. `custom` is the path from settings — the program itself, or the folder holding it. Empty means not set.
pub fn locate(custom: &str) -> Located {
    let mut located = Located::default();
    let custom = custom.trim();
    if !custom.is_empty() {
        match check_custom(Path::new(custom)) {
            Ok((path, version)) => {
                located.found = Some(Found { path, version, source: Source::Custom });
                return located;
            }
            Err(e) => located.custom_error = Some(e),
        }
    }
    let on_path = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).map(|dir| dir.join(GIT)).collect()).unwrap_or_default();
    located.found = first_working(on_path, Source::Path).or_else(|| first_working(common_locations(), Source::Common));
    located
}

/// The program at the custom path, or `git` inside it if it is a folder.
fn check_custom(path: &Path) -> Result<(PathBuf, String), String> {
    let program = if path.is_dir() { path.join(GIT) } else { path.to_path_buf() };
    if !program.is_file() {
        return Err(format!("{} does not exist", program.display()));
    }
    version(&program).map(|v| (program, v))
}

fn first_working(candidates: Vec<PathBuf>, source: Source) -> Option<Found> {
    candidates.into_iter().filter(|p| p.is_file() && usable(p)).find_map(|path| version(&path).ok().map(|version| Found { path, version, source }))
}

/// On macOS, `/usr/bin/git` is a stub that only works once the Command Line Tools are installed. Without them, running it opens
/// the system's install prompt — so it is skipped instead, and the app shows its own instructions.
fn usable(path: &Path) -> bool {
    if cfg!(target_os = "macos") && path == Path::new("/usr/bin/git") {
        return Command::new("/usr/bin/xcode-select").arg("-p").stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
    }
    true
}

/// Runs `git version`. An answer that isn't git's is an error.
fn version(program: &Path) -> Result<String, String> {
    let out = crate::git::no_console(&mut Command::new(program))
        .arg("version")
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("could not run {}: {e}", program.display()))?;
    let text = String::from_utf8_lossy(&out.stdout);
    match text.trim().strip_prefix("git version ") {
        Some(v) if out.status.success() => Ok(v.to_owned()),
        _ => Err(format!("{} is not a working git program", program.display())),
    }
}

/// Usual install locations, for when `PATH` doesn't include them.
fn common_locations() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if cfg!(target_os = "macos") {
        // Homebrew (Apple Silicon, Intel), MacPorts, Command Line Tools, Xcode.
        for p in [
            "/opt/homebrew/bin/git",
            "/usr/local/bin/git",
            "/opt/local/bin/git",
            "/Library/Developer/CommandLineTools/usr/bin/git",
            "/Applications/Xcode.app/Contents/Developer/usr/bin/git",
        ] {
            out.push(PathBuf::from(p));
        }
    } else if cfg!(windows) {
        // Git for Windows, installed for all users or for the current user only.
        for var in ["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)"] {
            if let Some(dir) = std::env::var_os(var) {
                out.push(Path::new(&dir).join("Git").join("cmd").join(GIT));
            }
        }
        if let Some(dir) = std::env::var_os("LOCALAPPDATA") {
            out.push(Path::new(&dir).join("Programs").join("Git").join("cmd").join(GIT));
        }
    } else {
        for p in ["/usr/bin/git", "/usr/local/bin/git", "/bin/git", "/snap/bin/git"] {
            out.push(PathBuf::from(p));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_git_on_path() {
        let located = locate("");
        let found = located.found.expect("the tests need git on PATH");
        assert!(found.version.chars().next().is_some_and(|c| c.is_ascii_digit()), "{}", found.version);
        assert!(located.custom_error.is_none());
    }

    #[test]
    fn custom_path_wins_and_accepts_a_folder() {
        let git = locate("").found.unwrap().path;
        let by_file = locate(git.to_str().unwrap());
        assert_eq!(by_file.found.as_ref().map(|f| f.source), Some(Source::Custom));
        let by_dir = locate(git.parent().unwrap().to_str().unwrap());
        assert_eq!(by_dir.found.map(|f| (f.source, f.path)), Some((Source::Custom, git)));
    }

    #[test]
    fn broken_custom_path_falls_back_and_says_why() {
        let missing = std::env::temp_dir().join("ctxcairn-no-such-git");
        let located = locate(missing.to_str().unwrap());
        assert!(located.custom_error.unwrap().contains("does not exist"));
        assert_ne!(located.found.map(|f| f.source), Some(Source::Custom));

        // A file that exists but isn't git.
        let not_git = std::env::temp_dir().join(format!("ctxcairn-not-git-{}.txt", std::process::id()));
        std::fs::write(&not_git, "hello").unwrap();
        let located = locate(not_git.to_str().unwrap());
        let _ = std::fs::remove_file(&not_git);
        assert!(located.custom_error.is_some());
    }
}
