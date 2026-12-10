//! Making a folder a git repository, and making new folders. Neither needs a session: they work from a path, so the
//! repository list can offer them for a folder that isn't open.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ctxcairn_write::Git;
use ctxcairn_write::oplog::{OpLog, Operation};
use serde::Deserialize;
use serde_json::Value;

use crate::api::{Api, ApiError, json};
use crate::dto::{InitFiles, InitIdentity, InitPreview, InitResult, InitRisky};
use crate::session::Manager;

/// The `.gitignore` templates offered, built in so nothing is fetched. Each is `(id, lines)`.
pub(crate) const TEMPLATES: &[(&str, &[&str])] = &[
    ("os", &[".DS_Store", "Thumbs.db", "desktop.ini", "*~"]),
    ("node", &["node_modules/", "dist/", "*.log", ".env*", "!.env.example"]),
    ("rust", &["target/"]),
    ("python", &["__pycache__/", "*.pyc", ".venv/", "venv/", ".pytest_cache/"]),
    ("go", &["/bin/", "*.test"]),
    ("java", &["target/", "build/", ".gradle/", "*.class"]),
    ("dotnet", &["bin/", "obj/"]),
    ("editor", &[".idea/", ".vscode/*", "!.vscode/extensions.json"]),
];

/// Past these the first commit is turned off by default: such a folder is better looked over first.
const MANY_FILES: usize = 50_000;
const MANY_BYTES: u64 = 1 << 30;
const WALK_BUDGET: Duration = Duration::from_millis(1500);
/// Files larger than this are flagged: git keeps every version of them forever.
const LARGE: u64 = 50 * 1024 * 1024;

fn bad(message: impl Into<String>) -> ApiError {
    ApiError::new("bad-request", message.into())
}

fn home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
}

fn config(git: &Git, key: &str) -> Option<String> {
    let out = git.run(&["config", "--get", key], None).ok()?;
    let value = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (!value.is_empty()).then_some(value)
}

fn version_at_least(version: &str, want: (u32, u32)) -> bool {
    let mut parts = version.split(|c: char| !c.is_ascii_digit()).filter(|p| !p.is_empty()).map(|p| p.parse::<u32>().unwrap_or(0));
    let (major, minor) = (parts.next().unwrap_or(0), parts.next().unwrap_or(0));
    (major, minor) >= want
}

/// `-b` for `git init` came with git 2.28.
fn supports_b(version: &str) -> bool {
    version_at_least(version, (2, 28))
}

/// `--pathspec-from-file` came with git 2.25.
fn supports_pathspec_from_file(version: &str) -> bool {
    version_at_least(version, (2, 25))
}

/// A file that should most likely not be committed, by its name.
pub(crate) fn secret(name: &str) -> bool {
    let lower = name.to_lowercase();
    if lower == ".env" || (lower.starts_with(".env.") && ![".env.example", ".env.sample", ".env.template"].contains(&lower.as_str())) {
        return true;
    }
    if [".pem", ".key", ".p12", ".pfx", ".kdbx"].iter().any(|ext| lower.ends_with(ext)) || lower == ".netrc" {
        return true;
    }
    ["id_rsa", "id_ecdsa", "id_ed25519"].iter().any(|key| lower.starts_with(key)) && !lower.ends_with(".pub")
}

/// Warnings about where the folder is: places where a repository is rarely what's wanted.
fn place_warnings(path: &Path) -> Vec<String> {
    let mut out = Vec::new();
    if home().is_some_and(|h| crate::edit::real(&h) == path) {
        out.push("home".to_owned());
    }
    // `C:\` and `/` have no parent; `C:\projects` has one, `C:\`, and is not the root.
    let is_root = path.parent().is_none();
    if is_root {
        out.push("root".to_owned());
    }
    let text = path.to_string_lossy().replace('\\', "/").to_lowercase();
    let system: &[&str] = if cfg!(windows) {
        &["c:/windows", "c:/program files"]
    } else {
        &["/usr", "/etc", "/bin", "/sbin", "/var", "/system", "/applications", "/library"]
    };
    if !is_root && system.iter().any(|s| text == *s || text.starts_with(&format!("{s}/")) || (cfg!(windows) && text.starts_with(s))) {
        out.push("system".to_owned());
    }
    // Compared without case: such folders are often mounted under lowercase names.
    let synced = path.components().any(|c| {
        let name = c.as_os_str().to_string_lossy().to_lowercase();
        name == "dropbox" || name.starts_with("onedrive") || name == "icloud drive" || name == "mobile documents" || name == "google drive"
    });
    if synced {
        out.push("sync-folder".to_owned());
    }
    out
}

/// The working folder of a repository above `path`, if any.
fn repository_above(path: &Path) -> Option<PathBuf> {
    path.ancestors().skip(1).find(|dir| dir.join(".git").exists()).map(Path::to_path_buf)
}

#[derive(Deserialize)]
pub struct PathIn {
    path: String,
}

/// What making this folder a repository would involve, for the dialog to show before anything happens.
pub fn preview(input: PathIn) -> Api<Value> {
    let dir = Path::new(&input.path);
    if !dir.is_dir() {
        return Err(ApiError::new("not-found", format!("{}: no such folder", input.path)));
    }
    let real = crate::edit::real(dir);
    let git = Git::new(&real);
    let version = git.version().ok();
    let already_repo = real.join(".git").exists();
    let inside_repo = if already_repo { None } else { repository_above(&real).map(|p| p.display().to_string()) };
    let mut warnings = place_warnings(&real);
    if inside_repo.is_some() {
        warnings.push("inside-repo".to_owned());
    }

    let started = Instant::now();
    let (mut count, mut bytes, mut truncated) = (0usize, 0u64, false);
    let mut risky = Vec::new();
    let mut found = std::collections::HashSet::new();
    for entry in crate::walk::walker(&real, &real).build().flatten() {
        if count >= MANY_FILES || started.elapsed() > WALK_BUDGET {
            truncated = true;
            break;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(kind) = entry.file_type() else { continue };
        if entry.depth() == 1 {
            found.insert(if kind.is_dir() { format!("{name}/") } else { name.clone() });
        }
        if kind.is_dir() {
            continue;
        }
        if entry.depth() > 1 && name.ends_with(".py") {
            found.insert("*.py".to_owned());
        }
        let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
        count += 1;
        bytes += size;
        let rel = entry.path().strip_prefix(&real).map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or(name.clone());
        if secret(&name) {
            risky.push(InitRisky { path: rel, reason: "secret".to_owned(), size });
        } else if size > LARGE {
            risky.push(InitRisky { path: rel, reason: "large".to_owned(), size });
        }
    }
    if truncated || bytes > MANY_BYTES {
        warnings.push("many-files".to_owned());
    }
    let has = |name: &str| found.contains(name);
    let ends = |ext: &str| found.iter().any(|f| f.ends_with(ext) && !f.ends_with('/'));
    let mut templates = vec!["os".to_owned()];
    let detected = [
        ("node", has("package.json") || has("node_modules/")),
        ("rust", has("Cargo.toml")),
        ("python", has("pyproject.toml") || has("requirements.txt") || ends(".py") || has("*.py") || has(".venv/") || has("__pycache__/")),
        ("go", has("go.mod")),
        ("java", has("pom.xml") || found.iter().any(|f| f.starts_with("build.gradle"))),
        ("dotnet", ends(".csproj") || ends(".sln")),
        ("editor", has(".idea/") || has(".vscode/")),
    ];
    templates.extend(detected.iter().filter(|(_, on)| *on).map(|(id, _)| (*id).to_owned()));
    let first_commit = risky.is_empty() && !warnings.iter().any(|w| w == "many-files") && count > 0;
    let nested = if already_repo { Vec::new() } else { crate::nested::own_repos(&real, &Default::default()) };
    if !nested.is_empty() {
        warnings.push("nested-repos".to_owned());
    }
    json(InitPreview {
        path: real.display().to_string(),
        git: version.is_some(),
        git_supports_b: version.as_deref().is_some_and(supports_b),
        default_branch: config(&git, "init.defaultBranch").unwrap_or_else(|| "main".to_owned()),
        identity: InitIdentity { name: config(&git, "user.name"), email: config(&git, "user.email"), global: false },
        inside_repo,
        already_repo,
        files: InitFiles { count: count as u32, bytes, truncated },
        gitignore_exists: real.join(".gitignore").is_file(),
        templates,
        risky,
        warnings,
        first_commit,
        nested,
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FirstCommit {
    message: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitIn {
    path: String,
    branch: String,
    #[serde(default)]
    templates: Vec<String>,
    /// Paths to add to `.gitignore`: the flagged files the user chose to keep out.
    #[serde(default)]
    ignore: Vec<String>,
    identity: Option<InitIdentity>,
    first_commit: Option<FirstCommit>,
    remote: Option<String>,
}

/// The lines `.gitignore` gains: those of the chosen templates and the chosen paths, minus lines it already has.
/// Each template's lines come under a `# id` comment. Preserves non-UTF-8 bytes in the existing file as is.
pub(crate) fn gitignore_bytes(existing: Option<&[u8]>, templates: &[String], ignore: &[String]) -> Option<Vec<u8>> {
    let raw = existing.unwrap_or(&[]);
    let lossy = String::from_utf8_lossy(raw);
    let have: std::collections::HashSet<&str> = lossy.lines().map(str::trim).collect();
    let mut blocks: Vec<String> = Vec::new();
    for id in templates {
        let Some((_, lines)) = TEMPLATES.iter().find(|(t, _)| t == id) else { continue };
        let fresh: Vec<&str> = lines.iter().copied().filter(|l| !have.contains(l)).collect();
        if !fresh.is_empty() {
            blocks.push(format!("# {id}\n{}\n", fresh.join("\n")));
        }
    }
    // Anchored at the top, so only that file is meant, not every file of that name. A name that can't be written on
    // one line is left out; the caller refuses it first.
    let paths: Vec<String> = ignore
        .iter()
        .filter(|p| !p.contains(['\n', '\r']))
        .map(|p| format!("/{}", literal_pattern(p.trim_start_matches('/'))))
        .filter(|p| !have.contains(p.as_str()))
        .collect();
    if !paths.is_empty() {
        blocks.push(format!("{}\n", paths.join("\n")));
    }
    if blocks.is_empty() {
        return None;
    }
    // Same line endings as the file already has; LF for a new one.
    let crlf = raw.windows(2).any(|w| w == b"\r\n");
    let eol: &[u8] = if crlf { b"\r\n" } else { b"\n" };
    let mut out = raw.to_vec();
    if !out.is_empty() && !out.ends_with(b"\n") {
        out.extend_from_slice(eol);
    }
    if !out.is_empty() {
        out.extend_from_slice(eol);
    }
    let appended = blocks.join("\n");
    let appended = if crlf { appended.replace('\n', "\r\n") } else { appended };
    out.extend_from_slice(appended.as_bytes());
    Some(out)
}

#[cfg(test)]
pub(crate) fn gitignore_text(existing: Option<&str>, templates: &[String], ignore: &[String]) -> Option<String> {
    gitignore_bytes(existing.map(str::as_bytes), templates, ignore).map(|b| String::from_utf8(b).unwrap())
}

/// A path as a `.gitignore` pattern that matches only itself: `*`, `?`, `[`, and `\` stand for themselves, and spaces
/// at the end (which git drops) are kept. A `/` at the end (a folder) stays a folder mark.
fn literal_pattern(path: &str) -> String {
    let (body, dir) = path.strip_suffix('/').map_or((path, ""), |b| (b, "/"));
    let mut out = String::with_capacity(body.len() + 4);
    for c in body.chars() {
        if matches!(c, '*' | '?' | '[' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    let kept = out.trim_end_matches(' ');
    let spaces = out.len() - kept.len();
    let mut out = kept.to_owned();
    for _ in 0..spaces {
        out.push_str("\\ ");
    }
    out.push_str(dir);
    out
}

/// Stages everything for the first commit except folders that hold repositories of their own. Plain `git add -A`
/// would record each of those as a gitlink: an embedded repository nobody else can check out.
fn stage_all(git: &Git, version: &str) -> Result<ctxcairn_write::git::Output, ctxcairn_write::GitError> {
    // Without the status, which repositories inside to leave out is unknown: `add -A` alone would take them in as
    // gitlinks, so it is not run.
    let nested: Vec<String> = ctxcairn_write::status::read(git)?.untracked.into_iter().filter(|e| e.nested_repo).map(|e| e.path).collect();
    if nested.is_empty() {
        return git.run(&["add", "-A"], None);
    }
    let excludes: Vec<String> = nested.iter().map(|p| format!(":(exclude,literal){}", p.trim_end_matches('/'))).collect();
    // Pass pathspecs on stdin when git supports it so a folder holding hundreds of repositories doesn't hit Windows's
    // command-line length limit.
    if supports_pathspec_from_file(version) {
        let mut stdin = b".\0".to_vec();
        for ex in &excludes {
            stdin.extend_from_slice(ex.as_bytes());
            stdin.push(0);
        }
        return git.run(&["add", "-A", "--pathspec-from-file=-", "--pathspec-file-nul"], Some(&stdin));
    }
    let mut args = vec!["add", "-A", "--", "."];
    args.extend(excludes.iter().map(String::as_str));
    git.run(&args, None)
}

/// A `.gitignore` larger than this is left as it is rather than read and rewritten.
const MAX_GITIGNORE_BYTES: u64 = 1024 * 1024;

/// Makes the folder a repository. Once `git init` has run, later steps failing doesn't undo it: the result says which
/// step failed, and the folder opens as the repository it now is.
pub fn init(manager: &Manager, input: InitIn) -> Api<Value> {
    let dir = Path::new(&input.path);
    if !dir.is_dir() {
        return Err(ApiError::new("not-found", format!("{}: no such folder", input.path)));
    }
    let real = crate::edit::real(dir);
    if real.join(".git").exists() {
        return Err(bad("this folder is a repository already"));
    }
    let git = Git::new(&real);
    let version = git.version().map_err(|e| ApiError::new("git", e.to_string()))?;
    crate::remote::valid_name(&git, &input.branch)?;
    if let Some(url) = &input.remote
        && (url.trim().is_empty() || url.trim().starts_with('-'))
    {
        return Err(bad(format!("not a valid remote: {url}")));
    }
    let branch_ref = format!("refs/heads/{}", input.branch);
    let made = if supports_b(&version) {
        git.run(&["init", "-q", "-b", &input.branch], None).map(|_| ())
    } else {
        git.run(&["init", "-q"], None).and_then(|_| git.run(&["symbolic-ref", "HEAD", &branch_ref], None)).map(|_| ())
    };
    made.map_err(|e| ApiError::new("git", e.to_string()))?;

    let mut failed: Option<(&str, String)> = None;
    let gitignore = real.join(".gitignore");
    // A link in its place is left alone (git keeps it as a link): rewriting it would read whatever it points to —
    // anywhere — into a plain file in the first commit.
    // Likewise anything but a regular file of a sensible size (a pipe would block the read): it isn't touched.
    let meta = std::fs::symlink_metadata(&gitignore).ok();
    let linked = meta.as_ref().is_some_and(|m| !m.is_file() || m.len() > MAX_GITIGNORE_BYTES);
    // One that exists but can't be read isn't written over: its rules would be lost.
    let existing = match (&meta, linked) {
        (Some(_), false) => match std::fs::read(&gitignore) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) => Err(e.to_string()),
        },
        _ => Ok(None),
    };
    // What is to be left out must be: if it can't go in `.gitignore`, nothing is committed (it would go in).
    if let Some(bad) = input.ignore.iter().find(|p| p.contains(['\n', '\r'])) {
        failed = Some(("gitignore", format!("a name with a line break can't be ignored: {bad:?}")));
    } else {
        match existing {
            Err(e) => failed = Some(("gitignore", e)),
            Ok(existing) => {
                if let Some(bytes) = gitignore_bytes(existing.as_deref(), &input.templates, &input.ignore) {
                    if linked {
                        failed = Some(("gitignore", ".gitignore is not a regular file that can be added to".to_owned()));
                    } else if let Err(e) = crate::edit::write_atomic(&gitignore, &bytes) {
                        failed = Some(("gitignore", e.to_string()));
                    }
                }
            }
        }
    }
    if failed.is_none()
        && let Some(identity) = &input.identity
    {
        let scope = if identity.global { "--global" } else { "--local" };
        for (key, value) in [("user.name", &identity.name), ("user.email", &identity.email)] {
            let Some(value) = value.as_deref().filter(|v| !v.trim().is_empty()) else { continue };
            if let Err(e) = git.run(&["config", scope, "--", key, value], None) {
                failed = Some(("identity", e.to_string()));
                break;
            }
        }
    }
    if failed.is_none()
        && let Some(url) = &input.remote
        && let Err(e) = git.run(&["remote", "add", "--", "origin", url.trim()], None)
    {
        failed = Some(("remote", e.to_string()));
    }
    let mut committed = false;
    if failed.is_none()
        && let Some(first) = &input.first_commit
    {
        let message = if first.message.trim().is_empty() { "Initial commit" } else { first.message.trim() };
        match stage_all(&git, &version).and_then(|_| git.run(&["commit", "-q", "-m", message], None)) {
            Ok(_) => committed = true,
            Err(e) => failed = Some(("commit", e.to_string())),
        }
    }
    let head = git.run(&["rev-parse", "--verify", "-q", "HEAD"], None).ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned());
    let _ = OpLog::new(real.join(".git")).append(&Operation {
        time: OpLog::now(),
        kind: "repo-init".to_owned(),
        summary: input.branch.clone(),
        head_after: head,
        ref_after: Some(branch_ref),
        irreversible: true,
        ..Default::default()
    });
    for folder in manager.find_folders(&real) {
        manager.close(folder.id);
    }
    json(InitResult {
        path: real.display().to_string(),
        committed,
        failed_step: failed.as_ref().map(|(step, _)| (*step).to_owned()),
        message: failed.map(|(_, message)| ctxcairn_write::redact(&message)),
    })
}

/// Whether `name` can name a new folder on every system the app runs on.
pub(crate) fn valid_folder_name(name: &str) -> bool {
    // Characters Windows forbids in names are refused everywhere, so a folder made here can be opened there too.
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains(['/', '\\', '\0', '<', '>', ':', '"', '|', '?', '*'])
        || name.chars().any(|c| c.is_control())
        || name.ends_with(['.', ' '])
    {
        return false;
    }
    let stem = name.split('.').next().unwrap_or("").to_uppercase();
    let reserved = ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str())
        || ((stem.starts_with("COM") || stem.starts_with("LPT")) && stem.len() == 4 && stem.as_bytes()[3].is_ascii_digit());
    !reserved
}

#[derive(Deserialize)]
pub struct FolderIn {
    parent: String,
    name: String,
}

/// Makes a new, empty folder.
pub fn folder_create(input: FolderIn) -> Api<Value> {
    let name = input.name.trim();
    if !valid_folder_name(name) {
        return Err(bad(format!("not a valid folder name: {name}")));
    }
    let parent = Path::new(&input.parent);
    if !parent.is_dir() {
        return Err(ApiError::new("not-found", format!("{}: no such folder", input.parent)));
    }
    let path = parent.join(name);
    if path.exists() {
        return Err(bad(format!("already exists: {}", path.display())));
    }
    std::fs::create_dir(&path).map_err(|e| ApiError::new("io", format!("{}: {e}", path.display())))?;
    json(serde_json::json!({ "path": path.display().to_string() }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_told_apart_from_their_examples() {
        for name in [".env", ".env.local", "server.pem", "id_rsa", "id_ed25519", "vault.kdbx", ".netrc"] {
            assert!(secret(name), "{name}");
        }
        for name in [".env.example", ".env.sample", "id_rsa.pub", "readme.md", "keys.txt"] {
            assert!(!secret(name), "{name}");
        }
    }

    #[test]
    fn folder_names_that_wont_work_everywhere_are_refused() {
        for name in ["", ".", "..", "a/b", "a\\b", "CON", "nul.txt", "com1", "trailing.", "trailing "] {
            assert!(!valid_folder_name(name), "{name:?}");
        }
        for name in ["notes", "새 폴더", "com10", "console", ".hidden"] {
            assert!(valid_folder_name(name), "{name:?}");
        }
    }

    #[test]
    fn gitignore_gains_only_missing_lines_and_keeps_its_line_endings() {
        let text = gitignore_text(Some("node_modules/\r\n*.log\r\n"), &["node".to_owned()], &[".env".to_owned()]).unwrap();
        assert_eq!(text, "node_modules/\r\n*.log\r\n\r\n# node\r\ndist/\r\n.env*\r\n!.env.example\r\n\r\n/.env\r\n");
        assert_eq!(gitignore_text(None, &["rust".to_owned()], &[]).unwrap(), "# rust\ntarget/\n");
        assert_eq!(gitignore_text(Some("target/\n"), &["rust".to_owned()], &[]), None);
        // Names with pattern characters or spaces at the end match only themselves.
        assert_eq!(
            gitignore_text(None, &[], &["src/routes/[id]/.env".to_owned(), "a*b?.txt".to_owned(), "notes ".to_owned(), "sub/".to_owned()]).unwrap(),
            "/src/routes/\\[id]/.env\n/a\\*b\\?.txt\n/notes\\ \n/sub/\n"
        );
        // Existing non-UTF-8 bytes are preserved verbatim when appending new rules.
        let legacy = b"# \xbb\xf5\xc6\xfa\xb4\xf5\n*.bak\n";
        let out = gitignore_bytes(Some(legacy), &[], &[".env".to_owned()]).unwrap();
        assert!(out.starts_with(legacy));
        assert!(out.ends_with(b"\n\n/.env\n"));
    }

    #[test]
    fn init_b_came_with_git_2_28() {
        assert!(supports_b("2.28.0"));
        assert!(supports_b("2.53.0.windows.1"));
        assert!(!supports_b("2.27.1"));
    }
}
