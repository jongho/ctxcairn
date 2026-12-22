//! Takes the answer on git's behalf when git asks for a password.
//!
//! Without a terminal, git and ssh call the program named in `GIT_ASKPASS` / `SSH_ASKPASS`, pass it
//! the question, and use what it prints to stdout as the answer. The app itself plays that program
//! (`maybe_run_helper`). The app invoked as the helper forwards the question to the already running app's **broker**,
//! which has the UI show a dialog and returns the answer it gets.
//!
//! Guarantees
//! - Passwords are kept **in memory only**. Never written to disk or logged. Gone when the app quits
//! - Only those marked "remember" are held. Otherwise the app asks again next time — unless git's own credential
//!   helper (`credential.helper`), which git hands every password that worked, saved it. That is git's, not the app's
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
/// Which operation a git command belongs to (see [`Broker::begin`]). Absent means operation 0.
const ENV_OP: &str = "CTXCAIRN_ASKPASS_OP";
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

/// One remote operation (a fetch, pull, push, clone). Several can run at once in different repositories, each with its
/// own dialogs, its own password typed for the next question, and its own list of what it used.
pub type Op = u64;

/// Where an open question's answer goes, with the operation that asked.
type Waiting = HashMap<u32, (Op, mpsc::Sender<Option<Answer>>)>;
/// A password typed with a username, per operation, target, and user, with when it was typed.
type OneShot = HashMap<(Op, String, Option<String>), (String, Instant)>;

struct Inner {
    port: u16,
    token: String,
    next: AtomicU32,
    next_op: std::sync::atomic::AtomicU64,
    waiting: Mutex<Waiting>,
    memory: Mutex<HashMap<Key, String>>,
    /// The password typed with a username, for git's next question in the same operation. Keyed by operation, target,
    /// and user, so it never answers another operation or another account on the same host.
    one_shot: Mutex<OneShot>,
    /// Credentials used in each operation — ones auto-answered from memory and ones just collected and remembered.
    /// If authentication fails they were wrong, so these are forgotten.
    used: Mutex<HashMap<Op, Vec<Key>>>,
    /// The sites each operation is for (see [`site`]), when known. Remembered answers go only to questions about them:
    /// a program the operation runs (a hook) inherits the token, and must not get what was remembered for another host
    /// by asking about it. Asked about anything else, the dialog shows, naming what is asked for.
    sites: Mutex<HashMap<Op, Vec<String>>>,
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
            next_op: std::sync::atomic::AtomicU64::new(1),
            waiting: Mutex::new(HashMap::new()),
            memory: Mutex::new(HashMap::new()),
            one_shot: Mutex::new(HashMap::new()),
            used: Mutex::new(HashMap::new()),
            sites: Mutex::new(HashMap::new()),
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

    /// The extra environment variable that ties a git command's questions to operation `op`.
    pub fn op_env(op: Op) -> (String, String) {
        (ENV_OP.to_owned(), op.to_string())
    }

    pub fn answer(&self, id: u32, answer: Answer) -> bool {
        self.finish(id, Some(answer))
    }

    pub fn cancel(&self, id: u32) -> bool {
        self.finish(id, None)
    }

    fn finish(&self, id: u32, answer: Option<Answer>) -> bool {
        match lock(&self.inner.waiting).remove(&id) {
            Some((_, sender)) => sender.send(answer).is_ok(),
            None => false,
        }
    }

    /// Operation `op` ended: cancels its questions still open, so no dialog is left behind, and drops a password typed
    /// for it that git never asked for. Other operations' dialogs stay.
    pub fn cancel_all(&self, op: Op) -> Vec<u32> {
        let ids: Vec<u32> = lock(&self.inner.waiting).iter().filter(|(_, (o, _))| *o == op).map(|(id, _)| *id).collect();
        for id in &ids {
            self.cancel(*id);
        }
        lock(&self.inner.one_shot).retain(|(o, _, _), _| *o != op);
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
        lock(&self.inner.one_shot).retain(|(_, target, _), _| !of_site(site, target));
    }

    /// Called when a remote operation starts. Its git commands carry [`op_env`](Self::op_env) with the number returned;
    /// end it with [`end`](Self::end).
    ///
    /// Remembered answers go to any question it asks. Prefer [`begin_for`](Self::begin_for) when the remote URLs are known.
    pub fn begin(&self) -> Op {
        let op = self.inner.next_op.fetch_add(1, Ordering::SeqCst);
        lock(&self.inner.used).insert(op, Vec::new());
        op
    }

    /// [`begin`](Self::begin) for an operation with the remotes at `urls`: remembered answers go only to questions
    /// about those hosts (and, for an SSH remote, to key passphrases).
    pub fn begin_for(&self, urls: &[String]) -> Op {
        let op = self.begin();
        let mut sites: Vec<String> = urls.iter().filter_map(|u| site(u)).collect();
        sites.sort();
        sites.dedup();
        lock(&self.inner.sites).insert(op, sites);
        op
    }

    /// Authentication failed. Credentials used in operation `op` were wrong, so forget them — ask again next time.
    pub fn forget_used(&self, op: Op) {
        let used = lock(&self.inner.used).remove(&op).unwrap_or_default();
        let mut memory = lock(&self.inner.memory);
        for key in used {
            memory.remove(&key);
        }
    }

    /// Operation `op` is over: what it used is no longer tracked. Call after [`forget_used`](Self::forget_used), if at all.
    pub fn end(&self, op: Op) {
        lock(&self.inner.used).remove(&op);
        lock(&self.inner.sites).remove(&op);
        lock(&self.inner.one_shot).retain(|(o, _, _), _| *o != op);
    }

    /// Whether a question of operation `op` is waiting for an answer: the operation waits on a person, it isn't stuck.
    pub fn asking(&self, op: Op) -> bool {
        lock(&self.inner.waiting).values().any(|(o, _)| *o == op)
    }
}

/// What a remote URL lets remembered answers go to: `https://host[:port]` for HTTP(S), `ssh:host` for SSH (either
/// `ssh://user@host:port/path` or `user@host:path`). None for a local path, which asks for nothing.
pub fn site(url: &str) -> Option<String> {
    if let Some(i) = url.find("://") {
        let scheme = url[..i].to_ascii_lowercase();
        let rest = &url[i + 3..];
        let authority = &rest[..rest.find('/').unwrap_or(rest.len())];
        let host_port = authority.rsplit('@').next().unwrap_or_default().to_ascii_lowercase();
        return match scheme.as_str() {
            "http" | "https" => Some(format!("{scheme}://{host_port}")),
            "ssh" | "git+ssh" | "ssh+git" => {
                let host = host_port.strip_prefix('[').and_then(|h| h.split(']').next()).unwrap_or_else(|| host_port.split(':').next().unwrap_or_default());
                Some(format!("ssh:{host}"))
            }
            _ => None,
        };
    }
    // scp-like `user@host:path`: a colon before any slash.
    let colon = url.find(':')?;
    if url[..colon].contains('/') {
        return None;
    }
    let host = url[..colon].rsplit('@').next().unwrap_or_default().to_ascii_lowercase();
    (!host.is_empty()).then(|| format!("ssh:{host}"))
}

/// Whether a remembered answer to a question of `kind` about `target` may go to an operation for `sites`.
fn permitted(sites: &[String], kind: Kind, target: &str) -> bool {
    match kind {
        Kind::Passphrase => sites.iter().any(|s| s.starts_with("ssh:")),
        _ if target.contains("://") => {
            let target = target.to_ascii_lowercase();
            sites.iter().any(|s| of_site(s, &target))
        }
        // "user@host" from ssh.
        _ => {
            let host = target.rsplit('@').next().unwrap_or_default().to_ascii_lowercase();
            sites.iter().any(|s| s.strip_prefix("ssh:") == Some(host.as_str()))
        }
    }
}

/// Normalizes an HTTP(S) URL's default port (`http` → 80, `https` → 443) so `https://host:443/x` matches `https://host/x`.
fn normalize_default_port(url: &str) -> String {
    let lower = url.to_ascii_lowercase();
    let Some((scheme, rest)) = lower.split_once("://") else { return lower };
    let default_port = match scheme {
        "http" => ":80",
        "https" => ":443",
        _ => return lower,
    };
    let end = rest.find('/').unwrap_or(rest.len());
    let authority = &rest[..end];
    if let Some(stripped) = authority.strip_suffix(default_port) {
        format!("{scheme}://{stripped}{}", &rest[end..])
    } else {
        lower
    }
}

/// Whether `url` is on `site`: the exact same scheme and host:port (with default ports normalized), followed by end or `/`.
fn of_site(site: &str, url: &str) -> bool {
    let site = normalize_default_port(site);
    let url = normalize_default_port(url);
    url.strip_prefix(&site).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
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

/// `%XX` escapes decoded; None when that isn't valid UTF-8 or an escape is malformed.
fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = b.get(i + 1..i + 3).filter(|h| h.iter().all(u8::is_ascii_hexdigit))?;
            out.push(u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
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
fn resolve(inner: &Inner, op: Op, text: &str, quiet: bool) -> Option<String> {
    let (kind, target, user) = classify(text);
    let key: Key = (kind, target.clone(), user.clone());
    let used = |key: Key| {
        if let Some(list) = lock(&inner.used).get_mut(&op) {
            list.push(key);
        }
    };
    if kind == Kind::Password
        && let Some((password, at)) = {
            // The name was stored as typed. Some git versions write it percent-encoded in the password prompt
            // (`hana%40example.test`), so the decoded form is tried too.
            let mut shots = lock(&inner.one_shot);
            shots.remove(&(op, target.clone(), user.clone())).or_else(|| {
                let decoded = user.as_deref().and_then(percent_decode).filter(|d| Some(d.as_str()) != user.as_deref())?;
                shots.remove(&(op, target.clone(), Some(decoded)))
            })
        }
        && at.elapsed() < ONE_SHOT
    {
        return Some(password);
    }
    let may_remember = lock(&inner.sites).get(&op).is_none_or(|sites| permitted(sites, kind, &target));
    if matches!(kind, Kind::Username | Kind::Password | Kind::Passphrase)
        && may_remember
        && let Some((found, saved)) = {
            // Remembered under the name as typed; the prompt may carry it percent-encoded, as above.
            let memory = lock(&inner.memory);
            let decoded = user.as_deref().and_then(percent_decode).filter(|d| Some(d.as_str()) != user.as_deref());
            std::iter::once(key.clone())
                .chain(decoded.map(|d| (kind, target.clone(), Some(d))))
                .find_map(|k| memory.get(&k).cloned().map(|v| (k, v)))
        }
    {
        used(found);
        return Some(saved);
    }
    if quiet {
        return None;
    }

    let id = inner.next.fetch_add(1, Ordering::SeqCst);
    let (sender, receiver) = mpsc::channel();
    lock(&inner.waiting).insert(id, (op, sender));
    (inner.on_prompt)(Prompt { id, kind, text: text.to_owned(), target: target.clone(), user: user.clone() });
    let answer = receiver.recv_timeout(WAIT).ok().flatten();
    lock(&inner.waiting).remove(&id);
    let answer = answer?;

    if kind == Kind::Username
        && let Some(password) = &answer.password
    {
        // git asks for the password separately after the username. Use the password collected in the same dialog.
        lock(&inner.one_shot).insert((op, target.clone(), Some(answer.value.clone())), (password.clone(), Instant::now()));
        if answer.remember {
            let password_key: Key = (Kind::Password, target.clone(), Some(answer.value.clone()));
            lock(&inner.memory).insert(password_key.clone(), password.clone());
            used(password_key);
        }
    }
    if answer.remember && matches!(kind, Kind::Username | Kind::Password | Kind::Passphrase) {
        lock(&inner.memory).insert(key.clone(), answer.value.clone());
        // What was just collected also counts as used in this operation. If wrong, it isn't kept in memory.
        used(key);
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
    // "<token>", then flags: `quiet`, `op=<n>`. The token is hex, so a space can only be the separator.
    let mut words = line.split_whitespace();
    let token = words.next().unwrap_or_default();
    let (mut quiet, mut op) = (false, 0);
    for word in words {
        if word == "quiet" {
            quiet = true;
        } else if let Some(n) = word.strip_prefix("op=") {
            op = n.parse().unwrap_or(0);
        }
    }
    let prompt = read_bounded_line(&mut reader, MAX_LINE)?;
    let mut stream = stream;
    // Compare only when lengths match, and scan to the end so timing doesn't reveal where a mismatch is.
    let given = token.as_bytes();
    let wanted = inner.token.as_bytes();
    let same = given.len() == wanted.len() && given.iter().zip(wanted).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0;
    if !same {
        return stream.write_all(b"cancel\n");
    }
    // Only a remote operation under way is answered: a program that got the token some other way (a hook run by one,
    // say) can't read what was remembered for other operations by asking under a number of its own.
    if !lock(&inner.used).contains_key(&op) {
        return stream.write_all(b"cancel\n");
    }
    match resolve(inner, op, &unescape(prompt.trim_end_matches(['\n', '\r'])), quiet) {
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
    let op: Op = std::env::var(ENV_OP).ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    let code = match ask(&port, &token, &prompt, quiet, op) {
        Some(answer) => {
            println!("{answer}");
            0
        }
        None => 1,
    };
    std::process::exit(code);
}

fn ask(port: &str, token: &str, prompt: &str, quiet: bool, op: Op) -> Option<String> {
    let mut stream = TcpStream::connect(format!("127.0.0.1:{port}")).ok()?;
    let flag = if quiet { " quiet" } else { "" };
    stream.write_all(format!("{token} op={op}{flag}\n{}\n", escape(prompt)).as_bytes()).ok()?;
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
        assert!(of_site("https://git.example.test", "https://git.example.test:443/x"));
        assert!(!of_site("https://git.example.test", "https://git.example.test:8443/x"));
        assert!(!of_site("https://git.example.test", "https://git.example.testing.example/x"));
        assert!(!of_site("https://git.example", "https://git.example.test"));
    }

    #[test]
    fn remotes_are_reduced_to_the_hosts_answers_may_go_to() {
        assert_eq!(site("https://hana@Git.Example.test:8443/x.git").as_deref(), Some("https://git.example.test:8443"));
        assert_eq!(site("ssh://git@host.test:2222/x.git").as_deref(), Some("ssh:host.test"));
        assert_eq!(site("git@host.test:hana/x.git").as_deref(), Some("ssh:host.test"));
        assert_eq!(site("/srv/git/x.git"), None);
        assert_eq!(site("./x:y"), None);

        let https = vec!["https://git.example.test".to_owned()];
        assert!(permitted(&https, Kind::Password, "https://git.example.test/hana/x.git"));
        assert!(!permitted(&https, Kind::Password, "https://other.example.test"));
        assert!(!permitted(&https, Kind::Password, "https://git.example.testing.example"));
        assert!(!permitted(&https, Kind::Passphrase, "/home/hana/.ssh/id_ed25519"));
        assert!(!permitted(&https, Kind::Password, "hana@git.example.test"));
        let ssh = vec!["ssh:host.test".to_owned()];
        assert!(permitted(&ssh, Kind::Passphrase, "/home/hana/.ssh/id_ed25519"));
        assert!(permitted(&ssh, Kind::Password, "hana@host.test"));
        assert!(!permitted(&ssh, Kind::Password, "hana@other.test"));
    }

    #[test]
    fn tokens_differ_each_time() {
        assert_ne!(random_token(), random_token());
        assert_eq!(random_token().len(), 32);
    }
}
