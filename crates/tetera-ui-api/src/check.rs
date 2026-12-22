//! Checking a panel. [`Panel::problems`] names everything wrong with one, each where it is;
//! [`Panel::check`] refuses one with any, as one error. [`Panel::affordances`] lists the
//! properties and actions a panel names, and [`Panel::mark_missing`] marks broken the
//! elements whose Thing lacks theirs, as microscope's panels did.
//!
//! ```
//! use tetera_ui_api::{Button, Number, Panel};
//!
//! let mut panel = Panel::new(vec![
//!     Number::new("exposure_ms", "Exposure").range(5.0, 1.0).into(),
//!     Button::new("no_such_action", "Go").into(),
//! ]);
//! let problems: Vec<String> = panel.problems().iter().map(|p| p.to_string()).collect();
//! assert_eq!(problems, ["/elements/0: its least, 5, is more than its most, 1"]);
//!
//! let missing = panel.mark_missing(|a| a.name != "no_such_action");
//! assert_eq!(missing[0].to_string(), "the action no_such_action");
//! ```

use crate::condition::Binding;
use crate::panel::{Element, Field, Fold, Kind, Panel};
use std::fmt;
use tetera_core::{Error, Result};

/// How deep groups nest: a group in a group in a group in a group, and no deeper.
pub const MAX_DEPTH: usize = 4;

/// The longest name a Thing, a property or an action may have.
pub const MAX_NAME: usize = 64;

/// One thing wrong with a panel: where, a JSON Pointer into it, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Problem {
    /// Where, such as `/elements/2/elements/0`.
    pub at: String,
    /// Why, in words.
    pub why: String,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.at, self.why)
    }
}

/// What kind of affordance a panel names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AffordanceKind {
    /// A property, which an input, a progress bar, a value or a condition reads.
    Property,
    /// An action, which a button invokes.
    Action,
}

/// A property or action a panel names: of the panel's own Thing, unless another is named.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub struct Affordance {
    /// Property or action.
    pub kind: AffordanceKind,
    /// The Thing named, if not the panel's own.
    pub thing: Option<String>,
    /// Its name.
    pub name: String,
}

impl Affordance {
    fn property(bind: &Binding) -> Self {
        Self {
            kind: AffordanceKind::Property,
            thing: bind.thing.clone(),
            name: bind.property.clone(),
        }
    }
}

impl fmt::Display for Affordance {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = match self.kind {
            AffordanceKind::Property => "property",
            AffordanceKind::Action => "action",
        };
        match &self.thing {
            Some(thing) => write!(f, "{thing}'s {kind} {}", self.name),
            None => write!(f, "the {kind} {}", self.name),
        }
    }
}

impl Panel {
    /// Everything wrong with it, each where it is: a name that isn't one, a label that is
    /// empty, limits that cross, a step that doesn't move, a choice offered twice, a group
    /// that holds nothing, or nests too deep, or folds with no title, an empty condition,
    /// and text with a control character or a link that isn't to the web.
    pub fn problems(&self) -> Vec<Problem> {
        let mut out = Vec::new();
        elements(&self.elements, "/elements", 0, &mut out);
        let problem = |(at, why)| Problem { at, why };
        out.into_iter().map(problem).collect()
    }

    /// Refuses it, as [`ErrorKind::InvalidArgument`](tetera_core::ErrorKind), if it has any
    /// problem: the error names every one, each as `<where>: <why>`, joined by `; `.
    pub fn check(&self) -> Result<()> {
        let problems = self.problems();
        if problems.is_empty() {
            return Ok(());
        }
        let all: Vec<String> = problems.iter().map(Problem::to_string).collect();
        Err(Error::invalid_argument(format!(
            "the panel has {} problem{}: {}",
            all.len(),
            if all.len() == 1 { "" } else { "s" },
            all.join("; ")
        )))
    }

    /// The properties and actions it names, each once, in the order it first names them.
    pub fn affordances(&self) -> Vec<Affordance> {
        let mut found = Vec::new();
        let mut add = |a: Affordance| {
            if !found.contains(&a) {
                found.push(a);
            }
        };
        each(&self.elements, &mut |element| {
            if let Some(when) = &element.when {
                when.reads()
                    .into_iter()
                    .for_each(|b| add(Affordance::property(b)));
            }
            if let Some(a) = named(&element.kind) {
                add(a);
            }
        });
        found
    }

    /// Marks broken each input, progress bar, value and button whose property or action
    /// `has` says its Thing lacks, so the app draws it as broken, and gives every
    /// affordance it lacks, conditions' properties too, for the log.
    pub fn mark_missing(&mut self, has: impl Fn(&Affordance) -> bool) -> Vec<Affordance> {
        let missing: Vec<Affordance> = (self.affordances().into_iter())
            .filter(|a| !has(a))
            .collect();
        each_mut(&mut self.elements, &mut |kind| {
            if named(kind).is_some_and(|a| missing.contains(&a)) {
                *broken(kind) = true;
            }
        });
        missing
    }
}

/// The affordance an element of this kind names, if any.
fn named(kind: &Kind) -> Option<Affordance> {
    Some(match kind {
        Kind::Number(k) => Affordance::property(&k.field.bind),
        Kind::Integer(k) => Affordance::property(&k.field.bind),
        Kind::Text(k) => Affordance::property(&k.field.bind),
        Kind::Toggle(k) => Affordance::property(&k.field.bind),
        Kind::Select(k) => Affordance::property(&k.field.bind),
        Kind::Slider(k) => Affordance::property(&k.field.bind),
        Kind::Progress(k) => Affordance::property(&k.bind),
        Kind::Value(k) => Affordance::property(&k.bind),
        Kind::Button(k) => Affordance {
            kind: AffordanceKind::Action,
            thing: k.thing.clone(),
            name: k.action.clone(),
        },
        Kind::Group(_) | Kind::Help(_) | Kind::Stream(_) => return None,
    })
}

/// The `broken` mark of an element that [`named`] something.
fn broken(kind: &mut Kind) -> &mut bool {
    match kind {
        Kind::Number(k) => &mut k.field.broken,
        Kind::Integer(k) => &mut k.field.broken,
        Kind::Text(k) => &mut k.field.broken,
        Kind::Toggle(k) => &mut k.field.broken,
        Kind::Select(k) => &mut k.field.broken,
        Kind::Slider(k) => &mut k.field.broken,
        Kind::Progress(k) => &mut k.broken,
        Kind::Value(k) => &mut k.broken,
        Kind::Button(k) => &mut k.broken,
        Kind::Group(_) | Kind::Help(_) | Kind::Stream(_) => {
            unreachable!("only an element that names something is marked")
        }
    }
}

/// Calls `f` with every element, groups before what they hold.
fn each<'a>(elements: &'a [Element], f: &mut dyn FnMut(&'a Element)) {
    for element in elements {
        f(element);
        if let Kind::Group(group) = &element.kind {
            each(&group.elements, f);
        }
    }
}

/// Calls `f` with every element's kind, to change it.
fn each_mut(elements: &mut [Element], f: &mut dyn FnMut(&mut Kind)) {
    for element in elements {
        f(&mut element.kind);
        if let Kind::Group(group) = &mut element.kind {
            each_mut(&mut group.elements, f);
        }
    }
}

type Found = Vec<(String, String)>;

fn elements(elements: &[Element], at: &str, depth: usize, out: &mut Found) {
    for (n, element) in elements.iter().enumerate() {
        let at = format!("{at}/{n}");
        kind(&element.kind, &at, depth, out);
        if let Some(when) = &element.when {
            when.problems(&format!("{at}/when"), out);
        }
    }
}

fn kind(kind: &Kind, at: &str, depth: usize, out: &mut Found) {
    let mut say = |why: String| out.push((at.to_owned(), why));
    match kind {
        Kind::Group(g) => {
            if depth + 1 > MAX_DEPTH {
                say(format!("groups nest more than {MAX_DEPTH} deep"));
            }
            if g.title.as_deref().is_some_and(blank) {
                say("its title is empty".into());
            }
            if g.fold != Fold::Fixed && g.title.is_none() {
                say("it folds, but has no title to open it by".into());
            }
            if g.elements.is_empty() {
                say("it holds nothing".into());
            }
            elements(&g.elements, &format!("{at}/elements"), depth + 1, out);
        }
        Kind::Number(k) => {
            field(&k.field, at, out);
            let mut say = |why: String| out.push((at.to_owned(), why));
            finite("least", k.min, &mut say);
            finite("most", k.max, &mut say);
            limits(k.min, k.max, &mut say);
            if let Some(step) = k.step.filter(|s| !(s.is_finite() && *s > 0.0)) {
                say(format!("its step, {step}, should be more than 0"));
            }
        }
        Kind::Integer(k) => {
            field(&k.field, at, out);
            let mut say = |why: String| out.push((at.to_owned(), why));
            limits(k.min, k.max, &mut say);
            if let Some(step) = k.step.filter(|s| *s < 1) {
                say(format!("its step, {step}, should be 1 or more"));
            }
        }
        Kind::Text(k) => {
            field(&k.field, at, out);
            if k.max_length == Some(0) {
                out.push((at.to_owned(), "it takes no characters".into()));
            }
        }
        Kind::Toggle(k) => field(&k.field, at, out),
        Kind::Select(k) => {
            field(&k.field, at, out);
            let mut say = |why: String| out.push((at.to_owned(), why));
            if k.options.is_empty() {
                say("it offers no options".into());
            }
            for (n, choice) in k.options.iter().enumerate() {
                if blank(&choice.label) {
                    say(format!("option {n}'s label is empty"));
                }
                let first = k.options.iter().position(|c| c.value == choice.value);
                if first != Some(n) {
                    say(format!("option {n} offers {} again", choice.value));
                }
            }
        }
        Kind::Slider(k) => {
            field(&k.field, at, out);
            let mut say = |why: String| out.push((at.to_owned(), why));
            if !(k.min.is_finite() && k.max.is_finite() && k.min < k.max) {
                say(format!("its ends, {} and {}, should rise", k.min, k.max));
            }
            if let Some(step) = k.step.filter(|s| !(s.is_finite() && *s > 0.0)) {
                say(format!("its step, {step}, should be more than 0"));
            }
        }
        Kind::Button(k) => {
            if let Some(thing) = &k.thing {
                name("its Thing", thing, &mut say);
            }
            name("its action", &k.action, &mut say);
            if blank(&k.label) {
                say("its label is empty".into());
            }
            if let Some(stream) = &k.stream {
                name("its stream's camera", stream, &mut say);
            }
        }
        Kind::Progress(k) => {
            binding(&k.bind, at, out);
            let mut say = |why: String| out.push((at.to_owned(), why));
            if blank(&k.label) {
                say("its label is empty".into());
            }
            if let Some(max) = k.max.filter(|m| !(m.is_finite() && *m > 0.0)) {
                say(format!("its most, {max}, should be more than 0"));
            }
        }
        Kind::Value(k) => {
            binding(&k.bind, at, out);
            if blank(&k.label) {
                out.push((at.to_owned(), "its label is empty".into()));
            }
        }
        Kind::Help(k) => {
            if k.text.spans().iter().all(|s| blank(&s.text)) {
                say("it says nothing".into());
            }
            for why in k.text.problems() {
                say(format!("its text: {why}"));
            }
            for (n, bullet) in k.bullets.iter().enumerate() {
                for why in bullet.problems() {
                    say(format!("bullet {n}: {why}"));
                }
            }
        }
        Kind::Stream(k) => {
            if let Some(camera) = &k.camera {
                name("its camera", camera, &mut say);
            }
        }
    }
}

fn field(field: &Field, at: &str, out: &mut Found) {
    binding(&field.bind, at, out);
    if blank(&field.label) {
        out.push((at.to_owned(), "its label is empty".into()));
    }
}

/// The problems of a binding at `at`.
pub(crate) fn binding(bind: &Binding, at: &str, out: &mut Found) {
    let mut say = |why: String| out.push((at.to_owned(), why));
    if let Some(thing) = &bind.thing {
        name("its Thing", thing, &mut say);
    }
    name("its property", &bind.property, &mut say);
}

fn limits<T: PartialOrd + fmt::Display + Copy>(
    min: Option<T>,
    max: Option<T>,
    say: &mut dyn FnMut(String),
) {
    if let (Some(min), Some(max)) = (min, max)
        && min > max
    {
        say(format!("its least, {min}, is more than its most, {max}"));
    }
}

fn finite(what: &str, value: Option<f64>, say: &mut dyn FnMut(String)) {
    if let Some(v) = value.filter(|v| !v.is_finite()) {
        say(format!("its {what}, {v}, isn't a number"));
    }
}

/// Says why `value` isn't a name, if it isn't: from 1 to [`MAX_NAME`] characters, an
/// ASCII letter, then ASCII letters, digits, `_`, `-` or `.`.
fn name(what: &str, value: &str, say: &mut dyn FnMut(String)) {
    let mut chars = value.chars();
    let first = chars.next().is_some_and(|c| c.is_ascii_alphabetic());
    let rest = chars.all(|c| c.is_ascii_alphanumeric() || "_-.".contains(c));
    if !(first && rest && value.len() <= MAX_NAME) {
        say(format!(
            "{what}, {value:?}, isn't a name: an ASCII letter, then up to {} ASCII letters, \
             digits, `_`, `-` or `.`",
            MAX_NAME - 1
        ));
    }
}

fn blank(text: &str) -> bool {
    text.trim().is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Binding, Button, Condition, Group, Help, Integer, Number, Select, Slider, Stream};

    fn problems(elements: Vec<Element>) -> Vec<String> {
        let panel = Panel::new(elements);
        panel.problems().iter().map(Problem::to_string).collect()
    }

    #[test]
    fn a_good_panel_has_no_problems() {
        let columns = Group::row(vec![
            Group::column(vec![Help::new("Left").into()]).into(),
            Group::column(vec![Help::new("Right").into()]).into(),
        ])
        .title("Two columns")
        .fold(Fold::Closed);
        let panel = Panel::new(vec![
            Group::section(
                "Camera",
                vec![
                    Number::new("exposure_ms", "Exposure")
                        .range(0.01, 1000.0)
                        .into(),
                    Group::row(vec![Button::new("snap", "Snap").into()]).into(),
                ],
            )
            .fold(Fold::Open)
            .into(),
            columns.into(),
            Stream::new().of("camera.2").into(),
        ]);
        assert_eq!(panel.problems(), []);
        assert!(panel.check().is_ok());
        let json = serde_json::to_value(&panel).unwrap();
        assert_eq!(json["elements"][1]["layout"], "row");
        assert_eq!(json["elements"][1]["elements"][0].get("layout"), None);
    }

    #[test]
    fn each_problem_is_named_where_it_is() {
        let deep = (0..=MAX_DEPTH).fold(Element::from(Help::new("deep")), |inner, _| {
            Group::row(vec![inner]).into()
        });
        let cases: Vec<(Element, &str)> = vec![
            (
                Number::new("", "x").into(),
                "its property, \"\", isn't a name",
            ),
            (
                Number::new("a b", "x").into(),
                "its property, \"a b\", isn't a name",
            ),
            (
                Number::new(Binding::of("9", "p"), "x").into(),
                "its Thing, \"9\", isn't a name",
            ),
            (Number::new("p", " ").into(), "its label is empty"),
            (
                Number::new("p", "x").range(2.0, 1.0).into(),
                "its least, 2, is more than its most, 1",
            ),
            (
                Number::new("p", "x").step(0.0).into(),
                "its step, 0, should be more than 0",
            ),
            (
                Number::new("p", "x").range(f64::NAN, 1.0).into(),
                "its least, NaN, isn't a number",
            ),
            (
                Integer::new("p", "x").range(3, 1).into(),
                "its least, 3, is more than its most, 1",
            ),
            (
                Integer::new("p", "x").step(0).into(),
                "its step, 0, should be 1 or more",
            ),
            (
                crate::TextField::new("p", "x").max_length(0).into(),
                "it takes no characters",
            ),
            (
                Select::new("p", "x", Vec::<(&str, i32)>::new()).into(),
                "it offers no options",
            ),
            (
                Select::new("p", "x", [("a", 1), ("b", 1)]).into(),
                "option 1 offers 1 again",
            ),
            (
                Select::new("p", "x", [("", 1)]).into(),
                "option 0's label is empty",
            ),
            (
                Slider::new("p", "x", 1.0, 1.0).into(),
                "its ends, 1 and 1, should rise",
            ),
            (
                Button::new("go", "Go").on("a/b").into(),
                "its Thing, \"a/b\", isn't a name",
            ),
            (Button::new("go", "").into(), "its label is empty"),
            (
                crate::ProgressBar::new("p", "x").max(0.0).into(),
                "its most, 0, should be more than 0",
            ),
            (Help::new("").into(), "it says nothing"),
            (Group::row(vec![]).into(), "it holds nothing"),
            (
                Group::row(vec![Help::new("a").into()])
                    .fold(Fold::Closed)
                    .into(),
                "it folds, but has no title",
            ),
            (deep, "groups nest more than 4 deep"),
        ];
        for (element, expected) in cases {
            let found = problems(vec![element]);
            assert!(
                found.iter().any(|p| p.contains(expected)),
                "expected {expected:?}, found {found:?}"
            );
        }
    }

    #[test]
    fn problems_in_groups_and_conditions_say_where() {
        let found = problems(vec![
            Help::new("fine").into(),
            Group::section(
                "Section",
                vec![
                    Help::new("fine").into(),
                    Element::from(Help::new("shown")).when(Condition::All(vec![])),
                    Element::from(Help::new("shown"))
                        .when(Condition::one_of("p", Vec::<i32>::new()).negate()),
                ],
            )
            .into(),
        ]);
        assert_eq!(
            found,
            [
                "/elements/1/elements/1/when/all: holds no conditions",
                "/elements/1/elements/2/when/not/one_of: offers no values",
            ]
        );
        let err = Panel::new(vec![Help::new("").into(), Group::row(vec![]).into()])
            .check()
            .unwrap_err();
        assert_eq!(err.kind(), tetera_core::ErrorKind::InvalidArgument);
        assert_eq!(
            err.to_string(),
            "the panel has 2 problems: /elements/0: it says nothing; /elements/1: it holds nothing"
        );
    }

    #[test]
    fn missing_affordances_are_marked_broken_and_named() {
        let mut panel = Panel::new(vec![
            Number::new("exposure_ms", "Exposure").into(),
            Group::row(vec![
                Element::from(Button::new("snap", "Snap"))
                    .when(Condition::equals(Binding::of("stage", "moving"), false)),
                Button::new("halt", "Halt").on("stage").into(),
                crate::ReadOnly::new("gone", "Gone").into(),
            ])
            .into(),
        ]);
        let names: Vec<String> = panel.affordances().iter().map(|a| a.to_string()).collect();
        assert_eq!(
            names,
            [
                "the property exposure_ms",
                "stage's property moving",
                "the action snap",
                "stage's action halt",
                "the property gone",
            ]
        );
        let own = ["exposure_ms", "snap"];
        let missing = panel.mark_missing(|a| a.thing.is_none() && own.contains(&a.name.as_str()));
        let missing: Vec<String> = missing.iter().map(|a| a.to_string()).collect();
        assert_eq!(
            missing,
            [
                "stage's property moving",
                "stage's action halt",
                "the property gone"
            ]
        );
        let json = serde_json::to_value(&panel).unwrap();
        assert_eq!(json.pointer("/elements/0/broken"), None);
        assert_eq!(json.pointer("/elements/1/elements/0/broken"), None);
        assert_eq!(json["elements"][1]["elements"][1]["broken"], true);
        assert_eq!(json["elements"][1]["elements"][2]["broken"], true);
    }
}
