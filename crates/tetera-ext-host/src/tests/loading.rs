//! Loading at a start: each package through its loader, into the registrar, and what came of
//! each, whatever its loader does; and the host's loader of libraries, lending a library what
//! its manifest lends it (P2.12).

use super::Scratch;
use super::installed::{ID, install, names, outcome, package, python_package, root};
use crate::loading::{Loader, Loaders};
use crate::{Extensions, Guard, Outcome, Settings, Writer, load};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tetera_ext_api::core::{Cancel, Clock, Error, ErrorKind, ManualClock, Result, SystemClock, Um};
use tetera_ext_api::data::{MemoryStore, Store};
use tetera_ext_api::hal::camera::Camera;
use tetera_ext_api::hal::fake::{FakeStage, Pace};
use tetera_ext_api::hal::stage::Stage;
use tetera_ext_api::job::fake::FakeJobService;
use tetera_ext_api::job::{Job, JobService, JobState};
use tetera_ext_api::semver::Version;
use tetera_ext_api::ui::MemorySettings;
use tetera_ext_api::workflow::fake::{FakeInstrument, MemoryLog, WAIT};
use tetera_ext_api::workflow::{Device, Devices, Instrument, Request, run};
use tetera_ext_api::{About, Extension, Permission, Provides, Registrar, extension};
use tetera_ext_python::Python;

type Make = dyn Fn(About) -> Result<Box<dyn Extension>> + Send + Sync;

/// What a loader of the test's was asked to load.
#[derive(Debug, Clone)]
struct Asked {
    about: About,
    provides: Provides,
    permissions: Vec<Permission>,
    path: PathBuf,
    entry: Option<String>,
}

/// A loader of the test's: what it is asked for, kept, and what it gives, made by `make`.
struct Fake {
    make: Box<Make>,
    asked: Mutex<Vec<Asked>>,
}

impl Fake {
    fn new(make: impl Fn(About) -> Result<Box<dyn Extension>> + Send + Sync + 'static) -> Self {
        Self {
            make: Box::new(make),
            asked: Mutex::new(Vec::new()),
        }
    }

    fn asked(&self) -> Vec<Asked> {
        self.asked.lock().unwrap().clone()
    }

    fn ask(
        &self,
        about: About,
        provides: &Provides,
        permissions: &[Permission],
        path: &Path,
        entry: Option<&str>,
    ) -> Result<Box<dyn Extension>> {
        self.asked.lock().unwrap().push(Asked {
            about: about.clone(),
            provides: provides.clone(),
            permissions: permissions.to_vec(),
            path: path.to_owned(),
            entry: entry.map(str::to_owned),
        });
        (self.make)(about)
    }
}

impl Loader for Fake {
    fn library(
        &self,
        about: About,
        provides: &Provides,
        permissions: &[Permission],
        library: &Path,
    ) -> Result<Box<dyn Extension>> {
        self.ask(about, provides, permissions, library, None)
    }

    fn module(
        &self,
        about: About,
        provides: &Provides,
        permissions: &[Permission],
        package: &Path,
        entry: &str,
    ) -> Result<Box<dyn Extension>> {
        self.ask(about, provides, permissions, package, Some(entry))
    }
}

/// An extension of `about` that registers nothing.
fn nothing(about: About) -> Result<Box<dyn Extension>> {
    Ok(Box::new(extension::from_fn(about, |_| Ok(()))))
}

/// A data root whose packages are `packages`, installed at an earlier start.
fn installed(scratch: &Scratch, packages: impl IntoIterator<Item = Vec<u8>>) -> PathBuf {
    let root = root(scratch);
    let extensions = Extensions::open(&root).unwrap();
    for bytes in packages {
        install(&extensions, bytes);
    }
    root
}

/// A start: the packages in `root` opened and loaded through `loader`.
fn start(root: &Path, registrar: &mut Registrar, loader: &dyn Loader) -> Extensions {
    let mut extensions = Extensions::open(root).unwrap();
    extensions.load_with(registrar, loader);
    extensions
}

#[test]
fn a_package_installed_is_loaded_into_the_registrar_at_the_next_start() {
    let scratch = Scratch::new();
    let root = installed(&scratch, [package("1.2.3", "# Invert\n")]);
    let fake = Fake::new(nothing);
    let mut registrar = Registrar::new();
    let extensions = start(&root, &mut registrar, &fake);
    assert_eq!(
        outcome(extensions.plan()),
        Some(("1.2.3".into(), Outcome::Load))
    );
    assert_eq!(extensions.loaded(), 1);
    assert_eq!(registrar.extensions().len(), 1);
    assert_eq!(registrar.extensions()[0].id, ID);
    // Its loader is given who its manifest says it is and what it provides, to check its
    // code against, the permissions its manifest names, to give its code, and its library's
    // path, Windows'.
    let asked = fake.asked();
    assert_eq!(asked.len(), 1);
    let Asked {
        about,
        provides,
        permissions,
        path,
        entry,
    } = &asked[0];
    let manifest = (extensions.plan().get(ID).unwrap().manifest.clone()).unwrap();
    assert_eq!(about, &manifest.about());
    assert_eq!(provides, &manifest.extension.provides);
    assert_eq!(provides.nodes, ["example.invert"]);
    assert_eq!(permissions, &manifest.extension.permissions);
    assert_eq!(permissions, &[Permission::Gpu]);
    assert_eq!(
        path,
        &root.join(ID).join("1.2.3").join("lib").join("invert.dll")
    );
    assert!(!path.to_string_lossy().contains('/'), "{}", path.display());
    assert!(path.is_file());
    assert_eq!(entry, &None);
    assert!(extensions.pending().unwrap().is_empty());
}

#[test]
fn a_python_package_is_loaded_through_its_module() {
    let scratch = Scratch::new();
    let root = installed(&scratch, [python_package(ID)]);
    let fake = Fake::new(nothing);
    let mut registrar = Registrar::new();
    let extensions = start(&root, &mut registrar, &fake);
    assert_eq!(
        outcome(extensions.plan()),
        Some(("1.2.3".into(), Outcome::Load))
    );
    let asked = fake.asked();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].path, root.join(ID).join("1.2.3"));
    assert_eq!(asked[0].entry.as_deref(), Some("invert"));
    assert_eq!(asked[0].provides.nodes, ["example.invert"]);
    assert_eq!(asked[0].permissions, [Permission::Gpu]);
    assert_eq!(registrar.extensions()[0].id, ID);
}

#[test]
fn packages_load_in_the_order_of_their_ids_and_one_that_fails_stops_no_other() {
    let scratch = Scratch::new();
    let blur = "org.example.blur";
    let root = installed(
        &scratch,
        [
            package("1.2.3", "# Invert\n"),
            python_package(blur),
            python_package("org.example.zoom"),
        ],
    );
    let fake = Fake::new(|about| {
        if about.id == ID {
            panic!("the loader of {} broke", about.id);
        }
        nothing(about)
    });
    let mut registrar = Registrar::new();
    let extensions = start(&root, &mut registrar, &fake);
    let ids: Vec<_> = fake.asked().into_iter().map(|a| a.about.id).collect();
    assert_eq!(ids, [blur, ID, "org.example.zoom"]);
    match &extensions.plan().get(ID).unwrap().outcome {
        Outcome::Failed(why) => assert_eq!(
            why,
            "its loader panicked: the loader of org.example.invert broke"
        ),
        other => panic!("{other:?}"),
    }
    let loaded: Vec<_> = registrar
        .extensions()
        .iter()
        .map(|a| a.id.as_str())
        .collect();
    assert_eq!(loaded, [blur, "org.example.zoom"]);
    assert_eq!(extensions.loaded(), 2);
    assert_eq!(extensions.installed(), 3);
}

#[test]
fn what_its_loader_refuses_is_refused_and_what_else_goes_wrong_fails() {
    let scratch = Scratch::new();
    let root = installed(&scratch, [package("1.2.3", "# Invert\n")]);
    let outcome_of = |make: fn(About) -> Result<Box<dyn Extension>>| {
        let mut registrar = Registrar::new();
        let extensions = start(&root, &mut registrar, &Fake::new(make));
        assert!(registrar.extensions().is_empty());
        assert_eq!(extensions.loaded(), 0);
        // What failed to load would fail the same way at the next start: nothing waits.
        assert!(extensions.pending().unwrap().is_empty());
        assert_eq!(
            outcome(&extensions.next().unwrap()),
            Some(("1.2.3".into(), Outcome::Load))
        );
        extensions.plan().get(ID).unwrap().outcome.clone()
    };
    assert_eq!(
        outcome_of(|_| Err(Error::invalid_argument("its library isn't ABI 1"))),
        Outcome::Refused {
            by: None,
            why: "its library isn't ABI 1".into()
        }
    );
    assert_eq!(
        outcome_of(|_| Err(Error::internal("the DLL can't be read").context("loading"))),
        Outcome::Failed("loading: the DLL can't be read".into())
    );
    assert_eq!(
        outcome_of(|_| Err(Error::timeout("its worker didn't start"))),
        Outcome::Failed("its worker didn't start".into())
    );
    // A loader that refuses with a package's refusal names its guard.
    assert_eq!(
        outcome_of(|_| Err(crate::Refusal::new(Guard::Platform, "an Arm64EC DLL").into())),
        Outcome::Refused {
            by: Some(Guard::Platform),
            why: "the package is refused by its platform guard: an Arm64EC DLL".into()
        }
    );
    match outcome_of(|_| std::panic::panic_any(7_u32)) {
        Outcome::Failed(why) => assert_eq!(why, "its loader panicked: something other than text"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn what_the_registrar_refuses_is_refused_and_a_failed_register_fails() {
    let scratch = Scratch::new();
    let root = installed(&scratch, [package("1.2.3", "# Invert\n")]);
    // An extension of the same ID, built into the server.
    let mut registrar = Registrar::new();
    let builtin = About::new(ID, "Invert, built in", Version::new(9, 0, 0));
    registrar
        .install(&extension::from_fn(builtin, |_| Ok(())))
        .unwrap();
    let extensions = start(&root, &mut registrar, &Fake::new(nothing));
    match &extensions.plan().get(ID).unwrap().outcome {
        Outcome::Refused { by: None, why } => {
            assert!(
                why.contains("is installed already, at version 9.0.0"),
                "{why}"
            )
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(registrar.extensions().len(), 1);
    // Its register fails: as its error's kind says.
    let fails = |about| -> Result<Box<dyn Extension>> {
        Ok(Box::new(extension::from_fn(about, |_| {
            Err(Error::internal("its settings' migrations have a gap"))
        })))
    };
    let mut registrar = Registrar::new();
    let extensions = start(&root, &mut registrar, &Fake::new(fails));
    match &extensions.plan().get(ID).unwrap().outcome {
        Outcome::Failed(why) => assert!(why.contains("migrations have a gap"), "{why}"),
        other => panic!("{other:?}"),
    }
    assert!(registrar.extensions().is_empty());
}

#[test]
fn code_that_says_it_is_another_extension_is_refused() {
    let scratch = Scratch::new();
    let root = installed(&scratch, [package("1.2.3", "# Invert\n")]);
    for (id, version) in [("org.example.other", "1.2.3"), (ID, "1.2.4")] {
        let fake = Fake::new(move |about| {
            let claimed = About::new(id, "Other", Version::parse(version).unwrap())
                .needs(about.extension_api);
            nothing(claimed)
        });
        let mut registrar = Registrar::new();
        let extensions = start(&root, &mut registrar, &fake);
        match &extensions.plan().get(ID).unwrap().outcome {
            Outcome::Refused { by: None, why } => assert_eq!(
                why,
                &format!(
                    "its code says it is `{id}` {version}, and its manifest \
                     `org.example.invert` 1.2.3"
                )
            ),
            other => panic!("{other:?}"),
        }
        assert!(registrar.extensions().is_empty());
    }
}

#[test]
fn a_package_disabled_removed_or_failed_is_never_loaded() {
    let scratch = Scratch::new();
    let blur = "org.example.blur";
    let zoom = "org.example.zoom";
    let root = installed(
        &scratch,
        [
            package("1.2.3", "# Invert\n"),
            python_package(blur),
            python_package(zoom),
        ],
    );
    let extensions = Extensions::open(&root).unwrap();
    extensions.disable(ID).unwrap();
    extensions.remove(blur).unwrap();
    drop(extensions);
    std::fs::remove_file(root.join(zoom).join("1.2.3").join("pyproject.toml")).unwrap();
    let fake = Fake::new(nothing);
    let mut registrar = Registrar::new();
    let extensions = start(&root, &mut registrar, &fake);
    assert!(fake.asked().is_empty());
    assert!(registrar.extensions().is_empty());
    let outcomes: Vec<_> = (extensions.plan().extensions.iter())
        .map(|p| (p.id.as_str(), p.outcome.words()))
        .collect();
    assert_eq!(outcomes[0], (blur, "removed".to_owned()));
    assert_eq!(outcomes[1], (ID, "disabled".to_owned()));
    assert_eq!(outcomes[2].0, zoom);
    assert!(
        outcomes[2].1.starts_with("fails: its files are missing"),
        "{}",
        outcomes[2].1
    );
    assert_eq!(names(&root), [".incoming", ID, zoom]);
}

/// The kickoff's Python, its environments in `folder`.
fn python(folder: &Path) -> Python {
    let clock: Arc<dyn Clock> = Arc::new(ManualClock::default());
    Python::new(&tetera_ext_python::Settings::default(), folder, clock)
}

#[test]
fn on_an_empty_data_root_nothing_is_installed_and_nothing_registered() {
    let scratch = Scratch::new();
    let folder = root(&scratch);
    let mut registrar = Registrar::new();
    let python = python(&scratch.0.join("python"));
    let extensions = load(&Settings::default(), &folder, &python, &mut registrar).unwrap();
    assert_eq!(extensions.installed(), 0);
    assert!(registrar.extensions().is_empty());
    assert_eq!(names(&folder), [".incoming"]);
}

/// The real loaders, `tetera-ext-abi`'s and `tetera-ext-python`'s: a library whose headers
/// pass the platform's guard, but which is no DLL Windows loads, is refused by P2.10's
/// loader, and the server goes on. `tests/libraries.rs` loads a real one.
#[test]
fn a_library_its_loader_cant_load_never_stops_the_server() {
    let scratch = Scratch::new();
    let root = installed(&scratch, [package("1.2.3", "# Invert\n")]);
    let mut registrar = Registrar::new();
    let python = python(&scratch.0.join("python"));
    let extensions = load(&Settings::default(), &root, &python, &mut registrar).unwrap();
    match &extensions.plan().get(ID).unwrap().outcome {
        Outcome::Refused { by: None, why } => assert!(
            why.contains("extension `org.example.invert`'s library")
                && why.contains("can't be loaded: "),
            "{why}"
        ),
        other => panic!("{other:?}"),
    }
    assert!(registrar.extensions().is_empty());
    assert_eq!(extensions.installed(), 1);
    assert_eq!(extensions.loaded(), 0);
}

/// The nodes of `tetera-ext-python`'s fixture module `kinds`.
const KINDS: [&str; 10] = [
    "fixture.add",
    "fixture.area",
    "fixture.both",
    "fixture.bright",
    "fixture.halve",
    "fixture.invert",
    "fixture.keys",
    "fixture.measure",
    "fixture.picky",
    "fixture.scale",
];

/// A Python extension's package of `manifest`: `tetera-ext-python`'s fixture, its project,
/// its lock and its module `module`, as they are there.
fn fixture(manifest: &str, module: &str) -> Vec<u8> {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("tetera-ext-python")
        .join("tests")
        .join("fixtures")
        .join("nodes");
    let read = |name: &str| std::fs::read(fixture.join(name)).unwrap();
    let file = format!("{module}.py");
    let mut writer = Writer::new();
    writer
        .file("manifest.toml", manifest.as_bytes())
        .unwrap()
        .file("pyproject.toml", &read("pyproject.toml"))
        .unwrap()
        .file("uv.lock", &read("uv.lock"))
        .unwrap()
        .file(&file, &read(&file))
        .unwrap();
    writer.finish().unwrap()
}

/// A Python extension's package, its ID `id`: the fixture's module `kinds`, with a manifest
/// that provides `nodes`.
fn kinds(id: &str, nodes: &[&str]) -> Vec<u8> {
    let manifest = (super::python().replace(ID, id))
        .replace(
            "nodes = [\"example.invert\"]",
            &format!("nodes = {nodes:?}"),
        )
        .replace("entry = \"invert\"", "entry = \"kinds\"");
    fixture(&manifest, "kinds")
}

/// The real loaders, with Python: a module whose worker describes the nodes its manifest
/// provides is loaded, its nodes into the registrar; one whose manifest provides others is
/// refused, saying what differs, as a library is, and the server goes on. Their environments
/// are made from what uv's cache holds, which the gates fill before the tests.
#[test]
fn a_module_is_loaded_only_if_it_registers_what_its_manifest_provides() {
    let scratch = Scratch::new();
    let other = "org.example.kinds";
    let mut provided = KINDS[1..].to_vec();
    provided.push("fixture.subtract");
    let root = installed(&scratch, [kinds(ID, &KINDS), kinds(other, &provided)]);
    let mut registrar = Registrar::new();
    let clock: Arc<dyn Clock> = Arc::new(ManualClock::default());
    let settings = tetera_ext_python::Settings {
        offline: true,
        ..tetera_ext_python::Settings::default()
    };
    let python = Python::new(&settings, &scratch.0.join("python"), clock);
    let extensions = load(&Settings::default(), &root, &python, &mut registrar).unwrap();
    assert_eq!(
        outcome(extensions.plan()),
        Some(("1.2.3".into(), Outcome::Load)),
        "{:?}",
        extensions.plan()
    );
    match &extensions.plan().get(other).unwrap().outcome {
        Outcome::Refused { by: None, why } => assert_eq!(
            why,
            &format!(
                "extension `{other}`'s module `kinds` doesn't register what its manifest \
                 provides: it registers nodes {KINDS:?}, and its manifest provides {:?}",
                [&KINDS[1..], &["fixture.subtract"]].concat()
            )
        ),
        other => panic!("{other:?}"),
    }
    let loaded: Vec<_> = (registrar.extensions().iter())
        .map(|a| a.id.as_str())
        .collect();
    assert_eq!(loaded, [ID]);
    let mut nodes: Vec<_> = registrar.nodes().iter().map(|(id, _, _)| id).collect();
    nodes.dedup();
    assert_eq!(nodes, KINDS);
    assert_eq!(extensions.loaded(), 1);
}

/// The workflows of `tetera-ext-python`'s fixture module `flows`.
const FLOWS: [&str; 13] = [
    "stack", "each", "frames", "obeys", "deaf", "sleeps", "blocks", "exits", "moves", "fails",
    "oops", "fibs", "parts",
];

/// How long a run is waited for, in real time, before the test fails: only what would
/// otherwise hang.
const NET: Duration = Duration::from_secs(120);

/// A Python extension's package: the fixture's module `flows`, with a manifest that provides
/// its workflows, its panel and its card type, and names `permissions`, as TOML.
fn flows(permissions: &str) -> Vec<u8> {
    let provides = format!(
        "workflows = {FLOWS:?}\npanels = [\"fixture.stack\"]\ncard_types = [\"fixture.stack\"]"
    );
    let manifest = (super::python())
        .replace(
            "permissions = [\"gpu\"]",
            &format!("permissions = {permissions}"),
        )
        .replace("nodes = [\"example.invert\"]", &provides)
        .replace("entry = \"invert\"", "entry = \"flows\"");
    fixture(&manifest, "flows")
}

/// A run of `registrar`'s workflow `moves`, on a fake stage that moves at once: its job, once
/// it has ended.
fn moves(registrar: &Registrar) -> Job {
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    let store = Arc::new(MemoryStore::new(clock.clone()));
    let project = store.ensure_project("Loading").unwrap().id;
    let stage = Arc::new(FakeStage::new(clock.clone(), Pace::Instant));
    let instrument = Instrument::new(
        store,
        Arc::new(MemorySettings::new()),
        Arc::new(registrar.workflows().clone()),
        Arc::new(MemoryLog::new()),
    )
    .with_devices(Devices::new().with(Device::Stage(stage)));
    let jobs = FakeJobService::new(clock);
    let request = Request::new("moves", project, "test");
    let id = run::submit(&jobs, &instrument, request).unwrap().id;
    let (net, done) = (Cancel::new(), Cancel::new());
    let watchdog = std::thread::spawn({
        let (net, done) = (net.clone(), done.clone());
        move || {
            if SystemClock::new().wait_for(NET, &done).is_ok() {
                net.cancel();
            }
        }
    });
    let ended = jobs.wait(id, Duration::MAX, &net);
    done.cancel();
    let _ = watchdog.join();
    ended.unwrap_or_else(|e| panic!("`moves` didn't end: {e}"))
}

/// The real loaders, with Python: a module is given the permissions its manifest names, and
/// no other. One whose manifest names `instrument` runs a workflow that moves the stage; one
/// whose manifest names only `gpu` is refused the instrument, saying which permission it
/// lacks, as one never given any is (`tetera-ext-python`'s tests). Both are made from the
/// same environment, made once, from what uv's cache holds, which the gates fill before the
/// tests.
#[test]
fn a_module_is_given_the_permissions_its_manifest_names_and_no_other() {
    let held = Scratch::new();
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    let settings = tetera_ext_python::Settings {
        offline: true,
        ..tetera_ext_python::Settings::default()
    };
    let python = Python::new(&settings, &held.0.join("python"), clock);
    let run = |permissions: &str| {
        let scratch = Scratch::new();
        let root = installed(&scratch, [flows(permissions)]);
        let mut registrar = Registrar::new();
        let extensions = load(&Settings::default(), &root, &python, &mut registrar).unwrap();
        assert_eq!(
            outcome(extensions.plan()),
            Some(("1.2.3".into(), Outcome::Load)),
            "{:?}",
            extensions.plan()
        );
        moves(&registrar)
    };
    let job = run(r#"["gpu", "instrument"]"#);
    assert_eq!(job.state, JobState::Succeeded, "{job:?}");
    assert_eq!(job.result.unwrap().summary, "Moved to x 50000.0 µm");
    let job = run(r#"["gpu"]"#);
    assert_eq!(job.state, JobState::Failed, "{job:?}");
    let error = job.error.unwrap();
    assert_eq!(
        (error.kind, error.message.as_str()),
        (
            ErrorKind::InvalidArgument,
            "the instrument isn't lent: the manifest doesn't name the `instrument` permission"
        )
    );
}

/// How many folders above the running test's are looked in for a fixture's library.
const ABOVE: usize = 5;

/// The workflows fixture's library, `ext-fixture-workflows` (P2.12), as the gates build it
/// before the tests: in the running binary's folder or one of the few above it, as
/// `tests::libraries` finds the numbers fixture's. Its test fails, naming the command that
/// builds it, if it isn't built.
fn workflows_library() -> PathBuf {
    let file = format!(
        "{}ext_fixture_workflows{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    );
    let running = std::env::current_exe().expect("a test knows its own path");
    (running.ancestors().skip(1).take(ABOVE + 1))
        .map(|folder| folder.join(&file))
        .find(|path| path.is_file())
        .unwrap_or_else(|| {
            panic!(
                "ext-fixture-workflows's library isn't built: build it with `cargo build -p \
                 ext-fixture-workflows`, as `cargo xtask gate quick` does before the tests"
            )
        })
}

/// An instrument of fakes with the workflows fixture's `walk`, its library loaded by the
/// host's own loader of libraries, lent `permissions`, as its manifest would lend them.
fn walk_lent(permissions: &[Permission]) -> FakeInstrument {
    let scratch = Scratch::new();
    let clock: Arc<dyn Clock> = Arc::new(ManualClock::default());
    let settings = tetera_ext_python::Settings::default();
    let python = Python::new(&settings, &scratch.0.join("python"), clock);
    let loaders = Loaders { python: &python };
    let about = About::new("org.example.workflows", "Workflows", Version::new(0, 1, 0));
    let mut provides = Provides::default();
    provides.workflows = vec!["dwell".into(), "walk".into()];
    provides.panels = vec!["workflows.walk".into()];
    provides.card_types = vec!["workflows.walks".into()];
    let library = workflows_library();
    let extension = (loaders.library(about, &provides, permissions, &library)).unwrap();
    let mut registrar = Registrar::new();
    registrar.install(extension.as_ref()).unwrap();
    let bench = FakeInstrument::new();
    bench.add(registrar.workflows().get("walk").unwrap().item.clone());
    bench
}

#[test]
fn the_hosts_loader_lends_a_library_the_instrument_its_manifest_lends_it() {
    let bench = walk_lent(&[Permission::Instrument]);
    let job = bench.submit(bench.request("walk")).unwrap();
    for _ in 0..2 {
        let exposing = bench.clock.wait_for_waiters(1, WAIT);
        assert!(exposing, "the snap exposes: {:?}", bench.jobs.get(job.id));
        bench.clock.advance(bench.camera.config().exposure);
    }
    let ended = bench.wait(job.id);
    assert_eq!(ended.state, JobState::Succeeded, "{:?}", ended.error);
    assert_eq!(bench.stage.reading().unwrap().position.x, Um(20.0));
}

#[test]
fn the_hosts_loader_lends_a_library_nothing_its_manifest_doesnt_lend_it() {
    for permissions in [&[][..], &[Permission::Gpu]] {
        let bench = walk_lent(permissions);
        let ended = bench.run(bench.request("walk")).unwrap();
        assert_eq!(ended.state, JobState::Failed, "lent {permissions:?}");
        let error = ended.error.unwrap();
        assert_eq!(error.kind, ErrorKind::InvalidArgument);
        assert_eq!(
            error.message,
            "the instrument isn't lent: the manifest doesn't name the `instrument` permission"
        );
        assert_eq!(
            bench.stage.reading().unwrap().position.x,
            Um(0.0),
            "it never moved"
        );
    }
}
