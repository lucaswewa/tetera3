//! The lab's network (P2.21, ADR-0033), each server on loopback alone, on a port the system
//! picks. A server that asks for the token refuses a call without it, or with a wrong one,
//! with 401, and answers one with it: every kind of affordance, a route its crate merges, a
//! WebSocket that gives it in its first message. The Thing Descriptions, discovery, the docs
//! and the app's files answer anyone. The binary makes the token's file on its first start
//! that needs one, in a folder only LocalSystem, the administrators and its owner may read,
//! keeps it, and asks every Thing's affordance for it; on loopback without a token, it
//! answers anyone, as in M1; on the lab's network without one, or with its token's folder
//! one it can't restrict, it won't start.

mod common;

use common::{Answer, Run, Scratch};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread::JoinHandle;
use std::time::Duration;
use teta_wot::Principal;
use teta_wot::http::Subscriber;
use teta_wot::http::axum::Router;
use teta_wot::http::axum::extract::Path as UrlPath;
use teta_wot::http::axum::routing::get;
use tetera_api_core::ThingSet;
use tetera_ext_api::core::{Cancel, Clock, SystemClock};
use tetera_server::config::Folders;
use tetera_server::network::{Network, Settings, token_file};
use tetera_server::web::WebRoot;

/// How long a test waits for an answer before it fails: a net for what would hang, on a
/// loaded machine, never a measure.
const NET: Duration = Duration::from_secs(60);

/// How often [`until`] asks again.
const POLL: Duration = Duration::from_millis(10);

/// What `ask` gives once it gives anything, asked every [`POLL`] until it does, for up to
/// [`NET`] on the system's clock.
fn until<T>(what: &str, mut ask: impl FnMut() -> Option<T>) -> T {
    let clock = SystemClock::new();
    let deadline = clock.now().saturating_add(NET);
    let never = Cancel::new();
    loop {
        if let Some(found) = ask() {
            return found;
        }
        assert!(clock.now() < deadline, "{what} didn't come within {NET:?}");
        let _ = clock.wait_for(POLL, &never);
    }
}

/// What teta-wot's bearer security challenges a refused call with.
const CHALLENGE: &str = "bearer realm=\"teta-wot\"";

/// A Thing for the tests: a property, an action, and a stream of binary messages.
#[derive(teta_wot::Thing)]
struct Probe {
    /// How bright it is.
    #[property(default = 1)]
    level: teta_wot::Prop<i64>,
}

#[teta_wot::thing_impl]
impl Probe {
    /// Says who asked.
    #[action]
    async fn sign(&self) -> String {
        who()
    }

    /// Sends who the client is, once.
    #[binary_stream]
    async fn names(&self, subscriber: Subscriber<()>) {
        let id = subscriber.principal().id().unwrap_or("anyone").to_owned();
        subscriber.send(id.into_bytes());
        subscriber.closed().await;
    }
}

/// Who sent the request being answered: `bearer` for the token's, and `anyone` for anyone's.
fn who() -> String {
    Principal::current().id().unwrap_or("anyone").to_owned()
}

/// `method path` on `address` with `headers`, and `body` if it isn't empty, over a
/// connection of its own, closed after.
fn call(address: &str, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> Answer {
    let mut stream = TcpStream::connect(address).unwrap();
    stream.set_read_timeout(Some(NET)).unwrap();
    let mut head = format!("{method} {path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n");
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    match (method, body.len()) {
        ("GET" | "HEAD", 0) => {}
        (_, n) => head.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {n}\r\n"
        )),
    }
    stream
        .write_all(format!("{head}\r\n{body}").as_bytes())
        .unwrap();
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).unwrap();
    let end = (answer.windows(4))
        .position(|w| w == b"\r\n\r\n")
        .unwrap_or(answer.len());
    let (status, headers) = split_head(&answer[..end]);
    Answer {
        status,
        headers,
        body: answer.get(end + 4..).unwrap_or_default().to_vec(),
    }
}

/// A head's status line, and its headers, a line each, in lower case.
fn split_head(head: &[u8]) -> (String, String) {
    let head = String::from_utf8_lossy(head);
    let (status, headers) = head.split_once("\r\n").unwrap_or((&head, ""));
    (status.to_owned(), headers.to_lowercase())
}

/// The head of `GET path`'s answer alone, read up to its blank line, for a stream that never
/// ends: its status line and its headers.
fn head_of(address: &str, path: &str, headers: &[(&str, &str)]) -> (String, String) {
    let (stream, status, headers) = upgrade_or_head(address, path, headers);
    drop(stream);
    (status, headers)
}

/// Asks for `path` on `address` with `headers`, and reads the answer's head alone, a byte at
/// a time, so that nothing after it is taken: the connection, the status line and the
/// headers.
fn upgrade_or_head(
    address: &str,
    path: &str,
    headers: &[(&str, &str)],
) -> (TcpStream, String, String) {
    let mut stream = TcpStream::connect(address).unwrap();
    stream.set_read_timeout(Some(NET)).unwrap();
    let mut head = format!("GET {path} HTTP/1.1\r\nHost: {address}\r\n");
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    stream.write_all(format!("{head}\r\n").as_bytes()).unwrap();
    let mut read = Vec::new();
    let mut byte = [0u8; 1];
    while !read.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte).expect("the answer's head");
        read.push(byte[0]);
    }
    let (status, headers) = split_head(&read[..read.len() - 4]);
    (stream, status, headers)
}

/// The headers that ask for a WebSocket, as a browser's do.
const UPGRADE: [(&str, &str); 4] = [
    ("Upgrade", "websocket"),
    ("Connection", "Upgrade"),
    ("Sec-WebSocket-Key", "dGhlIHNhbXBsZSBub25jZQ=="),
    ("Sec-WebSocket-Version", "13"),
];

/// A WebSocket to `path` on `address`, asked for with `headers` beside [`UPGRADE`]: the
/// answer's status line, and the socket if it was switched to one.
fn open_socket(address: &str, path: &str, headers: &[(&str, &str)]) -> (String, Option<TcpStream>) {
    let mut all = UPGRADE.to_vec();
    all.extend_from_slice(headers);
    let (stream, status, _) = upgrade_or_head(address, path, &all);
    let switched = status.contains("101");
    (status, switched.then_some(stream))
}

/// Sends `text` on `socket` as a client does: one text frame, masked.
fn send_text(socket: &mut TcpStream, text: &str) {
    let payload = text.as_bytes();
    assert!(payload.len() < 126, "one short frame");
    let mask = [0x37, 0xfa, 0x21, 0x3d];
    let mut frame = vec![0x81, 0x80 | payload.len() as u8];
    frame.extend(mask);
    frame.extend((payload.iter().enumerate()).map(|(i, byte)| byte ^ mask[i % 4]));
    socket.write_all(&frame).unwrap();
}

/// The next frame `socket` is sent that is binary or a close, the others passed over: its
/// opcode, 2 or 8, and its payload.
fn next_frame(socket: &mut TcpStream) -> (u8, Vec<u8>) {
    loop {
        let mut head = [0u8; 2];
        socket.read_exact(&mut head).expect("a frame");
        let opcode = head[0] & 0x0f;
        let length = match head[1] & 0x7f {
            126 => {
                let mut length = [0u8; 2];
                socket.read_exact(&mut length).unwrap();
                usize::from(u16::from_be_bytes(length))
            }
            127 => {
                let mut length = [0u8; 8];
                socket.read_exact(&mut length).unwrap();
                usize::try_from(u64::from_be_bytes(length)).unwrap()
            }
            length => usize::from(length),
        };
        let mut payload = vec![0u8; length];
        socket.read_exact(&mut payload).unwrap();
        if opcode == 2 || opcode == 8 {
            return (opcode, payload);
        }
    }
}

/// A test's server in this process: a probe Thing and a route of its crate's under the API's
/// prefix, and an app at the root, built by the assembly's `server` with `network`, on a
/// port the system picked; with its data root and its app in a folder of its own. Stopped,
/// and waited for, when it drops.
struct Lab {
    /// Where it listens.
    address: String,
    /// The token, if its network asks for one, as its file holds it.
    token: Option<String>,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
    _scratch: Scratch,
}

impl Lab {
    /// Serves with `settings`, made into a network for its data root, as the server's start
    /// makes one.
    fn new(name: &str, settings: &Settings) -> Self {
        let scratch = Scratch::new(name);
        let folders = Folders::in_root(&scratch.0.join("data"));
        let network = Network::new(settings, &folders).expect("the network");
        let token = std::fs::read_to_string(token_file(&folders))
            .ok()
            .map(|text| text.trim().to_owned());
        assert_eq!(token.is_some(), network.asks_for_token());
        let app = scratch.0.join("app");
        std::fs::create_dir_all(app.join("assets")).unwrap();
        std::fs::write(app.join("index.html"), "<!doctype html>").unwrap();
        std::fs::write(app.join("assets").join("index-1.js"), "export {}").unwrap();
        let app = WebRoot::new(&app).unwrap();
        // Bound now: a connection made before the server answers waits for it.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let thread = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async move {
                let file =
                    |UrlPath(name): UrlPath<String>| async move { format!("{name} by {}", who()) };
                let set = ThingSet::new()
                    .thing("probe", Probe::default())
                    .routes(Router::new().route("/files/{name}", get(file)));
                let server = tetera_server::assembly::server(
                    vec![("tetera-api-test", set)],
                    Some(app),
                    &network,
                )
                .expect("the server builds");
                let listener = tokio::net::TcpListener::from_std(listener).unwrap();
                let stopped = async move {
                    let _ = stopped.await;
                };
                server.serve_with(listener, stopped).await.unwrap();
            });
        });
        Self {
            address,
            token,
            stop: Some(stop),
            thread: Some(thread),
            _scratch: scratch,
        }
    }

    /// `Authorization: Bearer <token>`.
    fn bearer(&self) -> String {
        format!("Bearer {}", self.token.as_deref().expect("a token"))
    }

    fn call(&self, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> Answer {
        call(&self.address, method, path, headers, body)
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Every kind of call the probe answers, but its socket and its stream: the method, the path,
/// the body, and the status it is answered with when it is let in.
const CALLS: [(&str, &str, &str, &str); 7] = [
    ("GET", "/api/v1/probe/level", "", "200 OK"),
    ("PUT", "/api/v1/probe/level", "3", "201 Created"),
    ("GET", "/api/v1/probe/properties", "", "200 OK"),
    ("POST", "/api/v1/probe/sign", "", "201 Created"),
    ("GET", "/api/v1/probe/sign", "", "200 OK"),
    ("GET", "/api/v1/action_invocations", "", "200 OK"),
    ("GET", "/api/v1/files/notes.txt", "", "200 OK"),
];

#[track_caller]
fn refused(answer: &Answer, what: &str) {
    assert!(
        answer.status.ends_with("401 Unauthorized"),
        "{what}: {} {}",
        answer.status,
        answer.text()
    );
    assert_eq!(answer.header("www-authenticate"), Some(CHALLENGE), "{what}");
    let body: Value = serde_json::from_slice(&answer.body).unwrap();
    assert_eq!(body, json!({"detail": "Not authenticated"}), "{what}");
}

#[test]
fn a_call_without_the_token_or_with_a_wrong_one_is_refused_with_401() {
    let lab = Lab::new("network-refused", &Settings::default().with_token());
    let wrong = "Bearer 00000000000000000000000000000000";
    let basic = "Basic dXNlcjpwYXNz";
    let bare = lab.token.clone().unwrap();
    for (method, path, body, _) in CALLS {
        for headers in [
            vec![],
            vec![("Authorization", wrong)],
            vec![("Authorization", basic)],
            vec![("Authorization", bare.as_str())],
        ] {
            let answer = lab.call(method, path, &headers, body);
            refused(&answer, &format!("{method} {path} with {headers:?}"));
        }
    }
    // Refused, its value is as it was.
    let level = lab.call(
        "GET",
        "/api/v1/probe/level",
        &[("Authorization", &lab.bearer())],
        "",
    );
    assert_eq!(level.text(), "1");
    // Observing a property, by server-sent events, as the app's client does through `fetch`.
    let events = [("Accept", "text/event-stream")];
    refused(
        &lab.call("GET", "/api/v1/probe/level", &events, ""),
        "events",
    );
}

#[test]
fn with_the_token_each_call_is_answered() {
    let lab = Lab::new("network-answered", &Settings::default().with_token());
    let bearer = lab.bearer();
    let lower = bearer.replacen("Bearer", "bearer", 1);
    for (method, path, body, status) in CALLS {
        for authorization in [bearer.as_str(), lower.as_str()] {
            let answer = lab.call(method, path, &[("Authorization", authorization)], body);
            assert!(
                answer.status.ends_with(status),
                "{method} {path}: {} {}",
                answer.status,
                answer.text()
            );
        }
    }
    let with = [("Authorization", bearer.as_str())];
    assert_eq!(
        lab.call("GET", "/api/v1/probe/level", &with, "").text(),
        "3"
    );
    // Each runs as the token's bearer.
    assert_eq!(
        lab.call("GET", "/api/v1/files/notes.txt", &with, "").text(),
        "notes.txt by bearer"
    );
    let invoked: Value =
        serde_json::from_slice(&lab.call("POST", "/api/v1/probe/sign", &with, "").body).unwrap();
    let href = format!(
        "/api/v1/action_invocations/{}",
        invoked["id"].as_str().unwrap()
    );
    let ended = until("the action's end", || {
        let record: Value = serde_json::from_slice(&lab.call("GET", &href, &with, "").body).ok()?;
        (record["status"] == "completed").then_some(record)
    });
    assert_eq!(ended["output"], "bearer", "{ended}");
    // Observing, by server-sent events.
    let events = [
        ("Authorization", bearer.as_str()),
        ("Accept", "text/event-stream"),
    ];
    let (status, headers) = head_of(&lab.address, "/api/v1/probe/level", &events);
    assert!(status.ends_with("200 OK"), "{status}");
    assert!(
        headers.contains("content-type: text/event-stream"),
        "{headers}"
    );
}

#[test]
fn the_public_routes_answer_anyone_and_describe_the_token() {
    let lab = Lab::new("network-public", &Settings::default().with_token());
    for authorization in [None, Some("Bearer wrong")] {
        let headers: Vec<_> = authorization
            .map(|a| ("Authorization", a))
            .into_iter()
            .collect();
        for (path, body) in [
            ("/", Some("<!doctype html>")),
            ("/index.html", Some("<!doctype html>")),
            ("/assets/index-1.js", Some("export {}")),
            ("/api/v1/probe/", None),
            ("/api/v1/things/", None),
            ("/api/v1/thing_descriptions/", None),
            ("/.well-known/wot", None),
            ("/api/v1/directory/things", None),
            ("/openapi.json", None),
            ("/docs", None),
            ("/redoc", None),
        ] {
            let answer = lab.call("GET", path, &headers, "");
            assert!(
                answer.status.ends_with("200 OK"),
                "{path} with {authorization:?}: {}",
                answer.status
            );
            if let Some(body) = body {
                assert_eq!(answer.text(), body, "{path}");
            }
        }
    }
    // A file the app hasn't is no file, for anyone, and no call to the API.
    let missing = lab.call("GET", "/assets/none.js", &[], "");
    assert!(missing.status.contains("404"), "{}", missing.status);
    // Each says what to send.
    let td: Value =
        serde_json::from_slice(&lab.call("GET", "/api/v1/probe/", &[], "").body).unwrap();
    assert_eq!(td["security"], json!("bearer_sc"), "{td}");
    let scheme = &td["securityDefinitions"]["bearer_sc"];
    assert_eq!(scheme["scheme"], "bearer", "{td}");
    assert_eq!(scheme["in"], "header", "{td}");
    let document: Value =
        serde_json::from_slice(&lab.call("GET", "/openapi.json", &[], "").body).unwrap();
    let schemes = &document["components"]["securitySchemes"];
    assert_eq!(
        schemes["bearer"],
        json!({"type": "http", "scheme": "bearer"}),
        "{schemes}"
    );
    let read = &document["paths"]["/api/v1/probe/level"]["get"];
    assert_eq!(read["security"], json!([{"bearer": []}]), "{read}");
    assert!(read["responses"]["401"].is_object(), "{read}");
}

#[test]
fn a_websocket_gives_the_token_in_its_first_message() {
    let lab = Lab::new("network-sockets", &Settings::default().with_token());
    let first = json!({"authorization": lab.bearer()}).to_string();
    // A browser can't give a header to a WebSocket: its first message gives the token.
    let (status, socket) = open_socket(&lab.address, "/api/v1/probe/names", &[]);
    let mut socket = socket.unwrap_or_else(|| panic!("switched: {status}"));
    send_text(&mut socket, &first);
    assert_eq!(
        next_frame(&mut socket),
        (2, b"bearer".to_vec()),
        "it runs as the bearer"
    );
    // A wrong one, or a message that isn't one, closes it as a policy violation: 1008.
    for message in [
        json!({"authorization": "Bearer 00000000000000000000000000000000"}).to_string(),
        json!({"authorization": lab.token}).to_string(),
        "{}".to_owned(),
    ] {
        for path in ["/api/v1/probe/names", "/api/v1/probe/ws"] {
            let (status, socket) = open_socket(&lab.address, path, &[]);
            let mut socket = socket.unwrap_or_else(|| panic!("{path}: switched: {status}"));
            send_text(&mut socket, &message);
            let (opcode, payload) = next_frame(&mut socket);
            assert_eq!(opcode, 8, "{path}: {message}: a close");
            assert_eq!(payload[..2], 1008u16.to_be_bytes(), "{path}: {message}");
        }
    }
    // A client that can give a header gives it to the upgrade, which is then checked as any
    // call is.
    let bearer = lab.bearer();
    let (status, socket) = open_socket(
        &lab.address,
        "/api/v1/probe/names",
        &[("Authorization", &bearer)],
    );
    let mut socket = socket.unwrap_or_else(|| panic!("switched: {status}"));
    assert_eq!(next_frame(&mut socket), (2, b"bearer".to_vec()));
    let wrong = [("Authorization", "Bearer 00000000000000000000000000000000")];
    let (status, socket) = open_socket(&lab.address, "/api/v1/probe/names", &wrong);
    assert!(status.ends_with("401 Unauthorized"), "{status}");
    assert!(socket.is_none());
}

#[test]
fn on_loopback_without_a_token_anyone_may_call_as_in_m1() {
    let lab = Lab::new("network-open", &Settings::default());
    assert_eq!(lab.token, None, "no token is made");
    for (method, path, body, status) in CALLS {
        let answer = lab.call(method, path, &[], body);
        assert!(
            answer.status.ends_with(status),
            "{method} {path}: {} {}",
            answer.status,
            answer.text()
        );
    }
    assert_eq!(
        lab.call("GET", "/api/v1/files/notes.txt", &[], "").text(),
        "notes.txt by anyone"
    );
    let td: Value =
        serde_json::from_slice(&lab.call("GET", "/api/v1/probe/", &[], "").body).unwrap();
    assert_eq!(td["security"], json!("no_security"), "{td}");
    let document: Value =
        serde_json::from_slice(&lab.call("GET", "/openapi.json", &[], "").body).unwrap();
    let components = &document["components"];
    assert!(components.get("securitySchemes").is_none(), "{components}");
    let (status, socket) = open_socket(&lab.address, "/api/v1/probe/names", &[]);
    let mut socket = socket.unwrap_or_else(|| panic!("switched: {status}"));
    assert_eq!(
        next_frame(&mut socket),
        (2, b"anyone".to_vec()),
        "no first message needed"
    );
}

/// The binary's configuration, in `scratch`: on a port the system picks, logging to its file,
/// with `network` as its `[network]` table.
fn config(scratch: &Scratch, network: &str) -> String {
    let path = scratch.config(&format!("[server]\nport = 0\n[network]\n{network}"));
    path.to_str().unwrap().to_owned()
}

/// The token's file in `scratch`'s data root, and what it holds, if it is there.
fn kept(scratch: &Scratch) -> (PathBuf, Option<String>) {
    let file = token_file(&Folders::in_root(&scratch.0.join("data")));
    let text = std::fs::read_to_string(&file).ok();
    (file, text)
}

/// Windows' own `icacls`, by its full path, as the tests set and read permissions with it.
fn icacls() -> Command {
    let system = PathBuf::from(std::env::var_os("SystemRoot").expect("Windows")).join("System32");
    let mut command = Command::new(system.join("icacls.exe"));
    command.current_dir(system).stdin(Stdio::null());
    command
}

/// Sets `path`'s permissions with `icacls`, as an administrator might.
fn set(path: &Path, args: &[&str]) {
    let output = icacls().arg(path).args(args).output().unwrap();
    assert!(
        output.status.success(),
        "icacls {} {args:?}: {}",
        path.display(),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// `path`'s permissions, as `icacls /save` writes them in SDDL into a file of `scratch`'s:
/// the DACL's flags, with `P` if it inherits nothing, and its entries.
fn permissions(path: &Path, scratch: &Scratch) -> (String, BTreeSet<String>) {
    let saved = scratch.0.join("saved.acl");
    let output = icacls()
        .arg(path)
        .arg("/save")
        .arg(&saved)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let bytes = std::fs::read(&saved).unwrap();
    std::fs::remove_file(&saved).unwrap();
    // UTF-16, as `icacls` writes it: the path's name, then its DACL.
    let (pairs, _) = bytes.as_chunks::<2>();
    let units: Vec<u16> = pairs.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
    let text = String::from_utf16(&units).unwrap();
    let dacl = (text.lines())
        .find_map(|line| line.trim().strip_prefix("D:"))
        .unwrap_or_else(|| panic!("no DACL in {text:?}"));
    let (flags, entries) = dacl.split_once('(').unwrap_or((dacl, ""));
    let entries = (entries.trim_end_matches(')').split(")("))
        .filter(|entry| !entry.is_empty())
        .map(str::to_owned)
        .collect();
    (flags.to_owned(), entries)
}

/// That the token's folder in `scratch`'s data root inherits nothing and grants full control
/// to LocalSystem, the administrators and its owner alone, and its file the same, inherited.
fn assert_restricted(scratch: &Scratch) {
    let (file, _) = kept(scratch);
    let (flags, granted) = permissions(file.parent().unwrap(), scratch);
    assert!(
        flags.contains('P'),
        "the folder inherits nothing: D:{flags}"
    );
    let folder = ["A;OICI;FA;;;SY", "A;OICI;FA;;;BA", "A;OICI;FA;;;OW"];
    assert_eq!(granted, BTreeSet::from(folder.map(str::to_owned)));
    let (_, granted) = permissions(&file, scratch);
    let inherited = ["A;ID;FA;;;SY", "A;ID;FA;;;BA", "A;ID;FA;;;OW"];
    assert_eq!(granted, BTreeSet::from(inherited.map(str::to_owned)));
}

#[test]
fn the_binary_makes_the_tokens_file_on_its_first_start_and_keeps_it() {
    let scratch = Scratch::new("network-binary");
    let config = config(&scratch, "token = true\n");
    let (file, none) = kept(&scratch);
    assert_eq!(none, None);
    // What it says of the token is at info, whatever the test run's RUST_LOG says.
    let start = || {
        let mut command = Run::server(&["--config", &config]);
        command.env_remove("RUST_LOG");
        Run::spawn(command)
    };
    let mut first = start();
    let address = first.address().expect("it serves");
    assert!(address.starts_with("127.0.0.1:"), "on loopback: {address}");
    let (_, text) = kept(&scratch);
    let text = text.expect("made on the first start");
    let token = text.trim().to_owned();
    assert_eq!(token.len(), 32, "{text:?}");
    assert_restricted(&scratch);
    let bearer = format!("Bearer {token}");
    let port = address.rsplit(':').next().unwrap().to_owned();
    let with = [("Authorization", bearer.as_str())];
    let answer = call(&address, "GET", "/api/v1/system/port", &with, "");
    assert!(answer.status.ends_with("200 OK"), "{}", answer.status);
    assert_eq!(answer.text(), port);
    refused(
        &call(&address, "GET", "/api/v1/system/port", &[], ""),
        "without",
    );
    let said = first.kill();
    assert!(
        said.contains("made the token for the lab's network"),
        "{said}"
    );
    assert!(said.contains(&file.display().to_string()), "{said}");
    assert!(!said.contains(&token), "the token is never logged: {said}");
    let made = std::fs::metadata(&file).unwrap().modified().unwrap();
    // Started again on the same data root: the same token, its file as it was.
    let mut second = start();
    let address = second.address().expect("it serves again");
    assert_eq!(kept(&scratch).1.as_deref(), Some(text.as_str()));
    assert_eq!(std::fs::metadata(&file).unwrap().modified().unwrap(), made);
    let answer = call(&address, "GET", "/api/v1/system/port", &with, "");
    assert!(answer.status.ends_with("200 OK"), "{}", answer.status);
    let said = second.kill();
    assert!(!said.contains("made the token"), "{said}");
    assert!(!said.contains(&token), "{said}");
    assert_restricted(&scratch);
}

#[test]
fn the_binary_asks_the_token_of_every_things_affordance_and_its_crates_routes() {
    let scratch = Scratch::new("network-sweep");
    let config = config(&scratch, "token = true\n");
    let mut server = Run::start(&["--config", &config]);
    let address = server.address().expect("it serves");
    let token = kept(&scratch).1.expect("its token").trim().to_owned();
    let bearer = format!("Bearer {token}");
    let with = [("Authorization", bearer.as_str())];
    // Every Thing the server serves, from its descriptions, which anyone may read.
    let things: Value =
        serde_json::from_slice(&call(&address, "GET", "/api/v1/things/", &[], "").body).unwrap();
    let things = things.as_object().expect("each Thing's path, by its name");
    for name in ["system", "logs", "extensions"] {
        assert!(things.contains_key(name), "{name}: {things:?}");
    }
    let mut asked = 0;
    for (name, url) in things {
        let thing = (url.as_str())
            .and_then(|url| url.find("/api/v1/").map(|at| url[at..].to_owned()))
            .unwrap_or_else(|| panic!("{name}: a path under the API: {url}"));
        let td: Value = serde_json::from_slice(&call(&address, "GET", &thing, &[], "").body)
            .unwrap_or_else(|e| panic!("{name}'s description: {e}"));
        assert_eq!(td["security"], json!("bearer_sc"), "{name}");
        let affordances = ["properties", "actions"]
            .iter()
            .flat_map(|kind| td[kind].as_object().into_iter().flat_map(|map| map.keys()));
        for affordance in affordances {
            // Read, or listed: a call that changes nothing, whatever the token says.
            let path = format!("{thing}{affordance}");
            refused(&call(&address, "GET", &path, &[], ""), &path);
            let answer = call(&address, "GET", &path, &with, "");
            assert!(!answer.status.contains("401"), "{path}: {}", answer.status);
            asked += 1;
        }
    }
    assert!(
        asked > things.len(),
        "{asked} affordances of {} Things",
        things.len()
    );
    // The routes the API crates merge: a capture's files, and the log's.
    for path in [
        "/api/v1/captures/0190a7c0-0000-7000-8000-000000000000/zip",
        "/api/v1/logs/files/tetera-server.log",
    ] {
        refused(&call(&address, "GET", path, &[], ""), path);
        let answer = call(&address, "GET", path, &with, "");
        assert!(!answer.status.contains("401"), "{path}: {}", answer.status);
    }
    let log = call(
        &address,
        "GET",
        "/api/v1/logs/files/tetera-server.log",
        &with,
        "",
    );
    assert!(log.status.ends_with("200 OK"), "{}", log.status);
    assert!(
        !log.text().contains(&token),
        "the log never holds the token"
    );
    server.kill();
}

#[test]
fn the_binary_on_loopback_without_a_token_answers_anyone_and_makes_no_file() {
    let scratch = Scratch::new("network-binary-open");
    let config = config(&scratch, "");
    let mut server = Run::start(&["--config", &config]);
    let address = server.address().expect("it serves");
    let answer = call(&address, "GET", "/api/v1/system/port", &[], "");
    assert!(answer.status.ends_with("200 OK"), "{}", answer.status);
    server.kill();
    assert!(!scratch.0.join("data").join("network").exists());
}

#[test]
fn the_binary_on_the_labs_network_without_the_token_wont_start_and_exits_with_2() {
    let scratch = Scratch::new("network-binary-unguarded");
    let config = config(&scratch, "address = \"0.0.0.0\"\ntoken = false\n");
    let mut server = Run::start(&["--config", &config]);
    let (status, said) = server.address().expect_err("it doesn't serve");
    assert_eq!(status.code(), Some(2), "{said}");
    assert!(said.contains("lab's network"), "{said}");
    assert!(
        said.contains("`token = false` is for loopback alone"),
        "{said}"
    );
    assert!(!scratch.0.join("data").exists(), "nothing was made");
}

#[test]
fn the_binary_with_its_tokens_folder_one_it_cant_restrict_keeps_no_token_and_exits_with_1() {
    let scratch = Scratch::new("network-binary-unrestricted");
    let config = config(&scratch, "token = true\n");
    let (file, _) = kept(&scratch);
    let folder = file.parent().unwrap();
    std::fs::create_dir_all(folder).unwrap();
    // Its owner, the test's account, may change what it holds but not its permissions.
    set(
        folder,
        &["/inheritance:r", "/grant:r", "*S-1-3-4:(OI)(CI)M"],
    );
    let mut server = Run::start(&["--config", &config]);
    let (status, said) = server.address().expect_err("it doesn't serve");
    assert_eq!(status.code(), Some(1), "{said}");
    let named = format!(
        "the token's folder {} can't be restricted",
        folder.display()
    );
    assert!(said.contains(&named), "{said}");
    assert!(said.contains("`icacls` said \""), "in its words: {said}");
    assert!(!file.exists(), "no token was written");
}
