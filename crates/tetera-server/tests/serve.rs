//! The server serving, on a port the system picks: as the binary, read from its listening
//! line; and in this process, stopped when asked. M1's first wave has no Things yet: the
//! server serves the API's description and its pages, which load everything from it, and
//! the app when it is built; and it logs to its file. A crate's Things and routes are under
//! `/api/v1`, and teta-wot's pages and the app at the root. Its `system` Thing says where it
//! listens, and its log names the Thing and the action each record was logged in.

mod common;

use common::{Run, Scratch, Served, act, request};
use serde_json::{Value, json};
use std::sync::Arc;
use teta_wot::http::axum::Router;
use teta_wot::http::axum::extract::Path;
use teta_wot::http::axum::routing::get as route;
use tetera_api_core::ThingSet;
use tetera_api_system::Logs;
use tetera_ext_api::core::{Clock, ManualClock};
use tetera_server::config::Config;
use tetera_server::web::WebRoot;

/// A Thing with one property, for the tests.
#[derive(teta_wot::Thing)]
struct Probe {
    /// How bright it is.
    #[property(default = 1)]
    level: teta_wot::Prop<i64>,
}

/// `GET path` on `address`: the status line, the headers in lower case, and the body.
fn get(address: &str, path: &str) -> (String, String, String) {
    let answer = request(address, "GET", path);
    let body = answer.text();
    (answer.status, answer.headers, body)
}

/// Every path `html` loads by a `src` or an `href`.
fn loaded(html: &str) -> Vec<String> {
    let mut paths = Vec::new();
    for attribute in ["src=\"", "href=\""] {
        let mut rest = html;
        while let Some(at) = rest.find(attribute) {
            rest = &rest[at + attribute.len()..];
            let end = rest.find('"').expect("the attribute ends");
            paths.push(rest[..end].to_owned());
            rest = &rest[end..];
        }
    }
    paths
}

/// Kinds no provider registers, whichever extensions have landed.
const UNREGISTERED: [(&str, &str); 2] = [("stage", "no-such-stage"), ("camera", "no-such-camera")];

#[test]
fn the_binary_serves_the_apis_description_and_logs_to_its_file() {
    let scratch = Scratch::new("serve-binary");
    let devices: String = (UNREGISTERED.iter())
        .map(|(role, kind)| format!("{role} = \"{kind}\"\n"))
        .collect();
    let config = scratch.config(&format!("[server]\nport = 0\n[devices]\n{devices}"));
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
    // Its log, in the data root: each device no provider registers is left out, its role
    // empty, and says why; then it serves all the same.
    let log = scratch
        .0
        .join("data")
        .join("logs")
        .join("tetera-server.log");
    let text = std::fs::read_to_string(&log).unwrap();
    for (role, kind) in UNREGISTERED {
        let line = (text.lines())
            .find(|line| line.contains(&format!("kind=\"{kind}\"")))
            .unwrap_or_else(|| panic!("nothing on {kind}: {text}"));
        assert!(line.contains("ERROR"), "{line}");
        assert!(line.contains("its role is empty"), "{line}");
        assert!(line.contains(&format!("role={role}")), "{line}");
        assert!(
            line.contains(&format!("no device `{kind}` is registered")),
            "{line}"
        );
    }
    assert!(text.contains("serving"), "{text}");
    let said = server.kill();
    assert!(
        said.contains("serving"),
        "standard error has it too: {said}"
    );
}

#[test]
fn the_binary_says_where_it_listens_and_logs_each_actions_thing_and_name() {
    let scratch = Scratch::new("serve-system");
    let config = scratch
        .config("[server]\nport = 0\n[log]\nfile = false\n[devices]\nstage = \"sim-stage\"\n");
    let mut command = Run::server(&["--config", config.to_str().unwrap()]);
    // The stage's records are at info, whatever the test run's RUST_LOG says.
    command.env_remove("RUST_LOG");
    let mut server = Run::spawn(command);
    let address = server.address().expect("it serves");
    let port = address.rsplit(':').next().unwrap().to_owned();
    // The port the system picked, which the server knew only once it was bound.
    let (status, _, body) = get(&address, "/api/v1/system/port");
    assert!(status.ends_with("200 OK"), "{status}");
    assert_eq!(body, port, "the system Thing's port");
    // Setting the stage's origin logs where it is, in the invocation, and moves nothing.
    let zeroed = act(&address, "/api/v1/stage/set_zero_position", "");
    assert_eq!(zeroed["status"], "completed", "{zeroed}");
    let query = json!({ "invocation": zeroed["id"] }).to_string();
    let found = act(&address, "/api/v1/logs/search", &query);
    assert_eq!(found["status"], "completed", "{found}");
    let entries = found["output"]["entries"].as_array().expect("a page");
    let origin = (entries.iter())
        .find(|e| (e["message"].as_str()).is_some_and(|m| m.contains("origin is now")))
        .unwrap_or_else(|| panic!("the invocation's records say nothing of the origin: {found}"));
    assert_eq!(origin["invocation"], zeroed["id"], "{origin}");
    assert_eq!(origin["thing"], "stage", "{origin}");
    assert_eq!(origin["action"], "set_zero_position", "{origin}");
    server.kill();
}

#[test]
fn the_binary_serves_the_app_built_where_its_file_says_beside_the_api() {
    let scratch = Scratch::new("serve-app");
    let app = scratch.0.join("app");
    std::fs::create_dir_all(app.join("assets")).unwrap();
    std::fs::write(
        app.join("index.html"),
        "<!doctype html><title>Tetera</title>",
    )
    .unwrap();
    std::fs::write(app.join("assets").join("index-1.js"), "export {}").unwrap();
    // From the file's folder, wherever the server runs.
    let config = scratch.config("[server]\nport = 0\n[log]\nfile = false\n[web]\nroot = 'app'\n");
    let mut server = Run::start(&["--config", config.to_str().unwrap()]);
    let address = server.address().expect("it serves");
    let (status, headers, body) = get(&address, "/");
    assert!(status.ends_with("200 OK"), "{status}");
    assert!(headers.contains("content-type: text/html"), "{headers}");
    assert_eq!(body, "<!doctype html><title>Tetera</title>");
    let (status, _, body) = get(&address, "/assets/index-1.js");
    assert!(status.ends_with("200 OK"), "{status}");
    assert_eq!(body, "export {}");
    let (status, _, _) = get(&address, "/openapi.json");
    assert!(status.ends_with("200 OK"), "the API beside it: {status}");
    let said = server.kill();
    assert!(said.contains("the app is served at /"), "{said}");
    assert!(said.contains(&app.display().to_string()), "{said}");
}

#[test]
fn without_a_build_the_binary_serves_the_api_alone_and_says_so() {
    let scratch = Scratch::new("serve-no-app");
    std::fs::create_dir_all(scratch.0.join("app")).unwrap();
    let config = scratch.config("[server]\nport = 0\n[log]\nfile = false\n[web]\nroot = 'app'\n");
    let mut server = Run::start(&["--config", config.to_str().unwrap()]);
    let address = server.address().expect("it serves all the same");
    let (status, _, _) = get(&address, "/");
    assert!(status.ends_with("404 Not Found"), "{status}");
    let (status, _, _) = get(&address, "/openapi.json");
    assert!(status.ends_with("200 OK"), "{status}");
    let said = server.kill();
    assert!(said.contains("the app isn't served"), "{said}");
    assert!(said.contains("holds no index.html"), "{said}");
    assert!(said.contains("npm run build"), "{said}");
}

#[test]
fn the_api_is_under_its_prefix_and_teta_wots_pages_and_the_app_at_the_root() {
    let scratch = Scratch::new("serve-prefix");
    let app = scratch.0.join("app");
    std::fs::create_dir_all(app.join("assets")).unwrap();
    std::fs::write(app.join("index.html"), "<!doctype html>").unwrap();
    std::fs::write(app.join("assets").join("index-1.js"), "export {}").unwrap();
    let served = Served::new(
        || {
            let zip = |Path(id): Path<String>| async move { format!("zip {id}") };
            // Named as the app's folder is: under the prefix, the app's files can't hide it.
            let set = ThingSet::new()
                .thing("assets", Probe::default())
                .routes(Router::new().route("/captures/{id}/zip", route(zip)));
            vec![("tetera-api-test", set)]
        },
        Some(WebRoot::new(&app).unwrap()),
    );
    for (path, body) in [
        ("/api/v1/captures/7/zip", "zip 7"),
        ("/api/v1/assets/level", "1"),
        ("/", "<!doctype html>"),
        ("/assets/index-1.js", "export {}"),
    ] {
        let answer = served.get(path);
        assert!(
            answer.status.ends_with("200 OK"),
            "{path}: {}",
            answer.status
        );
        assert_eq!(answer.text(), body, "{path}");
    }
    for path in ["/openapi.json", "/docs", "/redoc", "/.well-known/wot"] {
        let answer = served.get(path);
        assert!(
            answer.status.ends_with("200 OK"),
            "{path}: {}",
            answer.status
        );
    }
    for path in [
        "/captures/7/zip",
        "/assets/level",
        "/api/v1/openapi.json",
        "/api/v1/index.html",
    ] {
        let answer = served.get(path);
        assert!(answer.status.contains("404"), "{path}: {}", answer.status);
    }
    // The document's paths are the ones served.
    let document: Value = serde_json::from_str(&served.get("/openapi.json").text()).unwrap();
    let paths: Vec<_> = document["paths"].as_object().unwrap().keys().collect();
    assert!(
        paths.contains(&&"/api/v1/assets/level".to_owned()),
        "{paths:?}"
    );
    assert!(
        (paths.iter()).all(|p| p.starts_with("/api/v1/") || *p == "/.well-known/wot"),
        "{paths:?}"
    );
}

#[test]
fn the_docs_pages_load_everything_from_the_server() {
    let served = Served::new(Vec::new, None);
    for page in ["/docs", "/redoc"] {
        let answer = served.get(page);
        assert!(
            answer.status.ends_with("200 OK"),
            "{page}: {}",
            answer.status
        );
        let html = answer.text();
        assert!(!html.contains("://"), "{page} loads from elsewhere: {html}");
        let paths = loaded(&html);
        assert!(paths.len() >= 2, "{page} loads its assets: {paths:?}");
        for path in paths {
            let asset = served.get(&path);
            assert!(
                asset.status.ends_with("200 OK"),
                "{page}: {path}: {}",
                asset.status
            );
            assert!(!asset.body.is_empty(), "{page}: {path}");
        }
    }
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

#[test]
fn it_serves_in_this_process_until_asked_to_stop() {
    // It assembles the instrument in this process: so in a process of its own, on the CPU.
    if common::rerun_on_the_cpu("it_serves_in_this_process_until_asked_to_stop") {
        return;
    }
    assert!(
        common::on_the_cpu_here() || common::gpu_asked(),
        "assembled here, on the GPU, though {} doesn't ask for it",
        common::GPU
    );
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(serves_until_asked_to_stop());
}

/// [`it_serves_in_this_process_until_asked_to_stop`], in a runtime.
async fn serves_until_asked_to_stop() {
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
