//! The gallery and its routes, served in process by teta-wot's server on a port the system
//! picks, under the API's prefix, over a data root seeded through the store on disk: list,
//! filter, page, delete, and a ZIP download. P1.16's test kit isn't written yet, so this
//! serves them as `tetera-api-core`'s and `tetera-api-devices`' tests do (P1.19's notes).

use serde_json::{Value, json};
use std::io::{Cursor, Read};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use teta_wot::Invocation;
use teta_wot::prelude::{Runtime, ThingRef, ThingServer};
use tetera_api_core::{API_PREFIX, Host};
use tetera_api_data::GalleryThing;
use tetera_data_api::contract::{ORIGIN, frame, record, shape};
use tetera_data_api::{
    ArtifactKind, CardType, Dataset, DatasetKind, DatasetSpec, DatasetWriter, NewArtifact, Place,
    Project, Store,
};
use tetera_ext_api::Registrar;
use tetera_ext_api::core::{Clock, Id, ManualClock};
use tetera_ext_api::extension::{self, About};
use tetera_ext_api::job::FakeJobService;
use tetera_ext_api::semver::Version;
use tetera_ext_api::workflow::Instrument;
use tetera_ext_api::workflow::fake::FakeInstrument;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

/// How long a test waits for what it expects, in real time, before it fails: a safety net,
/// never a measure.
const NET: Duration = Duration::from_secs(10);

/// `path` in the API, under its prefix.
fn api(path: &str) -> String {
    format!("{API_PREFIX}{path}")
}

/// A folder of the test's own, under the system's temporary folder, removed when it drops.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        Self::under(&std::env::temp_dir())
    }

    /// A new folder under `parent`, never one already there. Windows gives a process's ID
    /// again, and a folder that a run with this one's ID left behind would bring its datasets.
    fn under(parent: &Path) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let dir = parent.join(format!("tetera-api-data-{}-{n}", std::process::id()));
            match std::fs::create_dir(&dir) {
                Ok(()) => return Self(dir),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => panic!("{}: {e}", dir.display()),
            }
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The datasets a bench is seeded with, newest last.
struct Seeded {
    /// A capture, with its thumbnail and a preview of no frame in particular.
    capture: Id<Dataset>,
    /// A burst of 3 frames, frames 0 and 2 with previews, and a table.
    burst: Id<Dataset>,
    /// A scan of 2 sites by the workflow `spiral`, which `example.spiral` shows.
    spiral: Id<Dataset>,
    /// A scan of 1 site, by no workflow.
    scan: Id<Dataset>,
    /// A result derived from the burst.
    result: Id<Dataset>,
    /// A burst of 1 frame so far, being written.
    writing: Id<Dataset>,
}

/// The gallery served on a port the system picked, over a store on disk.
struct Bench {
    store: Arc<dyn Store>,
    project: Id<Project>,
    seeded: Seeded,
    /// The writer of the dataset being written, until a test lets it go.
    writer: Option<Box<dyn DatasetWriter>>,
    runtime: Arc<Runtime>,
    at: SocketAddr,
    stop: Option<oneshot::Sender<()>>,
    serving: Option<JoinHandle<Result<(), teta_wot::server::ServeError>>>,
    /// Dropped last, once nothing holds the store, unless a test takes it from `stop`.
    scratch: Option<Scratch>,
}

/// The card type of the workflow `spiral`'s scans.
fn spiral_card() -> CardType {
    let mut spiral = CardType::standard(DatasetKind::Scan);
    spiral.name = "example.spiral".into();
    spiral.title = "Spiral scan".into();
    spiral.workflow = Some("spiral".into());
    spiral
}

/// Writes `frames` frames of `kind` at their places.
fn write_frames(writer: &mut dyn DatasetWriter, kind: DatasetKind, frames: u32) {
    for n in 0..frames {
        let place = match kind {
            DatasetKind::Burst => Place::burst(n),
            DatasetKind::Scan => Place::site(n),
            _ => Place::default(),
        };
        writer.write(&frame(shape(), n), record(place)).unwrap();
    }
}

/// A dataset named `name`, of `kind`, as `spec` makes it, of `frames` frames, finished.
fn seed(store: &dyn Store, project: Id<Project>, spec: DatasetSpec, frames: u32) -> Id<Dataset> {
    let kind = spec.kind;
    let mut writer = store.begin(project, spec.with_shape(shape())).unwrap();
    write_frames(writer.as_mut(), kind, frames);
    writer.finish().unwrap().id
}

/// A preview of `frame`, if one is given.
fn preview(name: &str, frame: Option<u64>) -> NewArtifact {
    NewArtifact {
        frame,
        ..NewArtifact::new(name, ArtifactKind::Preview, "image/jpeg")
    }
}

impl Bench {
    async fn start() -> Self {
        // Invocations' logs, as the server keeps them; nothing on the console.
        let layer = teta_wot::logging::invocation_log_layer(false);
        let _ = tracing_subscriber::registry().with(layer).try_init();
        let scratch = Scratch::new();
        let fakes = FakeInstrument::new();
        let manual = ManualClock::new(ORIGIN);
        let clock: Arc<dyn Clock> = Arc::new(manual.clone());
        let store = tetera_store::open(&scratch.0.join("datasets"), clock.clone()).unwrap();
        let (seeded, writer, project) = Self::seed(store.as_ref(), &manual);
        let mut registrar = Registrar::new();
        let about = About::new("tetera.test", "Test", Version::new(1, 0, 0));
        let register = |r: &mut Registrar| r.card_type(spiral_card());
        registrar
            .install(&extension::from_fn(about, register))
            .unwrap();
        let workflows = Arc::new(registrar.workflows().clone());
        let instrument = Instrument::new(
            store.clone(),
            fakes.settings.clone(),
            workflows,
            fakes.log.clone(),
        );
        let jobs = Arc::new(FakeJobService::new(clock.clone()));
        let host = Host::builder(Arc::new(registrar), instrument, jobs, clock).build();
        let set = tetera_api_data::things(&host);
        assert_eq!(set.names(), ["gallery"]);
        let server = set
            .add_to(ThingServer::builder().api_prefix(API_PREFIX))
            .build()
            .unwrap();
        let runtime = server.runtime().clone();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = listener.local_addr().unwrap();
        let (stop, stopped) = oneshot::channel::<()>();
        let serving = tokio::spawn(server.serve_with(listener, async {
            let _ = stopped.await;
        }));
        // Answered once the Things have started.
        assert_eq!(request(at, "GET", &api("/things/"), "").await.status, 200);
        Self {
            store,
            project,
            seeded,
            writer: Some(writer),
            runtime,
            at,
            stop: Some(stop),
            serving: Some(serving),
            scratch: Some(scratch),
        }
    }

    /// Seeds `store`, a minute between each dataset.
    fn seed(
        store: &dyn Store,
        clock: &ManualClock,
    ) -> (Seeded, Box<dyn DatasetWriter>, Id<Project>) {
        let project = store.ensure_project("Slides").unwrap().id;
        let minute = || clock.advance(Duration::from_secs(60));
        let mut writer = store
            .begin(
                project,
                DatasetSpec::new("Niere ä", DatasetKind::Capture).with_shape(shape()),
            )
            .unwrap();
        write_frames(writer.as_mut(), DatasetKind::Capture, 1);
        writer
            .attach(NewArtifact::thumbnail_jpeg(), b"thumbnail")
            .unwrap();
        writer
            .attach(preview("preview.jpg", None), b"preview")
            .unwrap();
        let capture = writer.finish().unwrap().id;
        minute();
        let spec = DatasetSpec::new("Burst", DatasetKind::Burst).with_shape(shape());
        let mut writer = store.begin(project, spec).unwrap();
        write_frames(writer.as_mut(), DatasetKind::Burst, 3);
        writer.attach(preview("0.jpg", Some(0)), b"zero").unwrap();
        writer.attach(preview("2.jpg", Some(2)), b"two").unwrap();
        let table = NewArtifact::new("Zellkern ä.csv", ArtifactKind::Table, "text/csv");
        writer.attach(table, b"x,y\n1,2\n").unwrap();
        let burst = writer.finish().unwrap().id;
        minute();
        let mut spec = DatasetSpec::new("Spiral", DatasetKind::Scan);
        spec.workflow = Some("spiral".into());
        let spiral = seed(store, project, spec, 2);
        minute();
        let scan = seed(
            store,
            project,
            DatasetSpec::new("Scan", DatasetKind::Scan),
            1,
        );
        minute();
        let mut spec = DatasetSpec::new("Derived", DatasetKind::Result);
        spec.source = Some(burst);
        let result = seed(store, project, spec, 1);
        minute();
        let spec = DatasetSpec::new("Growing", DatasetKind::Burst).with_shape(shape());
        let mut writer = store.begin(project, spec).unwrap();
        write_frames(writer.as_mut(), DatasetKind::Burst, 1);
        let writing = writer.id();
        let seeded = Seeded {
            capture,
            burst,
            spiral,
            scan,
            result,
            writing,
        };
        (seeded, writer, project)
    }

    async fn get(&self, path: &str) -> Answer {
        request(self.at, "GET", &api(path), "").await
    }

    /// Invokes the action at `path` with `input`: its invocation.
    async fn invoke(&self, path: &str, input: Value) -> Arc<Invocation> {
        let answer = request(self.at, "POST", &api(path), &input.to_string()).await;
        assert_eq!(answer.status, 201, "POST {path}: {}", answer.text());
        let id = answer.json()["id"].as_str().unwrap().parse().unwrap();
        self.runtime.invocations().get(id).unwrap()
    }

    /// Invokes the action at `path` with `input`, and waits for it to end: its record.
    async fn run(&self, path: &str, input: Value) -> Value {
        let invocation = self.invoke(path, input).await;
        let ended = tokio::time::timeout(NET, invocation.wait()).await;
        assert!(ended.is_ok(), "{:?} didn't end", invocation.record());
        let id = invocation.id();
        let answer = self.get(&format!("/action_invocations/{id}")).await;
        assert_eq!(answer.status, 200, "{}", answer.text());
        answer.json()
    }

    /// What the action at `path` gives `input`: its output.
    async fn output(&self, path: &str, input: Value) -> Value {
        let record = self.run(path, input).await;
        assert_eq!(record["status"], "completed", "{record}");
        record["output"].clone()
    }

    /// Why the action at `path` failed with `input`: its problem's detail.
    async fn failed(&self, path: &str, input: Value) -> String {
        let record = self.run(path, input).await;
        assert_eq!(record["status"], "error", "{record}");
        record["error"]["detail"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    }

    /// The datasets' IDs `list_data` gives `input`, and its total.
    async fn listed(&self, input: Value) -> (Vec<Id<Dataset>>, u64) {
        let listed = self.output("/gallery/list_data", input).await;
        let ids = (listed["entries"].as_array().unwrap().iter())
            .map(|e| e["card"]["dataset"].as_str().unwrap().parse().unwrap())
            .collect();
        (ids, listed["total"].as_u64().unwrap())
    }

    /// The gallery Thing.
    fn gallery(&self) -> Arc<GalleryThing> {
        let gallery = self.runtime.thing_ref::<GalleryThing>("gallery").unwrap();
        Arc::clone(ThingRef::thing(&gallery))
    }

    /// Stops serving, which stops the Things, and waits for it. Its folder is the caller's, and
    /// goes as it drops: a test that still holds what has the store, and so its files open,
    /// keeps the folder until that has gone.
    async fn stop(mut self) -> Scratch {
        if let Some(stop) = self.stop.take() {
            stop.send(()).unwrap();
        }
        if let Some(serving) = self.serving.take() {
            let served = tokio::time::timeout(NET, serving)
                .await
                .expect("it stopped");
            served.unwrap().unwrap();
        }
        self.scratch.take().expect("its folder")
    }
}

impl Drop for Bench {
    /// Ends what a failed test leaves running.
    fn drop(&mut self) {
        self.runtime.invocations().cancel_all();
    }
}

/// An answer: its status, its headers, and its body, whole.
struct Answer {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    /// Whether its body ended as HTTP ends one: every chunk, and the last.
    whole: bool,
}

impl Answer {
    /// Its header `name`, whatever its case.
    fn header(&self, name: &str) -> Option<&str> {
        (self.headers.iter())
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_else(|e| panic!("{e}: {}", self.text()))
    }
}

/// `method` `path` with `body`, as JSON, on a connection of its own to `at`: the answer.
async fn request(at: SocketAddr, method: &str, path: &str, body: &str) -> Answer {
    let mut stream = TcpStream::connect(at).await.unwrap();
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: {at}\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await.unwrap();
    stream.write_all(body.as_bytes()).await.unwrap();
    let mut answer = Vec::new();
    tokio::time::timeout(NET, stream.read_to_end(&mut answer))
        .await
        .unwrap()
        .unwrap();
    let end = (answer.windows(4)).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8_lossy(&answer[..end]).into_owned();
    let mut lines = head.split("\r\n");
    let status = lines
        .next()
        .and_then(|l| l.get(9..12)?.parse().ok())
        .unwrap_or(0);
    let headers: Vec<(String, String)> = (lines)
        .filter_map(|l| l.split_once(':'))
        .map(|(n, v)| (n.trim().to_owned(), v.trim().to_owned()))
        .collect();
    let raw = &answer[end + 4..];
    let chunked = (headers.iter())
        .any(|(n, v)| n.eq_ignore_ascii_case("transfer-encoding") && v.contains("chunked"));
    let (body, whole) = if chunked {
        dechunk(raw)
    } else {
        (raw.to_vec(), true)
    };
    Answer {
        status,
        headers,
        body,
        whole,
    }
}

/// A chunked body's bytes, and whether it ended with its last chunk.
fn dechunk(mut raw: &[u8]) -> (Vec<u8>, bool) {
    let mut body = Vec::new();
    loop {
        let Some(line) = raw.windows(2).position(|w| w == b"\r\n") else {
            return (body, false);
        };
        let size = String::from_utf8_lossy(&raw[..line]);
        let Ok(size) = usize::from_str_radix(size.split(';').next().unwrap_or("").trim(), 16)
        else {
            return (body, false);
        };
        if size == 0 {
            return (body, true);
        }
        let Some(chunk) = raw.get(line + 2..line + 2 + size) else {
            return (body, false);
        };
        body.extend_from_slice(chunk);
        raw = raw.get(line + 4 + size..).unwrap_or_default();
    }
}

/// A stream of server-sent events: an event's values, as they come.
struct Sse {
    stream: TcpStream,
    read: String,
}

impl Sse {
    /// Subscribes to the event at `path`, from now on.
    async fn open(at: SocketAddr, path: &str) -> Self {
        let mut stream = TcpStream::connect(at).await.unwrap();
        let head = format!(
            "GET {} HTTP/1.1\r\nHost: {at}\r\nAccept: text/event-stream\r\n\r\n",
            api(path)
        );
        stream.write_all(head.as_bytes()).await.unwrap();
        let mut sse = Self {
            stream,
            read: String::new(),
        };
        let status = sse.line().await;
        assert!(status.starts_with("HTTP/1.1 200"), "{path}: {status}");
        while !sse.line().await.is_empty() {}
        sse
    }

    /// The next line it says, without its end.
    async fn line(&mut self) -> String {
        loop {
            if let Some(end) = self.read.find('\n') {
                let line: String = self.read.drain(..=end).collect();
                return line.trim_end_matches(['\r', '\n']).to_owned();
            }
            let mut chunk = [0u8; 4096];
            let n = tokio::time::timeout(NET, self.stream.read(&mut chunk))
                .await
                .expect("the stream said something in time")
                .unwrap();
            assert!(n > 0, "the stream ended");
            self.read.push_str(&String::from_utf8_lossy(&chunk[..n]));
        }
    }

    /// The first value it gives that `ok` is true of. Its chunks' sizes, and its
    /// keep-alives, are passed over.
    async fn until(&mut self, ok: impl Fn(&Value) -> bool) -> Value {
        loop {
            let line = self.line().await;
            if let Some(data) = line.strip_prefix("data:")
                && let Ok(value) = serde_json::from_str::<Value>(data.trim())
                && ok(&value)
            {
                return value;
            }
        }
    }
}

/// The file `name` in the archive `zip`.
fn unzipped(zip: &mut zip::ZipArchive<Cursor<Vec<u8>>>, name: &str) -> Vec<u8> {
    let mut file = zip.by_name(name).unwrap_or_else(|e| panic!("{name}: {e}"));
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).unwrap();
    bytes
}

#[tokio::test(flavor = "multi_thread")]
async fn the_gallery_lists_a_seeded_data_root_a_page_at_a_time_filtered_by_card_type() {
    let bench = Bench::start().await;
    let s = &bench.seeded;
    let types = bench.get("/gallery/card_types").await.json();
    let names: Vec<&str> = (types.as_array().unwrap().iter())
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    let all = [
        "capture",
        "burst",
        "stack",
        "scan",
        "sequence",
        "result",
        "example.spiral",
    ];
    assert_eq!(names, all);
    assert_eq!(types[6]["title"], "Spiral scan");
    let bulk = bench.get("/gallery/bulk_actions").await.json();
    assert_eq!(bulk[0]["action"], "delete_data");
    // Every one, the newest first, being written too: the defaults.
    let newest = vec![s.writing, s.result, s.scan, s.spiral, s.burst, s.capture];
    assert_eq!(bench.listed(json!({})).await, (newest.clone(), 6));
    let page = bench.listed(json!({"offset": 1, "limit": 2})).await;
    assert_eq!(page, (vec![s.result, s.scan], 6));
    // By card type: the store's own filter, and each looked at.
    let by = |types: Value| json!({ "card_types": types });
    assert_eq!(
        bench.listed(by(json!(["burst"]))).await,
        (vec![s.writing, s.burst], 2)
    );
    assert_eq!(
        bench.listed(by(json!(["example.spiral"]))).await,
        (vec![s.spiral], 1)
    );
    assert_eq!(bench.listed(by(json!(["scan"]))).await, (vec![s.scan], 1));
    let both = by(json!(["capture", "result"]));
    assert_eq!(bench.listed(both).await, (vec![s.result, s.capture], 2));
    // A type that isn't one, and a page too big.
    let refused = bench
        .failed("/gallery/list_data", by(json!(["nothing"])))
        .await;
    assert!(
        refused.starts_with("invalid_argument") && refused.contains("`nothing`"),
        "{refused}"
    );
    let answer = request(
        bench.at,
        "POST",
        &api("/gallery/list_data"),
        r#"{"limit": 501}"#,
    )
    .await;
    assert_eq!(answer.status, 422, "{}", answer.text());
    // Each entry's card, and where its files are.
    let listed = bench
        .output("/gallery/list_data", by(json!(["capture"])))
        .await;
    let entry = &listed["entries"][0];
    assert_eq!(entry["card"]["card_type"], "capture");
    assert_eq!(entry["card"]["name"], "Niere ä");
    let at = api(&format!("/captures/{}", s.capture));
    assert_eq!(entry["links"]["delete"], at);
    assert_eq!(entry["links"]["downloads"], json!([format!("{at}/zip")]));
    assert_eq!(
        entry["links"]["viewer"],
        format!("{at}/frames/{{index}}/preview")
    );
    let thumbnail = entry["links"]["thumbnail"].as_str().unwrap();
    let got = request(bench.at, "GET", thumbnail, "").await;
    assert_eq!((got.status, got.body.as_slice()), (200, &b"thumbnail"[..]));
    assert_eq!(got.header("content-type"), Some("image/jpeg"));
    assert_eq!(got.header("x-content-type-options"), Some("nosniff"));
    assert!(got.header("cache-control").unwrap().contains("immutable"));
    let card = &bench
        .output("/gallery/list_data", by(json!(["example.spiral"])))
        .await;
    assert_eq!(card["entries"][0]["card"]["card_type"], "example.spiral");
    assert_eq!(card["entries"][0]["links"]["thumbnail"], Value::Null);
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dataset_is_downloaded_as_a_zip_of_its_records_frames_and_artifacts() {
    let bench = Bench::start().await;
    let burst = bench.seeded.burst;
    let got = bench.get(&format!("/captures/{burst}/zip")).await;
    assert_eq!(got.status, 200, "{}", got.text());
    assert!(got.whole, "the ZIP was cut short");
    assert_eq!(got.header("content-type"), Some("application/zip"));
    let named = got.header("content-disposition").unwrap();
    assert!(
        named.starts_with("attachment; filename=\"Burst.zip\""),
        "{named}"
    );
    assert_eq!(got.header("x-content-type-options"), Some("nosniff"));
    let mut zip = zip::ZipArchive::new(Cursor::new(got.body)).unwrap();
    assert_eq!(zip.len(), 2 + 3 + 3);
    let metadata: Value = serde_json::from_slice(&unzipped(&mut zip, "metadata.json")).unwrap();
    let served = bench.get(&format!("/captures/{burst}/metadata")).await;
    assert_eq!(served.status, 200);
    assert_eq!(metadata, served.json());
    assert_eq!(metadata["dataset"]["id"], burst.to_string());
    assert_eq!(metadata["frames"].as_array().unwrap().len(), 3);
    let reader = bench.store.read(burst).unwrap();
    for n in 0..3 {
        let pixels = unzipped(&mut zip, &format!("frames/{n:06}.raw"));
        assert_eq!(pixels, reader.pixels(n).unwrap(), "frame {n}");
    }
    assert_eq!(
        unzipped(&mut zip, "artifacts/Zellkern ä.csv"),
        b"x,y\n1,2\n"
    );
    assert_eq!(unzipped(&mut zip, "artifacts/2.jpg"), b"two");
    // One being written, as it is; one that isn't there.
    let writing = bench
        .get(&format!("/captures/{}/zip", bench.seeded.writing))
        .await;
    assert_eq!(writing.status, 200);
    let mut zip = zip::ZipArchive::new(Cursor::new(writing.body)).unwrap();
    let metadata: Value = serde_json::from_slice(&unzipped(&mut zip, "metadata.json")).unwrap();
    assert_eq!(metadata["dataset"]["state"], "writing");
    assert_eq!(
        unzipped(&mut zip, "frames/000000.raw").len(),
        shape().bytes()
    );
    for missing in [Id::<Dataset>::new().to_string(), "not-an-id".to_owned()] {
        let got = bench.get(&format!("/captures/{missing}/zip")).await;
        assert_eq!(got.status, 404, "{}", got.text());
        assert_eq!(got.header("content-type"), Some("application/problem+json"));
        assert!(got.json()["type"].as_str().unwrap().ends_with("#not_found"));
    }
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_frame_raw_its_preview_and_an_artifact_are_served_and_nothing_else() {
    let bench = Bench::start().await;
    let s = &bench.seeded;
    let at = |path: &str| format!("/captures/{}{path}", s.burst);
    let raw = bench.get(&at("/frames/1")).await;
    assert_eq!(raw.status, 200);
    assert_eq!(
        raw.body,
        bench.store.read(s.burst).unwrap().pixels(1).unwrap()
    );
    assert_eq!(raw.header("content-type"), Some("application/octet-stream"));
    let named = raw.header("content-disposition").unwrap();
    assert!(named.contains("Burst 000001.raw"), "{named}");
    let preview = bench.get(&at("/frames/2/preview")).await;
    assert_eq!(
        (preview.status, preview.body.as_slice()),
        (200, &b"two"[..])
    );
    let table = bench.get(&at("/artifacts/ZELLKERN%20%C3%84.CSV")).await;
    assert_eq!(
        (table.status, table.body.as_slice()),
        (200, &b"x,y\n1,2\n"[..])
    );
    assert_eq!(table.header("content-type"), Some("text/csv"));
    let capture = format!("/captures/{}/frames/0/preview", s.capture);
    assert_eq!(bench.get(&capture).await.body, b"preview");
    // What isn't there, and what would climb out of the dataset.
    let missing = [
        at("/frames/1/preview"),
        at("/frames/3"),
        at("/frames/-1"),
        at("/frames/x/preview"),
        at("/artifacts/missing.csv"),
        at("/artifacts/..%2Fmetadata.json"),
        at("/artifacts/..%5C..%5Cmetadata.json"),
        at("/artifacts/%2e%2e"),
        at("/artifacts/thumbnails%2F0.jpg"),
        at("/artifacts/%ff"),
        format!("/captures/{}/thumbnail", s.burst),
        format!("/captures/{}/thumbnail", Id::<Dataset>::new()),
        "/captures/..%2F..%2Fthings/thumbnail".to_owned(),
    ];
    for path in missing {
        let got = bench.get(&path).await;
        assert_eq!(got.status, 404, "{path}: {}", got.text());
        assert_eq!(
            got.header("content-type"),
            Some("application/problem+json"),
            "{path}"
        );
        assert_eq!(
            got.header("x-content-type-options"),
            Some("nosniff"),
            "{path}"
        );
    }
    bench.stop().await;
}

/// A scan of one frame, with a deep-zoom pyramid in parts, `mosaic.dzi`, whose tiles are
/// written out of order: its ID.
fn seed_pyramid(store: &dyn Store, project: Id<Project>) -> Id<Dataset> {
    let spec = DatasetSpec::new("Mosaic", DatasetKind::Scan).with_shape(shape());
    let mut writer = store.begin(project, spec).unwrap();
    write_frames(writer.as_mut(), DatasetKind::Scan, 1);
    let pyramid = NewArtifact::new("mosaic.dzi", ArtifactKind::Pyramid, "application/xml");
    let mut parts = writer.attach_parts(pyramid).unwrap();
    for (name, bytes) in TILES {
        parts.part(name, bytes).unwrap();
    }
    parts.finish(DESCRIPTOR).unwrap();
    drop(parts);
    writer.finish().unwrap().id
}

/// The pyramid's descriptor.
const DESCRIPTOR: &[u8] = b"<Image TileSize=\"256\" Overlap=\"0\" Format=\"jpeg\"/>";

/// The pyramid's tiles, in the order they are written.
const TILES: [(&str, &[u8]); 3] = [
    ("mosaic_files/1/0_0.jpeg", b"tile 1"),
    ("mosaic_files/0/0_0.jpeg", b"top"),
    ("mosaic_files/1/1_0.jpeg", b"tile two"),
];

#[tokio::test(flavor = "multi_thread")]
async fn a_pyramids_parts_are_served_beside_it_and_zipped_after_it() {
    let bench = Bench::start().await;
    let id = seed_pyramid(bench.store.as_ref(), bench.project);
    let at = |path: &str| format!("/captures/{id}/artifacts/{path}");
    let descriptor = bench.get(&at("mosaic.dzi")).await;
    assert_eq!(
        (descriptor.status, descriptor.body.as_slice()),
        (200, DESCRIPTOR)
    );
    assert_eq!(descriptor.header("content-type"), Some("application/xml"));
    for (name, bytes) in TILES {
        let tile = bench.get(&at(name)).await;
        assert_eq!((tile.status, tile.body.as_slice()), (200, bytes), "{name}");
        assert_eq!(tile.header("content-type"), Some("image/jpeg"), "{name}");
        let kept = tile.header("cache-control").unwrap_or_default();
        assert!(kept.contains("immutable"), "{name}: {kept}");
        assert_eq!(tile.header("x-content-type-options"), Some("nosniff"));
    }
    let shouted = bench.get(&at("MOSAIC_FILES/1/0_0.JPEG")).await;
    assert_eq!(
        (shouted.status, shouted.body.as_slice()),
        (200, &b"tile 1"[..])
    );
    // What isn't one of its parts, and what would climb out of its folder.
    for missing in [
        "mosaic_files/9/9_9.jpeg",
        "mosaic_files/1",
        "mosaic_files/.parts.jsonl",
        "mosaic_files/..%2F..%2Fmetadata.json",
        "mosaic_files%2F..%2Fmosaic.dzi",
        "mosaic_files/1/0_0.jpeg/",
        "mosaic_files/1/0_0.jpeg%00",
        "mosaic_files/1%5C0_0.jpeg",
        "mosaic.dzi/0_0.jpeg",
        "other_files/0/0_0.jpeg",
        "%2e%2e/%2e%2e/metadata.json",
    ] {
        let got = bench.get(&at(missing)).await;
        assert_eq!(got.status, 404, "{missing}: {}", got.text());
        assert_eq!(got.header("content-type"), Some("application/problem+json"));
    }
    // The ZIP: its parts after it, in the order written, the same bytes each time.
    let zipped = bench.get(&format!("/captures/{id}/zip")).await;
    assert_eq!(zipped.status, 200, "{}", zipped.text());
    let again = bench.get(&format!("/captures/{id}/zip")).await;
    assert!(
        zipped.body == again.body,
        "the same dataset zips to the same bytes"
    );
    let mut zip = zip::ZipArchive::new(Cursor::new(zipped.body)).unwrap();
    let names: Vec<String> = (0..zip.len())
        .map(|n| zip.by_index(n).unwrap().name().unwrap().into_owned())
        .collect();
    let mut want = vec!["metadata.json", "README.txt", "frames/000000.raw"];
    want.push("artifacts/mosaic.dzi");
    want.extend(TILES.map(|(name, _)| name));
    let want: Vec<String> = (want.iter())
        .map(|n| match n.starts_with("mosaic_files") {
            true => format!("artifacts/{n}"),
            false => (*n).to_owned(),
        })
        .collect();
    assert_eq!(names, want);
    for (name, bytes) in TILES {
        assert_eq!(unzipped(&mut zip, &format!("artifacts/{name}")), bytes);
    }
    let metadata: Value = serde_json::from_slice(&unzipped(&mut zip, "metadata.json")).unwrap();
    let parts = &metadata["parts"];
    assert_eq!(parts.as_array().map(Vec::len), Some(1), "{metadata}");
    assert_eq!(parts[0]["folder"], "mosaic_files");
    assert_eq!(
        (parts[0]["count"].as_u64(), parts[0]["bytes"].as_u64()),
        (Some(3), Some(17))
    );
    let served = bench.get(&format!("/captures/{id}/metadata")).await;
    assert_eq!(served.json(), metadata);
    let readme = String::from_utf8(unzipped(&mut zip, "README.txt")).unwrap();
    assert!(
        readme.contains("artifacts/mosaic_files/  the 3 parts of mosaic.dzi"),
        "{readme}"
    );
    // A dataset with none says so.
    let burst = bench
        .get(&format!("/captures/{}/metadata", bench.seeded.burst))
        .await;
    assert_eq!(burst.json()["parts"], json!([]));
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dataset_is_shown_whole_and_its_frames_a_page_at_a_time() {
    let bench = Bench::start().await;
    let burst = bench.seeded.burst;
    let details = bench
        .output("/gallery/details", json!({ "dataset": burst }))
        .await;
    assert_eq!(details["dataset"]["frames"], 3);
    assert_eq!(details["spec"]["name"], "Burst");
    assert_eq!(details["entry"]["card"]["card_type"], "burst");
    let artifacts = details["artifacts"].as_array().unwrap();
    assert_eq!(artifacts.len(), 3);
    let href = api(&format!(
        "/captures/{burst}/artifacts/Zellkern%20%C3%A4.csv"
    ));
    assert_eq!(artifacts[2]["href"], href);
    assert_eq!(artifacts[2]["artifact"]["kind"], "table");
    // Its frames by default, then a page of them.
    let frames = bench
        .output("/gallery/frames", json!({ "dataset": burst }))
        .await;
    let frames = frames.as_array().unwrap();
    assert_eq!(frames.len(), 3);
    assert_eq!(frames[1]["frame"]["record"]["place"]["burst"], 1);
    assert_eq!(
        frames[1]["raw"],
        api(&format!("/captures/{burst}/frames/1"))
    );
    assert_eq!(frames[1]["preview"], Value::Null);
    let preview = api(&format!("/captures/{burst}/frames/2/preview"));
    assert_eq!(frames[2]["preview"], preview);
    let page = json!({ "dataset": burst, "from": 2, "count": 5 });
    assert_eq!(
        bench
            .output("/gallery/frames", page)
            .await
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let missing = json!({ "dataset": Id::<Dataset>::new() });
    let refused = bench.failed("/gallery/details", missing).await;
    assert!(refused.starts_with("not_found"), "{refused}");
    let answer = request(
        bench.at,
        "POST",
        &api("/gallery/details"),
        r#"{"dataset": "7"}"#,
    )
    .await;
    assert_eq!(answer.status, 422, "{}", answer.text());
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn datasets_are_deleted_by_the_route_and_the_gallery_but_not_while_written() {
    let mut bench = Bench::start().await;
    let s = &bench.seeded;
    let (capture, burst, result, writing) = (s.capture, s.burst, s.result, s.writing);
    let (spiral, scan) = (s.spiral, s.scan);
    let route = |id: Id<Dataset>| api(&format!("/captures/{id}"));
    let deleted = request(bench.at, "DELETE", &route(capture), "").await;
    assert_eq!(deleted.status, 204, "{}", deleted.text());
    for gone in [route(capture), route(Id::new()), api("/captures/not-an-id")] {
        let again = request(bench.at, "DELETE", &gone, "").await;
        assert_eq!(again.status, 404, "{gone}: {}", again.text());
    }
    assert_eq!(
        bench
            .get(&format!("/captures/{capture}/thumbnail"))
            .await
            .status,
        404
    );
    let busy = request(bench.at, "DELETE", &route(writing), "").await;
    assert_eq!(busy.status, 409, "{}", busy.text());
    assert!(busy.json()["type"].as_str().unwrap().ends_with("#busy"));
    // Those selected: the result goes with its source; what is being written is kept.
    let selected = json!({ "datasets": [burst, result, writing] });
    let done = bench.output("/gallery/delete_data", selected).await;
    assert_eq!(done["deleted"], json!([burst, result]));
    assert_eq!(done["kept"][0]["dataset"], json!(writing));
    assert!(
        done["kept"][0]["reason"]
            .as_str()
            .unwrap()
            .starts_with("busy: ")
    );
    // Every one of a card type; none, for no type; a type that isn't one, refused.
    let spirals = json!({ "card_types": ["example.spiral"] });
    let done = bench.output("/gallery/delete_all_data", spirals).await;
    assert_eq!(done, json!({ "deleted": [spiral], "kept": [] }));
    let none = bench
        .output("/gallery/delete_all_data", json!({ "card_types": [] }))
        .await;
    assert_eq!(none, json!({ "deleted": [], "kept": [] }));
    let unknown = json!({ "card_types": ["nothing"] });
    let refused = bench.failed("/gallery/delete_all_data", unknown).await;
    assert!(refused.starts_with("invalid_argument"), "{refused}");
    assert_eq!(bench.listed(json!({})).await, (vec![writing, scan], 2));
    // Once it is let go, what was being written is deleted too.
    drop(bench.writer.take());
    let all = json!({ "card_types": ["burst", "scan"] });
    let done = bench.output("/gallery/delete_all_data", all).await;
    assert_eq!(done, json!({ "deleted": [writing, scan], "kept": [] }));
    assert_eq!(bench.listed(json!({})).await, (vec![], 0));
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn each_change_is_told_whoever_made_it_until_the_gallery_stops() {
    let bench = Bench::start().await;
    let gallery = bench.gallery();
    assert!(gallery.following());
    let mut changes = Sse::open(bench.at, "/gallery/changed").await;
    // Made by whatever has the store, then deleted through the gallery's route.
    let spec = DatasetSpec::new("New", DatasetKind::Capture);
    let made = seed(bench.store.as_ref(), bench.project, spec, 1);
    let of = |what: &'static str| move |v: &Value| v["what"] == what && v["dataset"] == json!(made);
    let finished = changes.until(of("finished")).await;
    assert_eq!(finished["kind"], "capture");
    let deleted = request(bench.at, "DELETE", &api(&format!("/captures/{made}")), "").await;
    assert_eq!(deleted.status, 204);
    changes.until(of("deleted")).await;
    let scratch = bench.stop().await;
    assert!(!gallery.following());
    // The gallery has the store, and the store its files open, until the gallery goes: only
    // then can the folder go.
    drop(gallery);
    drop(scratch);
}

#[test]
fn a_tests_folder_is_new_though_a_run_with_the_same_process_id_left_its_own() {
    let parent = Scratch::new();
    // Folders by the names this run takes, each with what a run before it left there.
    for n in 0..64 {
        let left = parent
            .0
            .join(format!("tetera-api-data-{}-{n}", std::process::id()));
        std::fs::create_dir(&left).unwrap();
        std::fs::write(left.join("left.txt"), "a dataset of an earlier run").unwrap();
    }
    let scratch = Scratch::under(&parent.0);
    let within = std::fs::read_dir(&scratch.0).unwrap().count();
    assert_eq!(within, 0, "{} was already there", scratch.0.display());
}
