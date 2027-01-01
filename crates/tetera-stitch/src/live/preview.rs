//! One scan's live mosaic (microscope's `Preview`): its frames read as they come, each site
//! shown by the middle of its stack, developed and kept small, placed where its stage position
//! puts it; and the mosaic drawn whole each time a site's tile comes or changes, since the
//! drawing's scale and corner move as the scan's extent grows.

use super::size::{self, Extent};
use super::{Drawing, Outline, Passed, Placed, Said};
use crate::develop::{Development, Packed};
use crate::mosaic::{Layout, Mosaic};
use crate::placement;
use crate::scan::Named;
use std::any::Any;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::panic::{self, AssertUnwindSafe};
use std::sync::Arc;
use tetera_ext_api::core::geometry::{Micrometres, Pixels};
use tetera_ext_api::core::{Affine2, Cancel, FrameMeta, Id, PointPx, PointUm, Result};
use tetera_ext_api::data::record::Site;
use tetera_ext_api::data::{Dataset, DatasetReader, DatasetState, FrameEntry, FrameShape};
use tetera_imaging::{Image, Resize, resize};
use tetera_jpeg::{Options, Pixels as Jpeg};
use tetera_store::calibration::Calibrations;

/// How many frames' entries are read at a time.
const PAGE: usize = 256;

/// How many of a drawing's rows are blended at a time.
const BAND: u32 = 128;

/// One scan, drawn as its frames come.
pub(super) struct Preview {
    dataset: Id<Dataset>,
    shape: FrameShape,
    camera_to_stage: Affine2<Pixels, Micrometres>,
    development: Development,
    /// How much of what the development has said has been told.
    told: usize,
    /// How many of the scan's frames have been read, its first.
    taken: u64,
    /// Each site's frames and tile, by the site's number: none once the scan has finished.
    sites: BTreeMap<u32, Stack>,
    passed: Vec<Passed>,
    picture: Option<Picture>,
    /// Whether a site's tile has changed since the last drawing: drawn again at the next
    /// catching up, if drawing it failed.
    stale: bool,
    finished: bool,
    /// Whether each drawing fails, on purpose.
    #[cfg(test)]
    failing: bool,
}

/// A site's frames, and the tile it shows.
struct Stack {
    site: Site,
    planes: Vec<Plane>,
    shown: Option<Shown>,
    /// The frame last shown, or tried and passed by: not tried again.
    tried: Option<u64>,
}

/// A frame of a site's stack, as its entry has it.
#[derive(Clone)]
struct Plane {
    frame: u64,
    /// Its plane's offset, µm, and number, if it is one of a stack.
    height: Option<(f64, u32)>,
    stage: Option<PointUm>,
    meta: FrameMeta,
}

/// A site's tile, as it is shown.
struct Shown {
    frame: u64,
    stage: PointUm,
    /// Where the stage puts its top-left pixel, in the frames' pixels.
    expected: PointPx,
    /// Its frame developed, halved [`Shown::halvings`] times.
    small: Image<u8>,
    halvings: u32,
}

/// The last drawing.
struct Picture {
    jpeg: Arc<[u8]>,
    size: (u32, u32),
    scale: f64,
    tiles: Vec<Placed>,
    /// How many of the scan's frames it holds, its first: those read when it was drawn, and
    /// since, while none has changed a site's tile.
    frames: u64,
}

/// The order of a stack's planes, as [`Scan::read`](crate::scan::Scan::read) takes them: by
/// their offsets, then their numbers, a frame at no plane first; then by their frames. A
/// total order, so that no offset can upset a sort: one that isn't a number goes at an end.
fn order(a: &Plane, b: &Plane) -> Ordering {
    let by_height = match (a.height, b.height) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Less,
        (Some(_), None) => Ordering::Greater,
        (Some((a, i)), Some((b, j))) => (a.partial_cmp(&b))
            .unwrap_or_else(|| a.total_cmp(&b))
            .then(i.cmp(&j)),
    };
    by_height.then(a.frame.cmp(&b.frame))
}

impl Stack {
    /// The plane that shows the site: the middle of its stack, the upper of two.
    fn middle(&self) -> &Plane {
        let mut planes: Vec<&Plane> = self.planes.iter().collect();
        planes.sort_by(|a, b| order(a, b));
        planes[planes.len() / 2]
    }
}

impl Preview {
    /// Scan `reader`'s live mosaic, its tiles developed through the set of `calibrations` it
    /// names, with what it says of that: refused, with why, if its frames can't be placed.
    pub(super) fn new(
        reader: &dyn DatasetReader,
        calibrations: Option<&Arc<Calibrations>>,
    ) -> std::result::Result<(Self, Vec<Said>), String> {
        let dataset = reader.dataset().id;
        let spec = reader.spec();
        let shape = spec.shape.ok_or("it has no frames' shape")?;
        let camera_to_stage = spec.camera_to_stage.ok_or(
            "it was taken without a camera–stage mapping, so its frames can't be placed: map \
             the camera to the stage first",
        )?;
        placement::expected(&camera_to_stage, PointUm::ORIGIN).map_err(|e| e.to_string())?;
        let mut said = Vec::new();
        let preview = "its tiles are developed as a capture's preview is";
        let development = match (Named::in_metadata(&spec.metadata), calibrations) {
            (Ok(named), Some(calibrations)) => Development::of(named, calibrations),
            (Ok(Some(named)), None) => {
                said.push(Said::note(
                    dataset,
                    format!(
                        "Scan {dataset} was taken under calibration set {}, but the host keeps \
                         no calibration sets: {preview}.",
                        named.set
                    ),
                ));
                Development::preview()
            }
            (Ok(None), None) => {
                said.push(Said::note(
                    dataset,
                    format!(
                        "Scan {dataset} names no calibration set: {preview}, with no dark, flat \
                         or colour taken out."
                    ),
                ));
                Development::preview()
            }
            (Err(e), _) => {
                said.push(Said::trouble(
                    dataset,
                    format!("Scan {dataset}: {e}; {preview}."),
                ));
                Development::preview()
            }
        };
        let mut preview = Self {
            dataset,
            shape,
            camera_to_stage,
            development,
            told: 0,
            taken: 0,
            sites: BTreeMap::new(),
            passed: Vec::new(),
            picture: None,
            stale: false,
            finished: false,
            #[cfg(test)]
            failing: false,
        };
        preview.tell_development(&mut said);
        Ok((preview, said))
    }

    /// Whether the scan has finished, and its frames' tiles are dropped.
    pub(super) fn finished(&self) -> bool {
        self.finished
    }

    /// The scan has finished: its sites' tiles dropped, its drawing kept.
    pub(super) fn finish(&mut self) {
        self.finished = true;
        self.sites.clear();
    }

    /// Its drawing, if it has one.
    pub(super) fn drawing(&self) -> Option<Drawing> {
        let picture = self.picture.as_ref()?;
        let passed = self.passed.iter().filter(|p| p.frame < picture.frames);
        Some(Drawing {
            jpeg: picture.jpeg.clone(),
            outline: Outline {
                dataset: self.dataset,
                frames: picture.frames,
                width: picture.size.0,
                height: picture.size.1,
                scale: picture.scale,
                tiles: picture.tiles.clone(),
                passed: passed.cloned().collect(),
                calibration: (self.development.version())
                    .map(|(set, version)| Named { set, version }),
                finished: self.finished,
            },
        })
    }

    /// Reads the frames `reader` has that it hasn't, shows each site they are at by the
    /// middle of its stack, and draws the mosaic again if a site's tile came or changed,
    /// saying in `said` what it passes by and what fails: whether the scan is no longer being
    /// written, as `reader` has it. Refused if the frames' entries can't be read.
    pub(super) fn catch_up(
        &mut self,
        reader: &dyn DatasetReader,
        said: &mut Vec<Said>,
    ) -> Result<bool> {
        if self.finished {
            return Ok(true);
        }
        let mut touched = BTreeSet::new();
        loop {
            let page = reader.frames(self.taken, PAGE)?;
            let Some(next) = page.last().map(|last| last.index + 1) else {
                break;
            };
            for entry in page {
                self.take(entry, &mut touched, said);
            }
            if next <= self.taken {
                break;
            }
            self.taken = next;
        }
        for site in touched {
            let changed = self.show(reader, site, said);
            self.stale |= changed;
        }
        if self.stale {
            match self.draw() {
                Ok(picture) => {
                    self.picture = picture;
                    self.stale = false;
                }
                Err(e) => {
                    let dataset = self.dataset;
                    said.push(Said::trouble(
                        dataset,
                        format!(
                            "The live mosaic of scan {dataset} couldn't be drawn, so its last \
                             drawing stays: {e}"
                        ),
                    ));
                }
            }
        }
        // What it holds, if it shows every site's tile.
        if let Some(picture) = self.picture.as_mut().filter(|_| !self.stale) {
            picture.frames = self.taken;
        }
        Ok(reader.dataset().state != DatasetState::Writing)
    }

    /// Takes in `entry`, a frame read: among its site's stack, the site `touched`.
    fn take(&mut self, entry: FrameEntry, touched: &mut BTreeSet<u32>, said: &mut Vec<Said>) {
        let place = entry.record.place;
        let Some(site) = place.site else {
            self.pass(entry.index, "it was taken at no site".to_owned(), said);
            return;
        };
        let plane = Plane {
            frame: entry.index,
            height: place.plane.map(|p| (p.offset.0, p.index)),
            stage: entry.record.stage.map(|s| s.xy()),
            meta: entry.meta,
        };
        let stack = self.sites.entry(site.index).or_insert_with(|| Stack {
            site,
            planes: Vec::new(),
            shown: None,
            tried: None,
        });
        stack.planes.push(plane);
        touched.insert(site.index);
    }

    /// Shows site `index` by the middle of its stack, unless that is the frame it last showed
    /// or tried: whether its tile changed. A frame that can't be shown is passed by, and the
    /// site keeps the tile it had.
    fn show(&mut self, reader: &dyn DatasetReader, index: u32, said: &mut Vec<Said>) -> bool {
        let Some(stack) = self.sites.get_mut(&index) else {
            return false;
        };
        let plane = stack.middle().clone();
        if stack.tried == Some(plane.frame) {
            return false;
        }
        stack.tried = Some(plane.frame);
        // A frame whose reading or development panics is passed by as one that fails is.
        let shown = panic::catch_unwind(AssertUnwindSafe(|| self.develop(reader, index, &plane)))
            .unwrap_or_else(|panic| {
                Err(format!(
                    "reading or developing it panicked: {}",
                    said_by(&*panic)
                ))
            });
        self.tell_development(said);
        match shown {
            Ok(shown) => {
                if let Some(stack) = self.sites.get_mut(&index) {
                    stack.shown = Some(shown);
                }
                true
            }
            Err(why) => {
                self.pass(plane.frame, why, said);
                false
            }
        }
    }

    /// `plane`, site `index`'s, developed and placed by its stage position, kept halved as
    /// the drawing it will be in needs, with every other site's shown; those halved again if
    /// the drawing has grown past what they were kept for. Why not, if it can't be.
    fn develop(
        &mut self,
        reader: &dyn DatasetReader,
        index: u32,
        plane: &Plane,
    ) -> std::result::Result<Shown, String> {
        let stage = (plane.stage).ok_or("it has no stage position, so it can't be placed")?;
        let expected =
            placement::expected(&self.camera_to_stage, stage).map_err(|e| e.to_string())?;
        let pixels =
            (reader.pixels(plane.frame)).map_err(|e| format!("its pixels can't be read: {e}"))?;
        let packed = Packed::new(&self.shape, pixels).map_err(|e| e.to_string())?;
        let developed = (self.development.develop(&packed, &plane.meta))
            .map_err(|e| format!("it can't be developed: {e}"))?;
        let size = (self.shape.width, self.shape.height);
        let got = (developed.width(), developed.height(), developed.channels());
        if got != (size.0, size.1, 3) {
            return Err(format!(
                "it was developed as {} × {} of {} channels, not {} × {} RGB",
                got.0, got.1, got.2, size.0, size.1
            ));
        }
        let others = (self.sites.iter())
            .filter(|&(&i, _)| i != index)
            .filter_map(|(_, s)| s.shown.as_ref().map(|s| s.expected));
        let halvings = Extent::of(others.chain([expected]), size)
            .map_or(0, |extent| size::halvings(extent.scale()));
        self.halve(halvings).map_err(|e| e.to_string())?;
        let small = shrink(developed, size, halvings).map_err(|e| e.to_string())?;
        Ok(Shown {
            frame: plane.frame,
            stage,
            expected,
            small,
            halvings,
        })
    }

    /// Halves every tile shown that is kept halved fewer than `halvings` times, to that.
    fn halve(&mut self, halvings: u32) -> Result<()> {
        let size = (self.shape.width, self.shape.height);
        for shown in self.sites.values_mut().filter_map(|s| s.shown.as_mut()) {
            if shown.halvings < halvings {
                let (w, h) = size::kept(size, halvings);
                let (sw, sh) = (shown.small.width(), shown.small.height());
                shown.small = resize(shown.small.view(), &Resize::new(sw, sh, w, h)?)?;
                shown.halvings = halvings;
            }
        }
        Ok(())
    }

    /// Passes frame `frame` by, for `why`, and says so.
    fn pass(&mut self, frame: u64, why: String, said: &mut Vec<Said>) {
        let dataset = self.dataset;
        said.push(Said::trouble(
            dataset,
            format!("Frame {frame} of scan {dataset} is passed by in its live mosaic: {why}."),
        ));
        self.passed.push(Passed { frame, why });
    }

    /// Tells `said` what the development has said since it last did.
    fn tell_development(&mut self, said: &mut Vec<Said>) {
        let notes = self.development.said();
        for note in notes.iter().skip(self.told) {
            said.push(Said::note(self.dataset, note.clone()));
        }
        self.told = notes.len();
    }

    /// The mosaic of every site's tile shown, drawn whole: none if none is shown.
    fn draw(&self) -> Result<Option<Picture>> {
        #[cfg(test)]
        if self.failing {
            return Err(tetera_ext_api::core::Error::internal(
                "the drawing failed, on purpose",
            ));
        }
        let shown: Vec<(&Stack, &Shown)> = (self.sites.values())
            .filter_map(|stack| Some((stack, stack.shown.as_ref()?)))
            .collect();
        let size = (self.shape.width, self.shape.height);
        let Some(extent) = Extent::of(shown.iter().map(|(_, s)| s.expected), size) else {
            return Ok(None);
        };
        let scale = extent.scale();
        let drawn = size::drawn(size, scale);
        let places: Vec<PointPx> = (shown.iter())
            .map(|(_, s)| {
                let x = (s.expected.x - extent.least.x) * scale;
                let y = (s.expected.y - extent.least.y) * scale;
                PointPx::new(x, y)
            })
            .collect();
        let layout = Layout::new(&places, drawn)?;
        let (width, height) = layout.size;
        let tiles = (shown.iter().zip(&layout.places))
            .map(|((stack, s), at)| Placed {
                frame: s.frame,
                site: stack.site,
                x: at.x,
                y: at.y,
                width: drawn.0,
                height: drawn.1,
                stage: s.stage,
            })
            .collect();
        let mut mosaic = Mosaic::new(layout, |i| fit(&shown[i].1.small, drawn));
        let cancel = Cancel::new();
        let row_bytes = width as usize * 3;
        let mut pixels = Vec::with_capacity(row_bytes * height as usize);
        let mut row = 0;
        while row < height {
            let end = height.min(row + BAND);
            pixels.extend(mosaic.band(row..end, &cancel)?);
            row = end;
        }
        let jpeg = Jpeg::rgb(&pixels, width, height, row_bytes)?;
        let jpeg = tetera_jpeg::encode(jpeg, Options::default())?;
        Ok(Some(Picture {
            jpeg: jpeg.into(),
            size: (width, height),
            scale,
            tiles,
            frames: self.taken,
        }))
    }
}

/// What a panic said, if it said anything.
pub(super) fn said_by(panic: &(dyn Any + Send)) -> String {
    (panic.downcast_ref::<&str>().map(|s| (*s).to_owned()))
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "a panic with no message".to_owned())
}

/// `developed`, a frame of `size`, halved `halvings` times.
fn shrink(developed: Image<u8>, size: (u32, u32), halvings: u32) -> Result<Image<u8>> {
    if halvings == 0 {
        return Ok(developed);
    }
    let (w, h) = size::kept(size, halvings);
    resize(developed.view(), &Resize::new(size.0, size.1, w, h)?)
}

/// `small`, a tile as kept, at `drawn`, the size it is drawn at.
fn fit(small: &Image<u8>, drawn: (u32, u32)) -> Result<Image<u8>> {
    let (w, h) = (small.width(), small.height());
    if (w, h) == drawn {
        return Ok(small.clone());
    }
    resize(small.view(), &Resize::new(w, h, drawn.0, drawn.1)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_ext_api::core::frame::HostAllocator;
    use tetera_ext_api::core::{
        Clock, FrameLayout, FramePool, ManualClock, PixelFormat, StagePos, Um,
    };
    use tetera_ext_api::data::{
        DatasetKind, DatasetSpec, DatasetWriter, FrameRecord, MemoryStore, Place, Store,
    };

    /// Writes a frame of one grey to `writer`, at site `index`, the stage at `x` µm.
    fn write(writer: &mut Box<dyn DatasetWriter>, index: u32, x: f64) {
        let layout = FrameLayout::new(PixelFormat::Rgb8, 48, 36).unwrap();
        let pool = FramePool::new(layout, 1, &HostAllocator).unwrap();
        let mut frame = pool.take().unwrap();
        frame.data_mut().fill(100);
        let site = Site {
            index,
            column: None,
            row: None,
        };
        let record = FrameRecord {
            stage: Some(StagePos::new(Um(x), Um(0.0), Um(0.0))),
            place: Place {
                site: Some(site),
                ..Place::default()
            },
            ..FrameRecord::default()
        };
        writer.write(&frame.freeze(), record).unwrap();
    }

    #[test]
    fn a_drawing_that_fails_is_said_and_the_last_one_stays() {
        let clock: Arc<dyn Clock> = Arc::new(ManualClock::default());
        let store = MemoryStore::new(clock);
        let project = store.ensure_project("Live").unwrap();
        let shape = FrameShape::new(PixelFormat::Rgb8, 48, 36).unwrap();
        let mut spec = DatasetSpec::new("scan", DatasetKind::Scan).with_shape(shape);
        spec.camera_to_stage = Some(Affine2::new(-0.25, 0.0, 0.0, 0.0, -0.25, 0.0));
        let mut writer = store.begin(project.id, spec).unwrap();
        let id = writer.id();
        write(&mut writer, 0, 0.0);
        let (mut preview, _) = Preview::new(&*store.read(id).unwrap(), None).unwrap();
        let mut said = Vec::new();
        preview
            .catch_up(&*store.read(id).unwrap(), &mut said)
            .unwrap();
        let first = preview.drawing().unwrap();
        assert_eq!((first.outline.frames, first.outline.tiles.len()), (1, 1));
        // The next drawing fails: said, and the last stays, holding what it held.
        preview.failing = true;
        write(&mut writer, 1, 5.0);
        preview
            .catch_up(&*store.read(id).unwrap(), &mut said)
            .unwrap();
        assert_eq!(preview.drawing(), Some(first));
        let trouble: Vec<&Said> = said.iter().filter(|s| s.trouble).collect();
        assert_eq!(trouble.len(), 1, "{said:?}");
        assert!(
            trouble[0]
                .text
                .contains("couldn't be drawn, so its last drawing stays")
        );
        assert!(trouble[0].text.contains("on purpose"));
        // Drawn again as it next catches up, with nothing new; and the scan goes on.
        preview.failing = false;
        preview
            .catch_up(&*store.read(id).unwrap(), &mut said)
            .unwrap();
        let again = preview.drawing().unwrap();
        assert_eq!((again.outline.frames, again.outline.tiles.len()), (2, 2));
        write(&mut writer, 2, 10.0);
        preview
            .catch_up(&*store.read(id).unwrap(), &mut said)
            .unwrap();
        let now = preview.drawing().unwrap();
        assert_eq!((now.outline.frames, now.outline.tiles.len()), (3, 3));
    }

    fn plane(frame: u64, height: Option<(f64, u32)>) -> Plane {
        Plane {
            frame,
            height,
            stage: None,
            meta: FrameMeta::default(),
        }
    }

    fn middle(planes: Vec<Plane>) -> u64 {
        let site = Site {
            index: 0,
            column: None,
            row: None,
        };
        let stack = Stack {
            site,
            planes,
            shown: None,
            tried: None,
        };
        stack.middle().frame
    }

    #[test]
    fn a_site_is_shown_by_the_middle_of_its_stack_the_upper_of_two() {
        assert_eq!(middle(vec![plane(0, None)]), 0);
        // Taken from the top down: by their offsets, not their frames.
        let down = |n: u64| {
            (0..n)
                .map(|k| plane(k, Some((2.0 - k as f64, k as u32))))
                .collect::<Vec<_>>()
        };
        assert_eq!(middle(down(1)), 0);
        assert_eq!(middle(down(2)), 0, "offsets 2 and 1: the upper is frame 0");
        assert_eq!(middle(down(3)), 1);
        assert_eq!(middle(down(5)), 2);
        // A frame at no plane goes first, and an offset that isn't a number at an end.
        let mixed = vec![
            plane(0, Some((f64::NAN, 0))),
            plane(1, None),
            plane(2, Some((1.0, 1))),
        ];
        assert_eq!(middle(mixed), 2);
        // The same offset twice: by the planes' numbers, then the frames.
        let same = vec![plane(4, Some((0.0, 1))), plane(3, Some((-0.0, 1)))];
        assert_eq!(middle(same), 4, "-0 and 0 alike: frame 3 then 4");
    }
}
