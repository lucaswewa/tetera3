//! The store's contract: the checks every [`Store`] passes, the
//! [`MemoryStore`](crate::MemoryStore) and the store on disk (P1.07) alike, so that what one
//! keeps the other keeps the same way. The rules are [`store`](crate::store)'s.
//!
//! [`all`] runs every check, each on a new store with a [`ManualClock`] of its own, started at
//! [`ORIGIN`]. Each check is public too, to run alone, and [`CHECKS`] names them. A check
//! panics at the first rule the store breaks, saying what went wrong. [`shape`], [`frame`] and
//! [`record`] make the frames the checks write, for other phases' tests too.
//!
//! ```
//! use std::sync::Arc;
//! use tetera_data_api::{MemoryStore, contract};
//!
//! contract::all(|clock| MemoryStore::new(Arc::new(clock)));
//! ```

use crate::artifact::{Artifact, ArtifactKind, NewArtifact};
use crate::change::Change;
use crate::change::What::{Created, Deleted, Finished, Updated};
use crate::dataset::DatasetKind::{Burst, Capture, Scan, Sequence, Stack};
use crate::dataset::DatasetState::{Complete, Incomplete, Writing};
use crate::dataset::{Dataset, DatasetKind, DatasetSpec, FrameShape, Project};
use crate::parts::{Part, Parts};
use crate::record::{DeviceRecord, FrameEntry, FrameRecord, LightRecord, ObjectiveRecord, Place};
use crate::store::{DatasetWriter, MAX_PAGE, Page, Query, Store};
use serde_json::json;
use std::fmt::Debug;
use std::panic::{self, AssertUnwindSafe};
use std::sync::mpsc::Receiver;
use std::time::Duration;
use tetera_core::frame::{BayerPattern, Device, HostAllocator};
use tetera_core::{Affine2, Clock, ErrorKind, Frame, FrameLayout, FramePool, Id, ManualClock};
use tetera_core::{MonoTime, PixelFormat, Rect, Result, StagePos, Timestamp, Um, UtcTime};

/// One check: it panics, saying what went wrong, if `store`, whose clock is the second
/// argument, breaks a rule.
pub type Check = fn(&dyn Store, &ManualClock);

/// Each check, by the name of its function.
macro_rules! checks {
    ($($check:ident),* $(,)?) => {
        &[$((stringify!($check), $check as Check)),*]
    };
}

/// Every check, by its name, in the order [`all`] runs them.
pub const CHECKS: &[(&str, Check)] = checks![
    projects_have_one_name_each,
    a_dataset_reads_back_as_written,
    frames_must_fit_their_dataset,
    artifacts_must_fit_their_dataset,
    a_writer_ends_once,
    an_abandoned_dataset_is_kept,
    a_dropped_writer_leaves_its_dataset_incomplete,
    datasets_are_listed_newest_first_in_pages,
    lists_filter_by_kind_and_project,
    a_reader_sees_the_dataset_as_it_was,
    deleting_waits_for_the_writer_and_takes_the_results,
    changes_are_told_in_order,
    what_isnt_there_is_not_found,
    an_artifact_in_parts_reads_back_as_written,
    parts_must_fit_their_artifact,
    an_artifact_in_parts_ends_once,
];

/// When the suite's clocks start: 2026-12-22T00:00:00Z.
pub const ORIGIN: UtcTime = UtcTime::from_unix_nanos(1_797_897_600_000_000_000);

/// Runs every check, each on a store that `make` makes for it with a clock started at
/// [`ORIGIN`]. It panics at the first check that fails, naming it and saying why.
pub fn all<S: Store>(make: impl Fn(ManualClock) -> S) {
    for (name, check) in CHECKS {
        let clock = ManualClock::new(ORIGIN);
        let store = make(clock.clone());
        let Err(cause) = panic::catch_unwind(AssertUnwindSafe(|| check(&store, &clock))) else {
            continue;
        };
        let said = match (cause.downcast_ref::<String>(), cause.downcast_ref::<&str>()) {
            (Some(said), _) => said.as_str(),
            (None, Some(said)) => said,
            (None, None) => "it panicked",
        };
        panic!("the store's contract, {name}: {said}");
    }
}

/// The shape of the suite's frames: 6 × 4 pixels of raw Bayer, RGGB, 12 bits in 16.
pub fn shape() -> FrameShape {
    let format = PixelFormat::bayer16(BayerPattern::Rggb, 12).expect("12 bits in 16");
    FrameShape::new(format, 6, 4).expect("a frame's shape")
}

/// Frame `seed` of `shape`, its pixels and times made from `seed`, and its rows padded, as a
/// camera's are, with bytes of 0xee that a store keeps none of.
pub fn frame(shape: FrameShape, seed: u32) -> Frame {
    let layout = FrameLayout::new(shape.format, shape.width, shape.height).expect("a layout");
    let stride = layout.stride;
    let pool = FramePool::new(layout, 1, &HostAllocator).expect("a pool");
    let mut frame = pool.take().expect("a frame");
    let row = shape.row_bytes();
    for (y, line) in frame.data_mut().chunks_mut(stride).enumerate() {
        for (x, byte) in line.iter_mut().enumerate() {
            let value = (seed as usize * 31 + y * 7 + x) % 200;
            *byte = if x < row { value as u8 } else { 0xee };
        }
    }
    let start = Duration::from_millis(u64::from(seed) * 100);
    let exposure = Duration::from_millis(10);
    let meta = frame.meta_mut();
    meta.seq = u64::from(seed);
    meta.device = Some(camera());
    meta.exposure_start = Timestamp {
        mono: MonoTime::from_duration(start),
        utc: ORIGIN.saturating_add(start),
    };
    meta.exposure_end = MonoTime::from_duration(start + exposure);
    meta.exposure = exposure;
    meta.gain = 1.5;
    meta.roi = Rect::new(0, 0, shape.width, shape.height);
    frame.freeze()
}

/// A frame's record at `place`, with every part of it filled.
pub fn record(place: Place) -> FrameRecord {
    let settings = [
        ("bit_depth", json!(12)),
        ("black_level", json!(64)),
        ("mode", json!("low noise")),
    ];
    let camera = DeviceRecord {
        device: Some(camera()),
        name: "camera".into(),
        model: "Simulated MIChrome 20".into(),
        settings: settings.map(|(k, v)| (k.to_string(), v)).into(),
    };
    let objective = ObjectiveRecord {
        name: "20× Plan".into(),
        magnification: 20.0,
        numerical_aperture: Some(0.5),
        pixel_size: Some(Um(0.125)),
    };
    let light = LightRecord {
        device: None,
        name: "transmitted".into(),
        on: true,
        level: 0.75,
        flash: false,
    };
    FrameRecord {
        camera,
        stage: Some(StagePos::new(Um(100.25), Um(-20.5), Um(3.75))),
        objective: Some(objective),
        illumination: vec![light],
        place,
        name: None,
        estimated_times: false,
        simulation: Some(json!({ "specimen": "kidney" })),
    }
}

/// A project's name is its own, whatever its case: a second project of that name is refused,
/// and ensuring one finds it. Projects are listed by name, and made at the store's time.
pub fn projects_have_one_name_each(store: &dyn Store, clock: &ManualClock) {
    let slides = ok(store.create_project("Slides"), "creating a project");
    same(slides.created, clock.utc(), "a project's time");
    let again = store.create_project("SLIDES");
    refused(again, BAD, "a second project named slides");
    let long = "x".repeat(65);
    for name in ["", " Slides", "a\tb", long.as_str()] {
        let what = format!("a project named {name:?}");
        refused(store.create_project(name), BAD, &what);
        refused(store.ensure_project(name), BAD, &what);
    }
    let made = tick(clock);
    let found = ok(store.ensure_project("sLIDES"), "ensuring a project");
    same(&found, &slides, "ensuring finds it, whatever its case");
    let blood = ok(store.ensure_project("blood"), "ensuring a project");
    same(blood.created, made, "a project's time");
    let all = ok(store.projects(), "listing the projects");
    same(all, vec![blood, slides], "the projects, by name");
}

/// A dataset reads back as it was written: its record, each frame's metadata, record and
/// pixels, packed, and each artifact and its bytes, at the store's times.
pub fn a_dataset_reads_back_as_written(store: &dyn Store, clock: &ManualClock) {
    let project = project(store, "Slides");
    let spec = with(Stack, |s| {
        s.planned = Some(2);
        s.pixel_size = Some(Um(0.125));
        s.camera_to_stage = Some(Affine2::new(0.125, 0.0, 100.0, 0.0, 0.125, -20.5));
        s.workflow = Some("focus_stack".into());
        s.metadata = json!({ "specimen": "kidney", "stain": "H&E" });
    });
    let begun = tick(clock);
    let mut writer = ok(store.begin(project, spec.clone()), "beginning a stack");
    let mut frames = Vec::new();
    let mut entries = Vec::new();
    for (index, offset) in [(0, -0.25), (1, 0.25)] {
        let record = record(Place::plane(index, Um(offset)));
        let frame = frame(shape(), index + 1);
        let written = ok(writer.write(&frame, record.clone()), "writing a frame");
        same(written, u64::from(index), "a frame's number in its dataset");
        let meta = frame.meta().clone();
        entries.push(FrameEntry {
            index: written,
            meta,
            record,
        });
        frames.push(frame);
    }
    same(writer.written(), 2, "the frames written");
    let attached = tick(clock);
    let (jpeg, csv) = (b"not quite a JPEG", b"plane,focus\n0,0.5\n1,0.75\n");
    let mut thumbnail = NewArtifact::thumbnail_jpeg();
    thumbnail.frame = Some(1);
    let mut focus = table("focus.csv");
    focus.summary = "Focus by plane".into();
    let mut artifacts = Vec::new();
    for (new, bytes) in [(thumbnail, &jpeg[..]), (focus, &csv[..])] {
        let got = ok(writer.attach(new.clone(), bytes), "attaching an artifact");
        let want = Artifact::of(&new, writer.id(), bytes, attached);
        let want = Artifact { id: got.id, ..want };
        same(&got, &want, "an artifact attached");
        artifacts.push(got);
    }
    let finished = tick(clock);
    let done = ok(writer.finish(), "finishing a stack");
    let want = Dataset {
        state: Complete,
        finished: Some(finished),
        frames: 2,
        artifacts: 2,
        bytes: (2 * shape().bytes() + jpeg.len() + csv.len()) as u64,
        thumbnail: Some(artifacts[0].id),
        first: Some(entries[0].clone()),
        ..Dataset::begun(done.id, project, &spec, begun)
    };
    same(&done, &want, "a dataset finished");
    let got = ok(store.get(done.id), "getting it");
    same(&got, &want, "a dataset got");
    let reader = ok(store.read(done.id), "reading it");
    same(reader.dataset(), &want, "a dataset read");
    same(reader.spec(), &spec, "what a dataset was begun with");
    let all = ok(reader.frames(0, 9), "its frames");
    same(all, entries.clone(), "its frames");
    let from_1 = ok(reader.frames(1, 1), "its frames from 1");
    same(from_1, entries[1..].to_vec(), "its frames from 1");
    for (index, frame) in (0..).zip(&frames) {
        let pixels = ok(reader.pixels(index), "a frame's pixels");
        let packed = shape().pack(frame).expect("packed pixels");
        same(pixels, packed, "a frame's pixels, packed");
    }
    let held = ok(reader.artifacts(), "its artifacts");
    same(&held, &artifacts, "its artifacts");
    for (artifact, bytes) in artifacts.iter().zip([&jpeg[..], &csv[..]]) {
        let got = ok(reader.artifact_bytes(artifact.id), "an artifact's bytes");
        same(&got[..], bytes, "an artifact's bytes");
    }
}

/// What a dataset is begun with must make sense, and each frame must fit its dataset: its
/// shape, its record, a place that its kind's and no other frame's, and no more frames than
/// its kind and its plan hold. A frame refused changes nothing.
pub fn frames_must_fit_their_dataset(store: &dyn Store, _clock: &ManualClock) {
    let project = project(store, "Slides");
    let mut burst = begin(store, project, Burst);
    write(&mut *burst, 1, Place::burst(0));
    let before = ok(store.get(burst.id()), "getting a burst");
    let mono8 = FrameShape::new(PixelFormat::Mono8, 6, 4).expect("a shape");
    let other = burst.write(&frame(mono8, 2), record(Place::burst(1)));
    refused(other, BAD, "a frame of another shape");
    let mut bright = record(Place::burst(1));
    bright.illumination[0].level = 1.5;
    let lit = burst.write(&frame(shape(), 2), bright);
    refused(lit, BAD, "a light over 1");
    let mut in_a_stack = Place::plane(0, Um(0.0));
    in_a_stack.burst = Some(1);
    let places = [
        (Place::default(), "a burst's frame with no number"),
        (in_a_stack, "a burst's frame in a stack's plane"),
        (Place::burst(0), "a second frame at burst 0"),
    ];
    for (place, what) in places {
        refused(put(&mut *burst, 2, place), BAD, what);
    }
    same(burst.written(), 1, "a frame refused changes nothing");
    let after = ok(store.get(burst.id()), "getting it");
    same(after, before, "a frame refused changes nothing");

    let mut capture = begin(store, project, Capture);
    write(&mut *capture, 1, Place::default());
    let second = put(&mut *capture, 2, Place::default());
    refused(second, BAD, "a capture's second frame");
    let one = with(Stack, |s| s.planned = Some(1));
    let mut stack = ok(store.begin(project, one), "beginning a stack");
    write(&mut *stack, 1, Place::plane(0, Um(0.0)));
    let unplanned = put(&mut *stack, 2, Place::plane(1, Um(1.0)));
    refused(unplanned, BAD, "a frame past those planned");
    let no_shape = DatasetSpec::new("no frames", Stack);
    let mut none = ok(store.begin(project, no_shape), "beginning it");
    let any = put(&mut *none, 1, Place::plane(0, Um(0.0)));
    refused(any, BAD, "a frame of a dataset of no shape");

    let mut floats = shape();
    floats.format = PixelFormat::PlanarF32 { planes: 1 };
    let source = Some(burst.id());
    let refuse = |what: &str, spec| refused(store.begin(project, spec), BAD, what);
    refuse("a dataset named \"\"", DatasetSpec::new("", Burst));
    refuse("a capture of 2", with(Capture, |s| s.planned = Some(2)));
    let nothing = Some(Um(0.0));
    refuse("pixels of 0 µm", with(Burst, |s| s.pixel_size = nothing));
    refuse("frames of floats", with(Burst, |s| s.shape = Some(floats)));
    refuse("a result of nothing", with(DatasetKind::Result, |_| ()));
    refuse("a burst's source", with(Burst, |s| s.source = source));
}

/// Each artifact must fit its dataset: a file's name, its own whatever its case, a media
/// type, an image for a thumbnail, one thumbnail, a short summary, and of a frame written. An
/// artifact refused changes nothing.
pub fn artifacts_must_fit_their_dataset(store: &dyn Store, _clock: &ManualClock) {
    let mut burst = begin(store, project(store, "Slides"), Burst);
    write(&mut *burst, 1, Place::burst(0));
    let thumbnail = NewArtifact::thumbnail_jpeg();
    ok(burst.attach(thumbnail, b"jpeg"), "attaching a thumbnail");
    let before = ok(store.get(burst.id()), "getting a burst");
    let picture = |name| NewArtifact::new(name, ArtifactKind::Thumbnail, "image/png");
    let mut text = picture("thumbnail.txt");
    text.media_type = "text/plain".into();
    let mut untyped = table("a.csv");
    untyped.media_type = "csv".into();
    let mut long = table("long.csv");
    long.summary = "x".repeat(1001);
    let mut of_later = table("later.csv");
    of_later.frame = Some(1);
    let mut refuse = |what: &str, new| refused(burst.attach(new, b"x"), BAD, what);
    refuse("an artifact named a/b.csv", table("a/b.csv"));
    refuse("an artifact named CON.csv", table("CON.csv"));
    refuse("an artifact named .csv", table(".csv"));
    refuse("a media type of csv", untyped);
    refuse("a thumbnail of text", text);
    refuse("a second thumbnail.jpg", table("THUMBNAIL.JPG"));
    refuse("a second thumbnail", picture("other.png"));
    refuse("a summary over 1000 characters", long);
    refuse("an artifact of a frame not written", of_later);
    let after = ok(store.get(burst.id()), "getting it");
    same(after, before, "an artifact refused changes nothing");
    let reader = ok(store.read(burst.id()), "reading it");
    let held = ok(reader.artifacts(), "its artifacts");
    same(held.len(), 1, "an artifact refused changes nothing");
}

/// A writer ends once, finished or abandoned, and refuses everything after. It can't finish
/// a dataset that holds nothing, or a capture before its frame, and it stays open then.
pub fn a_writer_ends_once(store: &dyn Store, clock: &ManualClock) {
    let project = project(store, "Slides");
    let mut capture = begin(store, project, Capture);
    let mut burst = begin(store, project, Burst);
    refused(capture.finish(), BAD, "finishing a capture with no frame");
    refused(burst.finish(), BAD, "finishing a burst that holds nothing");
    write(&mut *capture, 1, Place::default());
    ok(burst.attach(table("notes.csv"), b"x"), "attaching");
    let finished = tick(clock);
    let done = ok(capture.finish(), "finishing a capture");
    let ended = (done.state, done.finished);
    same(ended, (Complete, Some(finished)), "a capture finished");
    let kept = ok(burst.finish(), "finishing a burst of an artifact alone");
    same(kept.state, Complete, "a burst finished");
    refused(capture.finish(), BAD, "finishing a capture again");
    refused(capture.abandon("again"), BAD, "abandoning it after");
    refused(burst.abandon("again"), BAD, "abandoning a burst finished");
    refused(put(&mut *burst, 1, Place::burst(0)), BAD, "writing after");
    refused(burst.attach(table("a.csv"), b"x"), BAD, "attaching after");
    let got = ok(store.get(done.id), "getting it");
    same(got, done, "a dataset whose writer ended");

    let mut stack = begin(store, project, Stack);
    ok(stack.abandon("stopped"), "abandoning a stack");
    refused(stack.finish(), BAD, "finishing a stack abandoned");
    refused(stack.abandon("again"), BAD, "abandoning a stack again");
    let late = put(&mut *stack, 1, Place::plane(0, Um(0.0)));
    refused(late, BAD, "writing after abandoning");
}

/// An abandoned dataset is kept, incomplete, with what was written and why it stopped.
pub fn an_abandoned_dataset_is_kept(store: &dyn Store, clock: &ManualClock) {
    let project = project(store, "Slides");
    let mut burst = begin(store, project, Burst);
    write(&mut *burst, 1, Place::burst(0));
    write(&mut *burst, 2, Place::burst(1));
    let before = ok(store.get(burst.id()), "getting a burst");
    let stopped = tick(clock);
    let got = ok(burst.abandon("the stage stalled"), "abandoning a burst");
    let want = Dataset {
        state: Incomplete,
        reason: Some("the stage stalled".into()),
        finished: Some(stopped),
        ..before
    };
    same(&got, &want, "abandoned, it is incomplete, and it says why");
    let kept = ok(store.get(got.id), "getting it");
    same(kept, want, "abandoned, it is kept");
    let reader = ok(store.read(got.id), "reading it");
    let frames = ok(reader.frames(0, 9), "its frames");
    same(frames.len(), 2, "abandoned, its frames are kept");
    let mut stack = begin(store, project, Stack);
    let unsaid = ok(stack.abandon(" "), "abandoning a stack for no reason given");
    let reason = unsaid.reason.unwrap_or_default();
    assert!(!reason.trim().is_empty(), "with no reason, it gives one");
}

/// A writer dropped before it finishes leaves its dataset incomplete, with what was written
/// and why it stopped, and it may be deleted then.
pub fn a_dropped_writer_leaves_its_dataset_incomplete(store: &dyn Store, clock: &ManualClock) {
    let mut burst = begin(store, project(store, "Slides"), Burst);
    write(&mut *burst, 1, Place::burst(0));
    let before = ok(store.get(burst.id()), "getting a burst");
    let dropped = tick(clock);
    drop(burst);
    let got = ok(store.get(before.id), "getting it");
    let want = Dataset {
        state: Incomplete,
        reason: got.reason.clone(),
        finished: Some(dropped),
        ..before.clone()
    };
    let why = "a writer dropped leaves its dataset incomplete";
    same(&got, &want, why);
    let reason = got.reason.unwrap_or_default();
    assert!(!reason.trim().is_empty(), "a writer dropped says why");
    ok(store.delete(before.id), "deleting it then");
}

/// Every dataset is listed from the moment it is begun, writing, complete or incomplete, until
/// it is deleted: the newest first, in pages of 1 to [`MAX_PAGE`].
pub fn datasets_are_listed_newest_first_in_pages(store: &dyn Store, _clock: &ManualClock) {
    let project = project(store, "Slides");
    let mut writers: Vec<_> = (0..5).map(|_| begin(store, project, Capture)).collect();
    let mut newest_first: Vec<_> = writers.iter().rev().map(|w| w.id()).collect();
    write(&mut *writers[0], 1, Place::default());
    ok(writers[0].finish(), "finishing a capture");
    ok(writers[1].abandon("stopped"), "abandoning a capture");
    let all = list(store, Query::default());
    let why = "every dataset, writing, complete or incomplete, the newest first";
    same(ids(&all), newest_first.clone(), why);
    same(all.total, 5, why);
    for offset in 0..=5 {
        let page = list(store, query(offset, 2));
        let skip = newest_first.iter().skip(offset as usize);
        let want: Vec<_> = skip.take(2).copied().collect();
        same(ids(&page), want, "a page of datasets, the newest first");
        let at = (page.total, page.offset);
        same(at, (5, offset), "a page's total and offset");
    }
    for limit in [0, MAX_PAGE + 1] {
        let page = store.list(&query(0, limit));
        refused(page, BAD, &format!("a page of {limit}"));
    }
    let most = list(store, query(0, MAX_PAGE));
    same(most.datasets.len(), 5, "a page of the most datasets");
    drop(writers);
    let gone = newest_first.remove(2);
    ok(store.delete(gone), "deleting a dataset");
    let left = list(store, Query::default());
    same(ids(&left), newest_first, "deleted, a dataset isn't listed");
}

/// A list holds only the kinds it asks for, of the project it asks for, the newest first.
pub fn lists_filter_by_kind_and_project(store: &dyn Store, _clock: &ManualClock) {
    let one = project(store, "Slides");
    let two = project(store, "Blood");
    let begun = [(one, Capture), (one, Burst), (one, Stack), (two, Burst)];
    let [capture, burst, stack, other] = begun.map(|(p, kind)| begin(store, p, kind).id());
    let asks = [
        (None, vec![Burst], vec![other, burst]),
        (Some(one), vec![Burst], vec![burst]),
        (Some(one), vec![Capture, Stack], vec![stack, capture]),
        (Some(one), vec![], vec![stack, burst, capture]),
        (Some(two), vec![], vec![other]),
        (None, vec![Scan, Sequence], vec![]),
    ];
    for (project, kinds, want) in asks {
        let why = format!("the datasets of {kinds:?} in {project:?}, the newest first");
        let mut query = Query::default();
        (query.project, query.kinds) = (project, kinds);
        let page = list(store, query);
        same(page.total, want.len() as u64, &why);
        same(ids(&page), want, &why);
    }
}

/// A reader sees its dataset as it was when it was opened, while it is written too.
pub fn a_reader_sees_the_dataset_as_it_was(store: &dyn Store, _clock: &ManualClock) {
    let mut burst = begin(store, project(store, "Slides"), Burst);
    write(&mut *burst, 1, Place::burst(0));
    let early = ok(store.read(burst.id()), "reading a burst");
    write(&mut *burst, 2, Place::burst(1));
    ok(burst.attach(table("notes.csv"), b"x"), "attaching");
    let late = ok(store.read(burst.id()), "reading it again");
    let done = ok(burst.finish(), "finishing it");
    let frames = ok(early.frames(0, 9), "an early reader's frames");
    let why = "an early reader sees the frames written before it";
    same(frames.len(), 1, why);
    refused(early.pixels(1), NOT_FOUND, "an early reader's later frame");
    let artifacts = ok(early.artifacts(), "an early reader's artifacts");
    same(artifacts.len(), 0, "an early reader sees no later artifact");
    let seen = (early.dataset().frames, early.dataset().state);
    same(seen, (1, Writing), "an early reader's dataset");
    let frames = ok(late.frames(0, 9), "its frames");
    same(frames.len(), 2, "a later reader's frames");
    let artifacts = ok(late.artifacts(), "its artifacts");
    same(artifacts.len(), 1, "a later reader's artifacts");
    same(late.dataset().state, Writing, "a later reader's dataset");
    let now = ok(store.read(done.id), "reading it finished");
    same(now.dataset(), &done, "a reader of a dataset finished");
}

/// Deleting a dataset deletes its frames, its artifacts and its results. It is refused as
/// busy while the dataset, or one of its results, is being written.
pub fn deleting_waits_for_the_writer_and_takes_the_results(
    store: &dyn Store,
    _clock: &ManualClock,
) {
    let project = project(store, "Slides");
    let mut capture = begin(store, project, Capture);
    write(&mut *capture, 1, Place::default());
    let source = ok(capture.finish(), "finishing a capture");
    let other = begin(store, project, Capture).id();
    let of_it = with(DatasetKind::Result, |s| s.source = Some(source.id));
    let mut result = ok(store.begin(project, of_it), "beginning a result");
    let told = store.subscribe();
    let busy = ErrorKind::Busy;
    let writing = store.delete(result.id());
    refused(writing, busy, "deleting a dataset being written");
    let whose = "deleting a dataset whose result is being written";
    refused(store.delete(source.id), busy, whose);
    same(drain(&told), vec![], "a deletion refused is told nothing");
    write(&mut *result, 2, Place::default());
    let derived = ok(result.finish(), "finishing a result");
    drain(&told);
    ok(store.delete(source.id), "deleting a dataset with a result");
    for id in [source.id, derived.id] {
        refused(store.get(id), NOT_FOUND, "a dataset deleted, or its result");
        refused(store.read(id), NOT_FOUND, "reading a dataset deleted");
    }
    let mut deleted = drain(&told);
    deleted.sort_by_key(|c| c.dataset);
    let mut want = [&source, &derived].map(|d| Change::of(Deleted, d));
    want.sort_by_key(|c| c.dataset);
    same(deleted, want.to_vec(), "each dataset deleted is told");
    let left = list(store, Query::default());
    same(ids(&left), vec![other], "what is left after deleting");
}

/// Each change is told to every subscriber, in order, before the call that made it returns.
/// Nothing is told of what was refused, nor to a subscriber of what came before it.
pub fn changes_are_told_in_order(store: &dyn Store, _clock: &ManualClock) {
    let early = store.subscribe();
    let at_once = "each change, in order, at once";
    let slides = ok(store.create_project("Slides"), "creating a project");
    let made = Change::of_project(Created, slides.id);
    same(drain(&early), vec![made], at_once);
    let late = store.subscribe();
    ok(store.ensure_project("slides"), "ensuring the project");
    same(drain(&early), vec![], "finding a project changes nothing");
    let mut burst = begin(store, slides.id, Burst);
    let dataset = ok(store.get(burst.id()), "getting a burst");
    let change = |what| Change::of(what, &dataset);
    same(drain(&early), vec![change(Created)], at_once);
    write(&mut *burst, 1, Place::burst(0));
    same(drain(&early), vec![change(Updated)], at_once);
    ok(burst.attach(table("notes.csv"), b"x"), "attaching");
    same(drain(&early), vec![change(Updated)], at_once);
    let twice = put(&mut *burst, 2, Place::burst(0));
    refused(twice, BAD, "a second frame at burst 0");
    same(drain(&early), vec![], "nothing is told of what was refused");
    ok(burst.finish(), "finishing it");
    same(drain(&early), vec![change(Finished)], at_once);
    ok(store.delete(dataset.id), "deleting it");
    same(drain(&early), vec![change(Deleted)], at_once);
    let all = [Created, Updated, Updated, Finished, Deleted].map(change);
    same(drain(&late), all.to_vec(), "told what came after");
}

/// What isn't there is not found: a project, a dataset, a result's source, a frame, an
/// artifact. Frames past the last are none.
pub fn what_isnt_there_is_not_found(store: &dyn Store, _clock: &ManualClock) {
    let project = project(store, "Slides");
    let nothing: Id<Dataset> = Id::new();
    let nowhere = store.begin(Id::new(), spec(Burst));
    refused(nowhere, NOT_FOUND, "a dataset of no project");
    let orphan = with(DatasetKind::Result, |s| s.source = Some(nothing));
    let orphaned = store.begin(project, orphan);
    refused(orphaned, NOT_FOUND, "a result of nothing there");
    refused(store.get(nothing), NOT_FOUND, "getting no dataset");
    refused(store.read(nothing), NOT_FOUND, "reading no dataset");
    refused(store.delete(nothing), NOT_FOUND, "deleting no dataset");
    let mut burst = begin(store, project, Burst);
    write(&mut *burst, 1, Place::burst(0));
    let reader = ok(store.read(burst.id()), "reading a burst");
    refused(reader.pixels(1), NOT_FOUND, "a frame not written");
    refused(reader.artifact_bytes(Id::new()), NOT_FOUND, "no artifact");
    let past = ok(reader.frames(1, 9), "the frames past the last");
    same(past, vec![], "the frames past the last");
}

/// An artifact in parts reads back as it was written (ADR-0047): its record, at the store's
/// time when it finished, with its parts' folder, count and bytes; its own bytes; and each
/// part's name and bytes, in the order written, a part found by its name whatever its case.
/// The dataset's own writes go on meanwhile. Its parts tell nothing, and its finish one
/// change. A reader opened before it finished sees none of it, and what isn't one of its
/// parts is not found.
pub fn an_artifact_in_parts_reads_back_as_written(store: &dyn Store, clock: &ManualClock) {
    let mut burst = begin(store, project(store, "Slides"), Burst);
    write(&mut *burst, 1, Place::burst(0));
    let told = store.subscribe();
    let mut parts = ok(
        burst.attach_parts(pyramid()),
        "beginning an artifact in parts",
    );
    same(
        drain(&told),
        vec![],
        "beginning an artifact in parts tells nothing",
    );
    let tiles = tiles();
    ok(parts.part(tiles[0].0, tiles[0].1), "writing a part");
    write(&mut *burst, 2, Place::burst(1));
    ok(
        burst.attach(table("notes.csv"), b"x"),
        "attaching beside it",
    );
    for (name, bytes) in &tiles[1..] {
        ok(parts.part(name, bytes), "writing a part");
    }
    same(parts.written(), 3, "the parts written");
    let beside = drain(&told).iter().map(|c| c.what).collect::<Vec<_>>();
    let why = "the dataset's own writes go on, and its parts tell nothing";
    same(beside, vec![Updated, Updated], why);
    let early = ok(
        store.read(burst.id()),
        "reading the dataset before the finish",
    );
    let finished = tick(clock);
    let descriptor = b"<Image TileSize=\"256\" Overlap=\"0\" Format=\"jpeg\"/>";
    let got = ok(parts.finish(descriptor), "finishing an artifact in parts");
    let id = got.artifact.id;
    let artifact = Artifact {
        id,
        ..Artifact::of(&pyramid(), burst.id(), descriptor, finished)
    };
    let bytes: u64 = tiles.iter().map(|(_, b)| b.len() as u64).sum();
    let want = Parts::new(artifact.clone(), "mosaic_files", 3, bytes);
    same(&got, &want, "an artifact in parts, finished");
    let finish = drain(&told).iter().map(|c| c.what).collect::<Vec<_>>();
    same(finish, vec![Updated], "its finish tells one change");
    let dataset = ok(store.get(burst.id()), "getting the dataset");
    same(dataset.artifacts, 2, "the dataset counts it once");
    let all = 2 * shape().bytes() as u64 + 1 + descriptor.len() as u64 + bytes;
    same(
        dataset.bytes,
        all,
        "the dataset's bytes count its own and its parts'",
    );

    let reader = ok(store.read(burst.id()), "reading it");
    same(
        ok(reader.parts(), "its artifacts in parts"),
        vec![want.clone()],
        "parts",
    );
    let artifacts = ok(reader.artifacts(), "its artifacts");
    let names: Vec<_> = artifacts.iter().map(|a| a.name.as_str()).collect();
    let why = "its artifacts, one in parts when it finished";
    same(names, vec!["notes.csv", "mosaic.dzi"], why);
    same(
        &artifacts[1],
        &artifact,
        "an artifact in parts, among the artifacts",
    );
    let own = ok(reader.artifact_bytes(id), "an artifact in parts' own bytes");
    same(&own[..], &descriptor[..], "an artifact in parts' own bytes");
    let written: Vec<_> = tiles
        .iter()
        .map(|(n, b)| Part::new(*n, b.len() as u64))
        .collect();
    let listed = ok(reader.artifact_parts(id, 0, 99), "its parts");
    same(&listed, &written, "its parts, in the order written");
    let page = ok(reader.artifact_parts(id, 1, 1), "a page of its parts");
    same(page, written[1..2].to_vec(), "a page of its parts");
    let past = ok(reader.artifact_parts(id, 3, 9), "its parts past the last");
    same(past, vec![], "its parts past the last");
    for (name, bytes) in &tiles {
        let read = ok(reader.artifact_part(id, name), "a part's bytes");
        same(&read[..], *bytes, "a part's bytes");
    }
    let found = "a part found by its name, whatever its case";
    let shouted = ok(reader.artifact_part(id, "MOSAIC_FILES/0/0_0.JPEG"), found);
    same(&shouted[..], tiles[1].1, found);
    let whole = artifacts[0].id;
    let none = ok(reader.artifact_parts(whole, 0, 9), "an artifact's parts");
    same(none, vec![], "an artifact attached whole has no parts");
    let refuse = |result: Result<Vec<u8>>, what: &str| refused(result, NOT_FOUND, what);
    refuse(
        reader.artifact_part(whole, "notes.csv/x"),
        "a part of one attached whole",
    );
    refuse(
        reader.artifact_part(id, "mosaic_files/2/0_0.jpeg"),
        "a part not written",
    );
    refuse(
        reader.artifact_part(id, "mosaic_files/../notes.csv"),
        "a name that climbs",
    );
    refuse(
        reader.artifact_part(id, "mosaic_files/1"),
        "a folder of parts",
    );
    refuse(
        reader.artifact_part(id, "mosaic.dzi"),
        "an artifact's name, as a part's",
    );
    refuse(
        reader.artifact_part(Id::new(), tiles[0].0),
        "a part of no artifact",
    );
    let nothing = reader.artifact_parts(Id::new(), 0, 9);
    refused(nothing, NOT_FOUND, "the parts of no artifact");

    same(
        ok(early.parts(), "an early reader's"),
        vec![],
        "an early reader sees no later parts",
    );
    refuse(
        early.artifact_part(id, tiles[0].0),
        "an early reader's later part",
    );
    let done = ok(burst.finish(), "finishing the dataset");
    let reader = ok(store.read(done.id), "reading it finished");
    same(
        ok(reader.parts(), "its artifacts in parts"),
        vec![want],
        "parts, finished",
    );
    let read = ok(reader.artifact_part(id, tiles[2].0), "a part's bytes");
    same(&read[..], tiles[2].1, "a part of a dataset finished");
}

/// Each part must fit its artifact, and each name be the dataset's once, as Windows compares
/// names (ADR-0047): a part's name a path of file names, in the folder its first part names,
/// never written twice, never a folder of other parts nor below one; a folder no artifact's
/// name, its own's included, nor another's folder; an artifact's name no other's, nor a
/// folder of parts. An artifact in parts is checked as an artifact is, and is never a
/// thumbnail. What is refused changes nothing.
pub fn parts_must_fit_their_artifact(store: &dyn Store, _clock: &ManualClock) {
    let mut burst = begin(store, project(store, "Slides"), Burst);
    write(&mut *burst, 1, Place::burst(0));
    ok(burst.attach(table("notes.csv"), b"x"), "attaching");
    let mut parts = ok(
        burst.attach_parts(pyramid()),
        "beginning an artifact in parts",
    );
    let mut refuse = |name: &str, what: &str| refused(parts.part(name, b"x"), BAD, what);
    refuse("mosaic.dzi", "a part's name of one file name");
    refuse(
        "mosaic_files//0_0.jpeg",
        "a part's name with an empty file name",
    );
    refuse("mosaic_files/../notes.csv", "a part's name that climbs");
    refuse("mosaic_files/0\\0_0.jpeg", "a part's name with a backslash");
    refuse("mosaic_files/CON.jpeg", "a part's name that Windows keeps");
    refuse(
        "mosaic_files/.parts.jsonl",
        "a part's name beginning with a dot",
    );
    refuse(
        "notes.csv/0_0.jpeg",
        "a part in a folder an artifact's name",
    );
    refuse("Mosaic.DZI/0_0.jpeg", "a part in its own artifact's name");
    let long = format!(
        "mosaic_files/{}",
        ["a", "b", "c", "d"].map(|c| c.repeat(60)).join("/")
    );
    refuse(&long, "a part's name over 255 characters");
    same(parts.written(), 0, "a part refused changes nothing");
    ok(
        parts.part("mosaic_files/0/0_0.jpeg", b"one"),
        "writing a part",
    );
    let mut refuse = |name: &str, what: &str| refused(parts.part(name, b"x"), BAD, what);
    refuse("mosaic_files/0/0_0.jpeg", "a part written twice");
    refuse(
        "Mosaic_Files/0/0_0.JPEG",
        "a part written twice, in another case",
    );
    refuse("tiles/0/0_0.jpeg", "a part in another folder");
    refuse("mosaic_files/0", "a part that is a folder of parts");
    refuse("mosaic_files/0/0_0.jpeg/x", "a part below another");
    same(parts.written(), 1, "a part refused changes nothing");

    let mut refuse = |new: NewArtifact, what: &str| {
        refused(burst.attach(new.clone(), b"x"), BAD, what);
        refused(burst.attach_parts(new).map(drop), BAD, what);
    };
    refuse(
        table("MOSAIC.dzi"),
        "an artifact named as one being written in parts",
    );
    refuse(
        table("mosaic_files"),
        "an artifact named as a folder of parts",
    );
    refuse(table("notes.csv"), "an artifact named as another");
    refuse(table("a/b.csv"), "an artifact whose name isn't one");
    let mut later = pyramid();
    (later.name, later.frame) = ("later.dzi".into(), Some(1));
    refuse(later, "an artifact of a frame not written");
    let thumbnail = burst.attach_parts(NewArtifact::thumbnail_jpeg());
    refused(thumbnail.map(drop), BAD, "a thumbnail in parts");

    let mut other = ok(burst.attach_parts(named("other.dzi")), "beginning another");
    let taken = other.part("MOSAIC_files/0/0_0.jpeg", b"x");
    refused(taken, BAD, "a part in another's folder, being written");
    same(other.written(), 0, "a part refused changes nothing");
    let mut refuse = |name: &str, what: &str| refused(other.part(name, b"x"), BAD, what);
    refuse(
        "notes.csv/x.jpeg",
        "a part in a folder named as an artifact",
    );
    refuse("other.dzi/x.jpeg", "a part in its own artifact's name");
    refuse(
        "mosaic.dzi/x.jpeg",
        "a part in a folder named as one being written",
    );
    ok(parts.finish(b"<Image/>"), "finishing the first");
    let taken = other.part("mosaic_files/x.jpeg", b"x");
    refused(taken, BAD, "a part in another's folder, finished");
    ok(
        other.part("other_files/x.jpeg", b"x"),
        "a part in a folder of its own",
    );
    refused(
        burst.attach(table("Mosaic_Files"), b"x"),
        BAD,
        "an artifact named as a folder",
    );
    refused(
        burst.attach(table("other_FILES"), b"x"),
        BAD,
        "one named as a folder being written",
    );
    let other = ok(other.finish(b"<Image/>"), "finishing the other");
    same(other.count, 1, "parts refused change nothing");

    let dataset = ok(store.get(burst.id()), "getting the dataset");
    same(dataset.artifacts, 3, "what is refused changes nothing");
    let reader = ok(store.read(burst.id()), "reading it");
    let names = ok(reader.parts(), "its artifacts in parts").into_iter();
    let names: Vec<_> = names
        .map(|p| (p.artifact.name, p.folder, p.count))
        .collect();
    let want = vec![
        ("mosaic.dzi".to_string(), "mosaic_files".to_string(), 1),
        ("other.dzi".into(), "other_files".into(), 1),
    ];
    same(names, want, "what is refused changes nothing");
}

/// An artifact in parts ends once, finished or abandoned, and refuses everything after; it
/// can't finish with no part. Abandoned or dropped, it leaves nothing, and its names are free
/// again. Its dataset can't finish while it is being written; abandoning the dataset, or
/// dropping its writer, abandons it, and it refuses everything then. A dataset whose writer
/// has ended takes no artifact in parts.
pub fn an_artifact_in_parts_ends_once(store: &dyn Store, clock: &ManualClock) {
    let project = project(store, "Slides");
    let mut burst = begin(store, project, Burst);
    write(&mut *burst, 1, Place::burst(0));
    let before = ok(store.get(burst.id()), "getting a burst");
    let told = store.subscribe();
    let mut parts = ok(
        burst.attach_parts(pyramid()),
        "beginning an artifact in parts",
    );
    refused(
        parts.finish(b"x"),
        BAD,
        "finishing an artifact in parts with no part",
    );
    ok(parts.part(tiles()[0].0, tiles()[0].1), "writing a part");
    refused(
        burst.finish(),
        BAD,
        "finishing a dataset while an artifact is in parts",
    );
    write(&mut *burst, 2, Place::burst(1));
    ok(parts.abandon(), "abandoning an artifact in parts");
    let refuse = |result: Result<()>, what: &str| refused(result, BAD, what);
    refuse(
        parts.part(tiles()[1].0, tiles()[1].1),
        "writing a part once abandoned",
    );
    refused(parts.finish(b"x"), BAD, "finishing it once abandoned");
    refused(parts.abandon(), BAD, "abandoning it again");
    let dropped = {
        let mut parts = ok(burst.attach_parts(pyramid()), "its name is free again");
        ok(
            parts.part(tiles()[0].0, b"again"),
            "its folder is free again",
        );
        parts.written()
    };
    same(dropped, 1, "a part written, then the artifact dropped");
    let after = ok(store.get(burst.id()), "getting it");
    let left = Dataset {
        frames: 2,
        bytes: before.bytes + shape().bytes() as u64,
        first: after.first.clone(),
        ..before.clone()
    };
    same(&after, &left, "abandoned or dropped, it leaves nothing");
    let changes = drain(&told).iter().map(|c| c.what).collect::<Vec<_>>();
    same(
        changes,
        vec![Updated],
        "abandoned or dropped, it tells nothing",
    );
    let reader = ok(store.read(burst.id()), "reading it");
    same(
        ok(reader.parts(), "its artifacts in parts"),
        vec![],
        "it leaves no parts",
    );
    same(
        ok(reader.artifacts(), "its artifacts"),
        vec![],
        "it leaves no artifact",
    );

    let mut kept = ok(burst.attach_parts(pyramid()), "beginning it once more");
    ok(kept.part(tiles()[0].0, tiles()[0].1), "writing a part");
    tick(clock);
    ok(kept.finish(b"<Image/>"), "finishing it");
    refuse(
        kept.part(tiles()[1].0, b"x"),
        "writing a part once finished",
    );
    refused(kept.finish(b"x"), BAD, "finishing it again");
    refused(kept.abandon(), BAD, "abandoning it once finished");
    same(kept.written(), 1, "the parts written, once finished");

    let mut open = ok(burst.attach_parts(named("open.dzi")), "beginning another");
    ok(open.part("open_files/0.jpeg", b"x"), "writing a part");
    let stopped = ok(burst.abandon("stopped"), "abandoning the dataset");
    same(
        stopped.artifacts,
        1,
        "abandoning the dataset abandons its artifacts in parts",
    );
    refused(
        open.part("open_files/1.jpeg", b"x"),
        BAD,
        "a part once its dataset ended",
    );
    refused(open.finish(b"x"), BAD, "finishing once its dataset ended");
    let late = burst.attach_parts(named("late.dzi"));
    refused(
        late.map(drop),
        BAD,
        "an artifact in parts on a dataset ended",
    );
    drop(open);
    let reader = ok(store.read(stopped.id), "reading it");
    let names = ok(reader.parts(), "its artifacts in parts").into_iter();
    let names: Vec<_> = names.map(|p| p.artifact.name).collect();
    same(
        names,
        vec!["mosaic.dzi".to_string()],
        "what its dataset's end abandoned",
    );

    let mut other = begin(store, project, Burst);
    write(&mut *other, 1, Place::burst(0));
    let mut left = ok(
        other.attach_parts(pyramid()),
        "beginning an artifact in parts",
    );
    ok(left.part(tiles()[0].0, tiles()[0].1), "writing a part");
    let id = other.id();
    drop(other);
    let dropped = ok(store.get(id), "getting a dataset whose writer dropped");
    same(
        dropped.artifacts,
        0,
        "dropping a writer abandons its artifacts in parts",
    );
    refused(
        left.part(tiles()[1].0, b"x"),
        BAD,
        "a part once its dataset's writer dropped",
    );
    refused(
        left.finish(b"x"),
        BAD,
        "finishing once its dataset's writer dropped",
    );
}

const BAD: ErrorKind = ErrorKind::InvalidArgument;
const NOT_FOUND: ErrorKind = ErrorKind::NotFound;

/// Asserts that `got` is `want`, saying `why` if it isn't.
#[track_caller]
fn same<T: PartialEq + Debug>(got: T, want: T, why: &str) {
    assert!(got == want, "{why}: got {got:?}, not {want:?}");
}

/// `result`'s value, or a panic saying that `what` failed.
#[track_caller]
fn ok<T>(result: Result<T>, what: &str) -> T {
    match result {
        Ok(value) => value,
        Err(e) => panic!("{what} should work, but: {e}"),
    }
}

/// Asserts that `result`, of `what`, was refused as `kind`.
#[track_caller]
fn refused<T>(result: Result<T>, kind: ErrorKind, what: &str) {
    let kind_name = kind.name();
    match result {
        Err(e) if e.kind() == kind => {}
        Err(e) => panic!("{what} should be refused as {kind_name}, not: {e}"),
        Ok(_) => panic!("{what} should be refused as {kind_name}, but it worked"),
    }
}

/// The suite's camera.
fn camera() -> Id<Device> {
    let id = "0193f7a0-0000-7000-8000-000000000001";
    id.parse().expect("an ID")
}

/// The clock's time, a second on.
fn tick(clock: &ManualClock) -> UtcTime {
    clock.advance(Duration::from_secs(1));
    clock.utc()
}

/// The ID of project `name`.
fn project(store: &dyn Store, name: &str) -> Id<Project> {
    ok(store.ensure_project(name), "making a project").id
}

/// A dataset of `kind`, named for it, of the suite's shape.
fn spec(kind: DatasetKind) -> DatasetSpec {
    DatasetSpec::new(kind.name(), kind).with_shape(shape())
}

/// [`spec`]`(kind)`, changed by `change`.
fn with(kind: DatasetKind, change: impl FnOnce(&mut DatasetSpec)) -> DatasetSpec {
    let mut spec = spec(kind);
    change(&mut spec);
    spec
}

/// A table named `name`.
fn table(name: &str) -> NewArtifact {
    NewArtifact::new(name, ArtifactKind::Table, "text/csv")
}

/// A deep-zoom pyramid named `name`, whose parts are its tiles.
fn named(name: &str) -> NewArtifact {
    NewArtifact::new(name, ArtifactKind::Pyramid, "application/xml")
}

/// The suite's pyramid, `mosaic.dzi`.
fn pyramid() -> NewArtifact {
    let mut pyramid = named("mosaic.dzi");
    pyramid.summary = "The scan, stitched".into();
    pyramid
}

/// The suite's pyramid's tiles: their names, in the order written, and their bytes.
fn tiles() -> [(&'static str, &'static [u8]); 3] {
    [
        ("mosaic_files/1/0_0.jpeg", b"tile 1"),
        ("mosaic_files/0/0_0.jpeg", b"top"),
        ("mosaic_files/1/1_0.jpeg", b"tile two"),
    ]
}

/// Begins a dataset of `kind` in `project`.
fn begin(store: &dyn Store, project: Id<Project>, kind: DatasetKind) -> Box<dyn DatasetWriter> {
    ok(store.begin(project, spec(kind)), "beginning a dataset")
}

/// Writes frame `seed` at `place`.
fn put(writer: &mut dyn DatasetWriter, seed: u32, place: Place) -> Result<u64> {
    writer.write(&frame(shape(), seed), record(place))
}

/// Writes frame `seed` at `place`, which must work.
fn write(writer: &mut dyn DatasetWriter, seed: u32, place: Place) -> u64 {
    ok(put(writer, seed, place), "writing a frame")
}

/// At most `limit` datasets, of every kind in every project, skipping `offset`.
fn query(offset: u64, limit: u32) -> Query {
    let mut query = Query::default();
    (query.offset, query.limit) = (offset, limit);
    query
}

/// The page that `query` asks for.
fn list(store: &dyn Store, query: Query) -> Page {
    ok(store.list(&query), "listing datasets")
}

/// The IDs of `page`'s datasets.
fn ids(page: &Page) -> Vec<Id<Dataset>> {
    page.datasets.iter().map(|d| d.id).collect()
}

/// The changes told so far.
fn drain(told: &Receiver<Change>) -> Vec<Change> {
    told.try_iter().collect()
}
