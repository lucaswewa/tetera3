//! Recipes: a graph of nodes, as JSON with a published schema. A recipe names its inputs
//! and their types, its nodes, each fed from the recipe's inputs or from other nodes'
//! outputs, and its outputs. A [`Reference`] is a recipe input's name, or `node.port` for
//! a node's output.
//!
//! ```
//! use tetera_node_api::Recipe;
//!
//! let recipe = Recipe::from_json(r#"{
//!   "name": "crop and measure",
//!   "inputs": { "frame": { "kind": "image", "channels": 3, "sample": "u16" } },
//!   "nodes": [
//!     { "id": "crop", "node": "tetera.crop",
//!       "parameters": { "x": 0, "y": 0, "width": 64, "height": 64 },
//!       "inputs": { "image": "frame" } },
//!     { "id": "stats", "node": "tetera.statistics", "version": "^1",
//!       "inputs": { "image": "crop.image" } }
//!   ],
//!   "outputs": { "statistics": "stats.table" }
//! }"#)?;
//! assert_eq!(recipe.nodes[1].inputs["image"], "crop.image");
//! assert_eq!(Recipe::from_json(&recipe.to_json())?, recipe);
//! # Ok::<(), tetera_core::Error>(())
//! ```
//!
//! The schema is checked in at `schema/recipe.schema.json`, and a test fails when it is
//! stale. A recipe file may name it in `$schema`, for an editor to check it as it is typed.

use crate::port::PortType;
use schemars::JsonSchema;
use semver::VersionReq;
use serde::de::{Deserializer, Error as _, MapAccess, Visitor};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::marker::PhantomData;
use tetera_core::{Error, Result};

/// A recipe, as its JSON reads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(title = "Recipe")]
pub struct Recipe {
    /// The schema it follows, for an editor; Tetera doesn't read it.
    #[serde(rename = "$schema", default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
    /// Its name.
    pub name: String,
    /// What it does.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub summary: String,
    /// What it takes, by name, each of a type with nothing left open. A name is not empty,
    /// and holds no `.`.
    #[serde(default, deserialize_with = "unique_keys")]
    pub inputs: BTreeMap<String, PortType>,
    /// Its nodes, in any order: each runs after those that feed it.
    pub nodes: Vec<NodeUse>,
    /// What it gives, by name, each from a node's output: `node.port`.
    #[serde(deserialize_with = "unique_keys")]
    pub outputs: BTreeMap<String, String>,
}

/// A node in a recipe.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NodeUse {
    /// Its id in the recipe, which references to its outputs use: not empty, and holding no
    /// `.`.
    pub id: String,
    /// The node's id, as its provider registers it, such as `tetera.crop`.
    pub node: String,
    /// The versions of the node it takes, as Cargo writes them, such as `^1.2`; the newest
    /// when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub version: Option<VersionReq>,
    /// Its parameters, as the node's schema describes them.
    #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
    pub parameters: serde_json::Map<String, serde_json::Value>,
    /// What feeds each of its inputs, by the input's name: a recipe input's name, or
    /// another node's `node.port`.
    #[serde(
        default,
        deserialize_with = "unique_keys",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub inputs: BTreeMap<String, String>,
}

/// What a reference names: a recipe input, or a node's output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reference<'a> {
    /// The recipe's input of this name.
    Input(&'a str),
    /// A node's output: the node's id in the recipe, and the output's name.
    Output {
        /// The node's id in the recipe.
        node: &'a str,
        /// Its output's name.
        port: &'a str,
    },
}

impl<'a> Reference<'a> {
    /// `text` read as a reference: `node.port`, split at its first `.`, or an input's name.
    pub fn parse(text: &'a str) -> Self {
        match text.split_once('.') {
            Some((node, port)) => Self::Output { node, port },
            None => Self::Input(text),
        }
    }
}

impl fmt::Display for Reference<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Input(name) => f.write_str(name),
            Self::Output { node, port } => write!(f, "{node}.{port}"),
        }
    }
}

impl Recipe {
    /// A recipe from its JSON, or where and why the JSON doesn't make one.
    pub fn from_json(text: &str) -> Result<Self> {
        serde_json::from_str(text)
            .map_err(|e| Error::invalid_argument(format!("not a recipe: {e}")))
    }

    /// It as JSON, laid out for people.
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("a recipe is JSON")
    }

    /// The JSON Schema every recipe follows, as `schemars` makes it from these types.
    pub fn schema() -> serde_json::Value {
        schemars::schema_for!(Recipe).to_value()
    }
}

/// A map whose keys must each appear once: JSON allows a key twice, and would keep the
/// last.
fn unique_keys<'de, D, V>(deserializer: D) -> std::result::Result<BTreeMap<String, V>, D::Error>
where
    D: Deserializer<'de>,
    V: Deserialize<'de>,
{
    struct Unique<V>(PhantomData<V>);

    impl<'de, V: Deserialize<'de>> Visitor<'de> for Unique<V> {
        type Value = BTreeMap<String, V>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a map of names")
        }

        fn visit_map<A: MapAccess<'de>>(
            self,
            mut map: A,
        ) -> std::result::Result<Self::Value, A::Error> {
            let mut out = BTreeMap::new();
            while let Some((key, value)) = map.next_entry::<String, V>()? {
                if out.contains_key(&key) {
                    return Err(A::Error::custom(format!("`{key}` is given twice")));
                }
                out.insert(key, value);
            }
            Ok(out)
        }
    }

    deserializer.deserialize_map(Unique(PhantomData))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::{Channels, SampleType};
    use proptest::prelude::*;

    const EXAMPLE: &str = r#"{
  "name": "crop and measure",
  "inputs": { "frame": { "kind": "image", "channels": 3, "sample": "u16" } },
  "nodes": [
    { "id": "crop", "node": "tetera.crop",
      "parameters": { "x": 0, "y": 0, "width": 64, "height": 64 },
      "inputs": { "image": "frame" } },
    { "id": "stats", "node": "tetera.statistics", "version": "^1.2", "inputs": { "image": "crop.image" } }
  ],
  "outputs": { "statistics": "stats.table" }
}"#;

    #[test]
    fn a_recipe_reads_from_json_and_back() {
        let recipe = Recipe::from_json(EXAMPLE).unwrap();
        assert_eq!(recipe.name, "crop and measure");
        let rgb16 = PortType::image(Channels::Three, SampleType::U16);
        assert_eq!(recipe.inputs["frame"], rgb16);
        assert_eq!(recipe.nodes.len(), 2);
        assert_eq!(recipe.nodes[0].parameters["width"], 64);
        assert_eq!(recipe.nodes[0].version, None);
        let wanted = VersionReq::parse("^1.2").unwrap();
        assert_eq!(recipe.nodes[1].version.as_ref(), Some(&wanted));
        assert!(
            recipe.nodes[1].parameters.is_empty(),
            "none, an empty object"
        );
        assert_eq!(recipe.nodes[1].inputs["image"], "crop.image");
        assert_eq!(recipe.outputs["statistics"], "stats.table");
        let json = recipe.to_json();
        assert_eq!(Recipe::from_json(&json).unwrap(), recipe);
        for left_out in ["summary", "$schema", "\"parameters\": {}"] {
            assert!(
                !json.contains(left_out),
                "{left_out} is left out when empty"
            );
        }
    }

    #[test]
    fn json_that_makes_no_recipe_says_where_and_why() {
        let err = |text: &str| Recipe::from_json(text).unwrap_err().to_string();
        assert_eq!(
            err(&EXAMPLE.replace("\"nodes\"", "\"nodez\"")),
            "not a recipe: unknown field `nodez`, expected one of `$schema`, `name`, \
             `summary`, `inputs`, `nodes`, `outputs` at line 4 column 9"
        );
        assert!(
            err(&EXAMPLE.replace("\"node\": \"tetera.crop\",", ""))
                .contains("missing field `node`")
        );
        let picture = EXAMPLE.replace("\"kind\": \"image\"", "\"kind\": \"picture\"");
        assert!(err(&picture).contains("unknown variant `picture`"));
        let twice = EXAMPLE.replace(
            r#""inputs": { "image": "frame" }"#,
            r#""inputs": { "image": "frame", "image": "frame" }"#,
        );
        assert_eq!(
            err(&twice),
            "not a recipe: `image` is given twice at line 7 column 54"
        );
        let outputs_twice = r#"{"name": "x", "nodes": [], "outputs": {"a": "b", "a": "c"}}"#;
        assert!(err(outputs_twice).contains("`a` is given twice"));
        let a_list = r#"{"name": "x", "nodes": [], "outputs": []}"#;
        assert!(err(a_list).contains("expected a map of names"));
        let bad_version = EXAMPLE.replace("^1.2", "one");
        assert!(
            err(&bad_version).contains("unexpected character 'o'"),
            "{}",
            err(&bad_version)
        );
        let listed = EXAMPLE.replace(r#""parameters": { "x""#, r#""parameters": [{ "x""#);
        assert!(err(&listed.replace("64 },", "64 }],")).contains("expected a map"));
        assert!(err("{").starts_with("not a recipe: EOF while parsing"));
    }

    /// The crate's own folder `rest`.
    fn here(rest: &[&str]) -> std::path::PathBuf {
        let mut path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        path.extend(rest);
        path
    }

    /// The schema, as it is checked in.
    fn published() -> String {
        serde_json::to_string_pretty(&Recipe::schema()).unwrap() + "\n"
    }

    /// Each example under `schema/examples`, by name.
    fn examples() -> Vec<(String, serde_json::Value)> {
        let mut found = Vec::new();
        for entry in std::fs::read_dir(here(&["schema", "examples"])).unwrap() {
            let path = entry.unwrap().path();
            let text = std::fs::read_to_string(&path).unwrap();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            found.push((name, serde_json::from_str(&text).unwrap()));
        }
        found.sort_by(|a, b| a.0.cmp(&b.0));
        found
    }

    #[test]
    fn the_checked_in_schema_is_current() {
        let path = here(&["schema", "recipe.schema.json"]);
        if std::env::var_os("TETERA_WRITE_SCHEMA").is_some() {
            std::fs::write(&path, published()).unwrap();
        }
        let checked_in = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(
            checked_in.replace("\r\n", "\n") == published(),
            "{} is stale: write it again with `$env:TETERA_WRITE_SCHEMA=1; cargo test -p \
             tetera-node-api the_checked_in_schema_is_current`, and check it in",
            path.display()
        );
    }

    #[test]
    fn every_example_follows_the_schema_and_reads_as_a_recipe() {
        let schema = Recipe::schema();
        let found = examples();
        let names: Vec<&str> = found.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(
            names,
            ["crop-and-measure.json", "preview.json", "saturation.json"]
        );
        for (name, json) in found {
            assert_eq!(tetera_core::schema::validate(&schema, &json), [], "{name}");
            let recipe = Recipe::from_json(&json.to_string()).unwrap();
            let again: serde_json::Value = serde_json::from_str(&recipe.to_json()).unwrap();
            assert_eq!(again, json, "{name} reads and writes back as it was");
        }
    }

    #[test]
    fn json_the_schema_refuses_makes_no_recipe() {
        let schema = Recipe::schema();
        let (_, base) = examples().remove(0);
        let changed = |pointer: &str, value: Option<serde_json::Value>| {
            let mut json = base.clone();
            let (parent, key) = pointer.rsplit_once('/').unwrap();
            let parent = json.pointer_mut(parent).unwrap();
            match (value, parent) {
                (Some(v), serde_json::Value::Object(map)) => {
                    map.insert(key.into(), v);
                }
                (None, serde_json::Value::Object(map)) => {
                    map.remove(key);
                }
                (Some(v), serde_json::Value::Array(items)) => {
                    items[key.parse::<usize>().unwrap()] = v
                }
                _ => unreachable!("{pointer}"),
            }
            json
        };
        use serde_json::json;
        let refused = [
            ("no name", changed("/name", None)),
            ("no nodes", changed("/nodes", None)),
            ("a field no recipe has", changed("/nodez", Some(json!([])))),
            ("a name that is a number", changed("/name", Some(json!(1)))),
            (
                "a type no port has",
                changed("/inputs/frame/kind", Some(json!("picture"))),
            ),
            (
                "an image of 2 channels",
                changed("/inputs/frame/channels", Some(json!(2))),
            ),
            (
                "a port type's field there isn't",
                changed("/inputs/frame/chanels", Some(json!(3))),
            ),
            (
                "samples of u32",
                changed("/inputs/frame/sample", Some(json!("u32"))),
            ),
            (
                "an encoding there isn't",
                changed(
                    "/inputs/jpeg",
                    Some(json!({"kind": "encoded", "format": "gif"})),
                ),
            ),
            (
                "an encoding left out",
                changed("/inputs/jpeg", Some(json!({"kind": "encoded"}))),
            ),
            ("a node not named", changed("/nodes/0/node", None)),
            (
                "a node's field there isn't",
                changed("/nodes/0/params", Some(json!({}))),
            ),
            (
                "parameters in a list",
                changed("/nodes/0/parameters", Some(json!([1]))),
            ),
            (
                "a version as a number",
                changed("/nodes/1/version", Some(json!(1))),
            ),
            (
                "a reference as a number",
                changed("/nodes/0/inputs/image", Some(json!(1))),
            ),
            (
                "outputs in a list",
                changed("/outputs", Some(json!(["stats.table"]))),
            ),
            (
                "a summary that is null",
                changed("/summary", Some(json!(null))),
            ),
        ];
        for (what, json) in refused {
            assert_ne!(
                tetera_core::schema::validate(&schema, &json),
                [],
                "the schema takes {what}"
            );
            assert!(
                Recipe::from_json(&json.to_string()).is_err(),
                "a recipe has {what}"
            );
        }
    }

    #[test]
    fn the_schema_keeps_to_the_subset_its_check_supports() {
        assert_eq!(tetera_core::schema::unsupported(&Recipe::schema()), []);
    }

    fn port_type() -> impl Strategy<Value = PortType> {
        let channels = prop::option::of(prop::sample::select(vec![
            Channels::One,
            Channels::Three,
            Channels::Four,
        ]));
        let sample = prop::option::of(prop::sample::select(vec![
            SampleType::U8,
            SampleType::U16,
            SampleType::F32,
        ]));
        prop_oneof![
            Just(PortType::Raw),
            Just(PortType::Mask),
            Just(PortType::Scalar),
            Just(PortType::Table),
            Just(PortType::Encoded {
                format: crate::port::Encoding::Jpeg
            }),
            (channels, sample).prop_map(|(channels, sample)| PortType::Image { channels, sample }),
        ]
    }

    fn json_value() -> impl Strategy<Value = serde_json::Value> {
        let leaf = prop_oneof![
            any::<bool>().prop_map(serde_json::Value::from),
            any::<i32>().prop_map(serde_json::Value::from),
            "[a-z ]{0,6}".prop_map(serde_json::Value::from),
            Just(serde_json::Value::Null),
        ];
        leaf.prop_recursive(2, 8, 3, |inner| {
            prop_oneof![
                prop::collection::vec(inner.clone(), 0..3).prop_map(serde_json::Value::from),
                prop::collection::btree_map("[a-z]{1,4}", inner, 0..3)
                    .prop_map(|m| serde_json::Value::Object(m.into_iter().collect())),
            ]
        })
    }

    fn node_use() -> impl Strategy<Value = NodeUse> {
        let version = prop::option::of(
            (0u64..3, 0u64..3).prop_map(|(a, b)| VersionReq::parse(&format!("^{a}.{b}")).unwrap()),
        );
        let parameters = prop::collection::btree_map("[a-z_]{1,5}", json_value(), 0..3);
        let inputs = prop::collection::btree_map("[a-z]{1,4}", "[a-z]{1,4}(\\.[a-z]{1,4})?", 0..3);
        (
            "[a-z_]{1,6}",
            "[a-z]{1,5}\\.[a-z]{1,5}",
            version,
            parameters,
            inputs,
        )
            .prop_map(|(id, node, version, parameters, inputs)| NodeUse {
                id,
                node,
                version,
                parameters: parameters.into_iter().collect(),
                inputs,
            })
    }

    fn recipe() -> impl Strategy<Value = Recipe> {
        (
            prop::option::of("[a-z./]{1,12}"),
            "[a-z ]{1,12}",
            "[a-z ]{0,12}",
            prop::collection::btree_map("[a-z~/ ]{1,6}", port_type(), 0..4),
            prop::collection::vec(node_use(), 0..4),
            prop::collection::btree_map("[a-z]{1,6}", "[a-z]{1,4}\\.[a-z]{1,4}", 0..3),
        )
            .prop_map(|(schema, name, summary, inputs, nodes, outputs)| Recipe {
                schema,
                name,
                summary,
                inputs,
                nodes,
                outputs,
            })
    }

    proptest! {
        #[test]
        fn any_recipe_round_trips_through_json_and_follows_the_schema(recipe in recipe()) {
            let json = recipe.to_json();
            prop_assert_eq!(&Recipe::from_json(&json).unwrap(), &recipe);
            let value: serde_json::Value = serde_json::from_str(&json).unwrap();
            prop_assert_eq!(tetera_core::schema::validate(&Recipe::schema(), &value), []);
        }
    }

    #[test]
    fn a_reference_names_an_input_or_a_node_s_output() {
        assert_eq!(Reference::parse("frame"), Reference::Input("frame"));
        let output = Reference::parse("crop.image");
        assert_eq!(
            output,
            Reference::Output {
                node: "crop",
                port: "image"
            }
        );
        assert_eq!(output.to_string(), "crop.image");
        let dotted = Reference::parse("a.b.c");
        assert_eq!(
            dotted,
            Reference::Output {
                node: "a",
                port: "b.c"
            }
        );
    }
}
