//! Through the test kit (P1.16), the workspace's own server, each test's with a data root and
//! a port of its own: a package uploaded is listed as pending, and as loaded after a restart;
//! a refused one says why; a removal happens at the next start (P2.14's spec). The packages
//! hold the fixtures' real libraries, which the server loads: it is a process of its own, so
//! a library it loaded goes with it, and the kit removes its folder. And the server's
//! workflows, each with its category, as the Slide Scan tab chooses among them (P4.07).
//!
//! Ported from Tetera's `crates/tetera-api/src/extensions/tests.rs`, whose server ran in the
//! test; its status's subsystem, panels and acts are other phases'.

use serde_json::{Value, json};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use tetera_client::Client;
use tetera_ext_host::{Extensions, Package, Writer};
use tetera_testkit::{DataRoot, Server};

#[path = "../src/tests/http.rs"]
mod http;

/// The numbers fixture's extension, at 0.1.0 (P2.10).
const NUMBERS: &str = "org.example.numbers";

/// The nodes its library registers, as its manifest must provide them.
const NODES: [&str; 6] = [
    "numbers.add",
    "numbers.fail",
    "numbers.panic",
    "numbers.scale",
    "numbers.sum",
    "numbers.tally",
];

/// How many folders above the running test's are looked in for a library.
const ABOVE: usize = 5;

/// Fixture `name`'s library, as the gates build it before the tests, in the target folder
/// this test runs from: in the running binary's folder or one of the few above it, as cargo
/// lays them out. Its test fails, naming the command that builds it, if it isn't built.
/// Ported from P2.09's `crates/tetera-ext-host/src/tests/libraries.rs`, itself P2.10's.
fn library(name: &str) -> PathBuf {
    let file = format!(
        "{}{}{}",
        std::env::consts::DLL_PREFIX,
        name.replace('-', "_"),
        std::env::consts::DLL_SUFFIX
    );
    let running = std::env::current_exe().expect("a test knows its own path");
    let folders = || running.ancestors().skip(1).take(ABOVE + 1);
    if let Some(found) = folders().map(|f| f.join(&file)).find(|path| path.is_file()) {
        return found;
    }
    // Where the build puts it: above the nearest `build` or `deps` folder.
    let profile = (folders())
        .find_map(|folder| match folder.file_name().and_then(OsStr::to_str) {
            Some("build" | "deps") => folder.parent(),
            _ => None,
        })
        .unwrap_or_else(|| running.parent().unwrap_or(Path::new(".")));
    let release = if profile.ends_with("release") {
        " --release"
    } else {
        ""
    };
    panic!(
        "{name}'s library isn't built, at {}: build it with `cargo build -p {name}{release}`, as \
         `cargo xtask gate quick` does before the tests",
        profile.join(file).display()
    );
}

/// A package of fixture `fixture`'s library as extension `id` 0.1.0, its manifest providing
/// the nodes `nodes`.
fn package(fixture: &str, id: &str, nodes: &[&str]) -> Vec<u8> {
    let library = format!("lib/{}.dll", fixture.replace('-', "_"));
    let manifest = format!(
        r#"[extension]
id = "{id}"
name = "Numbers"
publisher = "Example"
version = "0.1.0"
license = "MIT OR Apache-2.0"
description = "Nodes on numbers and tables, run across ABI 1."
extension_api = "^1.0"

[extension.provides]
nodes = {nodes:?}

[rust]
library = "{library}"
"#
    );
    let bytes = std::fs::read(self::library(fixture)).unwrap();
    let mut writer = Writer::new();
    writer
        .file("manifest.toml", manifest.as_bytes())
        .unwrap()
        .file(&library, &bytes)
        .unwrap();
    writer.finish().unwrap()
}

/// The numbers fixture's package, as its library registers.
fn numbers() -> Vec<u8> {
    package("ext-fixture-numbers", NUMBERS, &NODES)
}

/// The names in `folder`, in order: none if it isn't there.
fn names(folder: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut names: Vec<String> = (entries.flatten())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// The packages' folder in `root`.
fn extensions(root: &DataRoot) -> PathBuf {
    root.path().join("extensions")
}

/// The `extensions` Thing's property `name`, as it reads.
async fn read(client: &Client, name: &str) -> Value {
    let thing = client.thing("extensions").await.unwrap();
    thing.read(name).await.unwrap()
}

/// Uploads `bytes` to where the `upload` property says, as the app would, in one piece.
async fn upload(client: &Client, bytes: Vec<u8>) -> http::Answered {
    upload_as(client, bytes, http::Sent::Whole).await
}

/// Uploads `bytes` to where the `upload` property says, as `sent`.
async fn upload_as(client: &Client, bytes: Vec<u8>, sent: http::Sent) -> http::Answered {
    let upload = read(client, "upload").await;
    let url = client.url(upload["href"].as_str().expect("the upload's href"));
    http::post(&url, bytes, sent, None).await
}

/// The IDs of the extensions installed.
async fn installed_ids(client: &Client) -> Vec<String> {
    let extensions = read(client, "extensions").await;
    (extensions.as_array().unwrap().iter())
        .map(|e| e["id"].as_str().unwrap().to_owned())
        .collect()
}

/// The registered nodes of the extension `by`: each node's ID, in order, once.
async fn nodes_by(client: &Client, by: &str) -> Vec<String> {
    let registered = read(client, "registered").await;
    let mut nodes: Vec<String> = (registered.as_array().unwrap().iter())
        .filter(|r| r["what"] == "node" && r["by"] == by)
        .map(|r| r["id"].as_str().unwrap().to_owned())
        .collect();
    nodes.dedup();
    nodes
}

/// Restarts `server` on its data root, off the async threads, as the kit's restart blocks: a
/// client of it, as it listens now.
fn restart(server: &mut Server) -> Client {
    tokio::task::block_in_place(|| server.restart()).unwrap();
    server.client()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_package_uploaded_is_pending_and_loaded_after_a_restart() {
    let mut server = Server::builder()
        .named("ext-uploaded")
        .start_async()
        .await
        .unwrap();
    let client = server.client();
    let bytes = numbers();
    let sha = Package::read(std::io::Cursor::new(&bytes))
        .unwrap()
        .sha256_hex();
    let done = upload(&client, bytes.clone()).await;
    assert_eq!(done.status, 200, "{done:?}");
    assert_eq!(
        done.json,
        json!({"id": NUMBERS, "version": "0.1.0", "sha256": sha, "changed": true})
    );
    let root = server.data_root().clone();
    assert!(names(&extensions(&root).join(".incoming")).is_empty());
    // Pending: installed for the next start, which loads it; this one loaded nothing.
    let next = json!({"version": "0.1.0", "does": "load", "guard": null, "why": null});
    let installed = read(&client, "installed").await;
    assert_eq!(installed[0]["id"], NUMBERS, "{installed}");
    assert_eq!(
        installed[0]["state"],
        json!({"version": "0.1.0", "sha256": sha, "enabled": true, "remove": false})
    );
    assert_eq!(installed[0]["next"], next);
    let manifest = &installed[0]["manifest"];
    assert_eq!(manifest["extension"]["name"], "Numbers");
    assert_eq!(manifest["extension"]["provides"]["nodes"], json!(NODES));
    assert_eq!(
        manifest["rust"],
        json!({"library": "lib/ext_fixture_numbers.dll"})
    );
    assert_eq!(read(&client, "plan").await, json!([]));
    assert_eq!(
        read(&client, "pending").await,
        json!([{"id": NUMBERS, "now": null, "next": next}])
    );
    assert_eq!(
        read(&client, "restart_needed").await,
        json!([{
            "extension": NUMBERS,
            "why": "org.example.numbers 0.1.0 is installed: it loads at the next start.",
        }])
    );
    assert!(!installed_ids(&client).await.contains(&NUMBERS.to_owned()));
    // The same package again changes nothing: streamed in pieces, its length unsaid.
    let again = upload_as(&client, bytes, http::Sent::Chunked(1 << 16)).await;
    assert_eq!(
        (again.status, &again.json["changed"]),
        (200, &json!(false)),
        "{again:?}"
    );

    // Loaded after a restart: its library's nodes in the registry, by it.
    let client = restart(&mut server);
    assert_eq!(
        read(&client, "plan").await,
        json!([{"id": NUMBERS, "version": "0.1.0", "does": "load", "guard": null, "why": null}])
    );
    assert_eq!(read(&client, "pending").await, json!([]));
    assert_eq!(read(&client, "restart_needed").await, json!([]));
    assert!(installed_ids(&client).await.contains(&NUMBERS.to_owned()));
    assert_eq!(nodes_by(&client, NUMBERS).await, NODES);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_package_says_why_and_the_server_goes_on() {
    let mut server = Server::builder()
        .named("ext-refused")
        .start_async()
        .await
        .unwrap();
    let client = server.client();
    // Refused as it is uploaded, by the guard that read it.
    let refused = upload(&client, b"not a zip at all".to_vec()).await;
    assert_eq!(refused.status, 422, "{refused:?}");
    assert_eq!(refused.media_type, "application/problem+json");
    assert_eq!(refused.json["guard"], "zip", "{:?}", refused.json);
    let detail = refused.json["detail"].as_str().unwrap();
    assert!(
        detail.starts_with("the package is refused by its zip guard: "),
        "{detail}"
    );
    // Refused as it is loaded: a library of another ABI, which the guards can't see.
    let abi = "org.example.abi";
    let done = upload(&client, package("ext-fixture-abi2", abi, &["abi.two"])).await;
    assert_eq!(done.status, 200, "{done:?}");
    assert_eq!(read(&client, "installed").await[0]["next"]["does"], "load");

    let client = restart(&mut server);
    let plan = read(&client, "plan").await;
    assert_eq!(plan[0]["id"], abi, "{plan}");
    assert_eq!(
        (&plan[0]["does"], &plan[0]["guard"]),
        (&json!("refused"), &Value::Null),
        "{plan}"
    );
    let why = plan[0]["why"].as_str().unwrap();
    assert!(
        why.contains("is built for ABI 2, and this Tetera loads ABI 1"),
        "{why}"
    );
    // It would be refused again: nothing waits for a restart.
    assert_eq!(read(&client, "pending").await, json!([]));
    // The server goes on, without it.
    assert!(!installed_ids(&client).await.contains(&abi.to_owned()));
    assert!(
        !installed_ids(&client).await.is_empty(),
        "the built-in ones"
    );
    // Disabled, it waits for the next start: refused now, as its loader refused it.
    let thing = client.thing("extensions").await.unwrap();
    let disabled: Value = (thing.run("disable", json!({"id": abi})).await).unwrap();
    assert_eq!(disabled["enabled"], false, "{disabled}");
    let pending = read(&client, "pending").await;
    assert_eq!(pending[0]["now"]["does"], "refused", "{pending}");
    assert_eq!(pending[0]["now"]["why"], plan[0]["why"], "{pending}");
    assert_eq!(pending[0]["next"]["does"], "disabled", "{pending}");
    assert_eq!(
        read(&client, "restart_needed").await[0]["why"],
        "org.example.abi is disabled at the next start."
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_servers_workflows_say_what_each_is_for_and_each_is_its_thing() {
    let server = Server::builder()
        .named("ext-workflows")
        .start_async()
        .await
        .unwrap();
    let client = server.client();
    let workflows = read(&client, "workflows").await;
    let listed = workflows.as_array().unwrap();
    let category = |id: &str| {
        let found = listed.iter().find(|w| w["id"] == id);
        found.map_or(Value::Null, |w| w["category"].clone())
    };
    // The scans the Slide Scan tab lists, P3.03's two stacks among them (P4.07); the stitch a
    // process, which it doesn't; the sequence a capture, and autofocus a focus.
    let scans = [
        "histo_scan_workflow",
        "positions_workflow",
        "raster_workflow",
        "smart_stack",
        "snake_workflow",
        "z_stack",
    ];
    for id in scans {
        assert_eq!(category(id), "scan", "{id} in {workflows}");
    }
    assert_eq!(category("stitch"), "process", "{workflows}");
    assert_eq!(category("sequence"), "capture", "{workflows}");
    assert_eq!(category("autofocus"), "focus", "{workflows}");
    // In the order of their IDs, as `registered` lists them, each by its extension.
    let ids: Vec<&str> = listed.iter().map(|w| w["id"].as_str().unwrap()).collect();
    let mut sorted = ids.clone();
    sorted.sort_unstable();
    assert_eq!(ids, sorted);
    let registered = read(&client, "registered").await;
    let named: Vec<(&Value, &Value)> = (registered.as_array().unwrap().iter())
        .filter(|r| r["what"] == "workflow")
        .map(|r| (&r["id"], &r["by"]))
        .collect();
    let by: Vec<(&Value, &Value)> = listed.iter().map(|w| (&w["id"], &w["by"])).collect();
    assert_eq!(by, named);
    // Each is a Thing of the server's by its ID, titled with its name and described by its blurb.
    let described = client.descriptions().await.unwrap();
    for workflow in listed {
        let id = workflow["id"].as_str().unwrap();
        let td = described.get(id).unwrap_or_else(|| panic!("no Thing {id}"));
        assert_eq!(td.title, workflow["name"].as_str().unwrap(), "{id}");
        let blurb = workflow["blurb"].as_str().unwrap();
        assert!(!blurb.is_empty(), "{id}'s blurb");
        assert_eq!(td.description.as_deref(), Some(blurb), "{id}");
    }
}

/// The data root's packages: the numbers fixture's, installed before the server starts, as
/// an earlier start would have installed it (the spec's "with a package installed").
fn with_numbers(root: &DataRoot) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let earlier = Extensions::open(&extensions(root)).map_err(|e| e.to_string())?;
    let installed =
        (earlier.install(std::io::Cursor::new(numbers()))).map_err(|e| e.to_string())?;
    assert!(installed.changed);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_removal_happens_at_the_next_start() {
    let mut server = (Server::builder().named("ext-removed").seed(with_numbers))
        .start_async()
        .await
        .unwrap();
    let client = server.client();
    let root = server.data_root().clone();
    assert_eq!(read(&client, "plan").await[0]["does"], "load");
    assert_eq!(nodes_by(&client, NUMBERS).await, NODES);
    let thing = client.thing("extensions").await.unwrap();
    let removed: Value = (thing.run("remove", json!({"id": NUMBERS})).await).unwrap();
    assert_eq!(removed["remove"], true, "{removed}");
    assert_eq!(
        read(&client, "installed").await[0]["next"]["does"],
        "removed"
    );
    assert_eq!(
        read(&client, "restart_needed").await,
        json!([{
            "extension": NUMBERS,
            "why": "org.example.numbers is removed at the next start.",
        }])
    );
    // Until then, it is loaded, and its files kept.
    assert_eq!(nodes_by(&client, NUMBERS).await, NODES);
    assert!(extensions(&root).join(NUMBERS).is_dir());

    let client = restart(&mut server);
    assert_eq!(
        read(&client, "plan").await,
        json!([{"id": NUMBERS, "version": "0.1.0", "does": "removed", "guard": null, "why": null}])
    );
    assert!(
        !extensions(&root).join(NUMBERS).exists(),
        "its files removed"
    );
    assert_eq!(read(&client, "installed").await, json!([]));
    assert_eq!(read(&client, "pending").await, json!([]));
    assert!(nodes_by(&client, NUMBERS).await.is_empty());
    let client = restart(&mut server);
    assert_eq!(read(&client, "plan").await, json!([]));
}
