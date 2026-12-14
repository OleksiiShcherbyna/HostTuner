//! A small HTTP server for one person on this computer. It listens on the loopback address
//! only, and every request has to prove it comes from the page this program opened.
use crate::{random_hex, state::App};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

const HEAD_LIMIT: u64 = 16 * 1024;
const BODY_LIMIT: usize = 512 * 1024;
const CONNECTIONS: usize = 32;
/// Without a request for this long and nothing running, the program stops.
const IDLE: Duration = Duration::from_secs(30 * 60);

const HTML: &str = include_str!("ui/index.html");
const CSS: &str = include_str!("ui/style.css");
const SCRIPT: &str = include_str!("ui/app.js");

struct Secrets {
    port: u16,
    /// Sent by the page with every request.
    token: String,
    /// Lets the browser reload the page. Cookies are shared by every port on 127.0.0.1, so it
    /// only gets the page without the token; the tab keeps the token in its own storage.
    cookie: String,
    /// In the address that opens the browser; good for one use, because other users of this
    /// computer can see command lines.
    ticket: Mutex<Option<String>>,
}

struct Shared {
    secrets: Secrets,
    app: Arc<App>,
    last: Mutex<Instant>,
    open: AtomicUsize,
}

pub struct Server {
    listener: TcpListener,
    shared: Arc<Shared>,
}

#[derive(Debug, Default)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub query: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Request {
    /// The value of a header that appears exactly once.
    fn header(&self, name: &str) -> Option<&str> {
        let mut found = self
            .headers
            .iter()
            .filter(|(n, _)| n.eq_ignore_ascii_case(name));
        let value = found.next()?;
        found.next().is_none().then_some(value.1.as_str())
    }
}

#[derive(Debug)]
pub struct Response {
    pub status: u16,
    pub kind: &'static str,
    pub body: Vec<u8>,
    pub headers: Vec<(&'static str, String)>,
}

impl Response {
    fn json(value: &Value) -> Self {
        Self {
            status: 200,
            kind: "application/json",
            body: value.to_string().into_bytes(),
            headers: Vec::new(),
        }
    }
    fn refuse(status: u16, message: &str) -> Self {
        Self {
            status,
            ..Self::json(&json!({ "error": message }))
        }
    }
}

/// Comparison that takes the same time wherever the first difference is.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

pub fn read_request(stream: impl Read) -> Result<Request, &'static str> {
    let mut reader = BufReader::new(stream);
    let mut head = Vec::new();
    {
        let mut limited = (&mut reader).take(HEAD_LIMIT);
        loop {
            let start = head.len();
            let n = limited
                .read_until(b'\n', &mut head)
                .map_err(|_| "read error")?;
            if n == 0 {
                return Err("incomplete request");
            }
            if matches!(&head[start..], b"\r\n" | b"\n") {
                break;
            }
        }
    }
    let head = std::str::from_utf8(&head).map_err(|_| "bad request")?;
    let mut lines = head.lines();
    let mut first = lines.next().ok_or("bad request")?.split(' ');
    let method = first.next().unwrap_or_default().to_owned();
    let target = first.next().ok_or("bad request")?;
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let mut request = Request {
        method,
        path: path.to_owned(),
        query: query.to_owned(),
        ..Request::default()
    };
    for line in lines.filter(|l| !l.is_empty()) {
        let (name, value) = line.split_once(':').ok_or("bad header")?;
        request
            .headers
            .push((name.to_owned(), value.trim().to_owned()));
    }
    if request.header("transfer-encoding").is_some() {
        return Err("unsupported encoding");
    }
    let length = match request.header("content-length") {
        Some(v) => v.parse::<usize>().map_err(|_| "bad length")?,
        None => 0,
    };
    if length > BODY_LIMIT {
        return Err("too large");
    }
    request.body = vec![0; length];
    reader
        .read_exact(&mut request.body)
        .map_err(|_| "incomplete body")?;
    Ok(request)
}

fn page(secrets: &Secrets, token: &str) -> Response {
    let nonce = random_hex(16);
    // The token and the nonce are hexadecimal, and the files are part of the program.
    let html = HTML
        .replace("__STYLE__", CSS)
        .replace("__SCRIPT__", SCRIPT)
        .replace("__NONCE__", &nonce)
        .replace("__TOKEN__", token);
    Response {
        status: 200,
        kind: "text/html; charset=utf-8",
        body: html.into_bytes(),
        headers: vec![
            (
                "Content-Security-Policy",
                format!(
                    "default-src 'none'; script-src 'nonce-{nonce}'; style-src 'unsafe-inline'; \
                     connect-src 'self'; img-src data:; base-uri 'none'; form-action 'none'; \
                     frame-ancestors 'none'"
                ),
            ),
            (
                "Set-Cookie",
                format!(
                    "twc{}={}; HttpOnly; SameSite=Strict; Path=/",
                    secrets.port, secrets.cookie
                ),
            ),
        ],
    }
}

fn respond(shared: &Shared, request: &Request) -> Response {
    let secrets = &shared.secrets;
    let host = format!("127.0.0.1:{}", secrets.port);
    // A web site that points its own name at 127.0.0.1 sends a different Host.
    if request.header("host") != Some(host.as_str()) {
        return Response::refuse(403, "wrong host");
    }
    let origin = request.header("origin");
    if origin.is_some_and(|o| o != format!("http://{host}")) {
        return Response::refuse(403, "wrong origin");
    }
    match (request.method.as_str(), request.path.as_str()) {
        ("GET", "/") => {
            let name = format!("twc{}=", secrets.port);
            let cookie = request.header("cookie").is_some_and(|c| {
                c.split(';')
                    .filter_map(|p| p.trim().strip_prefix(&name))
                    .any(|v| same(v, &secrets.cookie))
            });
            let mut ticket = secrets.ticket.lock().unwrap_or_else(|e| e.into_inner());
            let used = request.query.strip_prefix("t=");
            let fresh = matches!((ticket.as_deref(), used), (Some(a), Some(b)) if same(a, b));
            if fresh {
                *ticket = None;
            }
            if fresh {
                page(secrets, &secrets.token)
            } else if cookie {
                page(secrets, "")
            } else {
                Response::refuse(
                    403,
                    "Open the address that twc printed. It works once; start twc again for a new one.",
                )
            }
        }
        ("POST", path) => {
            if origin.is_none() {
                return Response::refuse(403, "no origin");
            }
            if !request
                .header("x-twc-token")
                .is_some_and(|t| same(t, &secrets.token))
            {
                return Response::refuse(403, "wrong token");
            }
            let body: Value = if request.body.is_empty() {
                Value::Null
            } else {
                match serde_json::from_slice(&request.body) {
                    Ok(v) => v,
                    Err(_) => return Response::refuse(400, "bad JSON"),
                }
            };
            match api(&shared.app, path, &body) {
                Ok(value) => Response::json(&value),
                Err(message) => Response::refuse(400, &message),
            }
        }
        _ => Response::refuse(404, "not found"),
    }
}

fn api(app: &Arc<App>, path: &str, body: &Value) -> Result<Value, String> {
    let id = || body["id"].as_u64().ok_or_else(|| "no id".to_owned());
    Ok(match path {
        "/api/state" => app.snapshot(),
        "/api/server" => json!({ "id": app.put_server(body)? }),
        "/api/remove" => {
            app.remove_server(id()?)?;
            json!({})
        }
        "/api/overview" => json!({ "overview": app.overview(id()?) }),
        "/api/start" => json!({ "jobs": app.start(body)? }),
        "/api/job" => json!(app.job(id()?).ok_or("no such job")?),
        "/api/trust" => {
            let fingerprints: Vec<String> =
                serde_json::from_value(body["fingerprints"].clone()).map_err(|e| e.to_string())?;
            app.trust(id()?, &fingerprints)?;
            json!({})
        }
        "/api/settings" => {
            app.set_bin_dir(body["bin_dir"].as_str().unwrap_or_default());
            json!({})
        }
        "/api/quit" => json!({ "quit": true }),
        _ => return Err("not found".into()),
    })
}

fn write_response(mut stream: impl Write, response: &Response) -> std::io::Result<()> {
    let reason = match response.status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        _ => "Not Found",
    };
    let mut head = format!(
        "HTTP/1.1 {} {reason}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\
         Cache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\n\
         Referrer-Policy: no-referrer\r\nCross-Origin-Resource-Policy: same-origin\r\n",
        response.status,
        response.kind,
        response.body.len()
    );
    for (name, value) in &response.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    stream.write_all(&response.body)?;
    stream.flush()
}

fn handle(shared: &Shared, stream: TcpStream) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    let Ok(request) = read_request(&stream) else {
        return;
    };
    let response = respond(shared, &request);
    if response.status == 200 {
        *shared.last.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now();
    }
    let _ = write_response(&stream, &response);
    if response.status == 200 && request.path == "/api/quit" {
        std::process::exit(0);
    }
}

impl Server {
    pub fn bind(port: u16, app: Arc<App>) -> Result<Self, String> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))
            .map_err(|e| format!("could not listen on 127.0.0.1: {e}"))?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        Ok(Self {
            listener,
            shared: Arc::new(Shared {
                secrets: Secrets {
                    port,
                    token: random_hex(32),
                    cookie: random_hex(32),
                    ticket: Mutex::new(Some(random_hex(32))),
                },
                app,
                last: Mutex::new(Instant::now()),
                open: AtomicUsize::new(0),
            }),
        })
    }

    pub fn first_url(&self) -> String {
        let secrets = &self.shared.secrets;
        let ticket = secrets.ticket.lock().unwrap_or_else(|e| e.into_inner());
        format!(
            "http://127.0.0.1:{}/?t={}",
            secrets.port,
            ticket.as_deref().unwrap_or_default()
        )
    }

    pub fn run(self) -> Result<(), String> {
        let shared = Arc::clone(&self.shared);
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(Duration::from_secs(30));
                let idle = shared
                    .last
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .elapsed();
                if idle > IDLE && !shared.app.busy() {
                    std::process::exit(0);
                }
            }
        });
        for stream in self.listener.incoming() {
            let Ok(stream) = stream else { continue };
            let shared = Arc::clone(&self.shared);
            if shared.open.fetch_add(1, Ordering::SeqCst) >= CONNECTIONS {
                shared.open.fetch_sub(1, Ordering::SeqCst);
                continue;
            }
            std::thread::spawn(move || {
                handle(&shared, stream);
                shared.open.fetch_sub(1, Ordering::SeqCst);
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server() -> Server {
        let dir = std::env::temp_dir().join(format!("twc-test-{}", random_hex(8)));
        Server::bind(0, Arc::new(App::new(dir, None))).unwrap()
    }

    fn request(method: &str, target: &str, headers: &[(&str, &str)]) -> Request {
        let mut text = format!("{method} {target} HTTP/1.1\r\n");
        for (name, value) in headers {
            text.push_str(&format!("{name}: {value}\r\n"));
        }
        text.push_str("\r\n");
        read_request(text.as_bytes()).unwrap()
    }

    #[test]
    fn only_the_opened_page_gets_in() {
        let server = server();
        let shared = &server.shared;
        let secrets = &shared.secrets;
        assert!(server.listener.local_addr().unwrap().ip().is_loopback());
        let host = format!("127.0.0.1:{}", secrets.port);
        let origin = format!("http://{host}");
        let ticket = server.first_url().split_once('?').unwrap().1.to_owned();
        let get = |target: &str, host: &str, cookie: &str| {
            respond(
                shared,
                &request("GET", target, &[("Host", host), ("Cookie", cookie)]),
            )
            .status
        };
        assert_eq!(get("/", &host, ""), 403, "no token");
        assert_eq!(get(&format!("/?{ticket}"), "evil.example", ""), 403);
        assert_eq!(get(&format!("/?{ticket}"), &host, ""), 200);
        assert_eq!(get(&format!("/?{ticket}"), &host, ""), 403, "one use");
        let cookie = format!("a=b; twc{}={}", secrets.port, secrets.cookie);
        let reload = respond(
            shared,
            &request("GET", "/", &[("Host", &host), ("Cookie", &cookie)]),
        );
        assert_eq!(reload.status, 200);
        assert!(!String::from_utf8_lossy(&reload.body).contains(&secrets.token));

        let post = |headers: &[(&str, &str)]| {
            respond(shared, &request("POST", "/api/state", headers)).status
        };
        let token = secrets.token.as_str();
        let good = [("Host", host.as_str()), ("Origin", origin.as_str())];
        assert_eq!(post(&[good[0], good[1], ("X-TWC-Token", token)]), 200);
        assert_eq!(post(&[good[0], good[1]]), 403, "no token");
        assert_eq!(post(&[good[0], good[1], ("X-TWC-Token", "0")]), 403);
        assert_eq!(post(&[good[0], ("X-TWC-Token", token)]), 403, "no origin");
        assert_eq!(
            post(&[
                good[0],
                ("Origin", "http://evil.example"),
                ("X-TWC-Token", token)
            ]),
            403
        );
        assert_eq!(
            post(&[("Host", "localhost:1"), good[1], ("X-TWC-Token", token)]),
            403
        );
        // The cookie alone does not authorize an action.
        assert_eq!(post(&[good[0], good[1], ("Cookie", &cookie)]), 403);
    }

    #[test]
    fn the_page_is_self_contained() {
        let text = [HTML, CSS, SCRIPT].concat();
        for outside in ["https://", "//cdn", "<link ", "src=\"http", "@import"] {
            assert!(!text.contains(outside), "{outside}");
        }
        for markup in [
            "innerHTML =",
            "innerHTML=",
            "outerHTML",
            "insertAdjacentHTML",
            "document.write",
            "eval(",
        ] {
            assert!(
                !SCRIPT.contains(markup),
                "server text must only be inserted as text"
            );
        }
    }

    #[test]
    fn oversized_requests_are_refused() {
        let long = format!("GET / HTTP/1.1\r\nX: {}\r\n\r\n", "a".repeat(20_000));
        assert!(read_request(long.as_bytes()).is_err());
        let huge = "POST / HTTP/1.1\r\nContent-Length: 99999999\r\n\r\n";
        assert!(read_request(huge.as_bytes()).is_err());
    }
}
