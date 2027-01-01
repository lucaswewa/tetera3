//! The scan's dataset (P4.00): begun with its first frame, as a burst's is (P1.24), so that
//! a scan that takes nothing leaves none. Each frame is written at its site, at its plane
//! where the site is a stack, with its preview, `preview-00007.jpg`, and the first with the
//! dataset's thumbnail, made as a capture's are. At its end, its log, `scan.log`, and its
//! record, `scan.json`, are attached, and it is finished, complete, or abandoned,
//! incomplete, saying why.

use crate::log::SCAN_LOG;
use crate::record::{SCAN_JSON, ScanRecord};
use tetera_ext_api::core::frame::PixelView;
use tetera_ext_api::core::{Error, Result, UtcTime};
use tetera_ext_api::data::{
    ArtifactKind, Dataset, DatasetSpec, DatasetWriter, FrameShape, NewArtifact,
};
use tetera_ext_api::workflow::Context;
use tetera_wf_autofocus::scope::Taken;
use tetera_wf_capture::preview;

/// A scan's dataset, once its first frame has begun it.
pub struct Written<'a> {
    /// What it is begun as, until it is.
    spec: Option<DatasetSpec>,
    /// What its name says it is, where its settings give none: `Snake scan`.
    title: &'static str,
    writer: Option<Box<dyn DatasetWriter + 'a>>,
}

impl<'a> Written<'a> {
    /// A dataset to be begun as `spec` with its first frame, named by `title` and the
    /// frame's time if `spec` has no name.
    pub fn new(spec: DatasetSpec, title: &'static str) -> Self {
        Self {
            spec: Some(spec),
            title,
            writer: None,
        }
    }

    /// Writes `taken`, the next frame: the first begins the dataset, and gets the
    /// thumbnail with its preview. Its number in the dataset.
    pub fn write(&mut self, ctx: &Context<'a>, taken: Taken) -> Result<u64> {
        let writer = match &mut self.writer {
            Some(writer) => writer,
            None => {
                let mut spec = (self.spec.take())
                    .ok_or_else(|| Error::internal("a scan's dataset begun twice"))?;
                spec.shape = Some(FrameShape::of(taken.frame.layout()));
                if spec.name.is_empty() {
                    spec.name = named(self.title, taken.frame.meta().exposure_start.utc);
                }
                self.writer.insert(ctx.begin(spec)?)
            }
        };
        let index = writer.write(&taken.frame, taken.record)?;
        attach(ctx, &mut **writer, &taken.frame, index)?;
        Ok(index)
    }

    /// Its end, if it has begun: `log` and `record` attached, then finished, or, for
    /// `why`, abandoned. What the store kept, or none if nothing was taken. Where an
    /// artifact or the finish fails, the dataset is abandoned for it, and that is the error.
    pub fn end(
        &mut self,
        log: &str,
        record: &ScanRecord,
        why: Option<&str>,
    ) -> Result<Option<Dataset>> {
        let Some(writer) = &mut self.writer else {
            return Ok(None);
        };
        let kept = (|| {
            let mut artifact = NewArtifact::new(SCAN_LOG, ArtifactKind::Report, "text/plain");
            artifact.summary = "The scan's log, each line with its time".to_owned();
            writer.attach(artifact, log.as_bytes())?;
            let json = serde_json::to_vec_pretty(record)
                .map_err(|e| Error::internal(format!("the scan's record: {e}")))?;
            let mut artifact =
                NewArtifact::new(SCAN_JSON, ArtifactKind::Report, "application/json");
            artifact.summary =
                "The scan's record: its settings, its sites, what each gave, and how it ended"
                    .to_owned();
            writer.attach(artifact, &json)?;
            match why {
                None => writer.finish(),
                Some(why) => writer.abandon(why),
            }
        })();
        match kept {
            Ok(dataset) => Ok(Some(dataset)),
            Err(e) => {
                let _ = writer.abandon(&e.to_string());
                Err(e)
            }
        }
    }
}

/// A scan's name by its workflow and when its first frame was taken: `Snake scan
/// 2026-12-31 10:05:09 UTC`.
pub fn named(title: &str, at: UtcTime) -> String {
    let at = at.to_string();
    let (date, time) = at.split_once('T').unwrap_or((at.as_str(), ""));
    let time = time.get(..8).unwrap_or(time).trim_end_matches('Z');
    format!("{title} {date} {time} UTC")
}

/// The name of frame `index`'s preview: `preview-00007.jpg`.
pub fn preview_name(index: u64) -> String {
    format!("preview-{index:05}.jpg")
}

/// Attaches `frame`'s preview, as frame `index`'s, and the dataset's thumbnail too if it is
/// the first, as a capture's are made (P1.24). A frame that can't be shown keeps none, and
/// the log says why: its pixels are what matter.
fn attach(
    ctx: &Context,
    writer: &mut dyn DatasetWriter,
    frame: &impl PixelView,
    index: u64,
) -> Result<()> {
    let made = match index {
        0 => preview::pictures(frame).map(|p| (p.preview, Some(p.thumbnail))),
        _ => preview::preview(frame).map(|p| (p, None)),
    };
    let (jpeg, small) = match made {
        Ok(made) => made,
        Err(e) => {
            ctx.warn(format!("frame {index} has no preview: {}", e.message()));
            return Ok(());
        }
    };
    let mut artifact = NewArtifact::new(preview_name(index), ArtifactKind::Preview, "image/jpeg");
    artifact.frame = Some(index);
    artifact.summary = format!("Frame {index}, at its full size");
    writer.attach(artifact, &jpeg)?;
    if let Some(small) = small {
        writer.attach(NewArtifact::thumbnail_jpeg(), &small)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scan_is_named_by_its_workflow_and_its_first_frames_time() {
        let at = UtcTime::from_unix_nanos(1_798_711_509_250_000_000);
        let name = named("Snake scan", at);
        assert_eq!(name, "Snake scan 2026-12-31 10:05:09 UTC");
        tetera_ext_api::data::name::check_dataset_name(&name).unwrap();
        assert_eq!(preview_name(7), "preview-00007.jpg");
        assert_eq!(preview_name(123_456), "preview-123456.jpg");
    }
}
