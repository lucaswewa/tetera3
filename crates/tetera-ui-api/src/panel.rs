//! Panels: what a device, a workflow or an extension shows the app, as plain data. A
//! [`Panel`] is a list of [`Element`]s, each a [`Kind`] and, optionally, the
//! [`Condition`] under which it shows. Groups hold elements, so a panel nests. The app's
//! renderers (P1.12) draw every kind from the JSON Schema that [`Panel::schema`] gives,
//! checked in as `schema/panel.schema.json`, with an example of each kind beside it.
//!
//! Inputs are bound to properties by name ([`Binding`]); a [`Button`] invokes an action by
//! name, with its input. Names are checked when a panel is checked, and
//! [`Panel::mark_missing`] marks the elements whose Thing lacks what they name.

use crate::condition::{Binding, Condition};
use crate::text::RichText;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// A panel: its elements, from the top.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct Panel {
    /// Its elements, from the top.
    pub elements: Vec<Element>,
}

impl Panel {
    /// A panel of `elements`.
    pub fn new(elements: Vec<Element>) -> Self {
        Self { elements }
    }

    /// The JSON Schema of a panel, as `schema/panel.schema.json` holds it.
    pub fn schema() -> Value {
        schemars::schema_for!(Panel).to_value()
    }
}

/// One element of a panel: what it is, and when it shows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct Element {
    /// What it is, by its `kind`.
    #[serde(flatten)]
    pub kind: Kind,
    /// When it shows: always, unless set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<Condition>,
}

impl Element {
    /// Shows it only while `condition` holds.
    pub fn when(mut self, condition: Condition) -> Self {
        self.when = Some(condition);
        self
    }
}

/// What an element is, serialised as its `kind`. More kinds may come: the app draws one it
/// doesn't know as a short note, and the rest of the panel as usual.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Kind {
    /// Elements together, in a column or a row, perhaps titled and folding.
    Group(Group),
    /// A number with a unit, limits and a step.
    Number(Number),
    /// A whole number.
    Integer(Integer),
    /// Text entered.
    Text(TextField),
    /// On or off.
    Toggle(Toggle),
    /// One of a list.
    Select(Select),
    /// A number between two limits, dragged.
    Slider(Slider),
    /// A button that invokes an action.
    Button(Button),
    /// How far something has come.
    Progress(ProgressBar),
    /// A property's value, read only.
    Value(ReadOnly),
    /// A paragraph of help, with bullets.
    Help(Help),
    /// A camera's small live stream.
    Stream(Stream),
}

impl Kind {
    /// Its name, as it serialises: `group`, `number`, and so on.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Group(_) => "group",
            Self::Number(_) => "number",
            Self::Integer(_) => "integer",
            Self::Text(_) => "text",
            Self::Toggle(_) => "toggle",
            Self::Select(_) => "select",
            Self::Slider(_) => "slider",
            Self::Button(_) => "button",
            Self::Progress(_) => "progress",
            Self::Value(_) => "value",
            Self::Help(_) => "help",
            Self::Stream(_) => "stream",
        }
    }
}

macro_rules! element_from {
    ($($kind:ident($ty:ident)),* $(,)?) => {$(
        impl From<$ty> for Element {
            fn from(kind: $ty) -> Self {
                Element { kind: Kind::$kind(kind), when: None }
            }
        }
    )*};
}

element_from!(
    Group(Group),
    Number(Number),
    Integer(Integer),
    Text(TextField),
    Toggle(Toggle),
    Select(Select),
    Slider(Slider),
    Button(Button),
    Progress(ProgressBar),
    Value(ReadOnly),
    Help(Help),
    Stream(Stream),
);

/// How a group lays out its elements.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Layout {
    /// One below another.
    #[default]
    Column,
    /// Side by side, wrapping when there's no room.
    Row,
}

/// Whether a group folds away under its title.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Fold {
    /// It doesn't fold.
    #[default]
    Fixed,
    /// It folds, and is open at first.
    Open,
    /// It folds, and is closed at first.
    Closed,
}

/// Elements together: a section of a panel, or a row within one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct Group {
    /// Its title, shown above it: needed if it folds, which opens and closes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// How it lays out its elements.
    #[serde(default, skip_serializing_if = "crate::is_default")]
    pub layout: Layout,
    /// Whether it folds.
    #[serde(default, skip_serializing_if = "crate::is_default")]
    pub fold: Fold,
    /// What it holds, at least one element. Groups nest at most four deep.
    pub elements: Vec<Element>,
}

impl Group {
    /// A section titled `title`: `elements` one below another.
    pub fn section(title: &str, elements: Vec<Element>) -> Self {
        Self::column(elements).title(title)
    }

    /// `elements` one below another, untitled, as one of the columns of a row.
    pub fn column(elements: Vec<Element>) -> Self {
        Self {
            title: None,
            layout: Layout::Column,
            fold: Fold::Fixed,
            elements,
        }
    }

    /// `elements` side by side, untitled.
    pub fn row(elements: Vec<Element>) -> Self {
        Self {
            layout: Layout::Row,
            ..Self::column(elements)
        }
    }

    /// Titles it `title`.
    pub fn title(mut self, title: &str) -> Self {
        self.title = Some(title.to_owned());
        self
    }

    /// Folds it under its title, open or closed at first.
    pub fn fold(mut self, fold: Fold) -> Self {
        self.fold = fold;
        self
    }
}

/// What every input shares: its property, its label, its help, and how it is written.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct Field {
    /// The property it shows and writes.
    #[serde(flatten)]
    pub bind: Binding,
    /// What it is labelled.
    pub label: String,
    /// A sentence of help, shown with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub help: Option<String>,
    /// Read the property again this many ms after writing it, for hardware that adjusts
    /// what it's given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_back_ms: Option<u32>,
    /// Whether its Thing lacks the property, so it is drawn as broken.
    #[serde(default, skip_serializing_if = "crate::is_false")]
    pub broken: bool,
}

impl Field {
    fn new(bind: impl Into<Binding>, label: &str) -> Self {
        Self {
            bind: bind.into(),
            label: label.to_owned(),
            help: None,
            read_back_ms: None,
            broken: false,
        }
    }
}

/// The setters every input shares: import it to call them, as in
/// `Number::new("gain", "Gain").help("…")`.
pub trait Input: Sized {
    /// Its field.
    fn field(&mut self) -> &mut Field;

    /// Shows `help` with it.
    fn help(mut self, help: &str) -> Self {
        self.field().help = Some(help.to_owned());
        self
    }

    /// Reads its property again `after_ms` after writing it.
    fn read_back(mut self, after_ms: u32) -> Self {
        self.field().read_back_ms = Some(after_ms);
        self
    }
}

macro_rules! input {
    ($($ty:ident),*) => {$(
        impl Input for $ty {
            fn field(&mut self) -> &mut Field {
                &mut self.field
            }
        }
    )*};
}

input!(Number, Integer, TextField, Toggle, Select, Slider);

/// How a number is entered.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InputStyle {
    /// As a number.
    #[default]
    Default,
    /// A number of seconds, as hours, minutes and seconds.
    DurationHms,
}

/// A number with a unit, limits and a step.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct Number {
    /// Its property, label and help.
    #[serde(flatten)]
    pub field: Field,
    /// Its unit, for people, such as `ms` or `µm`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    /// The least it takes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    /// The most it takes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    /// The step its input moves by, more than 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<f64>,
    /// How it is entered.
    #[serde(default, skip_serializing_if = "crate::is_default")]
    pub input: InputStyle,
}

impl Number {
    /// An input for the number `bind`, labelled `label`.
    pub fn new(bind: impl Into<Binding>, label: &str) -> Self {
        Self {
            field: Field::new(bind, label),
            unit: None,
            min: None,
            max: None,
            step: None,
            input: InputStyle::Default,
        }
    }

    /// Shows it in `unit`.
    pub fn unit(mut self, unit: &str) -> Self {
        self.unit = Some(unit.to_owned());
        self
    }

    /// Takes values from `min` to `max`.
    pub fn range(mut self, min: f64, max: f64) -> Self {
        (self.min, self.max) = (Some(min), Some(max));
        self
    }

    /// Steps its input by `step`.
    pub fn step(mut self, step: f64) -> Self {
        self.step = Some(step);
        self
    }

    /// Enters a number of seconds as hours, minutes and seconds.
    pub fn duration_hms(mut self) -> Self {
        self.input = InputStyle::DurationHms;
        self
    }
}

/// A whole number.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct Integer {
    /// Its property, label and help.
    #[serde(flatten)]
    pub field: Field,
    /// Its unit, for people, such as `frames`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    /// The least it takes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<i64>,
    /// The most it takes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<i64>,
    /// The step its input moves by, 1 or more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<i64>,
}

impl Integer {
    /// An input for the whole number `bind`, labelled `label`.
    pub fn new(bind: impl Into<Binding>, label: &str) -> Self {
        Self {
            field: Field::new(bind, label),
            unit: None,
            min: None,
            max: None,
            step: None,
        }
    }

    /// Shows it in `unit`.
    pub fn unit(mut self, unit: &str) -> Self {
        self.unit = Some(unit.to_owned());
        self
    }

    /// Takes values from `min` to `max`.
    pub fn range(mut self, min: i64, max: i64) -> Self {
        (self.min, self.max) = (Some(min), Some(max));
        self
    }

    /// Steps its input by `step`.
    pub fn step(mut self, step: i64) -> Self {
        self.step = Some(step);
        self
    }
}

/// Text entered.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct TextField {
    /// Its property, label and help.
    #[serde(flatten)]
    pub field: Field,
    /// The most characters it takes, 1 or more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_length: Option<u32>,
    /// Whether it takes several lines.
    #[serde(default, skip_serializing_if = "crate::is_false")]
    pub multiline: bool,
}

impl TextField {
    /// An input for the text `bind`, labelled `label`.
    pub fn new(bind: impl Into<Binding>, label: &str) -> Self {
        Self {
            field: Field::new(bind, label),
            max_length: None,
            multiline: false,
        }
    }

    /// Takes at most `max` characters.
    pub fn max_length(mut self, max: u32) -> Self {
        self.max_length = Some(max);
        self
    }

    /// Takes several lines.
    pub fn multiline(mut self) -> Self {
        self.multiline = true;
        self
    }
}

/// On or off.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct Toggle {
    /// Its property, label and help.
    #[serde(flatten)]
    pub field: Field,
}

impl Toggle {
    /// A switch for the boolean `bind`, labelled `label`.
    pub fn new(bind: impl Into<Binding>, label: &str) -> Self {
        Self {
            field: Field::new(bind, label),
        }
    }
}

/// A value to choose, and its label.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct Choice {
    /// What it's called.
    pub label: String,
    /// The value.
    pub value: Value,
}

/// One of a list.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct Select {
    /// Its property, label and help.
    #[serde(flatten)]
    pub field: Field,
    /// The values to choose from, in this order: at least one, each value once.
    pub options: Vec<Choice>,
}

impl Select {
    /// A choice of `options`, each a label and its value, for `bind`, labelled `label`.
    pub fn new<'a, V: Into<Value>>(
        bind: impl Into<Binding>,
        label: &str,
        options: impl IntoIterator<Item = (&'a str, V)>,
    ) -> Self {
        let options = options.into_iter().map(|(label, value)| Choice {
            label: label.to_owned(),
            value: value.into(),
        });
        Self {
            field: Field::new(bind, label),
            options: options.collect(),
        }
    }
}

/// A number between two limits, dragged.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct Slider {
    /// Its property, label and help.
    #[serde(flatten)]
    pub field: Field,
    /// Its unit, for people, such as `%`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    /// Its left end.
    pub min: f64,
    /// Its right end, more than `min`.
    pub max: f64,
    /// The step it moves by, more than 0: continuous, unless set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<f64>,
}

impl Slider {
    /// A slider from `min` to `max` for the number `bind`, labelled `label`.
    pub fn new(bind: impl Into<Binding>, label: &str, min: f64, max: f64) -> Self {
        Self {
            field: Field::new(bind, label),
            unit: None,
            min,
            max,
            step: None,
        }
    }

    /// Shows it in `unit`.
    pub fn unit(mut self, unit: &str) -> Self {
        self.unit = Some(unit.to_owned());
        self
    }

    /// Moves it in steps of `step`.
    pub fn step(mut self, step: f64) -> Self {
        self.step = Some(step);
        self
    }
}

/// Where an action's progress shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProgressPlace {
    /// Beside the button.
    #[default]
    Inline,
    /// In a dialog, for a long action to watch.
    Dialog,
}

/// What a button says when its action succeeds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Success {
    /// This message.
    Message(String),
    /// The action's output.
    Output,
}

/// A button that invokes an action by name, with its input.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct Button {
    /// The Thing whose action it is, such as `stage`: the panel's own, unless named.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thing: Option<String>,
    /// The action's name, such as `move_to_origin`.
    pub action: String,
    /// What the button says.
    pub label: String,
    /// The action's input: its arguments by name, or any value its schema takes.
    #[serde(default = "empty_input", skip_serializing_if = "is_empty_input")]
    pub input: Value,
    /// A question to answer before it runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
    /// Where its progress shows.
    #[serde(default, skip_serializing_if = "crate::is_default")]
    pub progress: ProgressPlace,
    /// The camera whose small live stream its progress dialog shows, by its Thing's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream: Option<String>,
    /// Whether it can be cancelled while it runs.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub cancellable: bool,
    /// What to say when it succeeds: nothing, unless set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub success: Option<Success>,
    /// Whether the panel is described again once it succeeds, because the action changes
    /// what it shows.
    #[serde(default, skip_serializing_if = "crate::is_false")]
    pub refresh: bool,
    /// Shown as a secondary button, rather than a primary one.
    #[serde(default, skip_serializing_if = "crate::is_false")]
    pub secondary: bool,
    /// Whether its Thing lacks the action, so it is drawn as broken.
    #[serde(default, skip_serializing_if = "crate::is_false")]
    pub broken: bool,
}

impl Button {
    /// A button labelled `label` that invokes the panel's own Thing's action `action`.
    pub fn new(action: &str, label: &str) -> Self {
        Self {
            thing: None,
            action: action.to_owned(),
            label: label.to_owned(),
            input: empty_input(),
            confirm: None,
            progress: ProgressPlace::Inline,
            stream: None,
            cancellable: true,
            success: None,
            refresh: false,
            secondary: false,
            broken: false,
        }
    }

    /// Invokes the action of the Thing `thing` instead.
    pub fn on(mut self, thing: &str) -> Self {
        self.thing = Some(thing.to_owned());
        self
    }

    /// Invokes it with `input`.
    pub fn input(mut self, input: Value) -> Self {
        self.input = input;
        self
    }

    /// Asks `question` before it runs.
    pub fn confirm(mut self, question: &str) -> Self {
        self.confirm = Some(question.to_owned());
        self
    }

    /// Shows its progress in a dialog, with the small live stream of the camera `stream`,
    /// if given.
    pub fn in_dialog(mut self, stream: Option<&str>) -> Self {
        self.progress = ProgressPlace::Dialog;
        self.stream = stream.map(str::to_owned);
        self
    }

    /// Doesn't offer to cancel it.
    pub fn not_cancellable(mut self) -> Self {
        self.cancellable = false;
        self
    }

    /// Says `success` when it succeeds.
    pub fn on_success(mut self, success: Success) -> Self {
        self.success = Some(success);
        self
    }

    /// Describes the panel again when it succeeds.
    pub fn refresh(mut self) -> Self {
        self.refresh = true;
        self
    }

    /// Shows it as a secondary button.
    pub fn secondary(mut self) -> Self {
        self.secondary = true;
        self
    }
}

/// How far something has come: its property's value out of `max`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct ProgressBar {
    /// The property whose value it shows, a number from 0 to `max`.
    #[serde(flatten)]
    pub bind: Binding,
    /// What it is labelled.
    pub label: String,
    /// The value when it is done, more than 0: 1, unless set, for a fraction.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    /// Whether its Thing lacks the property, so it is drawn as broken.
    #[serde(default, skip_serializing_if = "crate::is_false")]
    pub broken: bool,
}

impl ProgressBar {
    /// A bar for the fraction `bind`, from 0 to 1, labelled `label`.
    pub fn new(bind: impl Into<Binding>, label: &str) -> Self {
        Self {
            bind: bind.into(),
            label: label.to_owned(),
            max: None,
            broken: false,
        }
    }

    /// Done when its value is `max`.
    pub fn max(mut self, max: f64) -> Self {
        self.max = Some(max);
        self
    }
}

/// A property's value, read only.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct ReadOnly {
    /// The property whose value it shows.
    #[serde(flatten)]
    pub bind: Binding,
    /// What it is labelled.
    pub label: String,
    /// Its unit, for people, such as `°C`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    /// How many decimal places a number shows: as it comes, unless set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decimals: Option<u8>,
    /// A sentence of help, shown with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub help: Option<String>,
    /// Whether its Thing lacks the property, so it is drawn as broken.
    #[serde(default, skip_serializing_if = "crate::is_false")]
    pub broken: bool,
}

impl ReadOnly {
    /// The value of `bind`, labelled `label`.
    pub fn new(bind: impl Into<Binding>, label: &str) -> Self {
        Self {
            bind: bind.into(),
            label: label.to_owned(),
            unit: None,
            decimals: None,
            help: None,
            broken: false,
        }
    }

    /// Shows it in `unit`.
    pub fn unit(mut self, unit: &str) -> Self {
        self.unit = Some(unit.to_owned());
        self
    }

    /// Shows a number to `places` decimal places.
    pub fn decimals(mut self, places: u8) -> Self {
        self.decimals = Some(places);
        self
    }

    /// Shows `help` with it.
    pub fn help(mut self, help: &str) -> Self {
        self.help = Some(help.to_owned());
        self
    }
}

/// A paragraph of help, with bullets after it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct Help {
    /// The paragraph.
    pub text: RichText,
    /// Bullets after it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bullets: Vec<RichText>,
}

impl Help {
    /// A paragraph of `text`.
    pub fn new(text: impl Into<RichText>) -> Self {
        Self {
            text: text.into(),
            bullets: Vec::new(),
        }
    }

    /// Adds `bullet` after the paragraph.
    pub fn bullet(mut self, bullet: impl Into<RichText>) -> Self {
        self.bullets.push(bullet.into());
        self
    }
}

/// A camera's small live stream.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct Stream {
    /// The camera's Thing: the instrument's camera, `camera`, unless named.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<String>,
    /// What it shows, in words, for those who can't see it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

impl Stream {
    /// The instrument's camera's stream.
    pub fn new() -> Self {
        Self::default()
    }

    /// The stream of the camera `thing` instead.
    pub fn of(mut self, thing: &str) -> Self {
        self.camera = Some(thing.to_owned());
        self
    }

    /// Describes it as `label`.
    pub fn label(mut self, label: &str) -> Self {
        self.label = Some(label.to_owned());
        self
    }
}

fn is_true(value: &bool) -> bool {
    *value
}

fn yes() -> bool {
    true
}

fn empty_input() -> Value {
    Value::Object(Map::new())
}

fn is_empty_input(input: &Value) -> bool {
    input.as_object().is_some_and(Map::is_empty)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn here(rest: &[&str]) -> PathBuf {
        let mut path = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        path.extend(rest);
        path
    }

    /// The schema, as it is checked in.
    fn published() -> String {
        serde_json::to_string_pretty(&Panel::schema()).unwrap() + "\n"
    }

    #[test]
    fn the_checked_in_schema_is_current() {
        let path = here(&["schema", "panel.schema.json"]);
        if std::env::var_os("TETERA_WRITE_SCHEMA").is_some() {
            std::fs::write(&path, published()).unwrap();
        }
        let checked_in = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(
            checked_in.replace("\r\n", "\n") == published(),
            "{} is stale: write it again with `$env:TETERA_WRITE_SCHEMA=1; cargo test -p \
             tetera-ui-api the_checked_in_schema_is_current`, and check it in",
            path.display()
        );
    }

    /// Each example under `schema/examples`, by name, in order.
    fn examples() -> Vec<(String, Value)> {
        let mut found = Vec::new();
        for entry in std::fs::read_dir(here(&["schema", "examples"])).unwrap() {
            let path = entry.unwrap().path();
            let text = std::fs::read_to_string(&path).unwrap();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let json = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{name}: {e}"));
            found.push((name, json));
        }
        found.sort_by(|a, b| a.0.cmp(&b.0));
        found
    }

    /// The kinds of element, as the schema names them.
    fn kinds() -> Vec<String> {
        let schema = Panel::schema();
        let kinds = schema["$defs"]["Element"]["oneOf"].as_array().unwrap();
        let name = |k: &Value| {
            k["properties"]["kind"]["const"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        kinds.iter().map(name).collect()
    }

    /// The kinds of every element in `elements` and the groups they hold, as `Kind::name`
    /// gives them, and as their JSON says.
    fn kinds_in(elements: &[Element], json: &Value, out: &mut Vec<(&'static str, String)>) {
        for (element, json) in elements.iter().zip(json.as_array().unwrap()) {
            out.push((
                element.kind.name(),
                json["kind"].as_str().unwrap().to_owned(),
            ));
            if let Kind::Group(group) = &element.kind {
                kinds_in(&group.elements, &json["elements"], out);
            }
        }
    }

    #[test]
    fn every_kind_has_an_example_and_every_example_a_kind() {
        let mut kinds = kinds();
        assert_eq!(kinds.len(), 12, "a kind was added: give it an example");
        kinds.sort();
        let names: Vec<String> = examples().into_iter().map(|(name, _)| name).collect();
        let expected: Vec<String> = kinds.iter().map(|k| format!("{k}.json")).collect();
        assert_eq!(
            names, expected,
            "schema/examples should hold one panel for each kind"
        );
    }

    #[test]
    fn every_example_reads_as_a_panel_and_writes_back_as_it_was() {
        for (name, json) in examples() {
            let panel: Panel = (serde_json::from_value(json.clone()))
                .unwrap_or_else(|e| panic!("{name} doesn't read as a panel: {e}"));
            let again = serde_json::to_value(&panel).unwrap();
            assert_eq!(again, json, "{name} writes back as it was");
            assert_eq!(panel.problems(), [], "{name} has problems");
            let mut found = Vec::new();
            kinds_in(&panel.elements, &json["elements"], &mut found);
            for (named, said) in &found {
                assert_eq!(named, said, "{name}: Kind::name disagrees with the JSON");
            }
            let kind = name.trim_end_matches(".json");
            assert!(
                found.iter().any(|(k, _)| *k == kind),
                "{name} has no {kind}"
            );
        }
    }

    #[test]
    fn a_kind_the_crate_doesnt_know_is_refused_and_named() {
        let json = r#"{"elements": [{"kind": "chart", "label": "Focus"}]}"#;
        let err = serde_json::from_str::<Panel>(json).unwrap_err().to_string();
        assert!(err.contains("unknown variant `chart`"), "{err}");
    }
}
