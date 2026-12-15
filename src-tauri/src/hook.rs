//! Local hook: a tiny HTTP endpoint on 127.0.0.1 so other tools on this machine can make
//! the mascot move.
//!
//!   curl -X POST http://127.0.0.1:47815/move/celebrate -H "x-token: <token>"
//!   curl http://127.0.0.1:47815/status -H "x-token: <token>"
//!
//! Every request needs the token from config.json in the `x-token` header. Requests that
//! carry an `Origin` header (web pages) or a Host other than 127.0.0.1/localhost are refused,
//! so a website cannot reach the hook through the browser or by DNS rebinding.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Moves the hook accepts: the mascot's states. Renderers without the newer expression states
/// play the closest older one instead (see FALLBACK in src/pet.ts).
pub const MOVES: &[&str] = &[
    "idle", "welcome", "wave", "bounce", "celebrate", "think", "loading", "success", "error", "sleep",
    "look", "wink", "walk", "watch", "laugh", "cry", "shocked", "scared", "nervous", "awe", "love", "shy",
    "cheer", "clap", "dance", "angry", "protest", "yawn", "bored",
];

/// Minimum gap between two accepted moves, so a runaway script cannot flood the mascot.
const MIN_GAP: Duration = Duration::from_millis(150);

pub struct Reply {
    pub status: u16,
    pub body: String,
    /// A move to play when the request was accepted.
    pub play: Option<String>,
}

fn reply(status: u16, body: &str) -> Reply {
    Reply { status, body: body.to_string(), play: None }
}

/// Constant-time comparison, so the token cannot be guessed one character at a time.
fn same(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Decide what to do with one request. Pure, so it is easy to test.
pub fn handle(
    method: &str,
    path: &str,
    headers: &[(String, String)],
    token: &str,
    port: u16,
    status_json: impl FnOnce() -> String,
) -> Reply {
    let header = |name: &str| {
        headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.trim().to_string())
    };

    if header("origin").is_some() {
        return reply(403, r#"{"ok":false,"error":"Requests from web pages are not accepted."}"#);
    }
    let host_ok = match header("host") {
        Some(h) => h == format!("127.0.0.1:{port}") || h == format!("localhost:{port}"),
        None => false,
    };
    if !host_ok {
        return reply(403, r#"{"ok":false,"error":"Use http://127.0.0.1 with the hook port."}"#);
    }
    match header("x-token") {
        Some(t) if same(&t, token) => {}
        _ => return reply(401, r#"{"ok":false,"error":"Missing or wrong x-token header."}"#),
    }

    let path = path.split('?').next().unwrap_or("");
    match (method, path) {
        ("GET", "/status") => Reply { status: 200, body: status_json(), play: None },
        ("POST", p) if p.starts_with("/move/") => {
            let m = &p["/move/".len()..];
            if MOVES.contains(&m) {
                Reply {
                    status: 200,
                    body: format!(r#"{{"ok":true,"move":"{m}"}}"#),
                    play: Some(m.to_string()),
                }
            } else {
                Reply {
                    status: 404,
                    body: format!(
                        r#"{{"ok":false,"error":"Unknown move.","moves":[{}]}}"#,
                        MOVES.iter().map(|m| format!("\"{m}\"")).collect::<Vec<_>>().join(",")
                    ),
                    play: None,
                }
            }
        }
        (_, "/status") | (_, "/move") => reply(405, r#"{"ok":false,"error":"Use GET /status or POST /move/<name>."}"#),
        _ => reply(404, r#"{"ok":false,"error":"Not found. Use GET /status or POST /move/<name>."}"#),
    }
}

/// Bind the hook on 127.0.0.1. Tries the preferred port first, then any free port.
pub fn bind(preferred: u16) -> Option<(tiny_http::Server, u16)> {
    for port in [preferred, 0] {
        if let Ok(server) = tiny_http::Server::http(("127.0.0.1", port)) {
            let actual = server.server_addr().to_ip().map(|a| a.port()).unwrap_or(port);
            return Some((server, actual));
        }
    }
    None
}

/// Serve forever on the current thread. `token` is read on every request, so a new token
/// takes effect at once.
pub fn serve(
    server: tiny_http::Server,
    port: u16,
    token: Arc<Mutex<String>>,
    status_json: impl Fn() -> String,
    on_move: impl Fn(String),
) {
    let mut last = Instant::now() - MIN_GAP;
    for req in server.incoming_requests() {
        let headers: Vec<(String, String)> = req
            .headers()
            .iter()
            .map(|h| (h.field.as_str().as_str().to_string(), h.value.as_str().to_string()))
            .collect();
        let tok = token.lock().map(|t| t.clone()).unwrap_or_default();
        let mut r = handle(req.method().as_str(), req.url(), &headers, &tok, port, &status_json);
        if r.play.is_some() {
            if last.elapsed() < MIN_GAP {
                r = reply(429, r#"{"ok":false,"error":"Too many moves. Wait a moment."}"#);
            } else {
                last = Instant::now();
            }
        }
        let status = r.status;
        if let Some(m) = r.play.take() {
            on_move(m);
        }
        let resp = tiny_http::Response::from_string(r.body)
            .with_status_code(status)
            .with_header(tiny_http::Header::from_bytes("content-type", "application/json").unwrap())
            .with_header(tiny_http::Header::from_bytes("cache-control", "no-store").unwrap());
        let _ = req.respond(resp);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "abc123abc123abc123abc123abc123abc123";

    fn h(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    fn run(method: &str, path: &str, headers: &[(&str, &str)]) -> Reply {
        handle(method, path, &h(headers), TOKEN, 47815, || "{}".to_string())
    }

    #[test]
    fn accepts_a_move_with_token() {
        let r = run("POST", "/move/celebrate", &[("Host", "127.0.0.1:47815"), ("X-Token", TOKEN)]);
        assert_eq!(r.status, 200);
        assert_eq!(r.play.as_deref(), Some("celebrate"));
    }

    #[test]
    fn rejects_missing_or_wrong_token() {
        assert_eq!(run("POST", "/move/wave", &[("Host", "127.0.0.1:47815")]).status, 401);
        assert_eq!(run("POST", "/move/wave", &[("Host", "127.0.0.1:47815"), ("x-token", "nope")]).status, 401);
    }

    #[test]
    fn rejects_browsers_and_foreign_hosts() {
        let r = run("POST", "/move/wave", &[("Host", "127.0.0.1:47815"), ("x-token", TOKEN), ("Origin", "https://evil.example")]);
        assert_eq!(r.status, 403);
        let r = run("POST", "/move/wave", &[("Host", "evil.example:47815"), ("x-token", TOKEN)]);
        assert_eq!(r.status, 403);
    }

    #[test]
    fn unknown_move_and_routes() {
        assert_eq!(run("POST", "/move/moonwalk", &[("Host", "localhost:47815"), ("x-token", TOKEN)]).status, 404);
        assert_eq!(run("GET", "/move/wave", &[("Host", "localhost:47815"), ("x-token", TOKEN)]).status, 404);
        assert_eq!(run("GET", "/status", &[("Host", "localhost:47815"), ("x-token", TOKEN)]).status, 200);
        assert_eq!(run("DELETE", "/status", &[("Host", "localhost:47815"), ("x-token", TOKEN)]).status, 405);
    }
}
