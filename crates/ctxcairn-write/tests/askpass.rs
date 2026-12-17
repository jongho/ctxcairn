//! Has real git ask for a password and checks the path to the broker end to end.
//!
//! Done without a server — `git credential fill` calls `GIT_ASKPASS` when no credential is stored and
//! asks for username and password. It's the same path fetch and push use.
//! The names and passwords here are made-up test values.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use ctxcairn_write::Git;
use ctxcairn_write::askpass::{Answer, Broker, Kind, Prompt};

fn helper() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_ctxcairn-askpass"))
}

/// A broker that answers immediately as `reply` decides when a question comes.
fn broker(reply: impl Fn(&Prompt) -> Option<Answer> + Send + Sync + 'static) -> (Broker, Arc<Mutex<Vec<Prompt>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let slot: Arc<Mutex<Option<Broker>>> = Arc::new(Mutex::new(None));
    let (log, me) = (seen.clone(), slot.clone());
    let b = Broker::start(move |prompt| {
        log.lock().unwrap().push(prompt.clone());
        let broker = me.lock().unwrap().clone().expect("the broker is set first");
        let answer = reply(&prompt);
        // Simulates showing a dialog and a person answering — answers from another thread.
        std::thread::spawn(move || match answer {
            Some(a) => broker.answer(prompt.id, a),
            None => broker.cancel(prompt.id),
        });
    })
    .unwrap();
    *slot.lock().unwrap() = Some(b.clone());
    (b, seen)
}

/// Has git fill in credentials for a host with no stored credentials.
fn fill(git: &Git, host: &str) -> Result<String, String> {
    let input = format!("protocol=https\nhost={host}\n\n");
    git.run(&["-c", "credential.helper=", "credential", "fill"], Some(input.as_bytes()))
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .map_err(|e| e.to_string())
}

/// git as a remote operation runs it: with the helper and an operation begun for it.
fn git_with(broker: &Broker) -> Git {
    let (key, value) = Broker::op_env(broker.begin());
    Git::new(std::env::temp_dir()).with_envs(broker.env(&helper())).with_env(key, value)
}

#[test]
fn git_asks_the_app_and_gets_username_and_password_from_one_window() {
    let (b, seen) = broker(|p| {
        // Username and password collected together in one dialog.
        (p.kind == Kind::Username).then(|| Answer { value: "test-user".into(), password: Some("test-pass 한글 \\ 뒤".into()), remember: false })
    });
    let filled = fill(&git_with(&b), "auth.example.test").unwrap();
    assert!(filled.contains("username=test-user\n"), "{filled}");
    assert!(filled.contains("password=test-pass 한글 \\ 뒤\n"), "{filled}");
    // The password wasn't asked separately — the one from the username dialog was used.
    let kinds: Vec<Kind> = seen.lock().unwrap().iter().map(|p| p.kind).collect();
    assert_eq!(kinds, [Kind::Username]);
    assert_eq!(seen.lock().unwrap()[0].target, "https://auth.example.test");
    assert!(b.remembered().is_empty(), "nothing is kept unless remember was chosen");
}

#[test]
fn a_username_with_at_signs_and_spaces_still_takes_the_password_from_the_same_window() {
    for user in ["hana@example.test", "Hana Kim+ci:x"] {
        let (b, seen) = broker(move |p| (p.kind == Kind::Username).then(|| Answer { value: user.into(), password: Some("pw".into()), remember: false }));
        let filled = fill(&git_with(&b), "auth.example.test").unwrap();
        assert!(filled.contains("password=pw\n"), "{user}: {filled}");
        let kinds: Vec<Kind> = seen.lock().unwrap().iter().map(|p| p.kind).collect();
        assert_eq!(kinds, [Kind::Username], "{user}: asked again for the password");
    }
}

#[test]
fn a_remembered_email_username_answers_its_password_prompt_next_time() {
    let (b, seen) = broker(|p| (p.kind == Kind::Username).then(|| Answer { value: "hana@example.test".into(), password: Some("pw".into()), remember: true }));
    let git = git_with(&b);
    for round in 0..3 {
        let filled = fill(&git, "mail.example.test").unwrap();
        assert!(filled.contains("password=pw\n"), "round {round}: {filled}");
    }
    assert_eq!(seen.lock().unwrap().len(), 1, "asked again although remembered");
}

#[test]
fn without_remember_it_asks_every_time_and_with_remember_only_once() {
    let (b, seen) = broker(|p| {
        (p.kind == Kind::Username).then(|| Answer {
            value: "test-user".into(),
            password: Some("test-pass".into()),
            // Decide whether to remember based on the host name.
            remember: p.target.contains("keep"),
        })
    });
    let git = git_with(&b);
    for _ in 0..2 {
        assert!(fill(&git, "ask.example.test").unwrap().contains("password=test-pass"));
    }
    assert_eq!(seen.lock().unwrap().len(), 2, "without remembering, it asks every time");

    for _ in 0..3 {
        assert!(fill(&git, "keep.example.test").unwrap().contains("password=test-pass"));
    }
    assert_eq!(seen.lock().unwrap().len(), 3, "with remembering, it asks only the first time");
    let kept: Vec<String> = b.remembered().into_iter().map(|r| format!("{}:{}", r.kind.name(), r.target)).collect();
    assert_eq!(kept, ["password:https://keep.example.test", "username:https://keep.example.test"]);

    // Forgetting makes it ask again. This is how accounts are switched.
    b.forget(Some("https://keep.example.test"));
    assert!(b.remembered().is_empty());
    fill(&git, "keep.example.test").unwrap();
    assert_eq!(seen.lock().unwrap().len(), 4);
}

#[test]
fn a_failed_login_drops_what_was_answered_from_memory() {
    let (b, seen) = broker(|p| (p.kind == Kind::Username).then(|| Answer { value: "test-user".into(), password: Some("wrong".into()), remember: true }));
    let git = git_with(&b);
    fill(&git, "wrong.example.test").unwrap();
    assert_eq!(b.remembered().len(), 2);

    // In the next operation the remembered answer was rejected by the server — it's wrong, so forget it.
    // (Something just collected and remembered within the same operation is forgotten too. That's covered by the session tests.)
    let op = b.begin();
    let (key, value) = Broker::op_env(op);
    fill(&git.clone().with_env(key, value), "wrong.example.test").unwrap();
    assert_eq!(seen.lock().unwrap().len(), 1, "answered from memory without asking");
    b.forget_used(op);
    assert!(b.remembered().is_empty());
    fill(&git, "wrong.example.test").unwrap();
    assert_eq!(seen.lock().unwrap().len(), 2, "after forgetting, it asks again");
}

#[test]
fn cancelling_makes_git_fail_instead_of_hanging() {
    let (b, seen) = broker(|_| None);
    let err = fill(&git_with(&b), "cancel.example.test").unwrap_err();
    assert_eq!(seen.lock().unwrap().len(), 1);
    assert!(err.contains("could not read Username") || err.contains("terminal prompts disabled"), "{err}");
    assert!(b.remembered().is_empty());
}

#[test]
fn only_a_helper_that_knows_the_token_is_answered() {
    let (b, seen) = broker(|_| Some(Answer { value: "secret-should-not-leak".into(), ..Default::default() }));
    // A program that doesn't know the token asks through the same door.
    let mut envs = b.env(&helper());
    for (name, value) in &mut envs {
        if name == "CTXCAIRN_ASKPASS_TOKEN" {
            *value = "0".repeat(32);
        }
    }
    let err = fill(&Git::new(std::env::temp_dir()).with_envs(envs), "token.example.test").unwrap_err();
    assert!(!err.contains("secret-should-not-leak"));
    assert!(seen.lock().unwrap().is_empty(), "a wrong token doesn't even show a dialog");
}

#[test]
fn a_helper_outside_any_operation_is_not_answered_even_from_memory() {
    let (b, seen) = broker(|p| (p.kind == Kind::Username).then(|| Answer { value: "test-user".into(), password: Some("kept-secret".into()), remember: true }));
    fill(&git_with(&b), "op.example.test").unwrap();
    assert_eq!(b.remembered().len(), 2);
    // A program that got the token (a hook of a push, say) asks with no operation, or one never begun.
    for op in [None, Some("0"), Some("999999")] {
        let mut git = Git::new(std::env::temp_dir()).with_envs(b.env(&helper()));
        if let Some(op) = op {
            git = git.with_env(Broker::op_env(1).0, op.to_owned());
        }
        let out = fill(&git, "op.example.test");
        assert!(!format!("{out:?}").contains("kept-secret"), "{op:?}");
    }
    assert_eq!(seen.lock().unwrap().len(), 1, "no dialog for them either");
}

#[test]
fn an_operation_for_one_host_gets_nothing_remembered_for_another() {
    let (b, seen) = broker(|p| {
        (p.kind == Kind::Username).then(|| Answer { value: "test-user".into(), password: Some("other-pass".into()), remember: true })
    });
    // Remembered while working with the other host.
    fill(&git_with(&b), "other.example.test").unwrap();
    assert_eq!(seen.lock().unwrap().len(), 1);

    // An operation for this host (a hook it runs, say) asking about the other one gets a dialog, not the answer.
    let op = b.begin_for(&["https://this.example.test/x.git".to_owned()]);
    let (key, value) = Broker::op_env(op);
    let git = Git::new(std::env::temp_dir()).with_envs(b.env(&helper())).with_env(key, value);
    fill(&git, "other.example.test").unwrap();
    assert_eq!(seen.lock().unwrap().len(), 2, "asked again rather than answered from memory");

    // An operation for the other host is answered from memory.
    let op = b.begin_for(&["https://other.example.test/x.git".to_owned()]);
    let (key, value) = Broker::op_env(op);
    let git = Git::new(std::env::temp_dir()).with_envs(b.env(&helper())).with_env(key, value);
    let filled = fill(&git, "other.example.test").unwrap();
    assert!(filled.contains("password=other-pass\n"), "{filled}");
    assert_eq!(seen.lock().unwrap().len(), 2);
}
