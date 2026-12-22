//! Card types: how the Gallery shows a kind of dataset. A card type names the fields its
//! cards show, the actions they offer, their downloads, and how the viewer opens them.
//!
//! A card type is data, so a workflow or an extension registers one (P0.13), from Rust or
//! Python, with no change to the app. [`CardType::card`] fills one in for a dataset, as the
//! `gallery` Thing lists it (P1.19), and [`card_for`] picks the type: one for the workflow
//! that made the dataset first, then one for its kind, then the kind's
//! [standard](CardType::standard) one. Every card can be deleted, so deleting isn't an action
//! here: the `gallery` Thing offers it.

use crate::artifact::Artifact;
use crate::dataset::{Dataset, DatasetKind, DatasetState};
use crate::name::{check_dataset_name, check_file_name};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tetera_core::units::duration_ms;
use tetera_core::{Error, Id, Result, UtcTime};

/// How the Gallery shows a kind of dataset.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CardType {
    /// Its ID, unique among card types: lower-case letters, digits, `_`, `-` and `.`.
    pub name: String,
    /// What the Gallery's filter calls it, such as `Capture`.
    pub title: String,
    /// Its icon: a Material Symbol's name, such as `photo_camera`.
    pub icon: String,
    /// The kinds of dataset it shows.
    pub kinds: Vec<DatasetKind>,
    /// Only the datasets this workflow made, by its ID, if one is given.
    #[serde(default)]
    pub workflow: Option<String>,
    /// The fields its cards show, in order. A field with no value for a dataset is left out.
    #[serde(default)]
    pub fields: Vec<Field>,
    /// What can be done with one of its datasets.
    #[serde(default)]
    pub actions: Vec<CardAction>,
    /// What can be downloaded of one.
    #[serde(default)]
    pub downloads: Vec<Download>,
    /// How the viewer opens one.
    pub viewer: Viewer,
}

/// A field of a card: its label, and where its value comes from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Field {
    /// What it is, such as `Position`.
    pub label: String,
    /// Where its value comes from.
    pub value: FieldValue,
}

/// Where a field's value comes from: the dataset, or its first frame's record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "from", rename_all = "snake_case")]
pub enum FieldValue {
    /// The frames written, and of how many planned.
    Frames,
    /// The frames' size, in pixels.
    Size,
    /// The bytes it takes.
    Bytes,
    /// When it was begun: a time, which the app shows in local time.
    Created,
    /// How long it took, once it is finished.
    Duration,
    /// Where the stage was for its first frame.
    Position,
    /// The objective of its first frame.
    Objective,
    /// Its first frame's exposure.
    Exposure,
    /// Its first frame's gain.
    Gain,
    /// A pixel's side at the sample.
    PixelSize,
    /// The workflow that made it.
    Workflow,
    /// A setting of the camera for its first frame, by its name.
    Setting {
        /// The setting's name, as the driver reports it.
        name: String,
    },
}

/// An action a card offers: an action of a Thing, invoked with the dataset's ID as its
/// input's `dataset`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CardAction {
    /// What its button says.
    pub label: String,
    /// The Thing, such as a workflow's.
    pub thing: String,
    /// The Thing's action.
    pub action: String,
    /// A question to answer before it runs.
    #[serde(default)]
    pub confirm: Option<String>,
    /// Shown as a secondary button.
    #[serde(default)]
    pub secondary: bool,
}

/// A download a card offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Download {
    /// What its button says.
    pub label: String,
    /// What is downloaded.
    pub file: Downloadable,
    /// Shown as a secondary button.
    #[serde(default)]
    pub secondary: bool,
}

/// What a download gives.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "of", rename_all = "snake_case")]
pub enum Downloadable {
    /// The whole dataset as a ZIP: its frames, records and artifacts.
    Archive,
    /// Its records, as JSON.
    Metadata,
    /// A frame's raw pixels.
    Frame {
        /// The frame's number.
        index: u64,
    },
    /// An artifact, by its name.
    Artifact {
        /// The artifact's name, such as `preview.jpg`.
        name: String,
    },
}

/// How the viewer opens a dataset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Viewer {
    /// It doesn't: the card is all there is.
    None,
    /// As one picture, an artifact, such as a capture's preview.
    Image {
        /// The artifact's name.
        artifact: String,
    },
    /// Its frames one at a time, with a slider through them.
    Frames,
    /// As a deep-zoom image, an artifact, such as a stitched scan (M4).
    DeepZoom {
        /// The artifact's name.
        artifact: String,
    },
}

/// A dataset's card, as the Gallery shows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Card {
    /// The dataset.
    pub dataset: Id<Dataset>,
    /// Its card type's name.
    pub card_type: String,
    /// The dataset's name.
    pub name: String,
    /// Its kind.
    pub kind: DatasetKind,
    /// Its state.
    pub state: DatasetState,
    /// When it was begun.
    pub created: UtcTime,
    /// Its thumbnail, if it has one.
    #[serde(default)]
    pub thumbnail: Option<Id<Artifact>>,
    /// Its fields that have a value.
    pub fields: Vec<CardField>,
    /// Its actions.
    pub actions: Vec<CardAction>,
    /// Its downloads.
    pub downloads: Vec<Download>,
    /// How the viewer opens it.
    pub viewer: Viewer,
    /// What the card tells of its state.
    pub messages: Vec<CardMessage>,
}

/// A field of a card, filled in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CardField {
    /// What it is.
    pub label: String,
    /// What it shows.
    pub value: Shown,
}

/// What a field shows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum Shown {
    /// Text, as it is.
    Text(String),
    /// A time, which the app shows in local time.
    Time(UtcTime),
}

/// A message on a card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CardMessage {
    /// How much it matters.
    pub level: Level,
    /// What it says.
    pub text: String,
}

/// How much a card's message matters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// Something to know.
    Info,
    /// Something not as it should be.
    Warning,
}

impl CardType {
    /// The standard card type of `kind`, for its datasets that no registered card type
    /// shows: named after the kind, its frames shown one at a time, downloaded whole.
    pub fn standard(kind: DatasetKind) -> Self {
        use FieldValue::*;
        let (title, icon, values): (&str, &str, &[FieldValue]) = match kind {
            DatasetKind::Capture => (
                "Capture",
                "photo_camera",
                &[Size, Position, Objective, Exposure, Created],
            ),
            DatasetKind::Burst => (
                "Burst",
                "burst_mode",
                &[Frames, Size, Exposure, Created, Duration],
            ),
            DatasetKind::Stack => (
                "Z-stack",
                "stacks",
                &[Frames, Size, Position, Objective, Created],
            ),
            DatasetKind::Scan => (
                "Scan",
                "grid_on",
                &[Frames, Size, Objective, PixelSize, Created, Duration],
            ),
            DatasetKind::Sequence => ("Sequence", "timelapse", &[Frames, Size, Created, Duration]),
            DatasetKind::Result => ("Result", "auto_awesome", &[Frames, Workflow, Created]),
        };
        Self {
            name: kind.name().to_string(),
            title: title.to_string(),
            icon: icon.to_string(),
            kinds: vec![kind],
            workflow: None,
            fields: values.iter().map(Field::standard).collect(),
            actions: Vec::new(),
            downloads: vec![Download {
                label: "Everything (ZIP)".to_string(),
                file: Downloadable::Archive,
                secondary: false,
            }],
            viewer: Viewer::Frames,
        }
    }

    /// Whether it may be registered: its name an ID, its title and labels names, its icon a
    /// symbol's name, at least one kind, and its actions' and artifacts' names ones.
    pub fn check(&self) -> Result<()> {
        let bad = |why: String| {
            Err(Error::invalid_argument(format!(
                "card type {:?}: {why}",
                self.name
            )))
        };
        let id = |s: &str| {
            s.starts_with(|c: char| c.is_ascii_lowercase())
                && s.len() <= 64
                && s.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "_-.".contains(c))
        };
        if !id(&self.name) {
            return bad("its name is lower-case letters, digits, `_`, `-` and `.`".into());
        }
        if !id(&self.icon) || self.icon.contains(['-', '.']) {
            return bad(format!("{:?} isn't a symbol's name", self.icon));
        }
        if self.kinds.is_empty() {
            return bad("it shows no kind of dataset".into());
        }
        let labels = self.fields.iter().map(|f| &f.label);
        let labels = labels.chain(self.actions.iter().map(|a| &a.label));
        for label in labels
            .chain(self.downloads.iter().map(|d| &d.label))
            .chain([&self.title])
        {
            check_dataset_name(label)
                .map_err(|e| e.context(format!("card type {:?}", self.name)))?;
        }
        for action in &self.actions {
            if action.thing.is_empty() || action.action.is_empty() {
                return bad(format!(
                    "action {:?} names no Thing or no action",
                    action.label
                ));
            }
        }
        let artifacts = self.downloads.iter().filter_map(|d| match &d.file {
            Downloadable::Artifact { name } => Some(name),
            _ => None,
        });
        let viewed = match &self.viewer {
            Viewer::Image { artifact } | Viewer::DeepZoom { artifact } => Some(artifact),
            Viewer::None | Viewer::Frames => None,
        };
        for name in artifacts.chain(viewed) {
            check_file_name("an artifact", name)?;
        }
        Ok(())
    }

    /// Whether it shows `dataset`: of one of its kinds, and made by its workflow if it names
    /// one.
    pub fn shows(&self, dataset: &Dataset) -> bool {
        self.kinds.contains(&dataset.kind)
            && self
                .workflow
                .as_ref()
                .is_none_or(|w| dataset.workflow.as_ref() == Some(w))
    }

    /// `dataset`'s card, of this type.
    pub fn card(&self, dataset: &Dataset) -> Card {
        let fields = self.fields.iter().filter_map(|f| {
            f.value.of(dataset).map(|value| CardField {
                label: f.label.clone(),
                value,
            })
        });
        Card {
            dataset: dataset.id,
            card_type: self.name.clone(),
            name: dataset.name.clone(),
            kind: dataset.kind,
            state: dataset.state,
            created: dataset.created,
            thumbnail: dataset.thumbnail,
            fields: fields.collect(),
            actions: self.actions.clone(),
            downloads: self.downloads.clone(),
            viewer: self.viewer.clone(),
            messages: messages(dataset),
        }
    }
}

/// `dataset`'s card, of the first of `types` made for its workflow, else the first for its
/// kind, else its kind's standard type.
pub fn card_for(types: &[CardType], dataset: &Dataset) -> Card {
    let mut showing = types.iter().filter(|t| t.shows(dataset));
    let first = showing.clone().next();
    match showing.find(|t| t.workflow.is_some()).or(first) {
        Some(card_type) => card_type.card(dataset),
        None => CardType::standard(dataset.kind).card(dataset),
    }
}

impl Field {
    /// The field that shows `value`, with its usual label.
    pub fn standard(value: &FieldValue) -> Self {
        let label = match value {
            FieldValue::Frames => "Frames",
            FieldValue::Size => "Size",
            FieldValue::Bytes => "Size on disk",
            FieldValue::Created => "Taken",
            FieldValue::Duration => "Duration",
            FieldValue::Position => "Position",
            FieldValue::Objective => "Objective",
            FieldValue::Exposure => "Exposure",
            FieldValue::Gain => "Gain",
            FieldValue::PixelSize => "Pixel size",
            FieldValue::Workflow => "Made by",
            FieldValue::Setting { name } => name,
        };
        Self {
            label: label.to_string(),
            value: value.clone(),
        }
    }
}

impl FieldValue {
    /// Its value for `dataset`, if it has one.
    pub fn of(&self, dataset: &Dataset) -> Option<Shown> {
        let first = dataset.first.as_ref();
        let text = match self {
            Self::Frames => match dataset.planned {
                Some(planned) => format!("{} of {planned}", dataset.frames),
                None => dataset.frames.to_string(),
            },
            Self::Size => dataset
                .shape
                .map(|s| format!("{} × {} px", s.width, s.height))?,
            Self::Bytes => bytes(dataset.bytes),
            Self::Created => return Some(Shown::Time(dataset.created)),
            Self::Duration => {
                let took = dataset.finished?.nanos_since(dataset.created);
                duration(u64::try_from(took).ok()?)
            }
            Self::Position => {
                let at = first?.record.stage?;
                format!("({:.1}, {:.1}, {:.1}) µm", at.x.0, at.y.0, at.z.0)
            }
            Self::Objective => {
                let objective = first?.record.objective.as_ref()?;
                match objective.numerical_aperture {
                    Some(na) => format!("{}, NA {na:.2}", objective.name),
                    None => objective.name.clone(),
                }
            }
            Self::Exposure => format!("{} ms", rounded(duration_ms(first?.meta.exposure), 3)),
            Self::Gain => format!("{}×", rounded(first?.meta.gain, 2)),
            Self::PixelSize => format!("{} µm", rounded(dataset.pixel_size?.0, 3)),
            Self::Workflow => dataset.workflow.clone()?,
            Self::Setting { name } => match first?.record.camera.settings.get(name)? {
                serde_json::Value::String(s) => s.clone(),
                other => other.to_string(),
            },
        };
        Some(Shown::Text(text))
    }
}

/// What a card tells of `dataset`'s state: nothing once it is complete.
fn messages(dataset: &Dataset) -> Vec<CardMessage> {
    let held = match dataset.planned {
        Some(planned) => format!("{} of {planned} frames", dataset.frames),
        None if dataset.frames == 1 => "1 frame".to_string(),
        None => format!("{} frames", dataset.frames),
    };
    let (level, text) = match dataset.state {
        DatasetState::Complete => return Vec::new(),
        DatasetState::Writing => (Level::Info, format!("Being written: {held} so far.")),
        DatasetState::Incomplete => {
            let why = dataset.reason.as_deref().unwrap_or("it was stopped");
            (Level::Warning, format!("Incomplete ({why}): {held}."))
        }
    };
    vec![CardMessage { level, text }]
}

/// `v` to at most `places` decimal places, without trailing zeros.
fn rounded(v: f64, places: i32) -> f64 {
    let scale = 10f64.powi(places);
    (v * scale).round() / scale
}

/// `n` bytes, in decimal units.
fn bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["kB", "MB", "GB", "TB", "PB"];
    if n < 1_000 {
        return format!("{n} B");
    }
    let mut value = n as f64 / 1_000.0;
    let mut unit = 0;
    while value >= 1_000.0 && unit < UNITS.len() - 1 {
        value /= 1_000.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

/// `nanos` as seconds, minutes and seconds, or hours and minutes.
fn duration(nanos: u64) -> String {
    let secs = nanos / 1_000_000_000;
    match secs {
        0..60 => format!("{} s", rounded(nanos as f64 / 1e9, 1)),
        60..3_600 => format!("{} min {:02} s", secs / 60, secs % 60),
        _ => format!("{} h {:02} min", secs / 3_600, secs / 60 % 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dataset::{DatasetSpec, FrameShape};
    use crate::record::{FrameEntry, FrameRecord, ObjectiveRecord};
    use std::time::Duration;
    use tetera_core::frame::FrameMeta;
    use tetera_core::{PixelFormat, StagePos, Um};

    fn capture() -> Dataset {
        let shape = FrameShape::new(PixelFormat::Mono8, 5_472, 3_648).unwrap();
        let mut spec = DatasetSpec::new("Kidney", DatasetKind::Capture).with_shape(shape);
        spec.workflow = Some("capture".into());
        let created = UtcTime::from_unix_nanos(1_766_000_000_000_000_000);
        let mut dataset = Dataset::begun(Id::new(), Id::new(), &spec, created);
        dataset.frames = 1;
        dataset.first = Some(FrameEntry {
            index: 0,
            meta: FrameMeta {
                exposure: Duration::from_micros(12_500),
                gain: 2.0,
                ..FrameMeta::default()
            },
            record: FrameRecord {
                stage: Some(StagePos::new(Um(10.0), Um(-5.5), Um(2.0))),
                objective: Some(ObjectiveRecord {
                    name: "20× Plan".into(),
                    magnification: 20.0,
                    numerical_aperture: Some(0.4),
                    pixel_size: None,
                }),
                ..FrameRecord::default()
            },
        });
        dataset
    }

    fn texts(card: &Card) -> Vec<(String, String)> {
        let text = |f: &CardField| match &f.value {
            Shown::Text(t) => t.clone(),
            Shown::Time(t) => t.to_string(),
        };
        card.fields
            .iter()
            .map(|f| (f.label.clone(), text(f)))
            .collect()
    }

    #[test]
    fn a_capture_shows_how_it_was_taken() {
        let mut dataset = capture();
        dataset.state = DatasetState::Complete;
        let card = card_for(&[], &dataset);
        assert_eq!(card.card_type, "capture");
        let pairs = |p: &[(&str, &str)]| -> Vec<(String, String)> {
            p.iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect()
        };
        assert_eq!(
            texts(&card),
            pairs(&[
                ("Size", "5472 × 3648 px"),
                ("Position", "(10.0, -5.5, 2.0) µm"),
                ("Objective", "20× Plan, NA 0.40"),
                ("Exposure", "12.5 ms"),
                ("Taken", "2025-12-17T19:33:20Z"),
            ])
        );
        assert!(card.messages.is_empty());
        dataset.first = None;
        let fields = texts(&CardType::standard(DatasetKind::Capture).card(&dataset));
        assert_eq!(fields.len(), 2, "what isn't known is left out: {fields:?}");
    }

    #[test]
    fn a_card_tells_what_isnt_finished() {
        let mut dataset = capture();
        dataset.kind = DatasetKind::Burst;
        dataset.planned = Some(10);
        dataset.frames = 6;
        let writing = card_for(&[], &dataset);
        assert_eq!(writing.messages[0].level, Level::Info);
        assert!(
            writing.messages[0].text.contains("6 of 10"),
            "{:?}",
            writing.messages
        );
        dataset.state = DatasetState::Incomplete;
        dataset.reason = Some("cancelled".into());
        dataset.finished = Some(dataset.created.saturating_add(Duration::from_secs(125)));
        let stopped = card_for(&[], &dataset);
        assert_eq!(
            stopped.messages[0].text,
            "Incomplete (cancelled): 6 of 10 frames."
        );
        let fields = texts(&stopped);
        assert!(
            fields.contains(&("Duration".into(), "2 min 05 s".into())),
            "{fields:?}"
        );
    }

    #[test]
    fn a_workflows_own_card_type_comes_first() {
        let dataset = capture();
        let mut kind_only = CardType::standard(DatasetKind::Capture);
        kind_only.name = "any_capture".into();
        let mut own = kind_only.clone();
        own.name = "capture_with_preview".into();
        own.workflow = Some("capture".into());
        own.viewer = Viewer::Image {
            artifact: "preview.jpg".into(),
        };
        let types = [kind_only.clone(), own.clone()];
        assert_eq!(card_for(&types, &dataset).card_type, "capture_with_preview");
        assert_eq!(card_for(&types[..1], &dataset).card_type, "any_capture");
        own.workflow = Some("snake_scan".into());
        assert!(!own.shows(&dataset));
        assert_eq!(card_for(&[own], &dataset).card_type, "capture");
    }

    #[test]
    fn a_card_type_is_checked_before_it_is_registered() {
        for kind in DatasetKind::ALL {
            assert!(CardType::standard(kind).check().is_ok(), "{kind:?}");
        }
        let good = CardType::standard(DatasetKind::Scan);
        let mut cases = vec![good.clone(); 5];
        cases[0].name = "Scan".into();
        cases[1].icon = "grid-on".into();
        cases[2].kinds.clear();
        cases[3].viewer = Viewer::DeepZoom {
            artifact: "a/b.dzi".into(),
        };
        cases[4].actions.push(CardAction {
            label: "Stitch".into(),
            thing: String::new(),
            action: "stitch".into(),
            confirm: None,
            secondary: false,
        });
        for bad in cases {
            assert!(bad.check().is_err(), "{bad:?}");
        }
        let json = serde_json::to_value(&good).unwrap();
        assert_eq!(json["fields"][0]["value"]["from"], "frames");
        assert_eq!(json["downloads"][0]["file"]["of"], "archive");
        assert_eq!(serde_json::from_value::<CardType>(json).unwrap(), good);
    }

    #[test]
    fn sizes_and_durations_read_as_people_say_them() {
        assert_eq!(bytes(999), "999 B");
        assert_eq!(bytes(39_923_712), "39.9 MB");
        assert_eq!(bytes(2_500_000_000_000), "2.5 TB");
        assert_eq!(duration(12_340_000_000), "12.3 s");
        assert_eq!(duration(3_725_000_000_000), "1 h 02 min");
    }
}
