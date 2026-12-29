//! Dev bridge — lets the UI running in a browser read a real repository.
//!
//!     cargo run -p ctxcairn-devserver            # 127.0.0.1:1430
//!
//! In the app (Tauri) the UI calls the core directly. A browser has no such path, so this
//! exposes the same command dispatch (`ctxcairn_session::dispatch`) over HTTP. It exists so
//! the UI can be built with browser dev tools, and **is never shipped.**
//!
//! This server will read any repository on this machine, so it blocks other web pages from
//! calling it: it listens only on 127.0.0.1, requires a header (`x-ctxcairn-dev`) that browsers
//! cannot attach cross-origin, and rejects requests whose `Origin` is not the UI dev server.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ctxcairn_session::{Event, Manager, dispatch};
use serde_json::{Value, json};

const ADDRESS: &str = "127.0.0.1:1430";
const ALLOWED_ORIGINS: [&str; 2] = ["http://localhost:1420", "http://127.0.0.1:1420"];
/// Host names a request may carry: the UI dev server's, which the proxy passes on, and the bridge's own.
const ALLOWED_HOSTS: [&str; 4] = ["localhost:1420", "127.0.0.1:1420", "localhost:1430", "127.0.0.1:1430"];
/// Edit mode sends whole files of up to 5 MB (saving, keeping drafts); JSON escaping can grow that several times.
const MAX_BODY: usize = 32 * 1024 * 1024;
const MAX_HEADER_LINE: usize = 16 * 1024;
const MAX_HEADERS: usize = 100;

/// The events still kept, numbered from `dropped`: the oldest go once there are many, so a long session doesn't grow
/// without end. A UI that fell that far behind gets what is left.
#[derive(Default)]
struct Events {
    dropped: usize,
    list: std::collections::VecDeque<Event>,
}

const MAX_EVENTS: usize = 10_000;

impl Events {
    fn push(&mut self, event: Event) {
        self.list.push_back(event);
        if self.list.len() > MAX_EVENTS {
            self.list.pop_front();
            self.dropped += 1;
        }
    }
}

fn main() -> std::io::Result<()> {
    // If git invoked this program as its password helper, do only that and exit.
    ctxcairn_session::run_askpass_helper();
    // Events are numbered and queued; the UI polls for "everything after this number".
    let events: Arc<Mutex<Events>> = Arc::new(Mutex::new(Events::default()));
    let sink = events.clone();
    let manager = Arc::new(Manager::new(move |e| sink.lock().unwrap_or_else(|p| p.into_inner()).push(e)));
    // The app keeps commit data of large repositories in its cache folder. The bridge does so only when told where.
    if let Some(dir) = std::env::var_os("CTXCAIRN_CACHE_DIR") {
        manager.set_cache_dir(dir.into());
    }
    // Unsaved edits of the browser UI. A dedicated subfolder keeps the caller's existing directory permissions intact.
    if let Some(dir) = resolve_draft_dir(std::env::var_os("CTXCAIRN_DRAFT_DIR"), std::env::home_dir()) {
        manager.set_draft_dir(dir);
    }
    ctxcairn_session::warm_up();

    let listener = TcpListener::bind(ADDRESS)?;
    eprintln!("ctxcairn dev bridge: http://{ADDRESS}  (start the UI with `just ui`)");
    for stream in listener.incoming().flatten() {
        let (manager, events) = (manager.clone(), events.clone());
        std::thread::spawn(move || {
            let _ = serve(stream, &manager, &events);
        });
    }
    Ok(())
}

fn read_bounded_line(reader: &mut impl BufRead, max_bytes: usize) -> std::io::Result<String> {
    let mut buf = Vec::new();
    let n = reader.take((max_bytes + 1) as u64).read_until(b'\n', &mut buf)?;
    if n > max_bytes {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "line too long"));
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

fn serve(stream: TcpStream, manager: &Manager, events: &Mutex<Events>) -> std::io::Result<()> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let mut reader = BufReader::new(stream.try_clone()?);
    let request_line = match read_bounded_line(&mut reader, MAX_HEADER_LINE) {
        Ok(line) => line,
        Err(e) if e.kind() == std::io::ErrorKind::InvalidData => {
            return respond(stream, 400, &json!({ "error": { "code": "bad-request", "message": "request line too long" } }));
        }
        Err(e) => return Err(e),
    };
    let mut parts = request_line.split_whitespace();
    let (method, target) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));

    let (mut length, mut trusted, mut origin_ok, mut host_ok, mut host_seen) = (0usize, false, true, false, false);
    let mut header_count = 0usize;
    loop {
        let line = match read_bounded_line(&mut reader, MAX_HEADER_LINE) {
            Ok(line) => line,
            Err(e) if e.kind() == std::io::ErrorKind::InvalidData => {
                return respond(stream, 431, &json!({ "error": { "code": "bad-request", "message": "header too large" } }));
            }
            Err(e) => return Err(e),
        };
        if line.is_empty() || line.trim().is_empty() {
            break;
        }
        header_count += 1;
        if header_count > MAX_HEADERS {
            return respond(stream, 431, &json!({ "error": { "code": "bad-request", "message": "too many headers" } }));
        }
        let Some((name, value)) = line.split_once(':') else { continue };
        let value = value.trim();
        match name.to_ascii_lowercase().as_str() {
            "content-length" => match value.parse() {
                Ok(n) => length = n,
                Err(_) => return respond(stream, 400, &json!({ "error": { "code": "bad-request", "message": "bad content-length" } })),
            },
            "x-ctxcairn-dev" => trusted = value == "1",
            // A page whose own name was pointed at this address (DNS rebinding) sends its own name here, and no Origin
            // on a GET: only the bridge's own names are answered. Reject duplicate Host headers too.
            "host" => {
                host_ok = !host_seen && ALLOWED_HOSTS.contains(&value.to_ascii_lowercase().as_str());
                host_seen = true;
            }
            // Every Origin given must be allowed, not just the last one.
            "origin" => origin_ok &= ALLOWED_ORIGINS.contains(&value),
            _ => {}
        }
    }
    if !trusted || !origin_ok || !host_ok {
        return respond(stream, 403, &json!({ "error": { "code": "forbidden", "message": "the dev bridge only accepts calls from the UI dev server" } }));
    }
    if length > MAX_BODY {
        return respond(stream, 413, &json!({ "error": { "code": "bad-request", "message": "request too large" } }));
    }
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body)?;

    let path = target.split('?').next().unwrap_or("");
    match (method, path.strip_prefix("/rpc/")) {
        ("POST", Some(command)) => {
            let input: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            match dispatch(manager, command, input) {
                Ok(value) => respond(stream, 200, &json!({ "ok": value })),
                Err(error) => respond(stream, 200, &json!({ "error": error })),
            }
        }
        ("GET", None) if path == "/events" => {
            // `after=5`, also among other parameters (`?after=5&x=1`).
            let query = target.split_once('?').map_or("", |(_, q)| q);
            let after: usize = query.split('&').find_map(|pair| pair.strip_prefix("after=")?.parse().ok()).unwrap_or(0);
            let all = events.lock().unwrap_or_else(|p| p.into_inner());
            let fresh: Vec<&Event> = all.list.iter().skip(after.saturating_sub(all.dropped)).collect();
            respond(stream, 200, &json!({ "next": all.dropped + all.list.len(), "events": fresh }))
        }
        _ => respond(stream, 404, &json!({ "error": { "code": "not-found", "message": "no such endpoint" } })),
    }
}

fn respond(mut stream: TcpStream, status: u16, body: &Value) -> std::io::Result<()> {
    let body = body.to_string();
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        413 => "Payload Too Large",
        431 => "Request Header Fields Too Large",
        _ => "Error",
    };
    write!(
        stream,
        "HTTP/1.1 {status} {reason}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    )
}

/// Resolves the devserver's draft storage directory. When `CTXCAIRN_DRAFT_DIR` points to an existing folder,
/// drafts live in a `drafts` subfolder so securing it to owner-only permissions never alters the parent folder.
fn resolve_draft_dir(env: Option<std::ffi::OsString>, home: Option<std::path::PathBuf>) -> Option<std::path::PathBuf> {
    env.map(|dir| std::path::PathBuf::from(dir).join("drafts")).or_else(|| home.map(|h| h.join(".ctxcairn-dev-drafts")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_draft_dir_uses_dedicated_subfolder_and_preserves_parent_mode() {
        let base = std::env::temp_dir().join(format!("ctxcairn-devserver-drafts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&base, std::fs::Permissions::from_mode(0o750)).unwrap();
        }
        let resolved = resolve_draft_dir(Some(base.as_os_str().to_owned()), None).unwrap();
        assert_eq!(resolved, base.join("drafts"));

        let work = base.join("work");
        std::fs::create_dir_all(&work).unwrap();
        std::fs::write(work.join("note.txt"), "hello").unwrap();

        let manager = Manager::new(|_| {});
        manager.set_draft_dir(resolved.clone());
        let summary = dispatch(&manager, "open_repo", json!({ "path": work, "asFolder": true })).unwrap();
        let session = summary["session"].as_u64().unwrap();
        dispatch(
            &manager,
            "draft_save",
            json!({ "session": session, "path": "note.txt", "text": "edited", "base": "t1", "encoding": "UTF-8", "eol": "lf", "bom": false, "keep": [] }),
        )
        .unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(base.metadata().unwrap().permissions().mode() & 0o777, 0o750, "parent directory mode must stay intact");
            assert_eq!(resolved.metadata().unwrap().permissions().mode() & 0o777, 0o700, "child draft directory must be owner-only");
            let file = std::fs::read_dir(&resolved).unwrap().next().unwrap().unwrap().path();
            assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600, "draft file must be owner-only");
        }
        let _ = std::fs::remove_dir_all(&base);
    }
}
