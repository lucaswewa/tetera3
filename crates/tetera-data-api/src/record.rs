//! A frame's record: what the instrument was doing around it, beside the frame's own metadata
//! ([`FrameMeta`]: its device, exposure, gain, region, binning, and its times on both clocks).
//!
//! The camera, the illumination and the objective are recorded as they were, in this crate's
//! own types: a device by its [`Id<Device>`](tetera_core::frame::Device), which the HAL
//! gives each device it opens, with its name, its model and its settings by name. So this
//! crate needs nothing of `tetera-hal`, and a dataset reads back the same however the HAL's
//! types change later (ADR-0010).

use crate::dataset::DatasetKind;
use crate::name::check_dataset_name;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::Duration;
use tetera_core::frame::{Device, FrameMeta};
use tetera_core::{Error, Id, Result, StagePos, Um};

/// What is recorded of a frame as it is written, beside its own metadata.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FrameRecord {
    /// The camera, and its settings by name beyond those in the frame's metadata.
    pub camera: DeviceRecord,
    /// Where the stage was during the exposure, if there is a stage.
    #[serde(default)]
    pub stage: Option<StagePos>,
    /// The objective it was taken through, if that is known.
    #[serde(default)]
    pub objective: Option<ObjectiveRecord>,
    /// The lights, as they were.
    #[serde(default)]
    pub illumination: Vec<LightRecord>,
    /// Its place in its dataset's burst, stack, scan or sequence.
    #[serde(default)]
    pub place: Place,
    /// A name for it, given by its workflow, such as a scan site's.
    #[serde(default)]
    pub name: Option<String>,
    /// Whether its times were reckoned by the host, rather than given by the camera.
    #[serde(default)]
    pub estimated_times: bool,
    /// What decided a simulated frame: its specimen, its optics, the stage's true position.
    /// `None` for a real camera.
    #[serde(default)]
    pub simulation: Option<serde_json::Value>,
}

impl FrameRecord {
    /// Whether it may be written: its name, its objective's optics and its lights' levels.
    /// Its place is checked against its dataset's kind by [`DatasetKind::check_place`].
    pub fn check(&self) -> Result<()> {
        if let Some(name) = &self.name {
            check_dataset_name(name).map_err(|e| e.context("a frame's name"))?;
        }
        if let Some(objective) = &self.objective {
            objective.check()?;
        }
        for light in &self.illumination {
            if !(0.0..=1.0).contains(&light.level) {
                return Err(Error::invalid_argument(format!(
                    "light {:?}'s level is 0 to 1, not {}",
                    light.name, light.level
                )));
            }
        }
        Ok(())
    }
}

/// A device as it was: which one, and its settings.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DeviceRecord {
    /// The device, as the HAL opened it, if it was one.
    #[serde(default)]
    pub device: Option<Id<Device>>,
    /// Its role or name in the configuration, such as `camera`.
    pub name: String,
    /// What it is, as its driver says: its make, model and serial number.
    #[serde(default)]
    pub model: String,
    /// Its settings by name, as the driver reports them: its mode, bit depth, black level,
    /// white balance and vendor features.
    #[serde(default)]
    pub settings: BTreeMap<String, serde_json::Value>,
}

/// An objective, as it was.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ObjectiveRecord {
    /// Its name, such as `20× Plan`.
    pub name: String,
    /// Its magnification.
    pub magnification: f64,
    /// Its numerical aperture, if it is known.
    #[serde(default)]
    pub numerical_aperture: Option<f64>,
    /// A pixel's side at the sample through it, if it is known.
    #[serde(default)]
    pub pixel_size: Option<Um>,
}

impl ObjectiveRecord {
    /// Whether its optics are ones: a magnification and an aperture above zero, and a pixel's
    /// side too.
    pub fn check(&self) -> Result<()> {
        let positive = |v: f64| v.is_finite() && v > 0.0;
        let aperture = self.numerical_aperture.is_none_or(positive);
        let pixel = self.pixel_size.is_none_or(|Um(s)| positive(s));
        if positive(self.magnification) && aperture && pixel {
            return Ok(());
        }
        Err(Error::invalid_argument(format!(
            "objective {:?}: its magnification, aperture and pixel size are each above 0",
            self.name
        )))
    }
}

/// A light, as it was.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LightRecord {
    /// The device, as the HAL opened it, if it was one.
    #[serde(default)]
    pub device: Option<Id<Device>>,
    /// Its role or name in the configuration, such as `transmitted`.
    pub name: String,
    /// Whether it was on.
    pub on: bool,
    /// Its level, from 0 to 1.
    pub level: f64,
    /// Whether it was flashed for this frame.
    #[serde(default)]
    pub flash: bool,
}

/// A frame's place in its dataset: in a burst, in a stack, at a scan's site, at a point of a
/// sequence, or several of these at once, as a scan of stacks is. A capture's is empty.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Place {
    /// Its number in a burst, from 0.
    #[serde(default)]
    pub burst: Option<u32>,
    /// Its plane in a stack.
    #[serde(default)]
    pub plane: Option<Plane>,
    /// Its site in a scan.
    #[serde(default)]
    pub site: Option<Site>,
    /// Its point in a sequence.
    #[serde(default)]
    pub point: Option<TimePoint>,
}

/// A plane of a stack.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Plane {
    /// Its number, from 0, the lowest first.
    pub index: u32,
    /// Its height above the stack's centre.
    pub offset: Um,
}

/// A site of a scan.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Site {
    /// Its number, from 0, in the order it was visited.
    pub index: u32,
    /// Its column in the scan's grid, if it has one.
    #[serde(default)]
    pub column: Option<u32>,
    /// Its row in the scan's grid, if it has one.
    #[serde(default)]
    pub row: Option<u32>,
}

/// A point of a sequence.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TimePoint {
    /// Its number, from 0.
    pub index: u32,
    /// The time since the sequence began, in ms.
    #[serde(with = "tetera_core::units::ms")]
    #[schemars(with = "f64")]
    pub elapsed: Duration,
}

impl Place {
    /// The place in a burst numbered `n`.
    pub fn burst(n: u32) -> Self {
        Self {
            burst: Some(n),
            ..Self::default()
        }
    }

    /// The place of plane `index` of a stack, `offset` above its centre.
    pub fn plane(index: u32, offset: Um) -> Self {
        Self {
            plane: Some(Plane { index, offset }),
            ..Self::default()
        }
    }

    /// The place of site `index` of a scan, in no grid.
    pub fn site(index: u32) -> Self {
        Self {
            site: Some(Site {
                index,
                column: None,
                row: None,
            }),
            ..Self::default()
        }
    }

    /// The place of point `index` of a sequence, `elapsed` after it began.
    pub fn point(index: u32, elapsed: Duration) -> Self {
        Self {
            point: Some(TimePoint { index, elapsed }),
            ..Self::default()
        }
    }

    /// What makes it one place: its numbers, as no two frames of a dataset share them.
    pub fn key(&self) -> [Option<u32>; 4] {
        [
            self.burst,
            self.plane.map(|p| p.index),
            self.site.map(|s| s.index),
            self.point.map(|p| p.index),
        ]
    }
}

impl DatasetKind {
    /// Whether a frame at `place` may be in a dataset of this kind. A capture's frame has no
    /// place; a burst's has its number alone; a stack's its plane alone; a scan's its site,
    /// and a plane if it is a scan of stacks; a sequence's its point, and a site or a plane
    /// if it is a sequence of scans or stacks. A result's may have any.
    pub fn check_place(self, place: &Place) -> Result<()> {
        let has = [
            place.burst.is_some(),
            place.plane.is_some(),
            place.site.is_some(),
            place.point.is_some(),
        ];
        // For each kind, which of burst, plane, site and point a place needs, and may have.
        let (needs, may) = match self {
            Self::Capture => ([false; 4], [false; 4]),
            Self::Burst => ([true, false, false, false], [true, false, false, false]),
            Self::Stack => ([false, true, false, false], [false, true, false, false]),
            Self::Scan => ([false, false, true, false], [false, true, true, false]),
            Self::Sequence => ([false, false, false, true], [false, true, true, true]),
            Self::Result => ([false; 4], [true; 4]),
        };
        // What it lacks first, then what it has that it may not.
        let lacks = (0..4)
            .find(|&i| needs[i] && !has[i])
            .map(|i| ("needs a", i));
        let extra = (0..4).find(|&i| has[i] && !may[i]).map(|i| ("has no", i));
        let Some((why, i)) = lacks.or(extra) else {
            return Ok(());
        };
        let names = ["burst number", "plane", "site", "point"];
        let kind = self.name();
        Err(Error::invalid_argument(format!(
            "a frame of a {kind} {why} {}",
            names[i]
        )))
    }
}

/// A frame of a dataset as it was written: its place in the dataset, its metadata, and its
/// record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FrameEntry {
    /// Its number in the dataset, from 0, in the order it was written.
    pub index: u64,
    /// Its own metadata, as its camera gave it.
    pub meta: FrameMeta,
    /// What was recorded of it.
    pub record: FrameRecord,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_kind_takes_its_own_places() {
        use DatasetKind::*;
        let mm = Duration::from_secs(60);
        let scan_of_stacks = Place {
            plane: Some(Plane {
                index: 2,
                offset: Um(4.0),
            }),
            ..Place::site(7)
        };
        let sequence_of_scans = Place {
            point: Some(TimePoint {
                index: 1,
                elapsed: mm,
            }),
            ..Place::site(0)
        };
        let fits = [
            (Capture, Place::default()),
            (Burst, Place::burst(3)),
            (Stack, Place::plane(0, Um(-10.0))),
            (Scan, Place::site(4)),
            (Scan, scan_of_stacks),
            (Sequence, Place::point(2, mm)),
            (Sequence, sequence_of_scans),
            (Result, scan_of_stacks),
            (Result, Place::default()),
        ];
        for (kind, place) in fits {
            assert!(kind.check_place(&place).is_ok(), "{kind:?} at {place:?}");
        }
        let misfits = [
            (Capture, Place::burst(0), "has no burst"),
            (Burst, Place::default(), "needs a burst"),
            (Stack, Place::site(1), "needs a plane"),
            (Scan, Place::burst(1), "needs a site"),
            (
                Scan,
                Place {
                    burst: Some(0),
                    ..Place::site(0)
                },
                "has no burst",
            ),
            (Sequence, Place::plane(1, Um(0.0)), "needs a point"),
        ];
        for (kind, place, why) in misfits {
            let refused = kind.check_place(&place).unwrap_err().to_string();
            assert!(refused.contains(why), "{kind:?} at {place:?}: {refused}");
        }
    }

    #[test]
    fn a_place_is_known_by_its_numbers() {
        let a = Place::plane(3, Um(1.0));
        let b = Place::plane(3, Um(2.0));
        assert_eq!(a.key(), b.key(), "the offset doesn't make another plane");
        assert_ne!(Place::burst(3).key(), a.key());
        assert_eq!(Place::default().key(), [None; 4]);
    }

    #[test]
    fn a_record_is_checked() {
        let mut record = FrameRecord::default();
        assert!(record.check().is_ok());
        record.illumination.push(LightRecord {
            device: None,
            name: "transmitted".into(),
            on: true,
            level: 1.5,
            flash: false,
        });
        assert!(record.check().unwrap_err().to_string().contains("0 to 1"));
        record.illumination[0].level = 0.5;
        record.objective = Some(ObjectiveRecord {
            name: "20×".into(),
            magnification: 20.0,
            numerical_aperture: Some(0.0),
            pixel_size: None,
        });
        assert!(record.check().is_err());
        record.objective.as_mut().unwrap().numerical_aperture = Some(0.4);
        record.name = Some("\u{7}".into());
        assert!(record.check().is_err());
    }

    #[test]
    fn a_record_round_trips_with_its_times_in_milliseconds() {
        let record = FrameRecord {
            camera: DeviceRecord {
                device: Some(Id::new()),
                name: "camera".into(),
                model: "Tucsen MIChrome 20".into(),
                settings: [("black_level".into(), serde_json::json!(64))].into(),
            },
            stage: Some(StagePos::new(Um(10.0), Um(-5.5), Um(2.25))),
            place: Place::point(4, Duration::from_millis(12_500)),
            estimated_times: true,
            ..FrameRecord::default()
        };
        let json = serde_json::to_value(&record).unwrap();
        assert_eq!(json["place"]["point"]["elapsed"], 12_500.0);
        assert_eq!(serde_json::from_value::<FrameRecord>(json).unwrap(), record);
        let sparse: FrameRecord =
            serde_json::from_value(serde_json::json!({"camera": {"name": "camera"}})).unwrap();
        assert_eq!(sparse.place, Place::default());
    }
}
