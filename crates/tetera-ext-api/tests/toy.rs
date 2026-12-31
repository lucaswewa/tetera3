//! A toy extension of one of each kind, installed into a test host that lists what it
//! provides, makes its device and runs its workflow; and every refusal of an extension.
//!
//! The toy depends on `tetera-ext-api` alone, as an extension would: its serde and schemars
//! derives go through the crate's re-exports.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tetera_ext_api::data::Dataset;
use tetera_ext_api::hal::fake::stage::{FakeStage, Pace};
use tetera_ext_api::job::JobState;
use tetera_ext_api::node::{Context as NodeContext, PortSpec, PortType, Value, node};
use tetera_ext_api::prelude::*;
use tetera_ext_api::registrar::Listed;
use tetera_ext_api::schemars::JsonSchema;
use tetera_ext_api::serde::{Deserialize, Serialize};
use tetera_ext_api::serde_json::{self, json};
use tetera_ext_api::ui::{Button, Number, Stored, Toggle};
use tetera_ext_api::workflow::fake::FakeInstrument;
use tetera_ext_api::workflow::{Instrument, Request, submit};

const TOY: &str = "org.example.toy";

// The toy extension: a stage, a node, a workflow, a panel and a card type.

/// The toy stage's settings, at version 2: version 1 called `timed` `paced`.
#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(crate = "tetera_ext_api::serde", default)]
#[schemars(crate = "tetera_ext_api::schemars")]
struct StageSettings {
    /// Whether it moves at its speed, on the clock, rather than at once.
    timed: bool,
}

struct ToyStages {
    descriptor: DeviceDescriptor,
    settings: Settings,
    /// The role its devices claim to fill: a flawed provider claims another than it makes.
    makes: Role,
}

impl ToyStages {
    fn new(kind: &str) -> Self {
        let settings = Settings::typed::<StageSettings>(2)
            .unwrap()
            .migration(1, |mut values| {
                if let Some(paced) = values.remove("paced") {
                    values.insert("timed".into(), paced);
                }
                Ok(values)
            });
        let panel = Panel::new(vec![Toggle::new("timed", "Move on the clock").into()]);
        let descriptor =
            DeviceDescriptor::new(kind, Role::Stage, "Toy stage", settings.schema().clone())
                .blurb("A stage that moves at once, or on the clock.")
                .panel(panel);
        Self {
            descriptor,
            settings,
            makes: Role::Stage,
        }
    }
}

impl DeviceProvider for ToyStages {
    fn descriptor(&self) -> &DeviceDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    fn create(&self, setup: &Setup) -> Result<Device> {
        let settings: StageSettings = parse(setup.settings.clone())?;
        let pace = if settings.timed {
            Pace::Timed
        } else {
            Pace::Instant
        };
        let stage = Arc::new(FakeStage::new(setup.clock.clone(), pace));
        match self.makes {
            Role::Stage => Ok(Device::Stage(stage)),
            _ => Ok(Device::Camera(Arc::new(
                tetera_ext_api::hal::fake::camera::FakeCamera::new(setup.clock.clone(), 100.0),
            ))),
        }
    }
}

struct Invert(NodeDescriptor);

struct InvertStep;

impl Invert {
    fn at(version: Version) -> Self {
        Self(
            NodeDescriptor::new("toy.invert", version, "Negates a number.")
                .input(PortSpec::new("x", PortType::Scalar, "A number."))
                .output(PortSpec::new("y", PortType::Scalar, "It, negated.")),
        )
    }
}

impl Node for Invert {
    fn descriptor(&self) -> &NodeDescriptor {
        &self.0
    }

    fn prepare(&self, _: &serde_json::Value) -> Result<Box<dyn Step>> {
        Ok(Box::new(InvertStep))
    }
}

impl Step for InvertStep {
    fn run(&mut self, _: &NodeContext<'_>, inputs: &[&Value]) -> Result<Vec<Value>> {
        let [Value::Scalar(x)] = inputs else {
            return Err(Error::invalid_argument("it takes one number"));
        };
        Ok(vec![Value::Scalar(-x)])
    }
}

/// Where the toy workflow moves the stage to, in µm.
#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(crate = "tetera_ext_api::serde", default)]
#[schemars(crate = "tetera_ext_api::schemars")]
struct Target {
    /// Along x.
    x: f64,
    /// Along y.
    y: f64,
    /// Along z.
    z: f64,
}

struct ToyMove {
    descriptor: WorkflowDescriptor,
    settings: Settings,
}

impl ToyMove {
    fn new(id: &str) -> Self {
        Self::with(id, Settings::typed::<Target>(1).unwrap())
    }

    fn with(id: &str, settings: Settings) -> Self {
        let panel = Panel::new(vec![
            Number::new("x", "x").unit("µm").into(),
            Number::new("y", "y").unit("µm").into(),
            Number::new("z", "z").unit("µm").into(),
        ]);
        let descriptor =
            WorkflowDescriptor::new(id, "Move", Category::Calibration, settings.schema().clone())
                .blurb("Moves the stage to a place.")
                .panel(panel);
        Self {
            descriptor,
            settings,
        }
    }
}

impl Workflow for ToyMove {
    fn descriptor(&self) -> &WorkflowDescriptor {
        &self.descriptor
    }

    fn settings(&self) -> &Settings {
        &self.settings
    }

    fn run(&self, ctx: &Context, settings: Values) -> Result<JobResult> {
        let to: Target = parse(settings)?;
        let stage = ctx.stage()?;
        stage.move_to(StagePos::new(Um(to.x), Um(to.y), Um(to.z)), None)?;
        let at = stage.wait(Duration::from_secs(1), ctx.cancel())?.position;
        ctx.info(format!("at {}, {}, {}", at.x.0, at.y.0, at.z.0));
        Ok(JobResult::summary("Moved").with_output(json!({"x": at.x.0, "y": at.y.0, "z": at.z.0})))
    }
}

fn toy_panel(id: &str) -> PanelEntry {
    let panel = Panel::new(vec![Button::new("start", "Move").into()]);
    PanelEntry::new(id, "Move", PanelPlace::View, "toy_move", panel)
}

fn toy_card(name: &str) -> CardType {
    let mut card = CardType::standard(DatasetKind::Burst);
    card.name = name.into();
    card.title = "Moves".into();
    card.workflow = Some("toy_move".into());
    card
}

/// The toy: one of each kind.
struct Toy;

impl Extension for Toy {
    fn about(&self) -> About {
        About::new(TOY, "Toy", Version::new(0, 1, 0))
    }

    fn register(&self, r: &mut Registrar) -> Result<()> {
        r.device(Arc::new(ToyStages::new("toy-stage")))?;
        r.node(Arc::new(Invert::at(Version::new(1, 0, 0))))?;
        r.workflow(Arc::new(ToyMove::new("toy_move")))?;
        r.panel(toy_panel("toy.view"))?;
        r.card_type(toy_card("toy.moves"))
    }
}

// The test host.

/// A host as a test makes one: it installs extensions, lists what they provide, and makes
/// an instrument of a bench and their devices, which runs their workflows.
struct Host {
    registrar: Registrar,
}

impl Host {
    fn with(extensions: &[&dyn Extension]) -> Self {
        let mut registrar = Registrar::new();
        for extension in extensions {
            registrar
                .install(*extension)
                .unwrap_or_else(|e| panic!("{}: {e}", extension.about()));
        }
        Self { registrar }
    }

    /// Each thing the registries hold, as a line: `workflow toy_move by org.example.toy`.
    fn listing(&self) -> Vec<String> {
        self.registrar.list().iter().map(line).collect()
    }

    /// The bench's instrument, with its stage made by the provider of `kind`, from the
    /// settings the bench keeps for it, and the registry's workflows.
    fn instrument(&self, bench: &FakeInstrument, kind: &str) -> Result<Instrument> {
        let provider = &self.registrar.devices().get(kind).expect("registered").item;
        let owner = provider.descriptor().owner()?;
        let settings = provider.settings().read(&*bench.settings, &owner)?;
        let made = Devices::new();
        let clock: Arc<dyn Clock> = Arc::new(bench.clock.clone());
        let setup = Setup::new(clock, settings, &made);
        let stage = self.registrar.devices().create(kind, &setup)?;
        let workflows = Arc::new(self.registrar.workflows().clone());
        let devices = made.with(stage).with(Device::Camera(bench.camera.clone()));
        let instrument = Instrument::new(
            bench.store.clone(),
            bench.settings.clone(),
            workflows,
            bench.log.clone(),
        );
        Ok(instrument.with_devices(devices))
    }
}

fn line(listed: &Listed) -> String {
    let version = listed
        .version
        .as_ref()
        .map(|v| format!(" {v}"))
        .unwrap_or_default();
    format!(
        "{} {}{version} by {}",
        listed.what.name(),
        listed.id,
        listed.by
    )
}

fn values(json: serde_json::Value) -> Values {
    match json {
        serde_json::Value::Object(values) => values,
        _ => panic!("not an object"),
    }
}

/// An extension of `id` that registers what `register` does.
fn ext(id: &str, register: impl Fn(&mut Registrar) -> Result<()> + Send + Sync) -> impl Extension {
    extension::from_fn(About::new(id, id, Version::new(0, 1, 0)), register)
}

#[test]
fn the_toy_registers_one_of_each_kind_and_the_host_lists_them() {
    let host = Host::with(&[&Toy]);
    assert_eq!(
        host.listing(),
        [
            "device toy-stage by org.example.toy",
            "node toy.invert 1.0.0 by org.example.toy",
            "workflow toy_move by org.example.toy",
            "panel toy.view by org.example.toy",
            "card type toy.moves by org.example.toy",
        ]
    );
    let r = &host.registrar;
    assert_eq!(r.extensions(), [Toy.about()]);
    assert_eq!(r.devices().for_role(Role::Stage).len(), 1);
    assert!(r.devices().for_role(Role::Camera).is_empty());
    assert_eq!(r.panels().at(PanelPlace::View)[0].item.thing, "toy_move");
    assert!(r.panels().at(PanelPlace::Tab).is_empty());

    // The listing is what the app is sent.
    let sent = serde_json::to_value(r.list()).unwrap();
    assert_eq!(
        sent[1],
        json!({"what": "node", "id": "toy.invert", "version": "1.0.0", "by": TOY})
    );
    assert_eq!(sent[4]["what"], "card_type");
}

#[test]
fn the_hosts_instrument_runs_the_toys_workflow_on_the_toys_stage() {
    let host = Host::with(&[&Toy]);
    let bench = FakeInstrument::new();
    let instrument = host.instrument(&bench, "toy-stage").unwrap();
    let request = Request::new("toy_move", bench.project, "test")
        .with_settings(values(json!({"x": 100.0, "y": 200.0, "z": 50.0})));
    let job = submit(&bench.jobs, &instrument, request).unwrap();
    let job = bench.wait(job.id);
    assert_eq!(job.state, JobState::Succeeded, "{job:?}");
    let result = job.result.unwrap();
    assert_eq!(result.output, json!({"x": 100.0, "y": 200.0, "z": 50.0}));
    let at = instrument
        .devices
        .stage()
        .unwrap()
        .reading()
        .unwrap()
        .position;
    assert_eq!(at, StagePos::new(Um(100.0), Um(200.0), Um(50.0)));
    assert_eq!(bench.log.messages(), ["at 100, 200, 50"]);
    // The bench's own stage didn't move: the run had the toy's.
    assert_eq!(
        bench.stage.reading().unwrap().position,
        StagePos::new(Um(0.0), Um(0.0), Um(0.0))
    );
}

#[test]
fn the_toys_node_runs_and_is_found_by_its_version() {
    let newer = ext("org.example.newer", |r| {
        r.node(Arc::new(Invert::at(Version::new(2, 1, 0))))
    });
    let host = Host::with(&[&Toy, &newer]);
    let nodes = host.registrar.nodes();
    let latest = nodes.find("toy.invert", None).unwrap();
    assert_eq!(latest.descriptor().version, Version::new(2, 1, 0));
    let one = VersionReq::parse("^1").unwrap();
    let first = nodes.find("toy.invert", Some(&one)).unwrap();
    assert_eq!(first.descriptor().version, Version::new(1, 0, 0));
    let out = node::run_once(
        &**first,
        &json!({}),
        &NodeContext::cpu(),
        &[&Value::Scalar(2.0)],
    );
    assert_eq!(out.unwrap(), [Value::Scalar(-2.0)]);

    let three = VersionReq::parse("^3").unwrap();
    let e = nodes.find("toy.invert", Some(&three)).err().unwrap();
    assert_eq!(e.kind(), ErrorKind::NotFound);
    assert_eq!(
        e.message(),
        "node `toy.invert` has no version in ^3; the registry has 1.0.0, 2.1.0"
    );
    let e = nodes.find("toy.nothing", None).err().unwrap();
    assert_eq!(e.message(), "no node `toy.nothing` is registered");
    use tetera_ext_api::node::Catalog;
    assert_eq!(nodes.versions("toy.invert").len(), 2);
    assert_eq!(
        host.listing()[1..3],
        [
            "node toy.invert 1.0.0 by org.example.toy",
            "node toy.invert 2.1.0 by org.example.newer",
        ]
    );
}

#[test]
fn the_toys_card_shows_its_workflows_datasets_and_its_settings_migrate() {
    let host = Host::with(&[&Toy]);
    let mut spec = DatasetSpec::new("Moves", DatasetKind::Burst);
    spec.workflow = Some("toy_move".into());
    let created = tetera_ext_api::core::UtcTime::from_unix_nanos(1_766_000_000_000_000_000);
    let moves = Dataset::begun(Id::new(), Id::new(), &spec, created);
    assert_eq!(
        host.registrar.card_types().card_for(&moves).card_type,
        "toy.moves"
    );
    let other = Dataset::begun(
        Id::new(),
        Id::new(),
        &DatasetSpec::new("Other", DatasetKind::Burst),
        created,
    );
    assert_ne!(
        host.registrar.card_types().card_for(&other).card_type,
        "toy.moves"
    );

    let provider = &host.registrar.devices().get("toy-stage").unwrap().item;
    let old = Stored::new(1, json!({"paced": true})).unwrap();
    let upgraded = provider.settings().upgrade(old).unwrap();
    assert_eq!(upgraded.version, 2);
    assert_eq!(upgraded.values, values(json!({"timed": true})));
}

#[test]
fn an_id_registered_twice_is_refused_naming_both() {
    let mut registrar = Registrar::new();
    registrar.install(&Toy).unwrap();
    let before = registrar.list();
    // Each of the toy's IDs again: each refusal is named, and none of it is kept.
    let copycat = ext("org.example.copycat", |r| {
        let _ = r.device(Arc::new(ToyStages::new("toy-stage")));
        let _ = r.node(Arc::new(Invert::at(Version::new(1, 0, 0))));
        let _ = r.workflow(Arc::new(ToyMove::new("toy_move")));
        let _ = r.panel(toy_panel("toy.view"));
        let _ = r.card_type(toy_card("toy.moves"));
        r.card_type(toy_card("copycat.moves"))
    });
    let e = registrar.install(&copycat).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::InvalidArgument);
    assert_eq!(
        e.message(),
        "extension `org.example.copycat` is refused: \
         device `toy-stage` is `org.example.toy`'s already; \
         node `toy.invert` version `1.0.0` is `org.example.toy`'s already; \
         workflow `toy_move` is `org.example.toy`'s already; \
         panel `toy.view` is `org.example.toy`'s already; \
         card type `toy.moves` is `org.example.toy`'s already"
    );
    assert_eq!(registrar.list(), before);
    assert_eq!(registrar.extensions().len(), 1);

    // Twice within one extension.
    let twice = ext("org.example.twice", |r| {
        r.workflow(Arc::new(ToyMove::new("again")))?;
        r.workflow(Arc::new(ToyMove::new("again")))
    });
    let e = registrar.install(&twice).unwrap_err();
    assert_eq!(
        e.message(),
        "extension `org.example.twice` is refused: workflow `again` is registered twice"
    );

    // The same extension twice.
    let e = registrar.install(&Toy).unwrap_err();
    assert_eq!(
        e.message(),
        "extension `org.example.toy` is installed already, at version 0.1.0"
    );
    assert_eq!(registrar.list(), before);
}

#[test]
fn an_extension_for_an_api_out_of_range_is_refused_naming_both_versions() {
    let asked = Arc::new(AtomicBool::new(false));
    let alpha = ": it is built for a prerelease, and must be built again for ^1.1";
    for (range, why) in [
        ("^1.2", ""),
        ("=1.0.0", ""),
        ("^2", ""),
        ("=1.0.0-alpha.1", ""),
        ("^1.0.0-alpha.2", alpha),
        ("^1.0.0-alpha.3", alpha),
    ] {
        let flag = asked.clone();
        let later = extension::from_fn(
            About::new("org.example.later", "Later", Version::new(3, 0, 0))
                .needs(VersionReq::parse(range).unwrap()),
            move |r| {
                flag.store(true, Ordering::SeqCst);
                r.card_type(toy_card("later.moves"))
            },
        );
        let mut registrar = Registrar::new();
        let e = registrar.install(&later).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidArgument);
        let range = VersionReq::parse(range).unwrap();
        assert_eq!(
            e.message(),
            format!(
                "extension `org.example.later`: it needs the extension API {range}, and this \
                 Tetera offers 1.1.0{why}"
            )
        );
        assert!(registrar.list().is_empty());
    }
    assert!(
        !asked.load(Ordering::SeqCst),
        "an extension refused by its range is never asked to register"
    );
}

#[test]
fn a_panel_that_fails_its_check_is_refused() {
    let mut registrar = Registrar::new();
    let crossed = Panel::new(vec![Number::new("x", "x").range(1.0, 0.0).into()]);
    let bad = ext("org.example.panels", move |r| {
        let _ = r.panel(PanelEntry::new(
            "bad.view",
            "Bad",
            PanelPlace::Tab,
            "toy_move",
            crossed.clone(),
        ));
        let _ = r.panel(PanelEntry::new(
            "Bad View",
            " ",
            PanelPlace::Tab,
            "",
            Panel::default(),
        ));
        // A workflow whose panel binds what isn't a setting, and a device whose panel is flawed.
        let unbound = Panel::new(vec![Number::new("speed", "Speed").into()]);
        let mut flawed = ToyMove::new("flawed");
        flawed.descriptor = flawed.descriptor.clone().panel(unbound);
        let _ = r.workflow(Arc::new(flawed));
        let mut stages = ToyStages::new("bad-stage");
        stages.descriptor = stages
            .descriptor
            .clone()
            .panel(Panel::new(vec![Toggle::new("timed", "").into()]));
        r.device(Arc::new(stages))
    });
    let e = registrar.install(&bad).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::InvalidArgument);
    let message = e.message();
    for part in [
        "extension `org.example.panels` is refused: panel `bad.view`: panel: /elements/0",
        "panel `Bad View`: id: `Bad View` isn't a panel's ID",
        "title: it is empty",
        "thing: it is empty: name the Thing it binds",
        "workflow `flawed`: panel: it binds `speed`, which isn't one of the settings (x, y, z)",
        "device `bad-stage`: panel: /elements/0",
    ] {
        assert!(message.contains(part), "{part:?} in {message}");
    }
    assert!(registrar.list().is_empty());
}

#[test]
fn a_settings_migration_that_fails_its_check_is_refused() {
    let mut registrar = Registrar::new();
    // Settings at version 2 with no migration from 1, for a workflow and for a device.
    let gap = ext("org.example.gaps", |r| {
        let _ = r.workflow(Arc::new(ToyMove::with(
            "gappy",
            Settings::typed::<Target>(2)?,
        )));
        let mut stages = ToyStages::new("gappy-stage");
        stages.settings = Settings::typed::<StageSettings>(2)?;
        r.device(Arc::new(stages))
    });
    let e = registrar.install(&gap).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Internal);
    assert_eq!(
        e.message(),
        "extension `org.example.gaps` is refused: \
         workflow `gappy`: settings at version 2 have migrations wrong: none from version 1; \
         device `gappy-stage`: settings at version 2 have migrations wrong: none from version 1"
    );

    // Settings that aren't read by the schema the descriptor shows.
    let mismatched = ext("org.example.mismatched", |r| {
        let mut stages = ToyStages::new("odd-stage");
        stages.settings = Settings::typed::<Target>(2)?.migration(1, Ok);
        r.device(Arc::new(stages))
    });
    let e = registrar.install(&mismatched).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Internal);
    assert_eq!(
        e.message(),
        "extension `org.example.mismatched` is refused: device `odd-stage`: its settings \
         aren't read by the schema its descriptor shows"
    );
    assert!(registrar.list().is_empty());
}

#[test]
fn settings_given_as_a_schema_that_cant_be_checked_are_refused_as_they_register() {
    // Broken on purpose: a keyword outside the subset, for a workflow, and a default its
    // schema refuses, for a device. Before, each was found only as a value was written.
    let given = |schema, defaults| Settings::new(SettingsSchema::new(1, schema, defaults).unwrap());
    let stepped = json!({"type": "object", "properties": {
        "x": {"type": "number", "multipleOf": 0.5}, "y": {"type": "number"}, "z": {"type": "number"},
    }});
    let timed = json!({"type": "object", "properties": {"timed": {"type": "boolean"}}});
    let unchecked = ext("org.example.unchecked", |r| {
        let move_ = ToyMove::with(
            "stepped",
            given(stepped.clone(), json!({"x": 0.0, "y": 0.0, "z": 0.0})),
        );
        let _ = r.workflow(Arc::new(move_));
        let mut stages = ToyStages::new("odd-defaults");
        stages.settings = given(timed.clone(), json!({"timed": "yes"}));
        stages.descriptor = DeviceDescriptor::new(
            "odd-defaults",
            Role::Stage,
            "Toy stage",
            stages.settings.schema().clone(),
        )
        .blurb("A stage that moves at once, or on the clock.")
        .panel(Panel::new(vec![
            Toggle::new("timed", "Move on the clock").into(),
        ]));
        r.device(Arc::new(stages))
    });
    let mut registrar = Registrar::new();
    let e = registrar.install(&unchecked).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Internal);
    assert_eq!(
        e.message(),
        "extension `org.example.unchecked` is refused: workflow `stepped`: the settings' schema \
         can't be checked: `multipleOf` at `#/properties/x` is outside the subset of JSON Schema \
         this check supports; device `odd-defaults`: the settings' defaults fail their own \
         schema: /timed: it is a string, not a boolean"
    );
    assert!(registrar.list().is_empty());
}

#[test]
fn nothing_of_a_refused_extension_is_kept_and_it_may_be_installed_once_fixed() {
    let broken = AtomicBool::new(true);
    let toy = extension::from_fn(Toy.about(), |r| {
        Toy.register(r)?;
        if broken.load(Ordering::SeqCst) {
            r.card_type(toy_card("Not A Name"))?;
        }
        Ok(())
    });
    let mut registrar = Registrar::new();
    let e = registrar.install(&toy).unwrap_err();
    assert!(e.message().contains("card type \"Not A Name\""), "{e}");
    assert!(registrar.list().is_empty());
    assert!(registrar.extensions().is_empty());
    broken.store(false, Ordering::SeqCst);
    registrar.install(&toy).unwrap();
    assert_eq!(registrar.list().len(), 5);
}

#[test]
fn a_card_type_with_a_standard_types_name_is_refused_with_its_extension() {
    for kind in DatasetKind::ALL {
        let mut registrar = Registrar::new();
        let standard = ext("org.example.standard", move |r| {
            r.card_type(toy_card("standard.moves"))?;
            r.card_type(CardType::standard(kind))
        });
        let e = registrar.install(&standard).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidArgument);
        let name = kind.name();
        assert_eq!(
            e.message(),
            format!(
                "extension `org.example.standard` is refused: card type {name:?}: `{name}` is a \
                 standard card type's name, which no registered type may have: name it for its \
                 extension, as `example.{name}`"
            )
        );
        assert!(registrar.list().is_empty());
    }
}

#[test]
fn an_extension_that_fails_or_panics_as_it_registers_is_refused_whole() {
    let mut registrar = Registrar::new();
    let fails = ext("org.example.fails", |r| {
        r.card_type(toy_card("fails.moves"))?;
        Err(Error::hardware("its licence key isn't plugged in"))
    });
    let e = registrar.install(&fails).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Hardware);
    assert_eq!(
        e.message(),
        "extension `org.example.fails` is refused: its licence key isn't plugged in"
    );

    let panics = ext("org.example.panics", |r| {
        r.card_type(toy_card("panics.moves"))?;
        panic!("boom")
    });
    let e = registrar.install(&panics).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Internal);
    assert_eq!(
        e.message(),
        "extension `org.example.panics` is refused: it panicked as it registered: boom"
    );
    assert!(registrar.list().is_empty());

    // The registrar is whole after both: the next extension installs.
    registrar.install(&Toy).unwrap();
    assert_eq!(registrar.list().len(), 5);
}

#[test]
fn registrations_come_only_through_an_install() {
    let mut registrar = Registrar::new();
    let e = registrar
        .workflow(Arc::new(ToyMove::new("stray")))
        .unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Internal);
    assert_eq!(
        e.message(),
        "the workflow `stray` is registered by no extension: install the extension that registers it"
    );
    let nested = ext("org.example.nested", |r| r.install(&Toy));
    let e = registrar.install(&nested).unwrap_err();
    assert_eq!(
        e.message(),
        "extension `org.example.nested` is refused: extension `org.example.toy` can't be \
         installed while another registers"
    );
    assert!(registrar.list().is_empty());
}

#[test]
fn a_device_of_another_role_than_its_provider_says_is_refused_when_made() {
    let liar = ext("org.example.liar", |r| {
        let mut stages = ToyStages::new("liar-stage");
        stages.makes = Role::Camera;
        r.device(Arc::new(stages))
    });
    let host = Host::with(&[&liar]);
    let bench = FakeInstrument::new();
    let e = host.instrument(&bench, "liar-stage").err().unwrap();
    assert_eq!(e.kind(), ErrorKind::Internal);
    assert_eq!(
        e.message(),
        "device `liar-stage` made a camera, where it provides a stage"
    );
    let made = Devices::new();
    let setup = Setup::new(Arc::new(bench.clock.clone()), Values::new(), &made);
    let e = host
        .registrar
        .devices()
        .create("nothing", &setup)
        .err()
        .unwrap();
    assert_eq!(e.message(), "no device `nothing` is registered");
}
