//! The WebSocket stream, `stream` (ADR-0023): a preview session for each client, at its own
//! size, region, quality and rate, each frame a 96-byte header and a JPEG.
//!
//! - **The client's state** is its whole state, as JSON, whenever it changes and once it has
//!   painted each frame: `{"width", "height", "roi", "quality", "max_rate", "ack"}`, laid
//!   over the defaults, [`PreviewParams::default`]. One no session can take is answered
//!   `{"error": …}`, and changes nothing.
//! - **Two frames in flight:** no more go unacknowledged, and each is the newest preview
//!   when it is sent, so a socket never holds frames its client hasn't seen.
//! - **The slow link:** previews held back by the window step the session's link down, its
//!   quality capped and then its size scaled, and step it up again once they go.
//! - **The latency:** each frame carries the last acknowledged one's, from its exposure's end
//!   to its acknowledgement, on the acquisition's clock.
//! - **Turned off,** the stream's session stops, and what it held back goes with it: its
//!   client is sent nothing until the stream is turned on again, when a new session starts
//!   for it, its window and its link afresh.
//! - **The client gone,** its session stops, off the async threads.

use crate::feed::{lock, stop_soon};
use crate::preview::StreamInfo;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use teta_wot::http::Subscriber;
use tetera_acquire::protocol::{AckWindow, ClientState, Header, LinkControl};
use tetera_acquire::{Acquisition, Link, Preview, PreviewParams, Session};
use tetera_core::{MonoTime, Result};
use tokio::sync::{Notify, watch};

/// The name of the WebSocket's link: the last part of its path.
pub(crate) const STREAM: &str = "stream";

/// The newest preview not yet sent, between a session's thread and its socket's loop.
#[derive(Default)]
struct Slot {
    preview: Mutex<Option<Preview>>,
    ready: Notify,
    /// Previews replaced before they were sent: held back by the window.
    held: AtomicU64,
}

impl Slot {
    fn put(&self, preview: Preview) {
        if lock(&self.preview).replace(preview).is_some() {
            self.held.fetch_add(1, Ordering::Relaxed);
        }
        self.ready.notify_one();
    }

    fn take(&self) -> Option<Preview> {
        lock(&self.preview).take()
    }

    fn held(&self) -> u64 {
        self.held.load(Ordering::Relaxed)
    }
}

/// What a socket's loop has done, as `streams` shows it.
#[derive(Debug, Clone, Default)]
struct Counts {
    params: PreviewParams,
    dropped: u64,
    in_flight: usize,
    link_step: usize,
    latency: Option<Duration>,
}

/// One client's WebSocket: its session, while the stream is on, and what its loop has done.
struct Socket {
    session: Mutex<Option<Session>>,
    counts: Mutex<Counts>,
    /// Frames handed to the socket, counted as they are, with the stream's state held.
    sent: AtomicU64,
}

impl Socket {
    /// Starts its session, if it has none and the stream is on, as `on` says, making
    /// previews as `params` asks into `slot`. `on` is read with the session held, so that
    /// once the stream is turned off and [`Sockets::stop_all`] has taken each session, none
    /// starts.
    fn start(
        &self,
        acquisition: &Acquisition,
        slot: &Arc<Slot>,
        params: PreviewParams,
        on: &watch::Receiver<bool>,
    ) -> Result<()> {
        let mut session = lock(&self.session);
        if session.is_none() && *on.borrow() {
            let into = slot.clone();
            *session = Some(acquisition.preview(params, move |p| into.put(p))?);
        }
        Ok(())
    }

    /// Takes its session, to stop it.
    fn take(&self) -> Option<Session> {
        lock(&self.session).take()
    }

    /// Gives its session `params`, from its next frame, if they are new.
    fn ask(&self, params: &PreviewParams) -> Result<()> {
        let session = lock(&self.session);
        match session.as_ref() {
            Some(session) if session.params() != *params => session.set_params(params.clone()),
            _ => Ok(()),
        }
    }

    /// Gives its session `link`, from its next frame, if it is new: only then, as a change
    /// wakes a session waiting to keep to its rate.
    fn relink(&self, link: Link) -> Result<()> {
        let session = lock(&self.session);
        match session.as_ref() {
            Some(session) if session.link() != link => session.set_link(link),
            _ => Ok(()),
        }
    }

    /// It, as `streams` shows it, as the socket `id`.
    fn info(&self, id: u64) -> StreamInfo {
        let counts = lock(&self.counts).clone();
        let session = lock(&self.session);
        let session = session.as_ref();
        StreamInfo {
            name: STREAM.to_owned(),
            id: Some(id),
            viewers: 1,
            params: counts.params,
            running: session.is_some(),
            waiting: session.is_some_and(Session::is_waiting),
            stats: session.map(Session::stats).unwrap_or_default(),
            sent: self.sent.load(Ordering::Relaxed),
            dropped: counts.dropped,
            in_flight: counts.in_flight,
            link_step: counts.link_step,
            latency: counts.latency.map(|l| l.as_secs_f64() * 1e3),
        }
    }
}

/// The WebSockets open, by their numbers, from 1 since the server started.
#[derive(Default)]
pub(crate) struct Sockets {
    last: AtomicU64,
    open: Mutex<BTreeMap<u64, Arc<Socket>>>,
}

impl Sockets {
    /// Each socket open, as `streams` shows it, by its number.
    pub(crate) fn infos(&self) -> Vec<StreamInfo> {
        let open: Vec<_> = (lock(&self.open).iter())
            .map(|(id, socket)| (*id, socket.clone()))
            .collect();
        open.iter().map(|(id, socket)| socket.info(*id)).collect()
    }

    /// Stops every socket's session, in this thread, as the stream is turned off: each has
    /// stopped once it returns.
    pub(crate) fn stop_all(&self) {
        let open: Vec<_> = lock(&self.open).values().cloned().collect();
        for socket in open {
            if let Some(session) = socket.take() {
                session.stop();
            }
        }
    }

    /// A socket opened: its number, and its place.
    fn open(self: &Arc<Self>) -> Registered {
        let id = self.last.fetch_add(1, Ordering::Relaxed) + 1;
        let socket = Arc::new(Socket {
            session: Mutex::new(None),
            counts: Mutex::default(),
            sent: AtomicU64::new(0),
        });
        lock(&self.open).insert(id, socket.clone());
        Registered {
            sockets: self.clone(),
            id,
            socket,
        }
    }
}

/// A socket's place among those open: given up, and its session stopped off the async
/// threads, when its loop ends, or is cancelled.
struct Registered {
    sockets: Arc<Sockets>,
    id: u64,
    socket: Arc<Socket>,
}

impl Drop for Registered {
    fn drop(&mut self) {
        lock(&self.sockets.open).remove(&self.id);
        if let Some(session) = self.socket.take() {
            stop_soon(session);
        }
    }
}

/// One client's stream, until it leaves or the server shuts down: previews of
/// `acquisition`'s frames while `on` says the stream is on, the socket among `sockets`.
pub(crate) async fn serve(
    acquisition: Arc<Acquisition>,
    sockets: Arc<Sockets>,
    on: watch::Receiver<bool>,
    mut subscriber: Subscriber<ClientState>,
) {
    let registered = sockets.open();
    let ended = run(&acquisition, &registered.socket, on, &mut subscriber).await;
    if let Some(session) = registered.socket.take() {
        let _ = tokio::task::spawn_blocking(move || session.stop()).await;
    }
    drop(registered);
    if let Err(e) = ended {
        tracing::warn!("a preview stream failed: {e}");
    }
}

/// The client's state, laid over the defaults: the defaults, where it can't be.
fn wanted(state: &ClientState) -> PreviewParams {
    let defaults = PreviewParams::default();
    state.params(&defaults).unwrap_or(defaults)
}

/// The loop of one client's stream, as Tetera's was (ADR-0023).
async fn run(
    acquisition: &Acquisition,
    socket: &Socket,
    mut on: watch::Receiver<bool>,
    subscriber: &mut Subscriber<ClientState>,
) -> Result<()> {
    let clock = acquisition.clock().clone();
    let slot = Arc::new(Slot::default());
    let mut window = AckWindow::default();
    let mut link = LinkControl::new(clock.now());
    let mut held = 0;
    let mut exposures: BTreeMap<u64, MonoTime> = BTreeMap::new();
    let mut latency = None;
    on.mark_unchanged();
    socket.start(acquisition, &slot, wanted(&subscriber.params()), &on)?;
    loop {
        tokio::select! {
            changed = subscriber.changed() => {
                if !changed {
                    return Ok(());
                }
                if let Some(seq) = subscriber.params().ack {
                    let now = clock.now();
                    window.ack(seq, now);
                    if let Some(end) = exposures.remove(&seq) {
                        latency = Some(now.saturating_since(end));
                    }
                    exposures.retain(|s, _| *s > seq);
                }
            }
            () = slot.ready.notified() => {}
            turned = on.changed() => {
                if turned.is_err() {
                    return Ok(());
                }
                let now_on = *on.borrow_and_update();
                // What the session before made is never sent.
                drop(slot.take());
                if now_on {
                    // Afresh: the frames in flight before are let go, whatever their
                    // numbers, and the link starts at its best.
                    window = AckWindow::default();
                    link = LinkControl::new(clock.now());
                    exposures.clear();
                    held = slot.held();
                    socket.start(acquisition, &slot, wanted(&subscriber.params()), &on)?;
                } else if let Some(session) = socket.take() {
                    let _ = tokio::task::spawn_blocking(move || session.stop()).await;
                }
            }
        }
        let params = wanted(&subscriber.params());
        socket.ask(&params)?;
        let now = clock.now();
        let replaced = slot.held();
        for _ in held..replaced {
            link.record(now, true);
        }
        held = replaced;
        if window.open()
            && let Some(preview) = slot.take()
            && window.is_new(preview.meta.seq)
        {
            let handed = {
                // Held while the frame is handed on, so that none is once the stream is
                // turned off.
                let on = on.borrow();
                if *on {
                    // On the frame's own mapping of its clock to UTC, so that the time
                    // between its exposure's end and its sending is the clock's (ADR-0006).
                    let at = preview.meta.exposure_start.utc_at(now);
                    let header = Header::of(&preview, at, latency);
                    if !subscriber.send(header.message(preview.jpeg.bytes())) {
                        return Ok(());
                    }
                    socket.sent.fetch_add(1, Ordering::Relaxed);
                }
                *on
            };
            if handed {
                window.sent(preview.meta.seq, now);
                exposures.insert(preview.meta.seq, preview.meta.exposure_end);
                link.record(now, false);
            }
        }
        socket.relink(link.link())?;
        *lock(&socket.counts) = Counts {
            params,
            dropped: subscriber.dropped(),
            in_flight: window.in_flight(),
            link_step: link.step(),
            latency,
        };
    }
}
