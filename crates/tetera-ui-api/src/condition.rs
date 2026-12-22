//! Bindings and conditions: an element is bound to a property by name, and shows only while
//! its condition, if it has one, holds for the properties' values.
//!
//! ```
//! use serde_json::{Value, json};
//! use tetera_ui_api::{Binding, Condition};
//!
//! let manual = Condition::equals("auto_exposure", false).and(Condition::not_equals("mode", "off"));
//! let values = |binding: &Binding| match binding.property.as_str() {
//!     "auto_exposure" => json!(false),
//!     "mode" => json!("live"),
//!     _ => Value::Null,
//! };
//! assert!(manual.holds(&values));
//! ```

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A property, by name: of the panel's own Thing, unless another is named.
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[non_exhaustive]
pub struct Binding {
    /// The Thing whose property it is, such as `camera`: the panel's own, unless named.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thing: Option<String>,
    /// The property's name, such as `exposure_ms`.
    pub property: String,
}

impl Binding {
    /// The panel's own Thing's property `property`.
    pub fn own(property: &str) -> Self {
        Self {
            thing: None,
            property: property.to_owned(),
        }
    }

    /// The property `property` of the Thing `thing`.
    pub fn of(thing: &str, property: &str) -> Self {
        Self {
            thing: Some(thing.to_owned()),
            property: property.to_owned(),
        }
    }
}

impl From<&str> for Binding {
    fn from(property: &str) -> Self {
        Self::own(property)
    }
}

/// When an element shows: a test of properties' values, which the app makes again each time
/// one of them changes. A property whose value isn't known yet reads as `null`. Numbers
/// compare by value, so `1` equals `1.0`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Condition {
    /// The property has this value.
    Equals {
        /// The property.
        #[serde(flatten)]
        bind: Binding,
        /// The value.
        value: Value,
    },
    /// The property has one of these values.
    OneOf {
        /// The property.
        #[serde(flatten)]
        bind: Binding,
        /// The values, at least one.
        values: Vec<Value>,
    },
    /// Every one of these holds: at least one.
    All(Vec<Condition>),
    /// At least one of these holds: at least one.
    Any(Vec<Condition>),
    /// This doesn't hold.
    Not(Box<Condition>),
}

impl Condition {
    /// The property `bind` has the value `value`.
    pub fn equals(bind: impl Into<Binding>, value: impl Into<Value>) -> Self {
        Self::Equals {
            bind: bind.into(),
            value: value.into(),
        }
    }

    /// The property `bind` hasn't the value `value`.
    pub fn not_equals(bind: impl Into<Binding>, value: impl Into<Value>) -> Self {
        Self::equals(bind, value).negate()
    }

    /// The property `bind` has one of `values`.
    pub fn one_of<V: Into<Value>>(
        bind: impl Into<Binding>,
        values: impl IntoIterator<Item = V>,
    ) -> Self {
        Self::OneOf {
            bind: bind.into(),
            values: values.into_iter().map(Into::into).collect(),
        }
    }

    /// This and `other` both hold.
    pub fn and(self, other: Condition) -> Self {
        match self {
            Self::All(mut all) => {
                all.push(other);
                Self::All(all)
            }
            first => Self::All(vec![first, other]),
        }
    }

    /// This or `other` holds.
    pub fn or(self, other: Condition) -> Self {
        match self {
            Self::Any(mut any) => {
                any.push(other);
                Self::Any(any)
            }
            first => Self::Any(vec![first, other]),
        }
    }

    /// This doesn't hold.
    pub fn negate(self) -> Self {
        Self::Not(Box::new(self))
    }

    /// Whether it holds, where `value` gives each property's value: `null` if it isn't
    /// known. The app's renderers (P1.12) decide the same way.
    pub fn holds(&self, value: &dyn Fn(&Binding) -> Value) -> bool {
        match self {
            Self::Equals { bind, value: v } => same(&value(bind), v),
            Self::OneOf { bind, values } => {
                let now = value(bind);
                values.iter().any(|v| same(&now, v))
            }
            Self::All(all) => all.iter().all(|c| c.holds(value)),
            Self::Any(any) => any.iter().any(|c| c.holds(value)),
            Self::Not(not) => !not.holds(value),
        }
    }

    /// The properties it reads, each once, in the order it first reads them.
    pub fn reads(&self) -> Vec<&Binding> {
        let mut found = Vec::new();
        self.each(&mut |bind| {
            if !found.contains(&bind) {
                found.push(bind);
            }
        });
        found
    }

    fn each<'a>(&'a self, f: &mut dyn FnMut(&'a Binding)) {
        match self {
            Self::Equals { bind, .. } | Self::OneOf { bind, .. } => f(bind),
            Self::All(cs) | Self::Any(cs) => cs.iter().for_each(|c| c.each(f)),
            Self::Not(c) => c.each(f),
        }
    }

    /// What is wrong with it, each with where in it, a JSON Pointer from `at`.
    pub(crate) fn problems(&self, at: &str, out: &mut Vec<(String, String)>) {
        match self {
            Self::Equals { bind, .. } => crate::check::binding(bind, &format!("{at}/equals"), out),
            Self::OneOf { bind, values } => {
                let at = format!("{at}/one_of");
                crate::check::binding(bind, &at, out);
                if values.is_empty() {
                    out.push((at, "offers no values".into()));
                }
            }
            Self::All(cs) | Self::Any(cs) => {
                let at = format!(
                    "{at}/{}",
                    if matches!(self, Self::All(_)) {
                        "all"
                    } else {
                        "any"
                    }
                );
                if cs.is_empty() {
                    out.push((at.clone(), "holds no conditions".into()));
                }
                for (n, c) in cs.iter().enumerate() {
                    c.problems(&format!("{at}/{n}"), out);
                }
            }
            Self::Not(c) => c.problems(&format!("{at}/not"), out),
        }
    }
}

/// Whether two values are the same, numbers by value.
fn same(a: &Value, b: &Value) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(a), Some(b)) => a == b,
        _ => a == b,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn values(binding: &Binding) -> Value {
        match (binding.thing.as_deref(), binding.property.as_str()) {
            (None, "mode") => json!("manual"),
            (None, "frames") => json!(10),
            (Some("stage"), "moving") => json!(true),
            _ => Value::Null,
        }
    }

    #[test]
    fn conditions_hold_as_they_say() {
        let cases = [
            (Condition::equals("mode", "manual"), true),
            (Condition::equals("mode", "auto"), false),
            (Condition::not_equals("mode", "auto"), true),
            (Condition::equals("frames", 10.0), true),
            (
                Condition::equals(Binding::of("stage", "moving"), true),
                true,
            ),
            (Condition::equals("moving", true), false),
            (Condition::equals("unknown", Value::Null), true),
            (Condition::one_of("mode", ["auto", "manual"]), true),
            (Condition::one_of("mode", ["auto", "off"]), false),
            (
                Condition::equals("mode", "manual").and(Condition::equals("frames", 9)),
                false,
            ),
            (
                Condition::equals("mode", "auto").or(Condition::equals("frames", 10)),
                true,
            ),
            (
                Condition::equals("mode", "manual")
                    .and(Condition::equals("frames", 10))
                    .and(Condition::not_equals("unknown", 1)),
                true,
            ),
        ];
        for (condition, holds) in cases {
            assert_eq!(condition.holds(&values), holds, "{condition:?}");
        }
    }

    #[test]
    fn a_condition_serialises_by_what_it_tests() {
        let condition = Condition::equals(Binding::of("stage", "moving"), false)
            .and(Condition::one_of("mode", ["a", "b"]).negate());
        let json = serde_json::to_value(&condition).unwrap();
        assert_eq!(
            json,
            json!({"all": [
                {"equals": {"thing": "stage", "property": "moving", "value": false}},
                {"not": {"one_of": {"property": "mode", "values": ["a", "b"]}}}
            ]})
        );
        assert_eq!(
            serde_json::from_value::<Condition>(json).unwrap(),
            condition
        );
        let reads: Vec<_> = condition.reads().into_iter().cloned().collect();
        assert_eq!(
            reads,
            [Binding::of("stage", "moving"), Binding::own("mode")]
        );
    }
}
