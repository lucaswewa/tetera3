//! The MJPEG streams, `mjpeg_stream` and `lores_mjpeg_stream` (ADR-0023): each one preview
//! session, whoever watches it, its previews handed to every viewer as the parts of a
//! `multipart/x-mixed-replace` response.
//!
//! - **One session a stream.** The first viewer starts it, and it stops, off the async
//!   threads, once the last has gone. What a session that is let go makes late is never
//!   shown, as the previews of each session carry its generation: one that starts as another
//!   stops shows its own alone.
//! - **The newest wins.** Each preview replaces the one before for every viewer: a viewer
//!   slow to take them misses some, and never holds up the session or the others.
//! - **The first bytes at once:** a line's end, before the first boundary, which a reader
//!   skips; then the newest preview, if the stream has one; then each as it comes.
//! - **Turned off,** the stream's session stops and its newest preview is let go, and its
//!   viewers stay, sent nothing, until it is turned on again: a client sees a stream that
//!   waits, not one that ends, which the app would take for trouble with the service.
//! - **The server's shutdown** ends every viewer's response.

use crate::preview::StreamInfo;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::convert::Infallible;
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use teta_wot::http::ShutdownToken;
use teta_wot::http::axum::body::{Body, Bytes};
use teta_wot::http::axum::http::header;
use teta_wot::http::axum::response::{IntoResponse, Response};
use tetera_acquire::{Acquisition, Preview, PreviewParams, Session};
use tetera_api_core::error::Problem;
use tetera_core::{MonoTime, Result};
use tokio::sync::watch;

/// The boundary between the parts of an MJPEG stream, as teta-wot's own streams have it.
pub const BOUNDARY: &str = "frame";

/// The media type of the MJPEG streams, as their links in the Thing Description give it.
pub(crate) const MJPEG: &str = "multipart/x-mixed-replace";

/// The size `lores_mjpeg_stream`'s previews fit within: 320 × 240, as microscope's.
pub const LORES_SIZE: (u32, u32) = (320, 240);

/// The most previews a second each MJPEG stream makes: as many as the app draws.
pub const MJPEG_RATE: f64 = 30.0;

/// One of the two MJPEG streams, as `grab_jpeg` names them, in OpenFlexure's words.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum StreamName {
    /// `mjpeg_stream`: the preview within 1920 × 1280.
    #[default]
    Main,
    /// `lores_mjpeg_stream`: the preview within 320 × 240.
    Lores,
}

impl StreamName {
    /// Both, in order.
    pub const ALL: [StreamName; 2] = [StreamName::Main, StreamName::Lores];

    /// Its stream's name, as the stream's link ends.
    pub fn stream(self) -> &'static str {
        match self {
            StreamName::Main => "mjpeg_stream",
            StreamName::Lores => "lores_mjpeg_stream",
        }
    }

    /// What its session makes: the whole frame, within its size, at quality 80, at most
    /// [`MJPEG_RATE`] a second.
    pub fn params(self) -> PreviewParams {
        let (width, height) = match self {
            StreamName::Main => {
                let defaults = PreviewParams::default();
                (defaults.width, defaults.height)
            }
            StreamName::Lores => LORES_SIZE,
        };
        PreviewParams {
            width,
            height,
            max_rate: MJPEG_RATE,
            ..PreviewParams::default()
        }
    }

    /// Where its feed is among the Thing's.
    pub(crate) fn index(self) -> usize {
        match self {
            StreamName::Main => 0,
            StreamName::Lores => 1,
        }
    }
}

/// `mutex`, locked, whether or not a thread panicked while it held it.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Stops `session` off the async threads, or in this thread if there is no runtime here.
pub(crate) fn stop_soon(session: Session) {
    match tokio::runtime::Handle::try_current() {
        Ok(runtime) => drop(runtime.spawn_blocking(move || session.stop())),
        Err(_) => session.stop(),
    }
}

/// A preview as a part of an MJPEG stream: its boundary, its headers, its JPEG and a line's
/// end, made once and handed to every viewer.
#[derive(Debug, Clone)]
pub(crate) struct Part {
    /// When the frame's exposure began, on the acquisition's clock.
    pub(crate) exposure_start: MonoTime,
    bytes: Bytes,
    /// Where the JPEG is in `bytes`.
    jpeg: Range<usize>,
}

impl Part {
    /// The part showing `preview`.
    pub(crate) fn of(preview: &Preview) -> Part {
        let jpeg = preview.jpeg.bytes();
        let head = format!(
            "--{BOUNDARY}\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\n\r\n",
            jpeg.len()
        );
        let mut bytes = Vec::with_capacity(head.len() + jpeg.len() + 2);
        bytes.extend_from_slice(head.as_bytes());
        let start = bytes.len();
        bytes.extend_from_slice(jpeg);
        let end = bytes.len();
        bytes.extend_from_slice(b"\r\n");
        Part {
            exposure_start: preview.meta.exposure_start.mono,
            bytes: Bytes::from(bytes),
            jpeg: start..end,
        }
    }

    /// The whole part, as a viewer is sent it.
    pub(crate) fn bytes(&self) -> Bytes {
        self.bytes.clone()
    }

    /// The JPEG alone.
    pub(crate) fn jpeg(&self) -> Bytes {
        self.bytes.slice(self.jpeg.clone())
    }
}

/// What a stream's viewers are shown: the newest part its session made, if it is the
/// session of this generation.
#[derive(Debug, Clone, Default)]
pub(crate) struct Newest {
    /// The generation: one more each time a session is let go.
    pub(crate) generation: u64,
    /// The newest part, if the session has made one since it started, or since the stream
    /// was turned on.
    pub(crate) part: Option<Part>,
}

/// Shows `part` as the newest, if it is of the generation `generation`: a session let go
/// shows nothing more. Whether it was shown.
pub(crate) fn offer(newest: &watch::Sender<Newest>, generation: u64, part: Part) -> bool {
    newest.send_if_modified(|n| {
        let current = n.generation == generation;
        if current {
            n.part = Some(part);
        }
        current
    })
}

/// Lets the current session's previews go: none it makes from now on is shown, and its
/// newest is forgotten.
pub(crate) fn forget(newest: &watch::Sender<Newest>) {
    newest.send_modify(|n| {
        n.generation += 1;
        n.part = None;
    });
}

/// A stream's viewers, and its session while it has any and the stream is on.
#[derive(Default)]
struct State {
    viewers: usize,
    session: Option<Session>,
}

/// One MJPEG stream: its session, shared by its viewers.
pub(crate) struct Feed {
    name: StreamName,
    acquisition: Arc<Acquisition>,
    /// Whether the stream is on, as the Thing says: read before each part is handed on, so
    /// that once the stream is turned off, no viewer is handed another.
    on: watch::Receiver<bool>,
    state: Mutex<State>,
    newest: Arc<watch::Sender<Newest>>,
    /// Parts handed to viewers' responses, since the server started.
    sent: AtomicU64,
}

impl Feed {
    /// The stream `name`, of `acquisition`'s previews, on while `on` says so.
    pub(crate) fn new(
        name: StreamName,
        acquisition: Arc<Acquisition>,
        on: watch::Receiver<bool>,
    ) -> Arc<Feed> {
        Arc::new(Feed {
            name,
            acquisition,
            on,
            state: Mutex::default(),
            newest: Arc::new(watch::Sender::new(Newest::default())),
            sent: AtomicU64::new(0),
        })
    }

    /// A viewer of the stream: its session started, if it is the first and the stream is
    /// on. Starting one doesn't wait.
    pub(crate) fn join(self: &Arc<Self>) -> Result<Viewer> {
        let mut state = lock(&self.state);
        if state.session.is_none() && *self.on.borrow() {
            state.session = Some(self.start()?);
        }
        state.viewers += 1;
        Ok(Viewer {
            feed: self.clone(),
            newest: self.newest.subscribe(),
            fresh: true,
        })
    }

    /// A session for the stream's viewers, of the current generation.
    fn start(&self) -> Result<Session> {
        let generation = self.newest.borrow().generation;
        let newest = self.newest.clone();
        let deliver = move |preview: Preview| {
            offer(&newest, generation, Part::of(&preview));
        };
        self.acquisition.preview(self.name.params(), deliver)
    }

    /// A viewer has gone: once the last has, the session is let go, and stopped off the
    /// async threads.
    fn leave(&self) {
        let session = {
            let mut state = lock(&self.state);
            state.viewers = state.viewers.saturating_sub(1);
            if state.viewers > 0 {
                return;
            }
            forget(&self.newest);
            state.session.take()
        };
        if let Some(session) = session {
            stop_soon(session);
        }
    }

    /// Turns the stream's session on, for its viewers if it has any, or off, as the stream
    /// is turned on and off. Turned off, its session has stopped once this returns, and its
    /// newest preview is let go: it waits in this thread, so not on the async threads.
    pub(crate) fn turn(&self, on: bool) -> Result<()> {
        let mut state = lock(&self.state);
        if on {
            if state.viewers > 0 && state.session.is_none() {
                state.session = Some(self.start()?);
            }
            return Ok(());
        }
        forget(&self.newest);
        let session = state.session.take();
        drop(state);
        if let Some(session) = session {
            session.stop();
        }
        Ok(())
    }

    /// `part`'s bytes, for a viewer to be sent, if the stream is on, counted as sent: read
    /// with the stream's state held, so that none is handed on once it is turned off.
    fn hand(&self, part: &Part) -> Option<Bytes> {
        let on = self.on.borrow();
        if !*on {
            return None;
        }
        self.sent.fetch_add(1, Ordering::Relaxed);
        Some(part.bytes())
    }

    /// The stream, as `streams` shows it: none while no one watches.
    pub(crate) fn info(&self) -> Option<StreamInfo> {
        let state = lock(&self.state);
        if state.viewers == 0 {
            return None;
        }
        let session = state.session.as_ref();
        Some(StreamInfo {
            name: self.name.stream().to_owned(),
            id: None,
            viewers: state.viewers,
            params: self.name.params(),
            running: session.is_some(),
            waiting: session.is_some_and(Session::is_waiting),
            stats: session.map(Session::stats).unwrap_or_default(),
            sent: self.sent.load(Ordering::Relaxed),
            dropped: 0,
            in_flight: 0,
            link_step: 0,
            latency: None,
        })
    }
}

/// A viewer of a stream: the parts it is to be shown. Dropped, it leaves the stream.
pub(crate) struct Viewer {
    feed: Arc<Feed>,
    newest: watch::Receiver<Newest>,
    /// Whether it has yet to look at the newest part there was when it came.
    fresh: bool,
}

impl Viewer {
    /// The next part to show it: the newest there is, if it hasn't been shown it, else the
    /// next to come. None once the stream has gone.
    pub(crate) async fn next(&mut self) -> Option<Part> {
        loop {
            if !std::mem::take(&mut self.fresh) && self.newest.changed().await.is_err() {
                return None;
            }
            if let Some(part) = self.newest.borrow_and_update().part.clone() {
                return Some(part);
            }
        }
    }
}

impl Drop for Viewer {
    fn drop(&mut self) {
        self.feed.leave();
    }
}

/// The content type of the MJPEG streams' responses, with their boundary.
pub(crate) fn content_type() -> String {
    format!("{MJPEG}; boundary={BOUNDARY}")
}

/// `feed`'s stream, for one viewer, as `multipart/x-mixed-replace`: a line's end at once,
/// then its parts as they come, until the viewer goes or the server shuts down. Refused,
/// as a problem, if its session can't start.
pub(crate) fn respond(feed: &Arc<Feed>, shutdown: ShutdownToken) -> Response {
    let viewer = match feed.join() {
        Ok(viewer) => viewer,
        Err(e) => return Problem(e).into_response(),
    };
    let preamble =
        futures_util::stream::once(async { Ok::<_, Infallible>(Bytes::from_static(b"\r\n")) });
    let parts =
        futures_util::stream::unfold((viewer, shutdown), |(mut viewer, shutdown)| async move {
            loop {
                let part = tokio::select! {
                    biased;
                    () = shutdown.cancelled() => return None,
                    part = viewer.next() => part?,
                };
                if let Some(bytes) = viewer.feed.hand(&part) {
                    return Some((Ok(bytes), (viewer, shutdown)));
                }
            }
        });
    let body = Body::from_stream(futures_util::StreamExt::chain(preamble, parts));
    let headers = [
        (header::CONTENT_TYPE, content_type()),
        (header::CACHE_CONTROL, "no-store".to_owned()),
    ];
    (headers, body).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A part of a frame exposed from `at` ms, with a JPEG of `jpeg`.
    fn part(at: u64, jpeg: &[u8]) -> Part {
        let head = format!("--{BOUNDARY}\r\n\r\n");
        let mut bytes = head.clone().into_bytes();
        bytes.extend_from_slice(jpeg);
        Part {
            exposure_start: MonoTime::from_duration(std::time::Duration::from_millis(at)),
            bytes: Bytes::from(bytes),
            jpeg: head.len()..head.len() + jpeg.len(),
        }
    }

    /// An acquisition with no camera, for a feed's own state alone: its sessions wait for
    /// frames that never come.
    fn acquisition() -> Arc<Acquisition> {
        let nodes = tetera_ext_api::Registrar::new().nodes().clone();
        let compute = Arc::new(tetera_compute::Compute::cpu_only().unwrap());
        let engine = Arc::new(tetera_pipeline::Engine::new(nodes, compute));
        let clock: Arc<dyn tetera_core::Clock> = Arc::new(tetera_core::ManualClock::default());
        Arc::new(Acquisition::start(None, engine, clock).unwrap())
    }

    /// When the frame of the part `viewer` is shown began its exposure, in ms.
    fn shown(viewer: &mut watch::Receiver<Newest>) -> Option<u128> {
        let newest = viewer.borrow_and_update();
        (newest.part.as_ref()).map(|p| p.exposure_start.as_duration().as_millis())
    }

    #[test]
    fn the_two_streams_fit_their_sizes_at_the_apps_rate() {
        let main = StreamName::Main.params();
        assert_eq!((main.width, main.height, main.quality), (1_920, 1_280, 80));
        let lores = StreamName::Lores.params();
        assert_eq!((lores.width, lores.height), LORES_SIZE);
        for params in [main, lores] {
            assert_eq!((params.roi, params.max_rate), (None, MJPEG_RATE));
            params.check().unwrap();
        }
        assert_eq!(StreamName::Main.stream(), "mjpeg_stream");
        assert_eq!(StreamName::Lores.stream(), "lores_mjpeg_stream");
        let named: Vec<_> = StreamName::ALL.iter().map(|n| n.index()).collect();
        assert_eq!(named, [0, 1]);
        assert_eq!(StreamName::default(), StreamName::Main);
        let read: StreamName = serde_json::from_str("\"lores\"").unwrap();
        assert_eq!(read, StreamName::Lores);
        assert_eq!(content_type(), "multipart/x-mixed-replace; boundary=frame");
    }

    #[test]
    fn a_part_is_its_boundary_its_headers_its_jpeg_and_a_lines_end() {
        let jpeg = [0xFF, 0xD8, 1, 2, 3, 0xFF, 0xD9];
        let head = format!(
            "--frame\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\n\r\n",
            jpeg.len()
        );
        let mut whole = head.clone().into_bytes();
        whole.extend_from_slice(&jpeg);
        whole.extend_from_slice(b"\r\n");
        let made = {
            let mut bytes = head.into_bytes();
            let start = bytes.len();
            bytes.extend_from_slice(&jpeg);
            let end = bytes.len();
            bytes.extend_from_slice(b"\r\n");
            Part {
                exposure_start: MonoTime::ZERO,
                bytes: Bytes::from(bytes),
                jpeg: start..end,
            }
        };
        assert_eq!(&made.bytes()[..], &whole[..]);
        assert_eq!(&made.jpeg()[..], &jpeg[..]);
    }

    #[test]
    fn a_stream_has_one_session_while_anyone_watches_and_none_while_it_is_off() {
        let (on, watching) = watch::channel(true);
        let feed = Feed::new(StreamName::Lores, acquisition(), watching);
        assert!(feed.info().is_none(), "no one watches");
        let first = feed.join().unwrap();
        let second = feed.join().unwrap();
        let info = feed.info().unwrap();
        assert_eq!(info.name, "lores_mjpeg_stream");
        assert_eq!(
            (info.viewers, info.running, info.params),
            (2, true, StreamName::Lores.params())
        );
        drop(first);
        assert!(feed.info().unwrap().running, "one still watches");
        drop(second);
        assert!(feed.info().is_none());
        assert!(lock(&feed.state).session.is_none(), "let go with the last");
        // Off, a viewer starts none; turned on, one starts for it; off, it stops.
        on.send_replace(false);
        let viewer = feed.join().unwrap();
        assert!(!feed.info().unwrap().running);
        on.send_replace(true);
        feed.turn(true).unwrap();
        assert!(feed.info().unwrap().running);
        feed.turn(false).unwrap();
        assert!(!feed.info().unwrap().running);
        drop(viewer);
        assert!(feed.info().is_none());
    }

    #[test]
    fn once_the_stream_is_off_no_part_is_handed_on() {
        let (on, watching) = watch::channel(true);
        let feed = Feed::new(StreamName::Main, acquisition(), watching);
        let shown = part(1, b"one");
        assert_eq!(feed.hand(&shown).as_deref(), Some(&shown.bytes()[..]));
        on.send_replace(false);
        assert_eq!(feed.hand(&shown), None);
        assert_eq!(feed.sent.load(Ordering::Relaxed), 1, "counted once");
    }

    #[test]
    fn a_session_let_go_shows_nothing_more_and_its_successor_shows_its_own() {
        let newest = watch::Sender::new(Newest::default());
        let mut viewer = newest.subscribe();
        assert!(offer(&newest, 0, part(1, b"one")));
        assert!(viewer.has_changed().unwrap());
        assert_eq!(shown(&mut viewer), Some(1));
        // Let go: what it makes late is refused, and nothing is shown.
        forget(&newest);
        assert!(viewer.has_changed().unwrap());
        assert!(viewer.borrow_and_update().part.is_none());
        assert!(!offer(&newest, 0, part(2, b"late")));
        assert!(!viewer.has_changed().unwrap(), "no viewer is woken for it");
        assert!(newest.borrow().part.is_none());
        // The next session's generation is shown.
        assert!(offer(&newest, 1, part(3, b"three")));
        assert_eq!(shown(&mut viewer), Some(3));
        assert_eq!(&newest.borrow().part.as_ref().unwrap().jpeg()[..], b"three");
    }
}
