// Helpers shared by tests. Each crate's tests pull this in with `#[path]`.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::Command;

/// Builds a fresh fixture repository in a temp folder. The folder is removed when the test ends.
pub struct Fixture {
    pub dir: PathBuf,
}

impl Fixture {
    pub fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("ctxcairn-fixture-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/make.sh");
        let status = Command::new(bash()).arg(script).arg(&dir).status().expect("bash can be run");
        assert!(status.success(), "failed to build the fixture repository");
        Self { dir }
    }

    /// Calls git unaffected by the user's global config. Returns the output as raw bytes.
    pub fn git(&self, args: &[&str]) -> Vec<u8> {
        let out = Command::new("git")
            .current_dir(&self.dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .env("LC_ALL", "C")
            .env("GIT_AUTHOR_NAME", "Hana Kim")
            .env("GIT_AUTHOR_EMAIL", "hana@example.test")
            .env("GIT_COMMITTER_NAME", "Duri Lee")
            .env("GIT_COMMITTER_EMAIL", "duri@example.test")
            .args(args)
            .output()
            .expect("git can be run");
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        out.stdout
    }

    pub fn git_text(&self, args: &[&str]) -> String {
        String::from_utf8(self.git(args)).expect("UTF-8 output")
    }
}

/// The bash that runs `make.sh`. `CTXCAIRN_TEST_BASH` names one explicitly; otherwise it is `bash` from `PATH`.
///
/// On Windows, a bare `bash` is looked up in the system folder before `PATH` and can find the WSL launcher, which
/// runs the script inside a Linux distribution with a different git. The bash bundled with Git for Windows is used
/// instead, found from git's own install folder: `git --exec-path` is `<root>/<prefix>/libexec/git-core`, and bash
/// sits in `<root>/bin` or `<root>/usr/bin`.
fn bash() -> PathBuf {
    static BASH: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    BASH.get_or_init(|| {
        if let Some(path) = std::env::var_os("CTXCAIRN_TEST_BASH") {
            return path.into();
        }
        if cfg!(windows) {
            let out = Command::new("git").arg("--exec-path").output().expect("git can be run");
            let exec = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
            let found = exec
                .ancestors()
                .skip(2)
                .take(2)
                .flat_map(|root| [root.join("bin/bash.exe"), root.join("usr/bin/bash.exe")])
                .find(|p| p.is_file());
            return found.unwrap_or_else(|| {
                panic!("no bash.exe next to git ({}); set CTXCAIRN_TEST_BASH to a bash that can run fixtures/make.sh", exec.display())
            });
        }
        PathBuf::from("bash")
    })
    .clone()
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}
