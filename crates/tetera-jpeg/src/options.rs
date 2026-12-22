//! How to encode: the quality and the chroma subsampling.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::fmt;
use tetera_core::{Error, Result};

/// How much of an image's colour a JPEG keeps. A JPEG holds an image as its brightness and
/// two differences of colour, and the eye sees less of the colour than of the brightness,
/// so most JPEGs keep the colour at a lower resolution: that is its subsampling.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
pub enum Subsampling {
    /// 4:4:4: the colour of every pixel.
    #[serde(rename = "4:4:4")]
    S444,
    /// 4:2:2: the colour of each pair of pixels across.
    #[serde(rename = "4:2:2")]
    S422,
    /// 4:2:0: the colour of each 2 × 2 pixels; the default, and the live stream's.
    #[default]
    #[serde(rename = "4:2:0")]
    S420,
    /// Grey: the brightness alone.
    #[serde(rename = "grey")]
    Grey,
}

impl Subsampling {
    /// Every subsampling, from the most colour to none.
    pub const ALL: [Self; 4] = [Self::S444, Self::S422, Self::S420, Self::Grey];

    /// Its name, as it reads from JSON: `4:4:4`, `4:2:2`, `4:2:0` or `grey`.
    pub fn name(self) -> &'static str {
        match self {
            Self::S444 => "4:4:4",
            Self::S422 => "4:2:2",
            Self::S420 => "4:2:0",
            Self::Grey => "grey",
        }
    }

    /// libjpeg-turbo's name for it.
    pub(crate) fn turbo(self) -> turbojpeg::Subsamp {
        match self {
            Self::S444 => turbojpeg::Subsamp::None,
            Self::S422 => turbojpeg::Subsamp::Sub2x1,
            Self::S420 => turbojpeg::Subsamp::Sub2x2,
            Self::Grey => turbojpeg::Subsamp::Gray,
        }
    }
}

impl fmt::Display for Subsampling {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// How to encode an image: its quality and its subsampling.
///
/// It reads from JSON as a node's parameters do, and its schema is in the subset that a
/// recipe's check reads (`tetera_core::schema`). Either field left out takes its default:
/// `{"quality": 90}` is 4:2:0 at 90, and `{}` is the live stream's.
///
/// ```
/// use tetera_jpeg::{Options, Subsampling};
///
/// let options: Options = serde_json::from_str(r#"{"subsampling": "4:4:4"}"#).unwrap();
/// assert_eq!(options, Options::new(80, Subsampling::S444)?);
/// # Ok::<(), tetera_core::Error>(())
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Options {
    /// The quality, 1 to 100, on libjpeg's scale: the higher, the more of the image it
    /// keeps, and the larger the file.
    #[schemars(range(min = 1, max = 100))]
    pub quality: u8,
    /// How much of the colour it keeps.
    pub subsampling: Subsampling,
}

impl Options {
    /// The quality unless one is given: the live stream's, as in Tetera.
    pub const DEFAULT_QUALITY: u8 = 80;

    /// `quality` and `subsampling`, checked.
    pub fn new(quality: u8, subsampling: Subsampling) -> Result<Self> {
        let options = Self {
            quality,
            subsampling,
        };
        options.check()?;
        Ok(options)
    }

    /// Whether these can be encoded at: a quality of 1 to 100. A value read from JSON, or
    /// made field by field, isn't checked until this, or until it encodes.
    pub fn check(&self) -> Result<()> {
        if !(1..=100).contains(&self.quality) {
            return Err(Error::invalid_argument(format!(
                "a JPEG's quality is 1 to 100, not {}",
                self.quality
            )));
        }
        Ok(())
    }
}

/// Quality 80 in 4:2:0, as the live stream has it.
impl Default for Options {
    fn default() -> Self {
        Self {
            quality: Self::DEFAULT_QUALITY,
            subsampling: Subsampling::S420,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use tetera_core::ErrorKind;
    use tetera_core::schema;

    #[test]
    fn qualities_are_checked_from_1_to_100() {
        for quality in [0, 101, 255] {
            let e = Options::new(quality, Subsampling::S420).unwrap_err();
            assert_eq!(e.kind(), ErrorKind::InvalidArgument);
            assert_eq!(
                e.to_string(),
                format!("a JPEG's quality is 1 to 100, not {quality}")
            );
        }
        for quality in [1, 50, 100] {
            let options = Options::new(quality, Subsampling::Grey).unwrap();
            assert_eq!(
                (options.quality, options.subsampling),
                (quality, Subsampling::Grey)
            );
        }
        let made = Options {
            quality: 0,
            ..Options::default()
        };
        assert!(made.check().is_err(), "made field by field, then checked");
        assert_eq!(
            Options::default(),
            Options::new(80, Subsampling::S420).unwrap()
        );
        assert_eq!(Subsampling::default(), Subsampling::S420);
    }

    #[test]
    fn subsamplings_have_their_usual_names() {
        let names: Vec<String> = Subsampling::ALL.iter().map(|s| s.to_string()).collect();
        assert_eq!(names, ["4:4:4", "4:2:2", "4:2:0", "grey"]);
        for s in Subsampling::ALL {
            assert_eq!(serde_json::to_value(s).unwrap(), json!(s.name()));
            assert_eq!(
                serde_json::from_value::<Subsampling>(json!(s.name())).unwrap(),
                s
            );
        }
        assert!(serde_json::from_value::<Subsampling>(json!("4:1:1")).is_err());
    }

    #[test]
    fn options_read_as_a_nodes_parameters_with_their_defaults() {
        let read = |v: Value| serde_json::from_value::<Options>(v);
        assert_eq!(read(json!({})).unwrap(), Options::default());
        assert_eq!(
            read(json!({"quality": 95, "subsampling": "grey"})).unwrap(),
            Options::new(95, Subsampling::Grey).unwrap()
        );
        assert_eq!(
            read(json!({"quality": 60})).unwrap().subsampling,
            Subsampling::S420
        );
        assert!(read(json!({"qualty": 60})).is_err(), "an unknown field");
        assert_eq!(
            serde_json::to_value(Options::default()).unwrap(),
            json!({"quality": 80, "subsampling": "4:2:0"})
        );
        // Read without a check, so the check is the encoder's.
        assert!(read(json!({"quality": 0})).unwrap().check().is_err());
    }

    #[test]
    fn the_schema_is_in_the_checked_subset_and_bounds_the_quality() {
        let schema = serde_json::to_value(schemars::schema_for!(Options)).unwrap();
        assert!(schema::unsupported(&schema).is_empty(), "{schema:#}");
        for good in [
            json!({}),
            json!({"quality": 1, "subsampling": "4:4:4"}),
            json!({"quality": 100, "subsampling": "grey"}),
        ] {
            assert!(schema::validate(&schema, &good).is_empty(), "{good}");
        }
        for (bad, at) in [
            (json!({"quality": 0}), "/quality"),
            (json!({"quality": 101}), "/quality"),
            (json!({"subsampling": "4:1:1"}), "/subsampling"),
            (json!({"speed": 1}), "/speed"),
        ] {
            let faults = schema::validate(&schema, &bad);
            assert!(faults.iter().any(|f| f.pointer == at), "{bad}: {faults:?}");
        }
    }
}
