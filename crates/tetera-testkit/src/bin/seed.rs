//! `tetera-testkit-seed`: datasets written into a data root before its server starts, for the
//! tests that need a gallery to show, such as the Gallery tab's end-to-end tests (P1.27), and
//! stitched images among them, with their deep-zoom pyramids, for the viewer's (P4.04);
//! packages made, to be uploaded or installed there, for the tests of the extensions (P2.17);
//! and settings kept there, for the tests of a server calibrated in part or whole (P3.00).
//!
//! ```text
//! tetera-testkit-seed <data root> <seed.json>
//! ```
//!
//! It writes the seed's datasets with the store the server keeps them in, `tetera_store`, in
//! the data root's datasets folder, where the server opens it ([`DataRoot::datasets`]). Run it
//! while no server has the data root open: a store's folder is opened by one store at a time,
//! and the packages' folder is a start's to change.
//!
//! The store's clock is a manual one, set to each dataset's time as it is begun and ended, so
//! the cards' times are the seed's, whenever it runs. The datasets are written in the seed's
//! order, so the last is the newest, as the Gallery lists them, and their times never go
//! back. The whole seed is read and checked before anything is written.
//!
//! A seed is `{"datasets": [...], "packages": [...], "settings": [...]}`, any list left out if
//! it is empty, and each dataset:
//!
//! - `at`: when it was begun, in RFC 3339, such as `2026-12-22T10:05:00Z`;
//! - `spec`: what it holds, as `tetera_data_api::DatasetSpec` reads it: at least its `name`
//!   and `kind`, and its frames' `shape` if it has frames;
//! - `from`: for a result, the dataset of the seed it was derived from, by its number from 0,
//!   one before it;
//! - `project`: its project, `Slides` unless named;
//! - `frames`: how many frames are written: its plan's unless told, else 1 if it has a shape.
//!   Each is a picture of a few cells on a slide, its own, drawn in the shape's format;
//! - `seconds`: how long it took, from `at` to its end, 1 unless told;
//! - `record`: each frame's record, as `tetera_data_api::FrameRecord` reads it, its place
//!   set by its number for its dataset's kind;
//! - `exposure_ms`: each frame's exposure;
//! - `thumbnail`: whether it has a thumbnail, a BMP of its first frame at most 160 × 120: it
//!   does if it has frames, unless told not to; without frames, with a `pyramid`, the
//!   pyramid's, as `stitch` makes it;
//! - `previews`: whether each frame has its preview, a BMP of it: none unless told;
//! - `artifacts`: other artifacts, each `{"artifact": ..., "text": ...}`, its record as
//!   `tetera_data_api::NewArtifact` reads it, and its bytes as text;
//! - `pyramid`: a stitched image's picture, `{"width": ..., "height": ...}`, each from 1 to
//!   16,384 pixels: a slide of cells, drawn as a frame's picture is, written as `stitch`
//!   writes a stitched image's (P4.04, ADR-0052) with `tetera_stitch`'s own writer, a band of
//!   rows at a time: the artifact `mosaic.dzi`, a deep-zoom pyramid in parts, its descriptor
//!   its bytes and each tile a part beside it; its overview, `overview.jpg`; and its
//!   thumbnail, as `thumbnail` says. A stitched image is a result made by `stitch`, from its
//!   scan: `"spec": {"kind": "result", "workflow": "stitch", ...}` and `from`, so that the
//!   Gallery shows it with its card, in deep zoom. It has no tables, having stitched nothing;
//! - `incomplete`: why it was stopped, if it was: it is abandoned once its frames are
//!   written, and kept incomplete.
//!
//! Each package is made with P2.09's writer, `tetera_ext_host::Writer`, so that the same files
//! make the same bytes, and:
//!
//! - `files`: its files, in order, each `{"name": ..., "text": ...}`, its name in the package
//!   and its bytes as text, such as `manifest.toml`'s; or `{"name": ..., "library": ...}`, the
//!   library a fixture's crate builds, by the crate's name, such as `ext-fixture-numbers`,
//!   found beside this binary, where cargo builds both;
//! - `to`: a file it is written to, as a person would choose it to upload;
//! - `install`: whether it is installed in the data root's packages, for the server's next
//!   start, as `tetera_ext_host::Extensions` installs an upload: false unless told.
//!
//! A package is written, installed, or both. One to be installed is read and checked first, as
//! an upload is, under every guard; one only written is the test's to give the server, which
//! may refuse it.
//!
//! Each setting is kept in the data root's settings store, `tetera_api_system::settings`, as
//! the server keeps it ([`DataRoot::settings`]), in place of what was:
//!
//! - `owner`: whose settings they are, such as `calibration.camera_stage_mapping`, named once;
//! - `version`: the version they are in, as the owner's reader knows it;
//! - `values`: their values, an object: for a calibration, its record (ADR-0039).
//!
//! The settings are kept as they are given, unchecked by their owner's schema, so that a test
//! can keep one its reader refuses.
//!
//! It says on standard output each dataset it wrote, by its ID, kind and name, each package,
//! by where it was written or what was installed, and each owner whose settings it kept, and
//! exits 0; or says on standard error why it couldn't, and exits 1, or 2 for a command line it
//! can't use.

use serde::Deserialize;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tetera_core::frame::{BayerPattern, Channel, FrameMut, FramePool, HostAllocator};
use tetera_core::{FrameLayout, Id, ManualClock, MonoTime, PixelFormat, UtcTime};
use tetera_data_api::record::{Plane, Site, TimePoint};
use tetera_data_api::{
    ArtifactKind, Dataset, DatasetKind, DatasetSpec, DatasetWriter, FrameRecord, FrameShape,
    NewArtifact, Place, Store,
};
use tetera_ext_host::{Extensions, Package, Writer};
use tetera_stitch::{dzi, stitched};
use tetera_testkit::DataRoot;
use tetera_ui_api::{OwnerId, Stored};

/// The project a dataset is in unless the seed names one.
const PROJECT: &str = "Slides";

/// The largest thumbnail, each way, in pixels.
const THUMBNAIL: (u32, u32) = (160, 120);

/// How many cells each picture has.
const CELLS: u64 = 7;

/// The largest stitched image's picture, pixels each way: a seed's to write in a moment.
const MOST_PYRAMID: u32 = 16_384;

/// A seed: the datasets to write, the oldest first, the packages to make, and the settings to
/// keep.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Seed {
    #[serde(default)]
    datasets: Vec<Seeded>,
    #[serde(default)]
    packages: Vec<Packaged>,
    #[serde(default)]
    settings: Vec<Kept>,
}

/// Settings to keep for an owner: the version they are in, and their values.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Kept {
    owner: OwnerId,
    version: u32,
    values: serde_json::Value,
}

/// A package to make, and where it goes: written to a file, installed, or both.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Packaged {
    files: Vec<PackagedFile>,
    #[serde(default)]
    to: Option<PathBuf>,
    #[serde(default)]
    install: bool,
}

/// A file of a package: its name in it, and its bytes, as text or a fixture's library.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PackagedFile {
    name: String,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    library: Option<String>,
}

/// A package made: its bytes, and for one to be installed, its extension and version as its
/// manifest says, once it has been read as an upload is.
struct Made<'a> {
    packaged: &'a Packaged,
    bytes: Vec<u8>,
    checked: Option<(String, String)>,
}

/// A dataset to write.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Seeded {
    at: UtcTime,
    spec: DatasetSpec,
    #[serde(default)]
    from: Option<usize>,
    #[serde(default)]
    project: Option<String>,
    #[serde(default)]
    frames: Option<u64>,
    #[serde(default)]
    seconds: Option<f64>,
    #[serde(default)]
    record: Option<FrameRecord>,
    #[serde(default)]
    exposure_ms: Option<f64>,
    #[serde(default)]
    thumbnail: Option<bool>,
    #[serde(default)]
    previews: bool,
    #[serde(default)]
    artifacts: Vec<Attached>,
    #[serde(default)]
    incomplete: Option<String>,
    #[serde(default)]
    pyramid: Option<Pyramided>,
}

/// A stitched image's picture: its size, pixels.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pyramided {
    width: u32,
    height: u32,
}

/// Another artifact, with its bytes as text.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Attached {
    artifact: NewArtifact,
    text: String,
}

/// A dataset as it will be written, checked.
struct Planned<'a> {
    seeded: &'a Seeded,
    frames: u64,
    took: Duration,
    exposure: Option<Duration>,
}

impl Planned<'_> {
    /// When it ends.
    fn end(&self) -> UtcTime {
        self.seeded.at.saturating_add(self.took)
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [root, seed] = args.as_slice() else {
        eprintln!("tetera-testkit-seed: give the data root and the seed, as in");
        eprintln!("  tetera-testkit-seed <data root> <seed.json>");
        std::process::exit(2);
    };
    if let Err(why) = run(Path::new(root), Path::new(seed)) {
        eprintln!("tetera-testkit-seed: {why}");
        std::process::exit(1);
    }
}

/// The seed at `seed` written into the data root `root`: its datasets, then its packages, then
/// its settings, once all of them are checked.
fn run(root: &Path, seed: &Path) -> Result<(), String> {
    let text = std::fs::read_to_string(seed)
        .map_err(|e| format!("the seed {} can't be read: {e}", seed.display()))?;
    let seed: Seed = serde_json::from_str(&text)
        .map_err(|e| format!("the seed {} isn't one: {e}", seed.display()))?;
    let planned = plan(&seed)?;
    let made = pack(&seed.packages)?;
    let kept = check_settings(&seed.settings)?;
    write_datasets(root, &planned)?;
    put(root, &made)?;
    keep_settings(root, kept)
}

/// Each of `settings` as the store keeps it, checked: its values an object, and no owner named
/// twice.
fn check_settings(settings: &[Kept]) -> Result<Vec<(OwnerId, Stored)>, String> {
    let mut checked: Vec<(OwnerId, Stored)> = Vec::with_capacity(settings.len());
    for (n, kept) in settings.iter().enumerate() {
        let owner = &kept.owner;
        if checked.iter().any(|(named, _)| named == owner) {
            return Err(format!("setting {n}: the owner `{owner}` is named twice"));
        }
        let stored = Stored::new(kept.version, kept.values.clone())
            .map_err(|e| format!("setting {n}, `{owner}`: {e}"))?;
        checked.push((owner.clone(), stored));
    }
    Ok(checked)
}

/// The settings `kept` kept in the data root `root`'s settings store, as the server keeps
/// them, in place of what was.
fn keep_settings(root: &Path, kept: Vec<(OwnerId, Stored)>) -> Result<(), String> {
    if kept.is_empty() {
        return Ok(());
    }
    // The settings' folder, as the kit's `DataRoot` names it, and `Folders::in_root` too.
    let folder = DataRoot::new(root).settings();
    let store = tetera_api_system::settings(&folder)
        .map_err(|e| format!("the settings in {} can't be opened: {e}", folder.display()))?;
    for (owner, stored) in kept {
        (store.save(&owner, stored))
            .map_err(|e| format!("the settings of `{owner}` can't be kept: {e}"))?;
        println!("tetera-testkit-seed: kept the settings of {owner}");
    }
    Ok(())
}

/// The datasets `planned` written into the data root `root`, in order.
fn write_datasets(root: &Path, planned: &[Planned<'_>]) -> Result<(), String> {
    let Some(first) = planned.first() else {
        return Ok(());
    };
    let origin = first.seeded.at;
    let clock = Arc::new(ManualClock::new(origin));
    // The datasets' folder, as the kit's `DataRoot` names it: tetera-server's configuration
    // takes the same from `Folders::in_root`. The kit doesn't depend on the server; its test of
    // a server started on a seeded data root fails if the two part.
    let folder = DataRoot::new(root).datasets();
    let store = tetera_store::open(&folder, clock.clone())
        .map_err(|e| format!("the store in {} can't be opened: {e}", folder.display()))?;
    let mut written: Vec<Id<Dataset>> = Vec::with_capacity(planned.len());
    for (n, dataset) in planned.iter().enumerate() {
        let name = &dataset.seeded.spec.name;
        let source = dataset.seeded.from.map(|from| written[from]);
        let id = write(store.as_ref(), &clock, origin, n, source, dataset)
            .map_err(|e| format!("dataset {n}, {name:?}, can't be written: {e}"))?;
        let kind = dataset.seeded.spec.kind.name();
        println!("tetera-testkit-seed: wrote {id} {kind} {name:?}");
        written.push(id);
    }
    Ok(())
}

/// Each package of `packages` made, and one to be installed read and checked as an upload is,
/// before anything is written.
fn pack(packages: &[Packaged]) -> Result<Vec<Made<'_>>, String> {
    let mut made = Vec::with_capacity(packages.len());
    for (n, packaged) in packages.iter().enumerate() {
        let bad = |why: String| format!("package {n}: {why}");
        if packaged.to.is_none() && !packaged.install {
            return Err(bad(
                "it goes nowhere: give `to`, the file it is written to, or `install`, or both"
                    .into(),
            ));
        }
        if packaged.files.is_empty() {
            return Err(bad("it has no files".into()));
        }
        let mut writer = Writer::new();
        for file in &packaged.files {
            let bytes = match (&file.text, &file.library) {
                (Some(text), None) => text.clone().into_bytes(),
                (None, Some(name)) => {
                    let path = library(name).map_err(&bad)?;
                    std::fs::read(&path).map_err(|e| {
                        bad(format!(
                            "{name}'s library {} can't be read: {e}",
                            path.display()
                        ))
                    })?
                }
                _ => {
                    return Err(bad(format!(
                        "its file {:?} is given by `text` or by `library`: one of them",
                        file.name
                    )));
                }
            };
            (writer.file(&file.name, &bytes)).map_err(|e| bad(format!("{:?}: {e}", file.name)))?;
        }
        let bytes = writer.finish().map_err(|e| bad(e.to_string()))?;
        let checked = match packaged.install {
            true => {
                let package = Package::read(Cursor::new(&bytes)).map_err(|refusal| {
                    bad(format!(
                        "it can't be installed: its {} guard refuses it: {refusal}",
                        refusal.guard.name()
                    ))
                })?;
                let manifest = package.manifest();
                Some((manifest.id().to_owned(), manifest.version().to_string()))
            }
            false => None,
        };
        made.push(Made {
            packaged,
            bytes,
            checked,
        });
    }
    Ok(made)
}

/// The library fixture `name`'s crate builds, such as `ext_fixture_numbers.dll` for
/// `ext-fixture-numbers`, in this binary's folder, where cargo builds both. Its error names the
/// command that builds it.
fn library(name: &str) -> Result<PathBuf, String> {
    let named = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_';
    if name.is_empty() || !name.chars().all(named) {
        return Err(format!(
            "{name:?} isn't a crate's name: a library is named by the crate that builds it, as \
             `ext-fixture-numbers`"
        ));
    }
    let file = format!(
        "{}{}{}",
        std::env::consts::DLL_PREFIX,
        name.replace('-', "_"),
        std::env::consts::DLL_SUFFIX
    );
    let me = std::env::current_exe().map_err(|e| format!("this binary can't find itself: {e}"))?;
    let folder = me.parent().unwrap_or(Path::new("."));
    let path = folder.join(&file);
    if path.is_file() {
        return Ok(path);
    }
    let release = if folder.ends_with("release") {
        " --release"
    } else {
        ""
    };
    Err(format!(
        "{name}'s library isn't built, at {}: build it with `cargo build -p {name}{release}`, as \
         the gates do before the tests",
        path.display()
    ))
}

/// The packages `made` written where each goes, in order: to its file, into the data root
/// `root`'s packages, or both. The packages' folder is opened once, as a start opens it.
fn put(root: &Path, made: &[Made<'_>]) -> Result<(), String> {
    // As tetera-server's configuration names it, from `Folders::in_root`: the kit doesn't
    // depend on the server, and its test of a server started with a package installed fails if
    // the two part.
    let folder = root.join("extensions");
    let mut extensions: Option<Extensions> = None;
    for (n, one) in made.iter().enumerate() {
        if let Some(to) = &one.packaged.to {
            std::fs::write(to, &one.bytes)
                .map_err(|e| format!("package {n} can't be written to {}: {e}", to.display()))?;
            let size = one.bytes.len();
            println!(
                "tetera-testkit-seed: wrote package {n}, {size} bytes, to {}",
                to.display()
            );
        }
        let Some((id, version)) = &one.checked else {
            continue;
        };
        let opened = match extensions.take() {
            Some(opened) => opened,
            None => Extensions::open(&folder).map_err(|e| {
                format!("the packages in {} can't be opened: {e}", folder.display())
            })?,
        };
        let installed = (opened.install(Cursor::new(&one.bytes)))
            .map_err(|e| format!("package {n}, {id} {version}, can't be installed: {e}"))?;
        let again = if installed.changed {
            ""
        } else {
            ", as it was already"
        };
        println!(
            "tetera-testkit-seed: installed {} {}, {}{again}",
            installed.id, installed.version, installed.sha256
        );
        extensions = Some(opened);
    }
    Ok(())
}

/// Each dataset of `seed` checked, as it will be written: its frames, how long it took, and
/// its times after the one before's.
fn plan(seed: &Seed) -> Result<Vec<Planned<'_>>, String> {
    let mut planned: Vec<Planned<'_>> = Vec::with_capacity(seed.datasets.len());
    for (n, seeded) in seed.datasets.iter().enumerate() {
        let spec = &seeded.spec;
        let bad = |why: String| format!("dataset {n}, {:?}: {why}", spec.name);
        match seeded.from {
            Some(from) if from >= n => {
                return Err(bad(format!(
                    "it is derived from dataset {from}, which isn't one before it"
                )));
            }
            Some(_) if spec.kind != DatasetKind::Result => {
                return Err(bad(format!(
                    "a {} isn't derived from a dataset",
                    spec.kind.name()
                )));
            }
            Some(_) if spec.source.is_some() => {
                return Err(bad(
                    "it names its source twice, by `from` and in its spec".into()
                ));
            }
            // The source is the dataset `from` names, once it is written.
            Some(_) => DatasetSpec {
                source: Some(Id::new()),
                ..spec.clone()
            }
            .check(),
            None => spec.check(),
        }
        .map_err(|e| bad(e.to_string()))?;
        let default = spec.planned.unwrap_or(u64::from(spec.shape.is_some()));
        let frames = seeded.frames.unwrap_or(default);
        if frames > 0 && spec.shape.is_none() {
            return Err(bad(format!("{frames} frames need a shape in its spec")));
        }
        let seconds = seeded.seconds.unwrap_or(1.0);
        let took = Duration::try_from_secs_f64(seconds)
            .map_err(|_| bad(format!("it takes 0 seconds or more, not {seconds}")))?;
        let exposure = (seeded.exposure_ms)
            .map(|ms| Duration::try_from_secs_f64(ms / 1_000.0))
            .transpose()
            .map_err(|_| bad("its exposure is 0 ms or more".to_string()))?;
        if let Some(before) = planned.last()
            && seeded.at < before.end()
        {
            return Err(bad(format!(
                "it begins at {}, before the dataset before it ended, at {}: a seed's times never go back",
                seeded.at,
                before.end()
            )));
        }
        for attached in &seeded.artifacts {
            attached.artifact.check().map_err(|e| bad(e.to_string()))?;
        }
        if let Some(pyramid) = &seeded.pyramid {
            let (width, height) = (pyramid.width, pyramid.height);
            if !(1..=MOST_PYRAMID).contains(&width) || !(1..=MOST_PYRAMID).contains(&height) {
                return Err(bad(format!(
                    "its pyramid is 1 to {MOST_PYRAMID} pixels each way, not {width} × {height}"
                )));
            }
        }
        planned.push(Planned {
            seeded,
            frames,
            took,
            exposure,
        });
    }
    Ok(planned)
}

/// `dataset`, the `n`th of the seed, derived from `source` if it is a result, written into
/// `store`, its times on `clock` from `origin`: its ID.
fn write(
    store: &dyn Store,
    clock: &ManualClock,
    origin: UtcTime,
    n: usize,
    source: Option<Id<Dataset>>,
    dataset: &Planned<'_>,
) -> Result<Id<Dataset>, String> {
    let seeded = dataset.seeded;
    let spec = &DatasetSpec {
        source: source.or(seeded.spec.source),
        ..seeded.spec.clone()
    };
    let n = n as u64;
    let to = |t: UtcTime| {
        let after = u64::try_from(t.nanos_since(origin)).unwrap_or(0);
        clock.advance_to(MonoTime::from_duration(Duration::from_nanos(after)));
    };
    to(seeded.at);
    let project = (store.ensure_project(seeded.project.as_deref().unwrap_or(PROJECT)))
        .map_err(|e| e.to_string())?;
    let mut writer = store
        .begin(project.id, spec.clone())
        .map_err(|e| e.to_string())?;
    if let Some(shape) = spec.shape
        && dataset.frames > 0
    {
        let layout =
            FrameLayout::new(shape.format, shape.width, shape.height).map_err(|e| e.to_string())?;
        let pool = FramePool::new(layout, 1, &HostAllocator).map_err(|e| e.to_string())?;
        for index in 0..dataset.frames {
            let mut frame = pool
                .take()
                .map_err(|_| "its frame's buffer is still held".to_string())?;
            draw(&mut frame, shape, n, index)?;
            if let Some(exposure) = dataset.exposure {
                frame.meta_mut().exposure = exposure;
            }
            let mut record = seeded.record.clone().unwrap_or_default();
            record.place = place(spec.kind, index, dataset);
            writer
                .write(&frame.freeze(), record)
                .map_err(|e| format!("frame {index}: {e}"))?;
            if seeded.previews {
                let preview = NewArtifact {
                    frame: Some(index),
                    ..NewArtifact::new(
                        format!("preview-{index}.bmp"),
                        ArtifactKind::Preview,
                        "image/bmp",
                    )
                };
                let bytes = bmp(shape, (shape.width, shape.height), n, index);
                writer.attach(preview, &bytes).map_err(|e| e.to_string())?;
            }
        }
        if seeded.thumbnail.unwrap_or(true) {
            let thumbnail = NewArtifact::new("thumbnail.bmp", ArtifactKind::Thumbnail, "image/bmp");
            let bytes = bmp(shape, thumbnail_size(shape), n, 0);
            writer
                .attach(thumbnail, &bytes)
                .map_err(|e| e.to_string())?;
        }
    }
    for attached in &seeded.artifacts {
        (writer.attach(attached.artifact.clone(), attached.text.as_bytes()))
            .map_err(|e| format!("artifact {:?}: {e}", attached.artifact.name))?;
    }
    if let Some(pyramid) = &seeded.pyramid {
        // Its own thumbnail, unless its frames gave it one.
        let framed = spec.shape.is_some() && dataset.frames > 0;
        let thumbnail = seeded.thumbnail.unwrap_or(true) && !framed;
        (stitch(writer.as_mut(), n, pyramid, thumbnail))
            .map_err(|e| format!("its pyramid: {e}"))?;
    }
    to(dataset.end());
    let ended = match &seeded.incomplete {
        Some(why) => writer.abandon(why),
        None => writer.finish(),
    };
    Ok(ended.map_err(|e| e.to_string())?.id)
}

/// Frame `index`'s place in a dataset of `kind`: its number in a burst, its plane in a stack,
/// 1 µm apart about the stack's centre, its site in a scan, or its point in a sequence.
fn place(kind: DatasetKind, index: u64, dataset: &Planned<'_>) -> Place {
    let number = u32::try_from(index).unwrap_or(u32::MAX);
    let mut place = Place::default();
    match kind {
        DatasetKind::Burst => place.burst = Some(number),
        DatasetKind::Stack => {
            let centre = (dataset.frames.saturating_sub(1)) as f64 / 2.0;
            place.plane = Some(Plane {
                index: number,
                offset: tetera_core::Um(index as f64 - centre),
            });
        }
        DatasetKind::Scan => {
            place.site = Some(Site {
                index: number,
                column: None,
                row: None,
            });
        }
        DatasetKind::Sequence => {
            let each = dataset.took.div_f64(dataset.frames.max(1) as f64);
            place.point = Some(TimePoint {
                index: number,
                elapsed: each.saturating_mul(number),
            });
        }
        // A capture's place is empty, and a result's is its own.
        _ => {}
    }
    place
}

/// The thumbnail's size for frames of `shape`: as large as fits [`THUMBNAIL`], no larger
/// than the frame, at least a pixel each way.
fn thumbnail_size(shape: FrameShape) -> (u32, u32) {
    let (width, height) = (f64::from(shape.width), f64::from(shape.height));
    let scale = (f64::from(THUMBNAIL.0) / width)
        .min(f64::from(THUMBNAIL.1) / height)
        .min(1.0);
    let side = |v: f64| ((v * scale).round() as u32).max(1);
    (side(width), side(height))
}

/// A number from 0 to 1, the same for the same `seed` (SplitMix64).
fn unit(seed: u64) -> f64 {
    let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    (z >> 11) as f64 / (1u64 << 53) as f64
}

/// The picture of dataset `n`'s frame `index`: its colour at (`x`, `y`), in the frame's
/// heights from its top left corner, as red, green and blue from 0 to 1. A pale slide, a
/// little uneven, and a few cells, each a pink body about a purple nucleus, that move a
/// little from frame to frame.
fn colour(n: u64, index: u64, aspect: f64, x: f64, y: f64) -> [f64; 3] {
    shade(&cells(n, index, aspect), aspect, x, y)
}

/// The cells of dataset `n`'s frame `index`, of `aspect`: each one's middle and radius, in
/// the frame's heights.
fn cells(n: u64, index: u64, aspect: f64) -> Vec<(f64, f64, f64)> {
    (0..CELLS)
        .map(|cell| {
            let seed = (n << 16) ^ (cell << 4);
            let drift = 0.02 * index as f64;
            let cx = aspect * unit(seed) + drift * (unit(seed + 3) - 0.5);
            let cy = unit(seed + 1) + drift * (unit(seed + 4) - 0.5);
            let radius = 0.07 + 0.08 * unit(seed + 2);
            (cx, cy, radius)
        })
        .collect()
}

/// The colour at (`x`, `y`), in heights, of a picture of `aspect` with `cells` on it.
fn shade(cells: &[(f64, f64, f64)], aspect: f64, x: f64, y: f64) -> [f64; 3] {
    let mut colour = [0.94 - 0.06 * y, 0.91 - 0.04 * x / aspect, 0.95];
    for &(cx, cy, radius) in cells {
        let d = ((x - cx).powi(2) + (y - cy).powi(2)).sqrt() / radius;
        if d < 0.35 {
            colour = [0.42, 0.24, 0.58];
        } else if d < 1.0 {
            let edge = 0.1 * d;
            colour = [0.88 - edge, 0.58 - edge, 0.76 - edge];
        }
    }
    colour
}

/// Dataset `n`'s stitched image written into `writer`, as `stitch` writes one (P4.04): its
/// picture, of `pyramid`'s size, a slide of cells as a frame's is, drawn a band of rows at a
/// time into its deep-zoom pyramid, the artifact `mosaic.dzi` in parts; its overview; and its
/// thumbnail, if `thumbnail`.
fn stitch(
    writer: &mut dyn DatasetWriter,
    n: u64,
    pyramid: &Pyramided,
    thumbnail: bool,
) -> Result<(), String> {
    let (width, height) = (pyramid.width, pyramid.height);
    let geometry = dzi::Geometry::of((width, height)).map_err(|e| e.to_string())?;
    let mut parts =
        (writer.attach_parts(stitched::pyramid_artifact())).map_err(|e| e.to_string())?;
    let folder = dzi::folder(dzi::ARTIFACT);
    let sink = |name: &str, jpeg: &[u8]| parts.part(name, jpeg);
    let mut levels =
        dzi::Writer::new(geometry, &folder, dzi::QUALITY, sink).map_err(|e| e.to_string())?;
    let h = f64::from(height);
    let aspect = f64::from(width) / h;
    let cells = cells(n, 0, aspect);
    let mut from = 0;
    while from < height {
        let to = (from + dzi::BAND_ROWS).min(height);
        let mut band = Vec::with_capacity(width as usize * (to - from) as usize * 3);
        for y in from..to {
            let y = (f64::from(y) + 0.5) / h;
            for x in 0..width {
                let rgb = shade(&cells, aspect, (f64::from(x) + 0.5) / h, y);
                band.extend(rgb.map(byte));
            }
        }
        levels.rows(&band).map_err(|e| e.to_string())?;
        from = to;
    }
    let made = levels.finish().map_err(|e| e.to_string())?;
    (parts.finish(made.descriptor.as_bytes())).map_err(|e| e.to_string())?;
    stitched::attach_pictures(writer, &made, thumbnail).map_err(|e| e.to_string())
}

/// The colour at the frame's pixel (`px`, `py`), of a frame of `shape`.
fn pixel(shape: FrameShape, n: u64, index: u64, px: f64, py: f64) -> [f64; 3] {
    let height = f64::from(shape.height);
    let aspect = f64::from(shape.width) / height;
    colour(n, index, aspect, (px + 0.5) / height, (py + 0.5) / height)
}

/// `v`, from 0 to 1, in a byte.
fn byte(v: f64) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// `v`, from 0 to 1, in a 16-bit word's low `bits`, little-endian.
fn word(v: f64, bits: u8) -> [u8; 2] {
    let most = f64::from((1u32 << bits) - 1);
    ((v.clamp(0.0, 1.0) * most).round() as u16).to_le_bytes()
}

/// How bright `rgb` looks, from 0 to 1.
fn luma([r, g, b]: [f64; 3]) -> f64 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// The part of `rgb` a mosaic of `pattern` keeps at (`x`, `y`).
fn site(pattern: BayerPattern, x: u32, y: u32, [r, g, b]: [f64; 3]) -> f64 {
    match pattern.channel_at(x, y) {
        Channel::Red => r,
        Channel::GreenOnRed | Channel::GreenOnBlue => g,
        Channel::Blue => b,
    }
}

/// Dataset `n`'s frame `index` drawn into `frame`, of `shape`, in its format.
fn draw(frame: &mut FrameMut, shape: FrameShape, n: u64, index: u64) -> Result<(), String> {
    let stride = frame.layout().stride;
    let data = frame.data_mut();
    for y in 0..shape.height {
        let row = &mut data[y as usize * stride..];
        for x in 0..shape.width {
            let rgb = pixel(shape, n, index, f64::from(x), f64::from(y));
            let at = x as usize;
            match shape.format {
                PixelFormat::Mono8 => row[at] = byte(luma(rgb)),
                PixelFormat::Mono16 { significant_bits } => {
                    row[2 * at..2 * at + 2].copy_from_slice(&word(luma(rgb), significant_bits));
                }
                PixelFormat::Rgb8 => row[3 * at..3 * at + 3].copy_from_slice(&rgb.map(byte)),
                PixelFormat::Rgb16 => {
                    for (c, v) in rgb.into_iter().enumerate() {
                        let place = 6 * at + 2 * c;
                        row[place..place + 2].copy_from_slice(&word(v, 16));
                    }
                }
                PixelFormat::Bayer8 { pattern } => row[at] = byte(site(pattern, x, y, rgb)),
                PixelFormat::Bayer16 {
                    pattern,
                    significant_bits,
                } => {
                    let v = site(pattern, x, y, rgb);
                    row[2 * at..2 * at + 2].copy_from_slice(&word(v, significant_bits));
                }
                other => {
                    return Err(format!(
                        "a frame of {other:?} can't be drawn: a dataset holds raw, grey or RGB frames"
                    ));
                }
            }
        }
    }
    Ok(())
}

/// Dataset `n`'s frame `index`, of `shape`, as a BMP of `size`: 24 bits a pixel, its rows
/// from the bottom up, each padded to 4 bytes.
fn bmp(shape: FrameShape, (width, height): (u32, u32), n: u64, index: u64) -> Vec<u8> {
    let row = (width as usize * 3).div_ceil(4) * 4;
    let pixels = row * height as usize;
    let size = 54 + pixels;
    let mut out = Vec::with_capacity(size);
    let le32 = |out: &mut Vec<u8>, v: u32| out.extend_from_slice(&v.to_le_bytes());
    // The file's header: its size, and where its pixels begin.
    out.extend_from_slice(b"BM");
    le32(&mut out, size as u32);
    le32(&mut out, 0);
    le32(&mut out, 54);
    // The picture's: its size, a plane of 24 bits a pixel, uncompressed, at 72 dpi.
    le32(&mut out, 40);
    le32(&mut out, width);
    le32(&mut out, height);
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    le32(&mut out, 0);
    le32(&mut out, pixels as u32);
    le32(&mut out, 2_835);
    le32(&mut out, 2_835);
    le32(&mut out, 0);
    le32(&mut out, 0);
    let (sx, sy) = (
        f64::from(shape.width) / f64::from(width),
        f64::from(shape.height) / f64::from(height),
    );
    for y in (0..height).rev() {
        let start = out.len();
        for x in 0..width {
            let px = (f64::from(x) + 0.5) * sx - 0.5;
            let py = (f64::from(y) + 0.5) * sy - 0.5;
            let [r, g, b] = pixel(shape, n, index, px, py);
            out.extend_from_slice(&[byte(b), byte(g), byte(r)]);
        }
        out.resize(start + row, 0);
    }
    out
}
