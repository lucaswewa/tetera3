//! The server serving, on a port the system picks: as the binary, read from its listening
//! line; and in this process, stopped when asked. M1's first wave has no Things yet: the
//! server serves the API's description and its pages, and logs to its file.

mod common;

use common::{Run, Scratch};
use serde_json::Value;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use tetera_api_system::Logs;
use tetera_ext_api::core::{Clock, ManualClock};
use tetera_server::config::Config;

/// `GET path` on `address`: the status line, the headers in lower case, and the body.
fn get(address: &str, path: &str) -> (String, String, String) {
    let mut stream = TcpStream::connect(address).unwrap();
    let request = format!("GET {path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    let (head, body) = answer.split_once("\r\n\r\n").unwrap_or((&answer, ""));
    let (status, headers) = head.split_once("\r\n").unwrap_or((head, ""));
    (status.to_owned(), headers.to_lowercase(), body.to_owned())
}

#[test]
fn the_binary_serves_the_apis_description_and_logs_to_its_file() {
    let scratch = Scratch::new("serve-binary");
    let config = scratch
        .config("[server]\nport = 0\n[devices]\nstage = \"sim-stage\"\ncamera = \"sim-camera\"\n");
    let mut server = Run::start(&["--config", config.to_str().unwrap()]);
    let address = server.address().expect("it serves");
    let port: u16 = address.rsplit(':').next().unwrap().parse().unwrap();
    assert!(address.starts_with("127.0.0.1:") && port != 0, "{address}");
    let (status, headers, body) = get(&address, "/docs");
    assert!(status.ends_with("200 OK"), "{status}");
    assert!(headers.contains("content-type: text/html"), "{headers}");
    assert!(body.contains("/openapi.json"), "{body}");
    let (status, _, body) = get(&address, "/openapi.json");
    assert!(status.ends_with("200 OK"), "{status}");
    let document: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(document["info"]["title"], "Tetera");
    // Its log, in the data root: the devices the providers don't register yet are left
    // out, and say so; then it serves.
    let log = scratch
        .0
        .join("data")
        .join("logs")
        .join("tetera-server.log");
    let text = std::fs::read_to_string(&log).unwrap();
    assert!(
        text.contains("no device `sim-camera` is registered"),
        "{text}"
    );
    assert!(text.contains("serving"), "{text}");
    let said = server.kill();
    assert!(
        said.contains("serving"),
        "standard error has it too: {said}"
    );
}

#[test]
fn a_port_in_use_is_refused_and_exits_with_1() {
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = taken.local_addr().unwrap().port().to_string();
    let scratch = Scratch::new("serve-taken");
    let config = scratch.config("[log]\nfile = false\n");
    let mut server = Run::start(&["--config", config.to_str().unwrap(), "--port", &port]);
    let (status, said) = server.address().expect_err("it doesn't serve");
    assert_eq!(status.code(), Some(1), "{said}");
    assert!(said.contains("can't be listened on"), "{said}");
    assert!(
        !scratch.0.join("data").join("logs").exists(),
        "no file was asked for"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn it_serves_in_this_process_until_asked_to_stop() {
    let scratch = Scratch::new("serve-in-process");
    let mut config = Config::default();
    config.data.root = scratch.0.join("data");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let clock: Arc<dyn Clock> = Arc::new(ManualClock::default());
    let server = tokio::spawn(tetera_server::serve(
        config,
        clock,
        Arc::new(Logs::new(None)),
        listener,
        async move {
            let _ = stopped.await;
        },
    ));
    // Bound before `serve` was called: a connection made now waits to be answered.
    let asked = address.clone();
    let (status, _, body) = tokio::task::spawn_blocking(move || get(&asked, "/openapi.json"))
        .await
        .unwrap();
    assert!(status.ends_with("200 OK"), "{status}");
    assert!(body.contains("\"openapi\":\"3.1.0\""), "{body}");
    let (status, _, _) = tokio::task::spawn_blocking(move || get(&address, "/no-such-thing"))
        .await
        .unwrap();
    assert!(status.contains("404"), "{status}");
    stop.send(()).unwrap();
    server.await.unwrap().unwrap();
    assert!(scratch.0.join("data").is_dir(), "the data root was made");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sets_routes_are_served_beside_its_things() {
    use teta_wot::http::axum::{Router, routing::get as route};
    use tetera_api_core::ThingSet;
    let set = ThingSet::new().routes(Router::new().route("/hello", route(|| async { "hello" })));
    let server = tetera_server::assembly::server(vec![("tetera-api-test", set)]).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let serving = tokio::spawn(server.serve_with(listener, async move {
        let _ = stopped.await;
    }));
    let (status, _, body) = tokio::task::spawn_blocking(move || get(&address, "/hello"))
        .await
        .unwrap();
    assert!(status.ends_with("200 OK"), "{status}");
    assert_eq!(body, "hello");
    stop.send(()).unwrap();
    serving.await.unwrap().unwrap();
}
