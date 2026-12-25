//! What the unit tests serve: a folder of their own, packages written by P2.09's writer, and
//! the crate's Things served in process, on a port the system picks, over the packages in a
//! folder, as a start of the server's finds them.

use super::http::{self, Answered, Sent};
use crate::things_with;
use serde_json::Value;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use teta_wot::prelude::ThingServer;
use teta_wot::server::Security;
use tetera_api_core::{API_PREFIX, Host};
use tetera_client::{Client, Thing};
use tetera_ext_api::Registrar;
use tetera_ext_api::core::Clock;
use tetera_ext_api::job::FakeJobService;
use tetera_ext_api::workflow::Instrument;
use tetera_ext_api::workflow::fake::FakeInstrument;
use tetera_ext_host::{Extensions, Writer};
use tetera_testkit::wait::{self, NET};
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

/// The extension of the packages the tests write.
pub const ID: &str = "org.example.invert";

/// A folder of the test's own, removed when it drops. Nothing in it is loaded, so Windows
/// lets it go.
pub struct Scratch(pub PathBuf);

impl Scratch {
    /// A new folder, empty.
    pub fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("tetera-api-ext-test-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    /// The packages' folder: the data root's `extensions`.
    pub fn extensions(&self) -> PathBuf {
        self.0.join("extensions")
    }

    /// The names in the packages' incoming folder.
    pub fn incoming(&self) -> Vec<String> {
        names(&self.extensions().join(tetera_ext_host::installed::INCOMING))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The names in `folder`, in order: none if it isn't there.
pub fn names(folder: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut names: Vec<String> = (entries.flatten())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// A manifest of `org.example.invert` at `version`, its library `lib/invert.dll`, as P2.09's
/// tests write theirs.
pub fn manifest(version: &str) -> String {
    format!(
        r#"[extension]
id = "{ID}"
name = "Invert"
publisher = "Example"
version = "{version}"
license = "MIT OR Apache-2.0"
description = "Inverts an image's samples."
extension_api = "^1.0.0-alpha.2"
permissions = ["gpu"]

[extension.provides]
nodes = ["example.invert"]

[rust]
library = "lib/invert.dll"
"#
    )
}

/// A library's bytes: an x86-64 DLL's headers, PE32+, as Microsoft's "PE Format" lays them
/// out, and some more. Never loaded: P2.09's platform guard reads its headers, and no more.
/// Ported from P2.09's `crates/tetera-ext-host/src/tests/raw.rs` (`pe`) and `mod.rs`
/// (`library`).
pub fn library() -> Vec<u8> {
    const PE_AT: usize = 0x80;
    let mut bytes = vec![0_u8; PE_AT + 24 + 240];
    bytes[..2].copy_from_slice(b"MZ");
    bytes[0x3c..0x40].copy_from_slice(&(PE_AT as u32).to_le_bytes());
    bytes[PE_AT..PE_AT + 4].copy_from_slice(b"PE\0\0");
    // The machine, x86-64; the optional header's size; the characteristics, a DLL's.
    bytes[PE_AT + 4..PE_AT + 6].copy_from_slice(&0x8664_u16.to_le_bytes());
    bytes[PE_AT + 20..PE_AT + 22].copy_from_slice(&240_u16.to_le_bytes());
    bytes[PE_AT + 22..PE_AT + 24].copy_from_slice(&0x2022_u16.to_le_bytes());
    // PE32+.
    bytes[PE_AT + 24..PE_AT + 26].copy_from_slice(&0x20b_u16.to_le_bytes());
    bytes.resize(4_096, 0xcc);
    bytes
}

/// A package of `org.example.invert` at `version`, its README saying `readme`: its bytes.
pub fn package(version: &str, readme: &str) -> Vec<u8> {
    with_manifest(&manifest(version), readme)
}

/// A package whose manifest is `manifest`, with the library and a README saying `readme`.
pub fn with_manifest(manifest: &str, readme: &str) -> Vec<u8> {
    let mut writer = Writer::new();
    writer
        .file("manifest.toml", manifest.as_bytes())
        .unwrap()
        .file("lib/invert.dll", &library())
        .unwrap()
        .file("README.md", readme.as_bytes())
        .unwrap();
    writer.finish().unwrap()
}

/// A package's SHA-256, in hex, as P2.09's reader gives it.
pub fn sha256(bytes: &[u8]) -> String {
    let read = tetera_ext_host::Package::read(std::io::Cursor::new(bytes));
    read.unwrap().sha256_hex()
}

/// How a bench is served.
#[derive(Default)]
pub struct Given {
    /// The most bytes an upload may hold, if not the crate's limit.
    pub limit: Option<u64>,
    /// The lab's token, if the server asks for one.
    pub token: Option<String>,
    /// No packages among the host's services, as a test's host may have none.
    pub no_packages: bool,
}

/// The crate's Things, served in process at a start on the packages in a folder.
pub struct Bench {
    /// A client of the server.
    pub client: Client,
    /// Where it listens.
    pub at: SocketAddr,
    stop: Option<oneshot::Sender<()>>,
    serving: Option<JoinHandle<std::result::Result<(), teta_wot::server::ServeError>>>,
}

impl Bench {
    /// A start on the packages in `scratch`, served as the crate's defaults say.
    pub async fn start(scratch: &Scratch) -> Self {
        Self::with(scratch, Given::default()).await
    }

    /// A start on the packages in `scratch`, served as `given` says: P2.09's
    /// [`Extensions::open`], whose plan loads what it would load, without loading it, as
    /// nothing here is a library to load.
    pub async fn with(scratch: &Scratch, given: Given) -> Self {
        let fakes = FakeInstrument::new();
        let clock: Arc<dyn Clock> = Arc::new(fakes.clock.clone());
        let jobs = Arc::new(FakeJobService::new(clock.clone()));
        let registrar = Registrar::new();
        let workflows = Arc::new(registrar.workflows().clone());
        let instrument = Instrument::new(
            fakes.store.clone(),
            fakes.settings.clone(),
            workflows,
            fakes.log.clone(),
        )
        .with_devices(fakes.devices());
        let mut host =
            Host::builder(Arc::new(registrar), instrument, jobs, clock).data_root(&scratch.0);
        let extensions = (!given.no_packages)
            .then(|| Arc::new(Extensions::open(&scratch.extensions()).unwrap()));
        if let Some(extensions) = &extensions {
            host = host.service(extensions.clone());
        }
        let host = host.build();
        let set = things_with(&host, given.limit.unwrap_or(crate::UPLOAD_LIMIT));
        assert_eq!(set.names(), ["extensions"]);
        assert_eq!(set.has_routes(), extensions.is_some(), "the upload's route");
        let mut builder = ThingServer::builder().api_prefix(API_PREFIX);
        if let Some(token) = given.token {
            builder = builder.security(Security::bearer(token));
        }
        let server = set.add_to(builder).build().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = listener.local_addr().unwrap();
        let (stop, stopped) = oneshot::channel::<()>();
        let serving = tokio::spawn(server.serve_with(listener, async {
            let _ = stopped.await;
        }));
        Self {
            client: Client::at(at),
            at,
            stop: Some(stop),
            serving: Some(serving),
        }
    }

    /// The `extensions` Thing.
    pub async fn thing(&self) -> Thing {
        self.client.thing("extensions").await.unwrap()
    }

    /// The `extensions` Thing's property `name`, as it reads.
    pub async fn read(&self, name: &str) -> Value {
        self.thing().await.read(name).await.unwrap()
    }

    /// The upload's route, as the `upload` property gives it, on the server's origin.
    pub async fn upload_url(&self) -> String {
        let upload = self.read("upload").await;
        let href = upload["href"].as_str().expect("the upload's href");
        self.client.url(href)
    }

    /// Uploads `bytes` in one piece.
    pub async fn upload(&self, bytes: Vec<u8>) -> Answered {
        self.upload_as(bytes, Sent::Whole, None).await
    }

    /// Uploads `bytes`, as `sent`, with the token `token`, if given.
    pub async fn upload_as(&self, bytes: Vec<u8>, sent: Sent, token: Option<&str>) -> Answered {
        let url = self.client.url(&format!("{API_PREFIX}{}", crate::PACKAGES));
        http::post(&url, bytes, sent, token).await
    }

    /// Stops serving, and waits for it.
    pub async fn stop(mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(serving) = self.serving.take() {
            let served = wait::within("the server's stop", NET, serving).await;
            served.unwrap().unwrap().unwrap();
        }
    }
}

impl Drop for Bench {
    /// Stops serving, if the test didn't, so that a failed test ends.
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }
}
