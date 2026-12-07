//! Follows the password-prompt path all the way through the repository session.
//!
//! Briefly runs "an HTTP server requiring auth" on this machine so a real `git fetch` asks for a password.
//! The names and passwords here are made-up test values.

#[path = "../../../fixtures/support.rs"]
mod support;

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine;
use ctxcairn_session::{ApiError, Event, Manager, dispatch};
use serde_json::{Value, json};

/// Demands a password with 401 when no auth comes, and answers 404 when correct auth comes (there's no repository).
/// Records the auth it receives.
fn auth_server(accept: &'static str) -> (u16, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut given = None;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
                    break;
                }
                if let Some(value) = line.strip_prefix("Authorization: Basic ").or_else(|| line.strip_prefix("authorization: Basic ")) {
                    let raw = base64::engine::general_purpose::STANDARD.decode(value.trim()).unwrap_or_default();
                    given = Some(String::from_utf8_lossy(&raw).into_owned());
                }
            }
            let mut stream = stream;
            let reply = match &given {
                Some(pair) if pair == accept => "HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
                _ => "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"test\"\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
            };
            if let Some(pair) = given {
                log.lock().unwrap().push(pair);
            }
            let _ = stream.write_all(reply.as_bytes());
        }
    });
    (port, seen)
}

struct Repo {
    fixture: support::Fixture,
    manager: Arc<Manager>,
    events: Arc<Mutex<Vec<Event>>>,
    session: u64,
}

fn open(tag: &str, port: u16) -> Repo {
    let fixture = support::Fixture::new(tag);
    // Keep test credentials out of the user's keychain, and keep what's there from being used.
    fixture.git(&["config", "credential.helper", ""]);
    fixture.git(&["config", "http.proxy", ""]);
    fixture.git(&["remote", "add", "locked", &format!("http://127.0.0.1:{port}/repo.git")]);
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    let manager = Arc::new(Manager::new(move |e| sink.lock().unwrap().push(e)));
    manager.set_askpass_helper(PathBuf::from(env!("CARGO_BIN_EXE_ctxcairn-session-askpass")));
    let summary = dispatch(&manager, "open_repo", json!({ "path": fixture.dir })).unwrap();
    Repo { session: summary["session"].as_u64().unwrap(), fixture, manager, events }
}

impl Repo {
    /// Runs fetch on another thread — it blocks while the password dialog is up.
    fn fetch(&self) -> std::thread::JoinHandle<Result<Value, ApiError>> {
        let (manager, session) = (self.manager.clone(), self.session);
        std::thread::spawn(move || dispatch(&manager, "fetch", json!({ "session": session, "remote": "locked" })))
    }

    /// Waits until there are `count` password-prompt events and returns the last one.
    fn prompt(&self, count: usize) -> (u64, String, String) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let prompts: Vec<(u64, String, String)> = self
                .events
                .lock()
                .unwrap()
                .iter()
                .filter_map(|e| match e {
                    Event::AuthPrompt { id, kind, target, .. } => Some((u64::from(*id), kind.clone(), target.clone())),
                    _ => None,
                })
                .collect();
            if prompts.len() >= count {
                return prompts[count - 1].clone();
            }
            assert!(Instant::now() < deadline, "no password-prompt event arrived (#{count})");
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    fn prompts(&self) -> usize {
        self.events.lock().unwrap().iter().filter(|e| matches!(e, Event::AuthPrompt { .. })).count()
    }

    fn remembered(&self) -> Vec<String> {
        dispatch(&self.manager, "auth_list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .map(|r| format!("{}:{}", r["kind"].as_str().unwrap(), r["target"].as_str().unwrap()))
            .collect()
    }
}

#[test]
fn fetch_asks_through_the_app_and_sends_what_was_typed() {
    let (port, seen) = auth_server("test-user:test-pass");
    let r = open("a-ask", port);
    let running = r.fetch();
    let (id, kind, target) = r.prompt(1);
    assert_eq!((kind.as_str(), target), ("username", format!("http://127.0.0.1:{port}")));
    dispatch(&r.manager, "auth_answer", json!({ "id": id, "value": "test-user", "password": "test-pass", "remember": false })).unwrap();
    // Auth passed. It fails for another reason since the server has no repository.
    let err = running.join().unwrap().unwrap_err();
    assert_eq!(err.code, "git", "{}", err.message);
    assert!(!err.message.contains("test-pass"), "the password must not appear in the error message");
    assert_eq!(seen.lock().unwrap().last().map(String::as_str), Some("test-user:test-pass"));
    assert!(r.remembered().is_empty());
    // No password in the operation log either.
    let log = std::fs::read_to_string(r.fixture.dir.join(".git/ctxcairn/oplog.jsonl")).unwrap_or_default();
    assert!(!log.contains("test-pass"));
}

#[test]
fn remembered_login_is_sent_without_asking_and_forgotten_when_it_fails() {
    let (port, seen) = auth_server("test-user:right");
    let r = open("a-remember", port);

    // Choose "remember" and enter a wrong password. It is forgotten as soon as it's rejected — not sent again.
    let running = r.fetch();
    let (id, ..) = r.prompt(1);
    dispatch(&r.manager, "auth_answer", json!({ "id": id, "value": "test-user", "password": "wrong", "remember": true })).unwrap();
    let err = running.join().unwrap().unwrap_err();
    assert_eq!(err.code, "auth", "{}", err.message);
    assert_eq!(seen.lock().unwrap().last().map(String::as_str), Some("test-user:wrong"));
    assert!(r.remembered().is_empty(), "credentials found to be wrong are not remembered");
    let before = r.prompts();

    // Next time it asks again. This time remember the right one.
    let running = r.fetch();
    let (id, ..) = r.prompt(before + 1);
    dispatch(&r.manager, "auth_answer", json!({ "id": id, "value": "test-user", "password": "right", "remember": true })).unwrap();
    assert_eq!(running.join().unwrap().unwrap_err().code, "git");
    let asked = r.prompts();
    assert_eq!(r.fetch().join().unwrap().unwrap_err().code, "git");
    assert_eq!(r.prompts(), asked, "if the remembered one is right, it doesn't ask again");
    assert_eq!(r.remembered().len(), 2);

    // Clear that remote's credentials to switch accounts.
    dispatch(&r.manager, "auth_reset_remote", json!({ "session": r.session, "remote": "locked" })).unwrap();
    assert!(r.remembered().is_empty());
}

#[test]
fn cancelling_the_window_fails_the_fetch_as_needing_login() {
    let (port, _) = auth_server("test-user:test-pass");
    let r = open("a-cancel", port);
    let running = r.fetch();
    let (id, ..) = r.prompt(1);
    assert_eq!(dispatch(&r.manager, "auth_cancel", json!({ "id": id })).unwrap(), true);
    let err = running.join().unwrap().unwrap_err();
    assert_eq!(err.code, "auth", "{}", err.message);
    // A prompt that already ended can't be answered.
    assert_eq!(dispatch(&r.manager, "auth_answer", json!({ "id": id, "value": "x" })).unwrap(), false);
}

#[test]
fn auto_pull_never_opens_a_password_window() {
    let (port, seen) = auth_server("test-user:test-pass");
    let r = open("a-auto", port);
    r.fixture.git(&["config", "branch.main.remote", "locked"]);
    r.fixture.git(&["config", "branch.main.merge", "refs/heads/main"]);
    let auto = || dispatch(&r.manager, "auto_pull", json!({ "session": r.session }));

    let err = auto().unwrap_err();
    assert_eq!(err.code, "auth", "{}", err.message);
    assert_eq!(r.prompts(), 0, "a round nobody started must not ask");

    // A remembered login is still used.
    let running = r.fetch();
    let (id, ..) = r.prompt(1);
    dispatch(&r.manager, "auth_answer", json!({ "id": id, "value": "test-user", "password": "test-pass", "remember": true })).unwrap();
    running.join().unwrap().unwrap_err();
    assert_eq!(auto().unwrap_err().code, "git", "past the login, the test server has no repository");
    assert_eq!(r.prompts(), 1);
    assert_eq!(seen.lock().unwrap().last().map(String::as_str), Some("test-user:test-pass"));
}
