//! A value checked against a JSON Schema, saying where in the value each problem is. A
//! recipe's check checks a node's parameters with it (ADR-0009), and settings given as a
//! schema alone have their values checked with it (ADR-0011). It checks a subset of draft
//! 2020-12: what `schemars` writes for Rust types, and no more.
//!
//! - **Checked:** `$ref` within the schema, `type`, `enum`, `const`, the numbers' bounds,
//!   strings' lengths, arrays' `items`, `prefixItems`, sizes and `uniqueItems`, objects'
//!   `required`, `properties` and `additionalProperties`, and `allOf`, `anyOf`, `oneOf`
//!   and `not`.
//! - **Read as annotations,** which constrain nothing: `$schema`, `$defs`, `$comment`,
//!   `title`, `description`, `default`, `examples`, `deprecated`, `readOnly`, `writeOnly`
//!   and `format`, which draft 2020-12 reads as an annotation too. What a format means is
//!   left to whatever reads the value, such as a node's own reading of its parameters.
//! - **Refused:** every other keyword, a keyword whose value has the wrong shape, and a
//!   `$ref` that leads outside the schema or nowhere. A schema with any of these is refused
//!   whole by [`unsupported`], and [`validate`] passes no value against it, so no schema
//!   is ever checked in part.
//! - **An integer** is one JSON wrote without a fraction or an exponent, as serde reads
//!   one: `1.0` isn't.
//!
//! ```
//! use serde_json::json;
//! use tetera_core::schema;
//!
//! let gain = json!({"type": "object", "properties": {"gain": {"type": "number", "maximum": 8}}});
//! let faults = schema::validate(&gain, &json!({"gain": 9}));
//! assert_eq!(faults[0].to_string(), "/gain: it is 9, more than its most, 8");
//! assert!(schema::validate(&gain, &json!({"gain": 2.5})).is_empty());
//!
//! // A keyword outside the subset refuses the schema whole.
//! let named = json!({"type": "string", "pattern": "^a"});
//! assert_eq!(schema::unsupported(&named)[0].pointer, "/pattern");
//! assert!(!schema::validate(&named, &json!("a")).is_empty());
//! ```

use serde_json::{Map, Value};
use std::fmt;

/// One way a value fails its schema, or a schema steps outside the subset: where in it, a
/// JSON Pointer, and what, in words. It shows as `<pointer>: <message>`, or the message
/// alone where the pointer is to the whole.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Fault {
    /// Where, as a JSON Pointer: `/levels/0/black`, or empty for the whole.
    pub pointer: String,
    /// What, in words, of the thing at the pointer: `it is a string, not an integer`.
    pub message: String,
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.pointer.as_str() {
            "" => f.write_str(&self.message),
            at => write!(f, "{at}: {}", self.message),
        }
    }
}

/// What a keyword's value must be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    /// Any JSON value.
    Any,
    /// `true` or `false`.
    Flag,
    /// A string.
    Text,
    /// A number.
    Number,
    /// A whole number of 0 or more.
    Count,
    /// An array of strings.
    Texts,
    /// An array.
    Values,
    /// One of JSON's types, or a non-empty array of them.
    Types,
    /// A reference within the schema: `#` and a JSON Pointer that leads somewhere.
    Ref,
    /// A schema.
    Schema,
    /// A non-empty array of schemas.
    Schemas,
    /// An object whose members are schemas.
    SchemaMap,
}

/// The subset: each keyword [`validate`] checks or reads as an annotation, with the shape
/// of its value. Anything else is refused.
const KEYWORDS: [(&str, Shape); 33] = {
    use Shape::*;
    [
        // Checked.
        ("$ref", Ref),
        ("type", Types),
        ("enum", Values),
        ("const", Any),
        ("minimum", Number),
        ("maximum", Number),
        ("exclusiveMinimum", Number),
        ("exclusiveMaximum", Number),
        ("minLength", Count),
        ("maxLength", Count),
        ("items", Schema),
        ("prefixItems", Schemas),
        ("minItems", Count),
        ("maxItems", Count),
        ("uniqueItems", Flag),
        ("required", Texts),
        ("properties", SchemaMap),
        ("additionalProperties", Schema),
        ("allOf", Schemas),
        ("anyOf", Schemas),
        ("oneOf", Schemas),
        ("not", Schema),
        // Read as annotations.
        ("$schema", Text),
        ("$defs", SchemaMap),
        ("$comment", Text),
        ("title", Text),
        ("description", Text),
        ("default", Any),
        ("examples", Values),
        ("deprecated", Flag),
        ("readOnly", Flag),
        ("writeOnly", Flag),
        ("format", Text),
    ]
};

/// JSON's types, as a schema's `type` names them.
const TYPES: [&str; 7] = [
    "null", "boolean", "integer", "number", "string", "array", "object",
];

/// Where `schema` steps outside the subset [`validate`] checks: each keyword it doesn't
/// support, each keyword's value of the wrong shape, and each `$ref` that leads outside the
/// schema or nowhere. Each fault's pointer is into the schema.
pub fn unsupported(schema: &Value) -> Vec<Fault> {
    let mut faults = Vec::new();
    walk(schema, schema, "", &mut faults);
    faults
}

fn walk(root: &Value, schema: &Value, at: &str, out: &mut Vec<Fault>) {
    let members = match schema {
        Value::Object(members) => members,
        Value::Bool(_) => return,
        _ => {
            let why = format!("`#{at}` isn't a schema: it should be an object or a boolean");
            return out.push(fault(at, why));
        }
    };
    for (key, value) in members {
        let here = format!("{at}/{}", token(key));
        let Some(&(_, shape)) = KEYWORDS.iter().find(|(k, _)| k == key) else {
            let why = format!(
                "`{key}` at `#{at}` is outside the subset of JSON Schema this check supports"
            );
            out.push(fault(&here, why));
            continue;
        };
        let wrong = |what: &str| fault(&here, format!("`{key}` at `#{at}` should be {what}"));
        match shape {
            Shape::Any => {}
            Shape::Flag if !value.is_boolean() => out.push(wrong("true or false")),
            Shape::Text if !value.is_string() => out.push(wrong("a string")),
            Shape::Number if !value.is_number() => out.push(wrong("a number")),
            Shape::Count if !value.is_u64() => out.push(wrong("a whole number")),
            Shape::Values if !value.is_array() => out.push(wrong("an array")),
            Shape::Texts => {
                if !value
                    .as_array()
                    .is_some_and(|a| a.iter().all(Value::is_string))
                {
                    out.push(wrong("an array of strings"));
                }
            }
            Shape::Types => {
                let names: Vec<Option<&str>> = match value {
                    Value::String(one) => vec![Some(one.as_str())],
                    Value::Array(many) if !many.is_empty() => {
                        many.iter().map(Value::as_str).collect()
                    }
                    _ => vec![None],
                };
                if !names.iter().all(|n| n.is_some_and(|n| TYPES.contains(&n))) {
                    let types: Vec<String> = TYPES.iter().map(ToString::to_string).collect();
                    let what = format!(
                        "one of JSON's types, or an array of them: {}",
                        either(&types)
                    );
                    out.push(wrong(&what));
                }
            }
            Shape::Ref => match value.as_str() {
                Some(r) if r.strip_prefix('#').and_then(|p| root.pointer(p)).is_some() => {}
                Some(r) => {
                    let why =
                        format!("`$ref` at `#{at}` refers to `{r}`, which isn't in the schema");
                    out.push(fault(&here, why));
                }
                None => out.push(wrong("a string")),
            },
            Shape::Schema => walk(root, value, &here, out),
            Shape::Schemas => match value.as_array() {
                Some(all) if !all.is_empty() => {
                    for (i, s) in all.iter().enumerate() {
                        walk(root, s, &format!("{here}/{i}"), out);
                    }
                }
                _ => out.push(wrong("a non-empty array of schemas")),
            },
            Shape::SchemaMap => match value.as_object() {
                Some(all) => {
                    for (name, s) in all {
                        walk(root, s, &format!("{here}/{}", token(name)), out);
                    }
                }
                None => out.push(wrong("an object of schemas")),
            },
            _ => {}
        }
    }
}

/// Every way `value` fails `schema`; none if it passes. A schema outside the subset fails
/// every value, with what [`unsupported`] found.
pub fn validate(schema: &Value, value: &Value) -> Vec<Fault> {
    let refused = unsupported(schema);
    if !refused.is_empty() {
        let refused = refused.into_iter();
        return refused
            .map(|f| fault("", format!("its schema can't be checked: {}", f.message)))
            .collect();
    }
    let mut faults = Vec::new();
    Validator { root: schema }.check(schema, value, "", &mut faults);
    faults
}

struct Validator<'s> {
    root: &'s Value,
}

fn fault(pointer: &str, message: impl Into<String>) -> Fault {
    Fault {
        pointer: pointer.to_string(),
        message: message.into(),
    }
}

/// What a JSON value is, as a schema's `type` names it, with its article.
fn kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(n) if n.is_i64() || n.is_u64() => "an integer",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "an array",
        Value::Object(_) => "an object",
    }
}

fn is_type(value: &Value, name: &str) -> bool {
    match name {
        "null" => value.is_null(),
        "boolean" => value.is_boolean(),
        "integer" => value.is_i64() || value.is_u64(),
        "number" => value.is_number(),
        "string" => value.is_string(),
        "array" => value.is_array(),
        "object" => value.is_object(),
        _ => true,
    }
}

fn with_article(name: &str) -> String {
    match name {
        "null" => "null".into(),
        "integer" | "array" | "object" => format!("an {name}"),
        other => format!("a {other}"),
    }
}

/// Names in backticks: `` `a`, `b` or `c` ``.
fn either(names: &[String]) -> String {
    match names {
        [] => "nothing".into(),
        [one] => format!("`{one}`"),
        [rest @ .., last] => {
            let rest: Vec<String> = rest.iter().map(|n| format!("`{n}`")).collect();
            format!("{} or `{last}`", rest.join(", "))
        }
    }
}

fn token(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}

impl<'s> Validator<'s> {
    fn check(&self, schema: &'s Value, value: &Value, at: &str, out: &mut Vec<Fault>) {
        let schema = match schema {
            Value::Object(schema) => schema,
            Value::Bool(false) => return out.push(fault(at, "nothing may be here")),
            _ => return,
        };
        // [`unsupported`] has seen that every reference leads somewhere.
        let target = schema.get("$ref").and_then(Value::as_str);
        if let Some(target) = target.and_then(|r| self.root.pointer(r.strip_prefix('#')?)) {
            self.check(target, value, at, out);
        }
        if let Some(types) = schema.get("type") {
            let names: Vec<&str> = match types {
                Value::String(one) => vec![one.as_str()],
                Value::Array(many) => many.iter().filter_map(Value::as_str).collect(),
                _ => Vec::new(),
            };
            if !names.is_empty() && !names.iter().any(|t| is_type(value, t)) {
                let wanted: Vec<String> = names.iter().map(|t| with_article(t)).collect();
                let wanted = wanted.join(" or ");
                return out.push(fault(at, format!("it is {}, not {wanted}", kind(value))));
            }
        }
        if let Some(allowed) = schema.get("enum").and_then(Value::as_array)
            && !allowed.contains(value)
        {
            let names: Vec<String> = allowed.iter().map(Value::to_string).collect();
            out.push(fault(at, format!("it is {value}, not {}", either(&names))));
        }
        if let Some(only) = schema.get("const")
            && only != value
        {
            out.push(fault(at, format!("it is {value}, not {only}")));
        }
        match value {
            Value::Number(n) => {
                Self::number(schema, n.as_f64().unwrap_or(f64::NAN), value, at, out)
            }
            Value::String(s) => Self::string(schema, s, at, out),
            Value::Array(items) => self.array(schema, items, at, out),
            Value::Object(members) => self.object(schema, members, at, out),
            Value::Null | Value::Bool(_) => {}
        }
        self.combinations(schema, value, at, out);
    }

    fn number(schema: &Map<String, Value>, n: f64, value: &Value, at: &str, out: &mut Vec<Fault>) {
        let bound = |key: &str| schema.get(key).and_then(Value::as_f64);
        if let Some(least) = bound("minimum")
            && n < least
        {
            out.push(fault(
                at,
                format!("it is {value}, less than its least, {least}"),
            ));
        }
        if let Some(most) = bound("maximum")
            && n > most
        {
            out.push(fault(
                at,
                format!("it is {value}, more than its most, {most}"),
            ));
        }
        if let Some(above) = bound("exclusiveMinimum")
            && n <= above
        {
            out.push(fault(
                at,
                format!("it is {value}, and must be more than {above}"),
            ));
        }
        if let Some(below) = bound("exclusiveMaximum")
            && n >= below
        {
            out.push(fault(
                at,
                format!("it is {value}, and must be less than {below}"),
            ));
        }
    }

    fn string(schema: &Map<String, Value>, s: &str, at: &str, out: &mut Vec<Fault>) {
        let chars = s.chars().count() as u64;
        let bound = |key: &str| schema.get(key).and_then(Value::as_u64);
        if let Some(least) = bound("minLength")
            && chars < least
        {
            out.push(fault(
                at,
                format!("it is {chars} characters, fewer than {least}"),
            ));
        }
        if let Some(most) = bound("maxLength")
            && chars > most
        {
            out.push(fault(
                at,
                format!("it is {chars} characters, more than {most}"),
            ));
        }
    }

    fn array(
        &self,
        schema: &'s Map<String, Value>,
        items: &[Value],
        at: &str,
        out: &mut Vec<Fault>,
    ) {
        let prefix = schema.get("prefixItems").and_then(Value::as_array);
        let prefixed = prefix.map_or(0, Vec::len);
        for (i, item) in items.iter().enumerate() {
            let item_at = format!("{at}/{i}");
            match prefix.and_then(|p| p.get(i)) {
                Some(s) => self.check(s, item, &item_at, out),
                None if i >= prefixed => {
                    if let Some(s) = schema.get("items") {
                        self.check(s, item, &item_at, out);
                    }
                }
                None => {}
            }
        }
        let n = items.len() as u64;
        let bound = |key: &str| schema.get(key).and_then(Value::as_u64);
        if let Some(least) = bound("minItems")
            && n < least
        {
            out.push(fault(at, format!("it has {n} items, fewer than {least}")));
        }
        if let Some(most) = bound("maxItems")
            && n > most
        {
            out.push(fault(at, format!("it has {n} items, more than {most}")));
        }
        let unique = schema.get("uniqueItems") == Some(&Value::Bool(true));
        if unique
            && items
                .iter()
                .enumerate()
                .any(|(i, a)| items[..i].contains(a))
        {
            out.push(fault(at, "it has an item twice"));
        }
    }

    fn object(
        &self,
        schema: &'s Map<String, Value>,
        members: &Map<String, Value>,
        at: &str,
        out: &mut Vec<Fault>,
    ) {
        let properties = schema.get("properties").and_then(Value::as_object);
        for name in schema
            .get("required")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(name) = name.as_str()
                && !members.contains_key(name)
            {
                out.push(fault(&format!("{at}/{}", token(name)), "it is missing"));
            }
        }
        let extra = schema.get("additionalProperties");
        for (name, member) in members {
            let member_at = format!("{at}/{}", token(name));
            match (properties.and_then(|p| p.get(name)), extra) {
                (Some(s), _) => self.check(s, member, &member_at, out),
                (None, Some(Value::Bool(false))) => {
                    let mut known: Vec<String> = properties
                        .into_iter()
                        .flat_map(|p| p.keys().cloned())
                        .collect();
                    known.sort();
                    let message = format!("`{name}` isn't one it takes: {}", either(&known));
                    out.push(fault(&member_at, message));
                }
                (None, Some(s)) => self.check(s, member, &member_at, out),
                (None, None) => {}
            }
        }
    }

    fn combinations(
        &self,
        schema: &'s Map<String, Value>,
        value: &Value,
        at: &str,
        out: &mut Vec<Fault>,
    ) {
        let branches = |key: &str| schema.get(key).and_then(Value::as_array);
        for s in branches("allOf").into_iter().flatten() {
            self.check(s, value, at, out);
        }
        let passes = |s: &'s Value| {
            let mut faults = Vec::new();
            self.check(s, value, at, &mut faults);
            faults.is_empty()
        };
        for key in ["anyOf", "oneOf"] {
            let Some(choices) = branches(key) else {
                continue;
            };
            let passed = choices.iter().filter(|s| passes(s)).count();
            if passed == 0 {
                out.push(fault(at, Self::none_of(choices, value)));
            } else if passed > 1 && key == "oneOf" {
                out.push(fault(at, "it is more than one of the forms it may take"));
            }
        }
        if let Some(s) = schema.get("not")
            && passes(s)
        {
            out.push(fault(at, "it is a form it may not take"));
        }
    }

    /// Why `value` is none of `choices`: the values they allow, if each allows one.
    fn none_of(choices: &[Value], value: &Value) -> String {
        fn only(s: &Value) -> Option<&Value> {
            s.get("const")
                .or_else(|| s.get("enum")?.as_array()?.first())
        }
        let names: Option<Vec<String>> = choices
            .iter()
            .map(|s| only(s).map(Value::to_string))
            .collect();
        match names {
            Some(names) => format!("it is {value}, not {}", either(&names)),
            None => "it is none of the forms it may take".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn faults(schema: Value, value: Value) -> Vec<(String, String)> {
        validate(&schema, &value)
            .into_iter()
            .map(|f| (f.pointer, f.message))
            .collect()
    }

    fn one(pointer: &str, message: &str) -> Vec<(String, String)> {
        vec![(pointer.into(), message.into())]
    }

    #[test]
    fn each_keyword_is_checked_where_it_applies() {
        let schema = json!({
            "type": "object",
            "properties": {
                "width": { "type": "integer", "minimum": 1, "maximum": 100 },
                "gain": { "type": "number", "exclusiveMinimum": 0, "exclusiveMaximum": 8 },
                "name": { "type": ["string", "null"], "minLength": 1, "maxLength": 3 },
                "levels": { "type": "array", "items": { "type": "integer" }, "minItems": 1, "maxItems": 2, "uniqueItems": true },
                "pair": { "type": "array", "prefixItems": [{ "type": "string" }, { "type": "boolean" }] },
                "curve": { "enum": ["srgb", "linear"] },
                "mode": { "const": "sum" },
            },
            "required": ["width"],
            "additionalProperties": false,
        });
        let ok = json!({"width": 5, "gain": 1.5, "name": null, "levels": [1, 2], "pair": ["a", true], "curve": "srgb", "mode": "sum"});
        assert_eq!(faults(schema.clone(), ok), []);
        let cases = [
            (json!({}), "/width", "it is missing"),
            (
                json!({"width": 0}),
                "/width",
                "it is 0, less than its least, 1",
            ),
            (
                json!({"width": 101}),
                "/width",
                "it is 101, more than its most, 100",
            ),
            (
                json!({"width": 1.0}),
                "/width",
                "it is a number, not an integer",
            ),
            (
                json!({"width": "1"}),
                "/width",
                "it is a string, not an integer",
            ),
            (
                json!({"width": 1, "gain": 0}),
                "/gain",
                "it is 0, and must be more than 0",
            ),
            (
                json!({"width": 1, "gain": 8}),
                "/gain",
                "it is 8, and must be less than 8",
            ),
            (
                json!({"width": 1, "name": 2}),
                "/name",
                "it is an integer, not a string or null",
            ),
            (
                json!({"width": 1, "name": ""}),
                "/name",
                "it is 0 characters, fewer than 1",
            ),
            (
                json!({"width": 1, "name": "four"}),
                "/name",
                "it is 4 characters, more than 3",
            ),
            (
                json!({"width": 1, "levels": []}),
                "/levels",
                "it has 0 items, fewer than 1",
            ),
            (
                json!({"width": 1, "levels": [1, 2, 3]}),
                "/levels",
                "it has 3 items, more than 2",
            ),
            (
                json!({"width": 1, "levels": [1, 1]}),
                "/levels",
                "it has an item twice",
            ),
            (
                json!({"width": 1, "levels": [true]}),
                "/levels/0",
                "it is a boolean, not an integer",
            ),
            (
                json!({"width": 1, "pair": [1, true]}),
                "/pair/0",
                "it is an integer, not a string",
            ),
            (
                json!({"width": 1, "curve": "log"}),
                "/curve",
                r#"it is "log", not `"srgb"` or `"linear"`"#,
            ),
            (
                json!({"width": 1, "mode": "mean"}),
                "/mode",
                r#"it is "mean", not "sum""#,
            ),
            (
                json!({"width": 1, "depth": 3}),
                "/depth",
                "`depth` isn't one it takes: `curve`, `gain`, `levels`, `mode`, `name`, `pair` or `width`",
            ),
        ];
        for (value, pointer, message) in cases {
            assert_eq!(
                faults(schema.clone(), value.clone()),
                one(pointer, message),
                "{value}"
            );
        }
        assert_eq!(
            faults(schema, json!([])),
            one("", "it is an array, not an object")
        );
    }

    #[test]
    fn references_and_choices_are_followed() {
        let schema = json!({
            "$defs": {
                "Level": { "type": "object", "properties": { "black": { "type": "integer" } }, "additionalProperties": { "type": "integer" } },
                "Curve": { "oneOf": [{ "const": "srgb", "description": "sRGB's" }, { "const": "linear" }] },
                "Shape": { "anyOf": [{ "type": "integer" }, { "type": "object", "required": ["r"] }] },
            },
            "type": "object",
            "properties": {
                "levels": { "type": "array", "items": { "$ref": "#/$defs/Level" } },
                "curve": { "$ref": "#/$defs/Curve" },
                "shape": { "$ref": "#/$defs/Shape" },
                "both": { "allOf": [{ "minimum": 1 }, { "maximum": 2 }] },
                "odd": { "not": { "const": 2 } },
                "twice": { "oneOf": [{ "type": "integer" }, { "minimum": 0 }] },
                "never": false,
            },
        });
        let cases = [
            (
                json!({"levels": [{"black": 0}, {"black": "x"}]}),
                "/levels/1/black",
                "it is a string, not an integer",
            ),
            (
                json!({"levels": [{"white": 0.5}]}),
                "/levels/0/white",
                "it is a number, not an integer",
            ),
            (
                json!({"curve": "log"}),
                "/curve",
                r#"it is "log", not `"srgb"` or `"linear"`"#,
            ),
            (
                json!({"shape": "x"}),
                "/shape",
                "it is none of the forms it may take",
            ),
            (
                json!({"both": 3}),
                "/both",
                "it is 3, more than its most, 2",
            ),
            (json!({"odd": 2}), "/odd", "it is a form it may not take"),
            (
                json!({"twice": 1}),
                "/twice",
                "it is more than one of the forms it may take",
            ),
            (json!({"never": 1}), "/never", "nothing may be here"),
        ];
        for (value, pointer, message) in cases {
            assert_eq!(
                faults(schema.clone(), value.clone()),
                one(pointer, message),
                "{value}"
            );
        }
        assert_eq!(
            faults(schema, json!({"shape": {"r": 1}, "twice": -1, "odd": 3})),
            []
        );
        let escaped = json!({"type": "object", "properties": {"a/b~c": {"type": "string"}}});
        assert_eq!(
            faults(escaped, json!({"a/b~c": 1})),
            one("/a~1b~0c", "it is an integer, not a string")
        );
    }

    #[test]
    fn every_keyword_of_the_subset_is_accepted() {
        let schema = json!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "$comment": "every keyword once",
            "title": "All",
            "description": "Each keyword the check supports.",
            "default": {},
            "examples": [{ "n": 1 }],
            "deprecated": false,
            "readOnly": false,
            "writeOnly": false,
            "$defs": {
                "N": {
                    "type": "integer",
                    "format": "uint16",
                    "minimum": 0,
                    "maximum": 9,
                    "exclusiveMinimum": -1,
                    "exclusiveMaximum": 10,
                },
            },
            "type": ["object", "null"],
            "properties": {
                "n": { "$ref": "#/$defs/N" },
                "s": { "type": "string", "minLength": 0, "maxLength": 3, "enum": ["a"], "const": "a" },
                "a": { "type": "array", "items": true, "prefixItems": [true], "minItems": 0, "maxItems": 2, "uniqueItems": true },
                "c": { "allOf": [true], "anyOf": [true], "oneOf": [true], "not": false },
            },
            "required": ["n"],
            "additionalProperties": false,
        });
        assert_eq!(unsupported(&schema), []);
        fn keys(schema: &Value, out: &mut Vec<String>) {
            match schema {
                Value::Object(members) => {
                    for (key, value) in members {
                        out.push(key.clone());
                        keys(value, out);
                    }
                }
                Value::Array(items) => items.iter().for_each(|v| keys(v, out)),
                _ => {}
            }
        }
        let mut used = Vec::new();
        keys(&schema, &mut used);
        for (keyword, _) in KEYWORDS {
            assert!(used.iter().any(|k| k == keyword), "`{keyword}` is untested");
        }
        assert_eq!(validate(&schema, &json!({"n": 1})), []);
    }

    #[test]
    fn a_schema_outside_the_subset_is_refused_whole() {
        let cases = [
            (
                json!({"type": "string", "pattern": "^a"}),
                "/pattern",
                "`pattern` at `#` is outside the subset of JSON Schema this check supports",
            ),
            (
                json!({"properties": {"n": {"multipleOf": 2}}}),
                "/properties/n/multipleOf",
                "`multipleOf` at `#/properties/n` is outside the subset of JSON Schema this check supports",
            ),
            (
                json!({"unevaluatedProperties": false}),
                "/unevaluatedProperties",
                "`unevaluatedProperties` at `#` is outside the subset of JSON Schema this check supports",
            ),
            (
                json!({"$ref": "other.json#/a"}),
                "/$ref",
                "`$ref` at `#` refers to `other.json#/a`, which isn't in the schema",
            ),
            (
                json!({"items": {"$ref": "#/$defs/Gone"}}),
                "/items/$ref",
                "`$ref` at `#/items` refers to `#/$defs/Gone`, which isn't in the schema",
            ),
            (
                json!({"minimum": "5"}),
                "/minimum",
                "`minimum` at `#` should be a number",
            ),
            (
                json!({"maxLength": -1}),
                "/maxLength",
                "`maxLength` at `#` should be a whole number",
            ),
            (
                json!({"type": "float"}),
                "/type",
                "`type` at `#` should be one of JSON's types, or an array of them: `null`, `boolean`, `integer`, `number`, `string`, `array` or `object`",
            ),
            (
                json!({"required": [1]}),
                "/required",
                "`required` at `#` should be an array of strings",
            ),
            (
                json!({"anyOf": []}),
                "/anyOf",
                "`anyOf` at `#` should be a non-empty array of schemas",
            ),
            (
                json!({"uniqueItems": "yes"}),
                "/uniqueItems",
                "`uniqueItems` at `#` should be true or false",
            ),
            (
                json!({"properties": {"n": 3}}),
                "/properties/n",
                "`#/properties/n` isn't a schema: it should be an object or a boolean",
            ),
        ];
        for (schema, pointer, message) in cases {
            assert_eq!(unsupported(&schema), [fault(pointer, message)], "{schema}");
            // No value passes it, not even one the rest of it would take.
            let why = format!("its schema can't be checked: {message}");
            assert_eq!(validate(&schema, &json!({})), [fault("", why)], "{schema}");
        }
    }

    #[test]
    fn a_fault_shows_where_it_is_unless_it_is_the_whole() {
        let schema = json!({"type": "object", "properties": {"gain": {"maximum": 8}}});
        let shown = |value: Value| -> Vec<String> {
            let faults = validate(&schema, &value);
            faults.iter().map(ToString::to_string).collect()
        };
        assert_eq!(
            shown(json!({"gain": 9})),
            ["/gain: it is 9, more than its most, 8"]
        );
        assert_eq!(shown(json!([])), ["it is an array, not an object"]);
    }
}
