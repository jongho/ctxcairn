//! Takes the answer on git's behalf when git asks for a password.
//!
//! Without a terminal, git and ssh call the program named in `GIT_ASKPASS` / `SSH_ASKPASS`, pass it
//! the question, and use what it prints to stdout as the answer. The app itself plays that program
//! (`maybe_run_helper`). The app invoked as the helper forwards the question to the already running app's **broker**,
//! which has the UI show a dialog and returns the answer it gets.
//!
//! Guarantees
//! - Passwords are kept **in memory only**. Never written to disk or logged. Gone when the app quits
//! - Only those marked "remember" are held. Otherwise the dialog appears every time
//! - The broker listens only on this machine (127.0.0.1) and answers only helpers that know the app's token

use std::collections::HashMap;
use std::hash::{BuildHasher, Hasher};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

const ENV_PORT: &str = "CTXCAIRN_ASKPASS_PORT";
const ENV_TOKEN: &str = "CTXCAIRN_ASKPASS_TOKEN";
/// Set for git commands that run without the user watching (Auto Pull). The helper then gets only remembered answers
/// and never opens a dialog — a password window popping up on its own would be confusing.
const ENV_QUIET: &str = "CTXCAIRN_ASKPASS_QUIET";
/// Longest time to wait for an answer with the dialog open. Past it, treated as cancelled.
const WAIT: Duration = Duration::from_secs(600);
/// How long a password collected with the username is held for the password question that follows right after.
const ONE_SHOT: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// HTTPS username. The dialog collects the password too.
    Username,
    Password,
    /// SSH key passphrase.
    Passphrase,
    /// Yes/no questions such as whether to trust an unknown host.
    Confirm,
    Other,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Username => "username",
            Self::Password => "password",
            Self::Passphrase => "passphrase",
            Self::Confirm => "confirm",
            Self::Other => "other",
        }
    }
}

/// A question to show in the UI.
#[derive(Debug, Clone)]
pub struct Prompt {
    pub id: u32,
    pub kind: Kind,
    /// Exactly what git or ssh said.
    pub text: String,
    /// What the credential is for — URL (without user info), `user@host`, or key file path.
    pub target: String,
    pub user: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Answer {
    /// Answer to the question (username, password, yes/no).
    pub value: String,
    /// Password collected along with the username.
    pub password: Option<String>,
    /// Remember until the app quits.
    pub remember: bool,
}

/// One remembered credential. The password itself is never exposed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remembered {
    pub kind: Kind,
    pub target: String,
    pub user: Option<String>,
}

type Key = (Kind, String, Option<String>);

struct Inner {
    port: u16,
    token: String,
    next: AtomicU32,
    waiting: Mutex<HashMap<u32, mpsc::Sender<Option<Answer>>>>,
    memory: Mutex<HashMap<Key, String>>,
    one_shot: Mutex<HashMap<String, (String, Instant)>>,
    /// Credentials used in this operation — ones auto-answered from memory and ones just collected and remembered.
    /// If authentication fails they were wrong, so these are forgotten.
    used: Mutex<Vec<Key>>,
    on_prompt: Box<dyn Fn(Prompt) + Send + Sync>,
}

#[derive(Clone)]
pub struct Broker {
    inner: Arc<Inner>,
}

/// Makes an unpredictable token. The standard library's hash seed comes from OS randomness.
fn random_token() -> String {
    let part = || std::collections::hash_map::RandomState::new().build_hasher().finish();
    format!("{:016x}{:016x}", part(), part())
}

impl Broker {
    /// Starts the broker. When a question arrives `on_prompt` is called — have the UI show a dialog, then reply with `answer` or `cancel`.
    pub fn start(on_prompt: impl Fn(Prompt) + Send + Sync + 'static) -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let inner = Arc::new(Inner {
            port: listener.local_addr()?.port(),
            token: random_token(),
            next: AtomicU32::new(1),
            waiting: Mutex::new(HashMap::new()),
            memory: Mutex::new(HashMap::new()),
            one_shot: Mutex::new(HashMap::new()),
            used: Mutex::new(Vec::new()),
            on_prompt: Box::new(on_prompt),
        });
        let serving = inner.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let inner = serving.clone();
                std::thread::spawn(move || {
                    let _ = serve(&inner, stream);
                });
            }
        });
        Ok(Self { inner })
    }

    /// Environment variables to pass when calling git. `helper` is the program to be invoked as the helper (the app itself).
    pub fn env(&self, helper: &Path) -> Vec<(String, String)> {
        let program = helper.to_string_lossy().into_owned();
        vec![
            ("GIT_ASKPASS".to_owned(), program.clone()),
            ("SSH_ASKPASS".to_owned(), program),
            // Make ssh use the helper even with a terminal (OpenSSH 8.4+). Older ssh uses it only when DISPLAY is set.
            ("SSH_ASKPASS_REQUIRE".to_owned(), "force".to_owned()),
            ("DISPLAY".to_owned(), std::env::var("DISPLAY").unwrap_or_else(|_| ":0".to_owned())),
            (ENV_PORT.to_owned(), self.inner.port.to_string()),
            (ENV_TOKEN.to_owned(), self.inner.token.clone()),
        ]
    }

    /// The extra environment variable that makes a git command [quiet](ENV_QUIET): remembered answers only, no dialog.
    pub fn quiet_env() -> (String, String) {
        (ENV_QUIET.to_owned(), "1".to_owned())
    }

    pub fn answer(&self, id: u32, answer: Answer) -> bool {
        self.finish(id, Some(answer))
    }

    pub fn cancel(&self, id: u32) -> bool {
        self.finish(id, None)
    }

    fn finish(&self, id: u32, answer: Option<Answer>) -> bool {
        match lock(&self.inner.waiting).remove(&id) {
            Some(sender) => sender.send(answer).is_ok(),
            None => false,
        }
    }

    /// Cancels all pending questions, so no dialog is left behind when an operation is cancelled.
    pub fn cancel_all(&self) -> Vec<u32> {
        let ids: Vec<u32> = lock(&self.inner.waiting).keys().copied().collect();
        for id in &ids {
            self.cancel(*id);
        }
        ids
    }

    pub fn remembered(&self) -> Vec<Remembered> {
        let mut list: Vec<Remembered> = lock(&self.inner.memory)
            .keys()
            .map(|(kind, target, user)| Remembered { kind: *kind, target: target.clone(), user: user.clone() })
            .collect();
        list.sort_by(|a, b| (&a.target, a.kind.name()).cmp(&(&b.target, b.kind.name())));
        list
    }

    /// Forgets what is remembered for `target`. Forgets everything if `None`.
    pub fn forget(&self, target: Option<&str>) {
        lock(&self.inner.memory).retain(|key, _| target.is_some_and(|t| key.1 != t));
        lock(&self.inner.one_shot).clear();
    }

    /// Forgets entries for the site `site` (`https://host` or `https://host:port`): its URLs, not other hosts whose name
    /// merely starts the same (`https://host.example`). Used to switch accounts for that host.
    pub fn forget_site(&self, site: &str) {
        lock(&self.inner.memory).retain(|key, _| !of_site(site, &key.1));
        lock(&self.inner.one_shot).retain(|target, _| !of_site(site, target));
    }

    /// Called when a remote operation starts.
    pub fn begin(&self) {
        lock(&self.inner.used).clear();
    }

    /// Authentication failed. Credentials used in this operation were wrong, so forget them — ask again next time.
    pub fn forget_used(&self) {
        let used = std::mem::take(&mut *lock(&self.inner.used));
        let mut memory = lock(&self.inner.memory);
        for key in used {
            memory.remove(&key);
        }
    }
}

/// Whether `url` is on `site`: the site itself, or followed by a path or a port.
fn of_site(site: &str, url: &str) -> bool {
    url.strip_prefix(site).is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', ':']))
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// Strips user info from a URL. `https://hana@host/x` → (`https://host/x`, `hana`)
fn split_user(url: &str) -> (String, Option<String>) {
    let Some(scheme_end) = url.find("://") else { return (url.to_owned(), None) };
    let rest = &url[scheme_end + 3..];
    let host_end = rest.find('/').unwrap_or(rest.len());
    match rest[..host_end].rfind('@') {
        Some(at) => {
            let user = rest[..at].split(':').next().unwrap_or_default().to_owned();
            (format!("{}{}", &url[..scheme_end + 3], &rest[at + 1..]), Some(user))
        }
        None => (url.to_owned(), None),
    }
}

/// Reads what is being asked from git's or ssh's prompt text.
pub fn classify(text: &str) -> (Kind, String, Option<String>) {
    let quoted = |prefix: &str| -> Option<&str> {
        let rest = text.strip_prefix(prefix)?;
        rest.rfind('\'').map(|end| &rest[..end])
    };
    if let Some(url) = quoted("Username for '") {
        let (target, _) = split_user(url);
        return (Kind::Username, target, None);
    }
    if let Some(url) = quoted("Password for '") {
        let (target, user) = split_user(url);
        return (Kind::Password, target, user);
    }
    if let Some(key) = quoted("Enter passphrase for key '") {
        return (Kind::Passphrase, key.to_owned(), None);
    }
    if text.contains("(yes/no") {
        return (Kind::Confirm, String::new(), None);
    }
    // "hana@host's password: "
    if let Some(who) = text.split("'s password").next().filter(|w| text.contains("'s password") && w.contains('@')) {
        let who = who.trim();
        let user = who.split('@').next().map(str::to_owned);
        return (Kind::Password, who.to_owned(), user);
    }
    (Kind::Other, String::new(), None)
}

/// Handles one question. Answers from memory if possible, otherwise asks the UI and waits.
fn resolve(inner: &Inner, text: &str, quiet: bool) -> Option<String> {
    let (kind, target, user) = classify(text);
    let key: Key = (kind, target.clone(), user.clone());
    if kind == Kind::Password
        && let Some((password, at)) = lock(&inner.one_shot).remove(&target)
        && at.elapsed() < ONE_SHOT
    {
        return Some(password);
    }
    if matches!(kind, Kind::Username | Kind::Password | Kind::Passphrase)
        && let Some(saved) = lock(&inner.memory).get(&key).cloned()
    {
        lock(&inner.used).push(key);
        return Some(saved);
    }
    if quiet {
        return None;
    }

    let id = inner.next.fetch_add(1, Ordering::SeqCst);
    let (sender, receiver) = mpsc::channel();
    lock(&inner.waiting).insert(id, sender);
    (inner.on_prompt)(Prompt { id, kind, text: text.to_owned(), target: target.clone(), user: user.clone() });
    let answer = receiver.recv_timeout(WAIT).ok().flatten();
    lock(&inner.waiting).remove(&id);
    let answer = answer?;

    if kind == Kind::Username
        && let Some(password) = &answer.password
    {
        // git asks for the password separately after the username. Use the password collected in the same dialog.
        lock(&inner.one_shot).insert(target.clone(), (password.clone(), Instant::now()));
        if answer.remember {
            let password_key: Key = (Kind::Password, target.clone(), Some(answer.value.clone()));
            lock(&inner.memory).insert(password_key.clone(), password.clone());
            lock(&inner.used).push(password_key);
        }
    }
    if answer.remember && matches!(kind, Kind::Username | Kind::Password | Kind::Passphrase) {
        lock(&inner.memory).insert(key.clone(), answer.value.clone());
        // What was just collected also counts as used in this operation. If wrong, it isn't kept in memory.
        lock(&inner.used).push(key);
    }
    Some(answer.value)
}

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\").replace('\n', "\\n").replace('\r', "\\r")
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

fn read_bounded_line(reader: &mut impl BufRead, max_bytes: usize) -> std::io::Result<String> {
    let mut buf = Vec::new();
    let n = reader.take((max_bytes + 1) as u64).read_until(b'\n', &mut buf)?;
    if n > max_bytes {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "line too long"));
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

/// A conversation with one helper. Answers only if the token matches.
fn serve(inner: &Inner, stream: TcpStream) -> std::io::Result<()> {
    const MAX_LINE: usize = 16 * 1024;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut reader = BufReader::new(stream.try_clone()?);
    let line = read_bounded_line(&mut reader, MAX_LINE)?;
    // "<token>" or "<token> quiet". The token is hex, so a space can only be the separator.
    let line = line.trim_end();
    let (token, quiet) = match line.split_once(' ') {
        Some((token, flag)) => (token, flag == "quiet"),
        None => (line, false),
    };
    let prompt = read_bounded_line(&mut reader, MAX_LINE)?;
    let mut stream = stream;
    // Compare only when lengths match, and scan to the end so timing doesn't reveal where a mismatch is.
    let given = token.as_bytes();
    let wanted = inner.token.as_bytes();
    let same = given.len() == wanted.len() && given.iter().zip(wanted).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0;
    if !same {
        return stream.write_all(b"cancel\n");
    }
    match resolve(inner, &unescape(prompt.trim_end_matches(['\n', '\r'])), quiet) {
        Some(value) => stream.write_all(format!("ok {}\n", escape(&value)).as_bytes()),
        None => stream.write_all(b"cancel\n"),
    }
}

/// If the app was invoked as git's helper, does that job and exits. Called first thing in `main`.
///
/// Whether it was invoked as the helper is known from environment variables. Forwards the question to the broker and prints the answer to stdout.
/// Exits with a nonzero code if cancelled — git takes that as "no answer".
pub fn maybe_run_helper() {
    let (Ok(port), Ok(token)) = (std::env::var(ENV_PORT), std::env::var(ENV_TOKEN)) else { return };
    // If the app was launched rather than the helper, there's no question in the arguments (the environment variable was inherited).
    let Some(prompt) = std::env::args().nth(1) else { return };
    let quiet = std::env::var_os(ENV_QUIET).is_some();
    let code = match ask(&port, &token, &prompt, quiet) {
        Some(answer) => {
            println!("{answer}");
            0
        }
        None => 1,
    };
    std::process::exit(code);
}

fn ask(port: &str, token: &str, prompt: &str, quiet: bool) -> Option<String> {
    let mut stream = TcpStream::connect(format!("127.0.0.1:{port}")).ok()?;
    let flag = if quiet { " quiet" } else { "" };
    stream.write_all(format!("{token}{flag}\n{}\n", escape(prompt)).as_bytes()).ok()?;
    let mut reply = String::new();
    BufReader::new(stream).read_line(&mut reply).ok()?;
    reply.trim_end_matches(['\n', '\r']).strip_prefix("ok ").map(unescape)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompts_are_read_for_what_they_ask() {
        assert_eq!(classify("Username for 'https://git.example.test': "), (Kind::Username, "https://git.example.test".to_owned(), None));
        assert_eq!(
            classify("Password for 'https://hana@git.example.test': "),
            (Kind::Password, "https://git.example.test".to_owned(), Some("hana".to_owned()))
        );
        assert_eq!(
            classify("Enter passphrase for key '/Users/hana/.ssh/id_ed25519': "),
            (Kind::Passphrase, "/Users/hana/.ssh/id_ed25519".to_owned(), None)
        );
        assert_eq!(classify("hana@host.test's password: "), (Kind::Password, "hana@host.test".to_owned(), Some("hana".to_owned())));
        assert_eq!(classify("Are you sure you want to continue connecting (yes/no/[fingerprint])? ").0, Kind::Confirm);
        assert_eq!(classify("something else").0, Kind::Other);
    }

    #[test]
    fn escaping_round_trips_awkward_text() {
        for text in ["plain", "back\\slash", "two\nlines", "a\\nb", "끝\r\n", ""] {
            assert_eq!(unescape(&escape(text)), text);
            assert!(!escape(text).contains('\n'));
        }
    }

    #[test]
    fn a_site_is_matched_whole() {
        assert!(of_site("https://git.example.test", "https://git.example.test"));
        assert!(of_site("https://git.example.test", "https://git.example.test/hana/notes.git"));
        assert!(of_site("https://git.example.test", "https://git.example.test:8443/x"));
        assert!(!of_site("https://git.example.test", "https://git.example.testing.example/x"));
        assert!(!of_site("https://git.example", "https://git.example.test"));
    }

    #[test]
    fn tokens_differ_each_time() {
        assert_ne!(random_token(), random_token());
        assert_eq!(random_token().len(), 32);
    }
}
