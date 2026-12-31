//! Writing behind the schedule (ADR-0050, microscope's queue): a thread beside the run
//! writes each frame taken, in order, with its preview, and the first's thumbnail, while the
//! run goes on to its next point. At most [`QUEUE`] frames wait for it, so a slow store
//! delays no point until it falls that far behind.

use std::any::Any;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use tetera_ext_api::core::{Cancel, Error, Frame, Result};
use tetera_ext_api::data::{ArtifactKind, DatasetWriter, FrameRecord, NewArtifact};
use tetera_ext_api::workflow::Context;
use tetera_wf_capture::preview;

/// The most frames that wait to be written, beside the one being written: microscope's.
pub const QUEUE: usize = 4;

/// A point's frame, taken, copied out of the camera's pool and recorded, for the writer.
pub(crate) struct Taken {
    /// The point's number.
    pub(crate) point: u64,
    /// Its frame.
    pub(crate) frame: Frame,
    /// What was recorded of it as it was taken.
    pub(crate) record: FrameRecord,
}

/// What the run hands the writer, in order: the dataset, once begun with the first frame,
/// then each frame.
pub(crate) enum Handed<'a> {
    /// The dataset's writer.
    Begun(Box<dyn DatasetWriter + 'a>),
    /// A frame to write, boxed, as it is the larger by far.
    Taken(Box<Taken>),
}

/// What the writer leaves once the run has closed its queue, or once a write failed.
pub(crate) struct Written<'a> {
    /// The dataset's writer, for the run to close: none if no frame came.
    pub(crate) writer: Option<Box<dyn DatasetWriter + 'a>>,
    /// The frames written.
    pub(crate) frames: u64,
    /// Why it stopped before the queue closed, if it did.
    pub(crate) failed: Option<Error>,
    /// Whether the dataset has its thumbnail.
    thumbnail: bool,
}

impl Written<'_> {
    /// What the writer's thread leaves if it panicked outside a frame's writing, which is
    /// that frame's failure (see [`write`]): its dataset, the job's, marked incomplete as its
    /// writer drops, and its frames' count, lost.
    pub(crate) fn panicked() -> Self {
        Self {
            writer: None,
            frames: 0,
            failed: Some(Error::internal("the sequence's writer panicked")),
            thumbnail: false,
        }
    }
}

/// The queue from the run to the writer, holding at most [`QUEUE`] frames.
pub(crate) fn queue<'a>() -> (SyncSender<Handed<'a>>, Receiver<Handed<'a>>) {
    sync_channel(QUEUE)
}

/// Writes what `handed` brings until the run closes it. A write that fails stops it: it
/// wakes the run through `stop`, and leaves the error. A frame whose writing panics, in the
/// store or in its preview, fails so, and the dataset is closed as for any failure.
pub(crate) fn write<'a>(
    ctx: &Context<'_>,
    handed: Receiver<Handed<'a>>,
    stop: &Cancel,
) -> Written<'a> {
    let mut written = Written {
        writer: None,
        frames: 0,
        failed: None,
        thumbnail: false,
    };
    for handed in handed {
        let wrote = match handed {
            Handed::Begun(writer) => {
                written.writer = Some(writer);
                Ok(())
            }
            Handed::Taken(taken) => match written.writer.as_mut() {
                Some(writer) => {
                    let (point, first) = (taken.point, !written.thumbnail);
                    let wrote =
                        catch_unwind(AssertUnwindSafe(|| one(ctx, &mut **writer, *taken, first)));
                    let wrote = wrote.unwrap_or_else(|panic| {
                        Err(Error::internal(format!(
                            "writing point {point}'s frame panicked: {}",
                            said(&*panic)
                        )))
                    });
                    wrote.map(|thumbnail| {
                        written.frames += 1;
                        written.thumbnail |= thumbnail;
                    })
                }
                None => Err(Error::internal("a frame came before its dataset was begun")),
            },
        };
        if let Err(e) = wrote {
            written.failed = Some(e);
            stop.cancel();
            break;
        }
    }
    written
}

/// What a panic said, where it said it in words.
fn said(panic: &(dyn Any + Send)) -> &str {
    (panic.downcast_ref::<&str>().copied())
        .or_else(|| panic.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("it said nothing")
}

/// The name of point `point`'s preview: `preview-00003.jpg`, by the point's number, so that a
/// point skipped leaves a gap.
pub fn preview_name(point: u64) -> String {
    format!("preview-{point:05}.jpg")
}

/// Writes `taken`, then its preview, as the frame's, and the dataset's thumbnail too if
/// `thumbnail`: whether it attached one. A frame that can't be shown keeps no preview, and
/// the log says why: its pixels are what matter.
fn one(
    ctx: &Context<'_>,
    writer: &mut dyn DatasetWriter,
    taken: Taken,
    thumbnail: bool,
) -> Result<bool> {
    let Taken {
        point,
        frame,
        record,
    } = taken;
    let index = (writer.write(&frame, record))
        .map_err(|e| e.context(format!("writing point {point}'s frame")))?;
    let made = match thumbnail {
        true => preview::pictures(&frame).map(|p| (p.preview, Some(p.thumbnail))),
        false => preview::preview(&frame).map(|p| (p, None)),
    };
    let (jpeg, small) = match made {
        Ok(made) => made,
        Err(e) => {
            ctx.warn(format!(
                "Point {point}'s frame has no preview: {}",
                e.message()
            ));
            return Ok(false);
        }
    };
    let mut artifact = NewArtifact::new(preview_name(point), ArtifactKind::Preview, "image/jpeg");
    artifact.frame = Some(index);
    artifact.summary = format!("Point {point}'s frame, at its full size");
    (writer.attach(artifact, &jpeg))
        .map_err(|e| e.context(format!("attaching point {point}'s preview")))?;
    let Some(small) = small else {
        return Ok(false);
    };
    (writer.attach(NewArtifact::thumbnail_jpeg(), &small))
        .map_err(|e| e.context("attaching the sequence's thumbnail"))?;
    Ok(true)
}
