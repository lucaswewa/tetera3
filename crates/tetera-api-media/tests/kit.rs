//! Through the test kit (P1.16): the workspace's own server, simulated, streams `preview`'s
//! MJPEG to two clients at once, each part a JPEG of the simulated camera's frame within its
//! stream's size; turning the stream off stops their frames, and turning it on brings them
//! back. In real time, on the simulated camera's own clock: every wait is for a condition,
//! the kit's net only catching what would otherwise hang.

mod common;

use common::jpeg_size;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex, PoisonError};
use tetera_api_media::{LORES_SIZE, StreamInfo};
use tetera_client::mjpeg::Frames;
use tetera_testkit::Server;
use tetera_testkit::wait::{self, NET};
use tokio::task::JoinHandle;

/// The simulated camera's frame, which the main stream's size holds whole.
const SIM_FRAME: (u32, u32) = (1600, 1200);

/// What a client has read of an MJPEG stream.
#[derive(Debug, Default)]
struct Seen {
    frames: u64,
    last: Vec<u8>,
    ended: bool,
}

/// A client's MJPEG stream, read as it comes, in a task of its own.
struct Reader {
    seen: Arc<Mutex<Seen>>,
    task: JoinHandle<()>,
}

impl Reader {
    fn new(mut frames: Frames) -> Reader {
        let seen = Arc::new(Mutex::new(Seen::default()));
        let into = seen.clone();
        let task = tokio::spawn(async move {
            while let Ok(Some(frame)) = frames.next().await {
                let mut seen = into.lock().unwrap_or_else(PoisonError::into_inner);
                seen.frames += 1;
                seen.last = frame.to_vec();
            }
            into.lock().unwrap_or_else(PoisonError::into_inner).ended = true;
        });
        Reader { seen, task }
    }

    /// The frames it has read.
    fn frames(&self) -> u64 {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .frames
    }

    /// The last frame it read.
    fn last(&self) -> Vec<u8> {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .last
            .clone()
    }

    /// Whether its stream has ended.
    fn ended(&self) -> bool {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .ended
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// The frames each reader has read.
fn counts(readers: &[Reader]) -> Vec<u64> {
    readers.iter().map(Reader::frames).collect()
}

/// What each stream open has sent, by name.
fn sent(streams: &[StreamInfo]) -> Vec<(String, u64)> {
    streams.iter().map(|s| (s.name.clone(), s.sent)).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn two_clients_stream_at_once_and_turning_the_stream_off_stops_their_frames() {
    let server = Server::builder().simulated().start_async().await.unwrap();
    let (one, two) = (server.client(), server.client());
    let preview = one.thing("preview").await.unwrap();
    let theirs = two.thing("preview").await.unwrap();
    assert!(preview.read::<bool>("stream_active").await.unwrap());
    // The first client watches the preview; the second, it and the small one.
    let readers = [
        Reader::new(preview.mjpeg("mjpeg_stream").await.unwrap()),
        Reader::new(theirs.mjpeg("mjpeg_stream").await.unwrap()),
        Reader::new(theirs.mjpeg("lores_mjpeg_stream").await.unwrap()),
    ];
    // Every stream parses, its parts JPEGs of the camera's frame, within its size.
    wait::until("two frames on every stream", NET, || async {
        counts(&readers).iter().all(|c| *c >= 2).then_some(())
    })
    .await
    .unwrap();
    for (reader, size) in readers.iter().zip([SIM_FRAME, SIM_FRAME, LORES_SIZE]) {
        assert_eq!(jpeg_size(&reader.last()), size);
    }
    // One session a stream, whoever watches it.
    let streams: Vec<StreamInfo> = preview.read("streams").await.unwrap();
    let watched: Vec<_> = streams
        .iter()
        .map(|s| (s.name.as_str(), s.viewers, s.running))
        .collect();
    assert_eq!(
        watched,
        [("mjpeg_stream", 2, true), ("lores_mjpeg_stream", 1, true)],
        "{streams:?}"
    );

    // Off: once it has returned, no stream sends another frame.
    preview
        .run::<Value>("stop_streaming", json!({}))
        .await
        .unwrap();
    assert!(!theirs.read::<bool>("stream_active").await.unwrap());
    let off: Vec<StreamInfo> = preview.read("streams").await.unwrap();
    assert!(off.iter().all(|s| !s.running), "{off:?}");
    let (main, lores) = (off[0].sent, off[1].sent);
    // Every frame sent reaches its client, and no more.
    wait::until("every frame sent read", NET, || async {
        let read = counts(&readers);
        (read[0] + read[1] == main && read[2] == lores).then_some(())
    })
    .await
    .unwrap();
    // While it is off, a snap is taken into memory, and still nothing is sent.
    let id: u64 = preview.run("capture_to_memory", json!({})).await.unwrap();
    let held: Vec<u64> = theirs.read("captures").await.unwrap();
    assert_eq!(held, [id]);
    let still: Vec<StreamInfo> = theirs.read("streams").await.unwrap();
    assert_eq!(sent(&still), sent(&off));
    assert!(still.iter().all(|s| !s.running), "{still:?}");
    let read = counts(&readers);
    assert_eq!((read[0] + read[1], read[2]), (main, lores));
    assert!(readers.iter().all(|r| !r.ended()), "each stream stays open");

    // On again: the frames come again, to every client.
    theirs
        .run::<Value>("start_streaming", json!({}))
        .await
        .unwrap();
    assert!(preview.read::<bool>("stream_active").await.unwrap());
    wait::until("a frame more on every stream", NET, || async {
        let now = counts(&readers);
        now.iter()
            .zip(&read)
            .all(|(now, then)| now > then)
            .then_some(())
    })
    .await
    .unwrap();
    let on: Vec<StreamInfo> = preview.read("streams").await.unwrap();
    assert!(on.iter().all(|s| s.running), "{on:?}");
    assert!(on[0].sent > main && on[1].sent > lores, "{on:?}");
}
