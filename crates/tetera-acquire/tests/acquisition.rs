//! The acquisition on the fake camera, on a manual clock: preview sessions at their own
//! sizes and rates, a client that stops reading, a new rate, the defaults, the stream turned
//! off and on, the capture buffer, recipes that won't do, their makers told of the frames
//! that fail with them, and a lossless reader that falls behind.

mod common;

use common::{Kept, Rig, SAFETY, engine, keep, ms, preview_recipe, recipe_of, says};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak, mpsc};
use std::time::Duration;
use tetera_acquire::protocol::Shown;
use tetera_acquire::{
    Acquisition, Captured, Link, Preview, PreviewParams, PreviewRecipe, Session, Shape,
};
use tetera_compute::Compute;
use tetera_core::{Cancel, Clock, Error, ErrorKind, ManualClock, MonoTime, Rect, Result};
use tetera_ext_api::{About, Registrar, extension};
use tetera_hal::camera::{Camera, CameraEvent, DropReason};
use tetera_hal::fake::camera::{CameraFault, FakeCamera};
use tetera_node_api::{
    Channels, Context, Descriptor, Encoded, Encoding, Node, PortSpec, PortType, Recipe, SampleType,
    Step, Value, Version,
};
use tetera_pipeline::Engine;

/// The fake camera's frames, 37 ms apart: a time no session's rate shares.
const EXPOSURE: u64 = 37;

/// A frame every 37 ms.
fn rig() -> Rig {
    Rig::new(1_000.0, Some(EXPOSURE))
}

/// A preview of a `width` × `height` viewport, at most `rate` a second.
fn params(width: u32, height: u32, rate: f64) -> PreviewParams {
    PreviewParams {
        width,
        height,
        max_rate: rate,
        ..PreviewParams::default()
    }
}

/// The previews kept, without their times.
fn previews(kept: &Kept) -> Vec<Preview> {
    kept.lock()
        .unwrap()
        .iter()
        .map(|(_, p)| p.clone())
        .collect()
}

/// The frames the camera dropped, by the events on `events`.
fn dropped(events: &mpsc::Receiver<CameraEvent>) -> Vec<DropReason> {
    (events.try_iter())
        .filter_map(|e| match e {
            CameraEvent::Dropped { reason, .. } => Some(reason),
            _ => None,
        })
        .collect()
}

#[test]
fn three_clients_at_their_own_sizes_each_get_previews_at_their_own_rates() {
    let rig = rig();
    let events = rig.camera.subscribe();
    let clients = [
        (
            PreviewParams {
                quality: 70,
                ..params(640, 480, 20.0)
            },
            40,
            "640x480 bin 1 q70 of 640x480",
            20.0,
        ),
        (
            params(320, 240, 10.0),
            20,
            "320x240 bin 2 q80 of 640x480",
            10.0,
        ),
        (params(100, 100, 4.0), 8, "100x75 bin 4 q80 of 640x480", 4.0),
    ];
    let mut sessions = Vec::new();
    for (params, ..) in &clients {
        let (kept, deliver) = keep(&rig.clock);
        let session = rig.acquisition.preview(params.clone(), deliver).unwrap();
        sessions.push((session, kept));
    }
    let running: Vec<&Session> = sessions.iter().map(|(s, _)| s).collect();
    rig.run_to(ms(2_000), &running);

    // Every frame came, and none was dropped: no session held one up.
    assert_eq!(rig.acquisition.bus().published(), 54, "a frame each 37 ms");
    assert_eq!(dropped(&events), []);
    for ((session, kept), (_, count, made, rate)) in sessions.iter().zip(clients) {
        let previews = kept.lock().unwrap().clone();
        // The first frame at 37 ms, then one each period: 50, 100 and 250 ms.
        assert_eq!(previews.len(), count, "{made}");
        let mut last = None;
        for (taken, p) in &previews {
            assert_eq!(says(&p.jpeg), made);
            assert!(!p.lowered);
            assert_eq!(p.meta.dropped_before, 0);
            // The newest frame there: none newer had ended, more than a frame's time ago.
            let age = taken.saturating_since(p.meta.exposure_end);
            assert!(
                age <= Duration::from_millis(EXPOSURE),
                "{made}: {age:?} old"
            );
            assert!(last < Some(p.meta.seq), "{made}: each frame after the last");
            last = Some(p.meta.seq);
            assert_eq!(
                p.times.total, 0.0,
                "no time passes on the clock while it works"
            );
        }
        let stats = session.stats();
        assert_eq!(
            (stats.previews, stats.failed, stats.planned),
            (count as u64, 0, 1)
        );
        assert!(!stats.on_gpu);
        assert!(
            (stats.rate - rate).abs() < 1e-9,
            "{made}: {} a second",
            stats.rate
        );
        assert!(
            stats.replaced > 0,
            "{made}: frames came while it kept to its rate"
        );
    }
    let (session, kept) = &sessions[2];
    let p = &previews(kept)[0];
    assert_eq!((p.width, p.height, p.quality), (100, 75, 80));
    assert_eq!(
        p.shown,
        Shown {
            frame: (640, 480),
            region: Rect::new(0, 0, 640, 480)
        }
    );
    assert_eq!(session.params(), params(100, 100, 4.0));
    assert!(session.last_error().is_none());
    assert_eq!(p.nodes.len(), 1, "each node timed");
    for (session, _) in sessions {
        session.stop();
    }
}

#[test]
fn a_client_that_stops_reading_holds_up_no_other() {
    let rig = rig();
    let events = rig.camera.subscribe();
    let (kept, deliver) = keep(&rig.clock);
    let quick = rig
        .acquisition
        .preview(params(640, 480, 20.0), deliver)
        .unwrap();
    // The stuck client takes its first preview, and no more until it is let go.
    let delivered = Arc::new(AtomicUsize::new(0));
    let (stuck_tx, stuck_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let stuck = {
        let delivered = delivered.clone();
        rig.acquisition.preview(PreviewParams::default(), move |_| {
            if delivered.fetch_add(1, Ordering::SeqCst) == 0 {
                stuck_tx.send(()).unwrap();
                let _ = release_rx.recv();
            }
        })
    }
    .unwrap();
    // Bound after the session, so a test that fails lets the stuck client go before it drops
    // the session, which waits for its thread.
    let release_tx = release_tx;
    rig.run_to(ms(EXPOSURE - 1), &[&quick, &stuck]);
    rig.clock.advance(Duration::from_millis(1));
    stuck_rx
        .recv_timeout(SAFETY)
        .expect("the stuck client's first preview");
    rig.run_to(ms(2_000), &[&quick]);

    assert_eq!(
        kept.lock().unwrap().len(),
        40,
        "the quick client kept to its rate"
    );
    assert_eq!(rig.acquisition.bus().published(), 54);
    assert_eq!(
        dropped(&events),
        [],
        "the stuck client held none of the camera's buffers"
    );
    assert_eq!(delivered.load(Ordering::SeqCst), 1);
    assert_eq!(
        stuck.stats().replaced,
        52,
        "each frame after the first two replaced one"
    );

    // Let go, it shows the newest frame, and goes on.
    release_tx.send(()).unwrap();
    rig.settle(&[&quick, &stuck], 0);
    assert_eq!(delivered.load(Ordering::SeqCst), 2);
    assert_eq!(stuck.stats().previews, 2);
    stuck.stop();
    quick.stop();
}

#[test]
fn a_new_rate_holds_at_once_not_after_the_old_rates_wait() {
    let rig = rig();
    let (tx, rx) = mpsc::channel();
    let clock = rig.clock.clone();
    let session = rig
        .acquisition
        .preview(params(640, 480, 1.0), move |p: Preview| {
            let _ = tx.send((clock.now(), p.meta.exposure_start.mono));
        })
        .unwrap();
    // The first frame, done at 37 ms, makes a preview. At 1 a second, the next would wait
    // until 1,037 ms, while frames come every 37 ms.
    rig.run_to(ms(100), &[&session]);
    assert_eq!(rx.try_iter().collect::<Vec<_>>(), [(ms(37), ms(0))]);
    // At 20 a second, the wait since the first is over: the newest frame, at once, with the
    // clock where it is.
    session.set_params(params(640, 480, 20.0)).unwrap();
    let got = rx.recv_timeout(SAFETY).expect("a preview at the new rate");
    assert_eq!(got, (ms(100), ms(37)), "the frame done at 74 ms");
    // Then one each 50 ms.
    rig.run_to(ms(300), &[&session]);
    let at: Vec<MonoTime> = rx.try_iter().map(|(t, _)| t).collect();
    assert_eq!(at, [ms(150), ms(200), ms(250), ms(300)]);
    assert_eq!(session.stats().previews, 6);
}

#[test]
fn the_default_preview_of_the_default_camera_shows_each_frame_whole() {
    let rig = Rig::new(30.0, None);
    let (kept, deliver) = keep(&rig.clock);
    let session = rig
        .acquisition
        .preview(PreviewParams::default(), deliver)
        .unwrap();
    rig.run_to(ms(1_000), &[&session]);
    let previews = previews(&kept);
    assert_eq!(
        previews.len(),
        30,
        "a frame each 33 ms, each shown at up to 60 a second"
    );
    assert_eq!(rig.acquisition.bus().published(), 30);
    for p in &previews {
        assert_eq!(
            (p.width, p.height, p.quality, p.lowered),
            (640, 480, 80, false)
        );
        assert_eq!(says(&p.jpeg), "640x480 bin 1 q80 of 640x480");
        assert_eq!(p.shown.region, Rect::new(0, 0, 640, 480));
    }
    let stats = session.stats();
    assert!((stats.rate - 30.0).abs() < 1.5, "{} a second", stats.rate);
    assert_eq!((stats.failed, stats.planned, stats.replaced), (0, 1, 0));
}

#[test]
fn the_stream_turns_off_and_on_and_a_camera_that_wont_start_is_tried_again() {
    let rig = rig();
    let (kept, deliver) = keep(&rig.clock);
    let session = rig
        .acquisition
        .preview(PreviewParams::default(), deliver)
        .unwrap();
    rig.run_to(ms(100), &[&session]);
    assert_eq!(kept.lock().unwrap().len(), 2, "at 37 and 74 ms");

    rig.acquisition.stop_stream().unwrap();
    assert!(!rig.acquisition.is_streaming());
    assert!(
        rig.acquisition.bus().newest().is_none(),
        "the bus forgot its frame"
    );
    // A wait for a frame ends at its timeout while the stream is off.
    let frames = rig.acquisition.frames().unwrap();
    let waited = std::thread::scope(|s| {
        let wait =
            s.spawn(|| frames.latest(MonoTime::ZERO, Duration::from_millis(50), &Cancel::new()));
        rig.run_with(ms(149), &[&session], 1);
        rig.clock.advance(Duration::from_millis(1));
        wait.join().unwrap()
    });
    assert_eq!(waited.unwrap_err().kind(), ErrorKind::Timeout);
    rig.run_to(ms(500), &[&session]);
    assert_eq!(kept.lock().unwrap().len(), 2, "nothing while it was off");

    rig.acquisition.start_stream().unwrap();
    rig.acquisition.start_stream().unwrap();
    assert!(rig.acquisition.is_streaming(), "on, once");
    rig.run_to(ms(600), &[&session]);
    assert_eq!(kept.lock().unwrap().len(), 4, "at 537 and 574 ms");
    session.stop();

    // Without a camera, nothing streams.
    let clock: Arc<dyn Clock> = Arc::new(ManualClock::default());
    let none = Acquisition::start(None, engine(None), clock).unwrap();
    assert!(none.frames().is_none() && none.camera().is_none() && !none.is_streaming());
    let cancel = Cancel::new();
    for e in [
        none.start_stream().unwrap_err(),
        none.stop_stream().unwrap_err(),
        none.capture_to_memory(1, Duration::ZERO, &cancel)
            .unwrap_err(),
    ] {
        assert_eq!(e.kind(), ErrorKind::NotFound, "{e}");
    }

    // A camera that won't start doesn't stop the acquisition starting, and starts later.
    let clock = ManualClock::default();
    let time: Arc<dyn Clock> = Arc::new(clock.clone());
    let camera = Arc::new(FakeCamera::new(time.clone(), 1_000.0));
    camera.inject(CameraFault::Disconnect);
    let acquisition = Acquisition::start(Some(camera.clone()), engine(None), time).unwrap();
    assert!(!acquisition.is_streaming());
    let why = acquisition.stream_error().expect("why it didn't start");
    assert!(why.contains("disconnected"), "{why}");
    assert!(acquisition.start_stream().is_err(), "still gone");
    camera.inject(CameraFault::Reconnect);
    acquisition.start_stream().unwrap();
    assert!(acquisition.is_streaming() && acquisition.stream_error().is_none());
    drop(acquisition);
    assert!(!camera.is_streaming(), "dropped, it turns the stream off");
}

#[test]
fn a_capture_is_the_first_frame_from_now_or_a_snap_and_leaves_memory_once_saved() {
    let rig = rig();
    let acquisition = &rig.acquisition;
    rig.run_to(ms(50), &[]);
    let cancel = Cancel::new();
    let told = acquisition.subscribe_captures();
    let capture = |at: u64| {
        std::thread::scope(|s| {
            let capture = s.spawn(|| acquisition.capture_to_memory(2, SAFETY, &cancel));
            rig.run_with(ms(at - 1), &[], 1);
            rig.clock.advance(Duration::from_millis(1));
            capture.join().unwrap()
        })
    };
    // Streaming: the first frame exposed from 50 ms, from 74 ms to 111.
    assert_eq!(capture(111).unwrap(), 1);
    let (_, first) = acquisition.captures().get(Some(1)).unwrap();
    assert_eq!(first.meta().exposure_start.mono, ms(74));
    // Off: a snap, exposed from 111 ms to 148.
    rig.settle(&[], 0);
    acquisition.stop_stream().unwrap();
    assert_eq!(capture(148).unwrap(), 2);
    let (_, snapped) = acquisition.captures().get(None).unwrap();
    assert_eq!(snapped.meta().exposure_start.mono, ms(111));
    assert_eq!(acquisition.captures().ids(), [1, 2]);

    // A cancelled capture ends at once, streaming or not.
    let cancelled = Cancel::new();
    cancelled.cancel();
    let e = acquisition
        .capture_to_memory(2, SAFETY, &cancelled)
        .unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Cancelled);
    acquisition.start_stream().unwrap();
    let e = acquisition
        .capture_to_memory(2, SAFETY, &cancelled)
        .unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Cancelled);
    // Each capture taken was told, and neither that failed.
    let captured: Vec<_> = told.try_iter().collect();
    assert_eq!(captured, [Captured { id: 1 }, Captured { id: 2 }]);

    // A save that fails loses nothing; one that succeeds takes the capture out.
    let failed = acquisition.save_from_memory(Some(1), |_, _| -> Result<()> {
        Err(Error::hardware("the disk is full"))
    });
    assert_eq!(failed.unwrap_err().kind(), ErrorKind::Hardware);
    assert_eq!(acquisition.captures().ids(), [1, 2]);
    let saved = acquisition.save_from_memory(Some(1), |id, f| Ok((id, f.meta().seq)));
    assert_eq!(saved.unwrap(), (1, first.meta().seq));
    let saved = acquisition.save_from_memory(None, |id, _| Ok(id));
    assert_eq!(saved.unwrap(), 2, "the latest");
    let e = acquisition
        .save_from_memory(None, |_, _| Ok(()))
        .unwrap_err();
    assert_eq!(e.kind(), ErrorKind::NotFound);
}

#[test]
fn a_session_says_why_its_frames_fail_tries_a_shape_once_and_recovers() {
    let rig = Rig::bare(engine(None), 1_000.0, Some(EXPOSURE));
    let (kept, deliver) = keep(&rig.clock);
    let session = rig
        .acquisition
        .preview(PreviewParams::default(), deliver)
        .unwrap();
    let why = || session.last_error().unwrap_or_default();
    // No recipe yet.
    rig.run_to(ms(111), &[&session]);
    assert_eq!((session.stats().failed, session.stats().previews), (3, 0));
    assert!(why().contains("no preview recipe is set"), "{}", why());
    assert!(!rig.acquisition.has_preview_recipe());

    // One that can't be made is asked for once for each shape.
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = calls.clone();
    rig.acquisition
        .set_preview_recipe(move |_: &Shape| -> Result<Recipe> {
            counted.fetch_add(1, Ordering::SeqCst);
            Err(Error::invalid_argument("there is no such recipe"))
        });
    rig.run_to(ms(222), &[&session]);
    assert_eq!(
        (session.stats().failed, calls.load(Ordering::SeqCst)),
        (6, 1)
    );
    assert!(why().contains("there is no such recipe"), "{}", why());
    session.set_params(params(320, 240, 60.0)).unwrap();
    rig.run_to(ms(259), &[&session]);
    assert_eq!(
        calls.load(Ordering::SeqCst),
        2,
        "asked again for the new shape"
    );

    // Each of these is refused, and says why.
    type Maker = fn(&Shape) -> Result<Recipe>;
    let cases: [(Maker, &str); 3] = [
        (
            |s| recipe_of("test.grey.jpeg", grey(), s, 1),
            "but the camera's region is a raw mosaic",
        ),
        (
            |s| recipe_of("test.jpeg", PortType::Raw, s, 2),
            "gives one JPEG",
        ),
        (
            |s| recipe_of("test.nothing", PortType::Raw, s, 1),
            "test.nothing",
        ),
    ];
    let mut at = 259;
    for (maker, said) in cases {
        let failed = session.stats().failed;
        rig.acquisition.set_preview_recipe(maker);
        at += EXPOSURE;
        rig.run_to(ms(at), &[&session]);
        assert_eq!(session.stats().failed, failed + 1, "{said}");
        assert!(why().contains(said), "{said}: {}", why());
    }
    assert!(kept.lock().unwrap().is_empty());

    // A recipe that will do: the previews come.
    rig.acquisition.set_preview_recipe(preview_recipe);
    rig.run_to(ms(at + EXPOSURE), &[&session]);
    assert_eq!(kept.lock().unwrap().len(), 1);
    assert_eq!(session.stats().planned, 1);
}

/// A grey image's type, of 16-bit samples.
fn grey() -> PortType {
    PortType::image(Channels::One, SampleType::U16)
}

#[test]
fn a_session_plans_again_only_when_its_shape_or_its_recipe_changes() {
    let rig = rig();
    let (kept, deliver) = keep(&rig.clock);
    let session = rig
        .acquisition
        .preview(params(640, 480, 60.0), deliver)
        .unwrap();
    let mut at = 0;
    let mut next = |session: &Session| {
        at += EXPOSURE;
        rig.run_to(ms(at), &[session]);
        let last = kept.lock().unwrap().last().unwrap().1.clone();
        (last, session.stats().planned)
    };
    let (p, planned) = next(&session);
    assert_eq!(
        (says(&p.jpeg), planned),
        ("640x480 bin 1 q80 of 640x480".into(), 1)
    );
    session.set_params(params(640, 480, 60.0)).unwrap();
    assert_eq!(next(&session).1, 1, "the same shape");

    session.set_params(params(320, 240, 60.0)).unwrap();
    let (p, planned) = next(&session);
    assert_eq!(
        (says(&p.jpeg), planned),
        ("320x240 bin 2 q80 of 640x480".into(), 2)
    );

    let slow = Link {
        quality: Some(40),
        scale: 0.5,
    };
    session.set_link(slow).unwrap();
    assert_eq!(session.link(), slow);
    let (p, planned) = next(&session);
    assert_eq!(
        (says(&p.jpeg), planned),
        ("160x120 bin 4 q40 of 640x480".into(), 3)
    );
    assert!(p.lowered && p.quality == 40);
    assert!(
        session
            .set_link(Link {
                quality: None,
                scale: 0.0
            })
            .is_err()
    );

    rig.acquisition.set_preview_recipe(preview_recipe);
    assert_eq!(next(&session).1, 4, "a new recipe");

    // A region of the frame, and one partly beyond it: the part within.
    session.set_link(Link::default()).unwrap();
    let roi = Rect::new(100, 50, 320, 240);
    session
        .set_params(PreviewParams {
            roi: Some(roi),
            ..params(640, 480, 60.0)
        })
        .unwrap();
    let (p, planned) = next(&session);
    assert_eq!(
        (says(&p.jpeg), planned),
        ("320x240 bin 1 q80 of 320x240".into(), 5)
    );
    assert_eq!(p.shown.region, roi);
    session
        .set_params(PreviewParams {
            roi: Some(Rect::new(600, 400, 100, 100)),
            ..params(640, 480, 60.0)
        })
        .unwrap();
    let (p, _) = next(&session);
    assert_eq!(says(&p.jpeg), "40x80 bin 1 q80 of 40x80");
    assert_eq!(p.shown.region, Rect::new(600, 400, 40, 80));
    assert!(
        session.set_params(params(8, 8, 60.0)).is_err(),
        "refused, and kept"
    );
    assert_eq!(session.params().width, 640);
}

#[test]
fn a_lossless_reader_that_falls_behind_makes_the_camera_drop_frames_and_say_so() {
    let rig = rig();
    let events = rig.camera.subscribe();
    let lossless = rig.acquisition.bus().subscribe_lossless();
    rig.run_to(ms(EXPOSURE * 6), &[]);
    assert_eq!(lossless.len(), 4, "the camera's four buffers, held");
    assert_eq!(
        dropped(&events),
        [DropReason::NoBuffer, DropReason::NoBuffer]
    );
    let mut seqs = Vec::new();
    while let Some(frame) = lossless.try_recv() {
        seqs.push(frame.meta().seq);
    }
    assert!(seqs.windows(2).all(|w| w[0] < w[1]), "in order: {seqs:?}");
    rig.run_to(ms(EXPOSURE * 7), &[]);
    let next = lossless.recv(Duration::ZERO, &Cancel::new()).unwrap();
    assert_eq!(
        next.meta().dropped_before,
        2,
        "and the next frame says what was lost"
    );
    assert_eq!((lossless.most(), rig.acquisition.bus().published()), (4, 5));
}

/// What the test's nodes `test.encodes`, `test.fails` and `test.holds` do as they run.
#[derive(Clone, Copy)]
enum Does {
    /// Gives a "JPEG".
    Encodes,
    /// Fails.
    Fails,
    /// Says it has begun, then holds its run until it is cancelled.
    Holds,
}

/// One of the test's nodes, of the region's raw mosaic to a JPEG, and what it says as a run
/// it holds begins.
struct Doer {
    descriptor: Descriptor,
    does: Does,
    begun: mpsc::Sender<()>,
}

impl Node for Doer {
    fn descriptor(&self) -> &Descriptor {
        &self.descriptor
    }

    fn prepare(&self, _: &serde_json::Value) -> Result<Box<dyn Step>> {
        Ok(Box::new(Doing(self.does, self.begun.clone())))
    }
}

struct Doing(Does, mpsc::Sender<()>);

impl Step for Doing {
    fn run(&mut self, ctx: &Context<'_>, _: &[&Value]) -> Result<Vec<Value>> {
        match self.0 {
            Does::Encodes => Ok(vec![Encoded::new(Encoding::Jpeg, b"made".to_vec()).into()]),
            Does::Fails => Err(Error::internal("the test's node fails as it runs")),
            Does::Holds => {
                let _ = self.1.send(());
                while !ctx.cancelled() {
                    std::thread::yield_now();
                }
                Err(Error::cancelled("the test's node was cancelled"))
            }
        }
    }
}

/// An engine of the test's nodes that do as they are told, on the CPU, and what says each
/// time a run of `test.holds` begins.
fn doers() -> (Arc<Engine>, mpsc::Receiver<()>) {
    let (begun, begins) = mpsc::channel();
    let jpeg = PortType::Encoded {
        format: Encoding::Jpeg,
    };
    let nodes: Vec<Arc<dyn Node>> = [
        ("test.encodes", Does::Encodes),
        ("test.fails", Does::Fails),
        ("test.holds", Does::Holds),
    ]
    .into_iter()
    .map(|(id, does)| {
        let descriptor = Descriptor::new(id, Version::new(1, 0, 0), "Does as it is told.")
            .input(PortSpec::new(
                "region",
                PortType::Raw,
                "The frame's region.",
            ))
            .output(PortSpec::new("jpeg", jpeg, "A JPEG, of sorts."))
            .live();
        let begun = begun.clone();
        Arc::new(Doer {
            descriptor,
            does,
            begun,
        }) as Arc<dyn Node>
    })
    .collect();
    let mut registrar = Registrar::new();
    let about = About::new("test.doers", "The makers' tests", Version::new(1, 0, 0));
    let install = move |r: &mut Registrar| nodes.iter().try_for_each(|n| r.node(n.clone()));
    registrar
        .install(&extension::from_fn(about, install))
        .unwrap();
    let compute = Arc::new(Compute::cpu_only().unwrap());
    let engine = Engine::new(registrar.nodes().clone(), compute);
    (Arc::new(engine), begins)
}

/// What a test's makers were told, each failure as it says.
type Heard = Arc<Mutex<Vec<String>>>;

/// A maker of the recipe of the one node `node`, or of none it can make, which keeps what it
/// is told in `heard`; told, it sets its `then`, on the rig's acquisition, if there is one.
struct Maker {
    node: Option<&'static str>,
    heard: Heard,
    then: Option<(Weak<Rig>, &'static str)>,
}

impl Maker {
    /// One of `node`, or of none.
    fn of(node: Option<&'static str>, heard: &Heard) -> Maker {
        Maker {
            node,
            heard: heard.clone(),
            then: None,
        }
    }

    /// The same, which, told, sets a maker of `then` on `rig`'s acquisition.
    fn then(node: &'static str, heard: &Heard, rig: &Arc<Rig>, then: &'static str) -> Maker {
        Maker {
            then: Some((Arc::downgrade(rig), then)),
            ..Maker::of(Some(node), heard)
        }
    }
}

impl PreviewRecipe for Maker {
    fn recipe(&self, _: &Shape) -> Result<Recipe> {
        let node = (self.node).ok_or_else(|| Error::invalid_argument("there is no such recipe"))?;
        let json = serde_json::json!({
            "name": "the maker's",
            "inputs": { "region": PortType::Raw },
            "nodes": [{
                "id": "jpeg",
                "node": node,
                "parameters": {},
                "inputs": { "region": "region" },
            }],
            "outputs": { "jpeg": "jpeg.jpeg" },
        });
        Recipe::from_json(&json.to_string())
    }

    fn failed(&self, error: &Error) {
        self.heard.lock().unwrap().push(error.to_string());
        if let Some((rig, then)) = &self.then
            && let Some(rig) = rig.upgrade()
        {
            let next = Maker::of(Some(then), &self.heard);
            rig.acquisition.set_preview_recipe(next);
        }
    }
}

#[test]
fn a_recipes_maker_hears_of_each_frame_that_fails_with_its_recipe_and_may_set_another() {
    let (engine, _) = doers();
    let rig = Arc::new(Rig::bare(engine, 1_000.0, Some(EXPOSURE)));
    let (kept, deliver) = keep(&rig.clock);
    let session = rig
        .acquisition
        .preview(PreviewParams::default(), deliver)
        .unwrap();
    let heard = Heard::default();
    let told = || heard.lock().unwrap().clone();
    let why = || session.last_error().unwrap_or_default();

    // No maker, none told.
    rig.run_to(ms(EXPOSURE), &[&session]);
    assert_eq!(session.stats().failed, 1);
    assert!(why().contains("no preview recipe is set"), "{}", why());

    // A recipe that can't be made: its maker hears of each frame, as the session says.
    rig.acquisition.set_preview_recipe(Maker::of(None, &heard));
    rig.run_to(ms(EXPOSURE * 4), &[&session]);
    assert_eq!(session.stats().failed, 4);
    assert_eq!(
        told(),
        vec![why(); 3],
        "each frame, the shape's plan tried once"
    );
    assert!(why().contains("making the preview's recipe: there is no such recipe"));

    // One that won't plan, of a node not registered; one that fails as it runs.
    for (frame, node, said) in [
        (5, "test.nothing", "test.nothing"),
        (6, "test.fails", "the test's node fails as it runs"),
    ] {
        rig.acquisition
            .set_preview_recipe(Maker::of(Some(node), &heard));
        rig.run_to(ms(EXPOSURE * frame), &[&session]);
        let told = told();
        assert_eq!(told.last(), Some(&why()), "{node}");
        assert!(why().contains(said), "{node}: {}", why());
    }
    assert_eq!((told().len(), session.stats().failed), (5, 6));

    // One told sets another where it is told, and the previews come with it.
    rig.acquisition
        .set_preview_recipe(Maker::then("test.fails", &heard, &rig, "test.encodes"));
    rig.run_to(ms(EXPOSURE * 7), &[&session]);
    assert_eq!((told().len(), session.stats().failed), (6, 7));
    assert!(kept.lock().unwrap().is_empty());
    rig.run_to(ms(EXPOSURE * 8), &[&session]);
    assert_eq!(kept.lock().unwrap().len(), 1);
    assert_eq!(says(&kept.lock().unwrap()[0].1.jpeg), "made");
    assert_eq!((told().len(), session.stats().failed), (6, 7));
}

#[test]
fn a_recipes_maker_hears_nothing_of_a_run_its_sessions_stop_cancels() {
    let (engine, begins) = doers();
    let rig = Rig::bare(engine, 1_000.0, Some(EXPOSURE));
    let heard = Heard::default();
    rig.acquisition
        .set_preview_recipe(Maker::of(Some("test.holds"), &heard));
    let (_, deliver) = keep(&rig.clock);
    let session = rig
        .acquisition
        .preview(PreviewParams::default(), deliver)
        .unwrap();
    rig.settle(&[&session], 0);
    rig.clock.advance(Duration::from_millis(EXPOSURE));
    begins
        .recv_timeout(SAFETY)
        .expect("the first frame's run begun");
    session.stop();
    assert!(heard.lock().unwrap().is_empty(), "{heard:?}");
}
