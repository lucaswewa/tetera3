//! Ports and their types: what a node's input takes and its output gives.
//!
//! A port's type may leave an image's channels or sample type open: an input open in
//! either takes any, and an output that [follows](PortSpec::following) an input fills
//! what it leaves open from that input's type.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::fmt;

/// The type of an image's samples.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SampleType {
    /// 8 bits, unsigned.
    U8,
    /// 16 bits, unsigned.
    U16,
    /// 32-bit floats.
    F32,
}

impl SampleType {
    /// Bytes in one sample.
    pub fn bytes(self) -> usize {
        match self {
            Self::U8 => 1,
            Self::U16 => 2,
            Self::F32 => 4,
        }
    }
}

impl fmt::Display for SampleType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::U8 => "u8",
            Self::U16 => "u16",
            Self::F32 => "f32",
        })
    }
}

/// How many samples an image's pixel has, interleaved: grey, colour, or colour and alpha.
/// It reads and writes as the number, 1, 3 or 4.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub enum Channels {
    /// One: grey.
    One,
    /// Three: red, green and blue.
    Three,
    /// Four: red, green, blue and alpha.
    Four,
}

impl Channels {
    /// The number.
    pub fn count(self) -> usize {
        match self {
            Self::One => 1,
            Self::Three => 3,
            Self::Four => 4,
        }
    }
}

impl fmt::Display for Channels {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::One => "1 channel",
            Self::Three => "3 channels",
            Self::Four => "4 channels",
        })
    }
}

impl From<Channels> for u8 {
    fn from(channels: Channels) -> u8 {
        channels.count() as u8
    }
}

impl TryFrom<u8> for Channels {
    type Error = String;

    fn try_from(n: u8) -> Result<Self, String> {
        match n {
            1 => Ok(Self::One),
            3 => Ok(Self::Three),
            4 => Ok(Self::Four),
            _ => Err(format!("an image has 1, 3 or 4 channels, not {n}")),
        }
    }
}

impl JsonSchema for Channels {
    fn schema_name() -> Cow<'static, str> {
        "Channels".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "description": "How many samples an image's pixel has, interleaved: 1, 3 or 4.",
            "type": "integer",
            "enum": [1, 3, 4],
        })
    }
}

/// How an encoded image is encoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum Encoding {
    /// JPEG.
    Jpeg,
}

impl fmt::Display for Encoding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Jpeg => "JPEG",
        })
    }
}

/// What a port carries. More kinds may come, so a `match` on one needs a last arm.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[non_exhaustive]
pub enum PortType {
    /// A raw Bayer mosaic, of 8-bit or 16-bit sites; its value carries its pattern and its
    /// significant bits.
    Raw,
    /// An image of interleaved channels. Either part left out means any, on an input.
    Image {
        /// Its channels a pixel.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        channels: Option<Channels>,
        /// Its samples' type.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sample: Option<SampleType>,
    },
    /// A mask: a byte a pixel, 0 outside and anything else inside.
    Mask,
    /// One number.
    Scalar,
    /// A table: a JSON object, such as a node's measurements.
    Table,
    /// An encoded image: its bytes, in a format.
    Encoded {
        /// The format.
        format: Encoding,
    },
}

impl PortType {
    /// An image of any channels and samples.
    pub const ANY_IMAGE: Self = Self::Image {
        channels: None,
        sample: None,
    };

    /// An image of `channels` channels of `sample`.
    pub fn image(channels: Channels, sample: SampleType) -> Self {
        Self::Image {
            channels: Some(channels),
            sample: Some(sample),
        }
    }

    /// Whether a port of this type takes a value of `given`, a type with nothing left open.
    pub fn accepts(&self, given: &PortType) -> bool {
        match (self, given) {
            (
                Self::Image { channels, sample },
                Self::Image {
                    channels: c,
                    sample: s,
                },
            ) => channels.is_none_or(|n| Some(n) == *c) && sample.is_none_or(|t| Some(t) == *s),
            _ => self == given,
        }
    }

    /// Whether it leaves nothing open.
    pub fn is_concrete(&self) -> bool {
        !matches!(
            self,
            Self::Image { channels: None, .. } | Self::Image { sample: None, .. }
        )
    }

    /// This type with what it leaves open taken from `input`'s.
    pub fn following(&self, input: &PortType) -> PortType {
        match (self, input) {
            (
                Self::Image { channels, sample },
                Self::Image {
                    channels: c,
                    sample: s,
                },
            ) => Self::Image {
                channels: channels.or(*c),
                sample: sample.or(*s),
            },
            _ => *self,
        }
    }

    /// Whether its values are rasters, which may live on a GPU: raw mosaics, images and
    /// masks.
    pub fn is_raster(&self) -> bool {
        matches!(self, Self::Raw | Self::Image { .. } | Self::Mask)
    }
}

impl fmt::Display for PortType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Raw => f.write_str("a raw mosaic"),
            Self::Mask => f.write_str("a mask"),
            Self::Scalar => f.write_str("a scalar"),
            Self::Table => f.write_str("a table"),
            Self::Encoded { format } => write!(f, "a {format} image"),
            Self::Image { channels, sample } => {
                f.write_str("an image")?;
                if let Some(n) = channels {
                    write!(f, " of {n}")?;
                }
                match sample {
                    Some(t) => write!(f, " of {t}"),
                    None => Ok(()),
                }
            }
        }
    }
}

/// A port of a node: its name, its type, and what it is for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PortSpec {
    /// Its name, a lower-case word, unique among the node's inputs or among its outputs.
    pub name: Cow<'static, str>,
    /// Its type.
    #[serde(rename = "type")]
    pub ty: PortType,
    /// On an output, the input whose type fills in what its own leaves open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follows: Option<Cow<'static, str>>,
    /// What it is for, in a sentence.
    pub summary: Cow<'static, str>,
}

impl PortSpec {
    /// A port named `name` of type `ty`.
    pub fn new(
        name: impl Into<Cow<'static, str>>,
        ty: PortType,
        summary: impl Into<Cow<'static, str>>,
    ) -> Self {
        Self {
            name: name.into(),
            ty,
            follows: None,
            summary: summary.into(),
        }
    }

    /// The same output, its open parts taken from the input named `input`.
    pub fn following(self, input: impl Into<Cow<'static, str>>) -> Self {
        Self {
            follows: Some(input.into()),
            ..self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RGB16: PortType = PortType::Image {
        channels: Some(Channels::Three),
        sample: Some(SampleType::U16),
    };

    #[test]
    fn an_open_image_type_accepts_any_image_that_fills_it() {
        assert!(PortType::ANY_IMAGE.accepts(&RGB16));
        let any_u16 = PortType::Image {
            channels: None,
            sample: Some(SampleType::U16),
        };
        let grey = PortType::Image {
            channels: Some(Channels::One),
            sample: None,
        };
        let rgb8 = PortType::image(Channels::Three, SampleType::U8);
        assert!(any_u16.accepts(&RGB16) && !any_u16.accepts(&rgb8));
        assert!(grey.accepts(&PortType::image(Channels::One, SampleType::F32)));
        assert!(!grey.accepts(&RGB16));
        assert!(RGB16.accepts(&RGB16) && !RGB16.accepts(&rgb8));
        assert!(!PortType::ANY_IMAGE.accepts(&PortType::Raw));
        assert!(!PortType::ANY_IMAGE.accepts(&PortType::Mask));
        assert!(!PortType::Raw.accepts(&RGB16) && PortType::Raw.accepts(&PortType::Raw));
        assert!(PortType::Table.accepts(&PortType::Table));
        assert!(!PortType::Table.accepts(&PortType::Scalar));
    }

    #[test]
    fn a_following_type_fills_in_what_it_leaves_open() {
        assert_eq!(PortType::ANY_IMAGE.following(&RGB16), RGB16);
        let any_u8 = PortType::Image {
            channels: None,
            sample: Some(SampleType::U8),
        };
        let rgb8 = PortType::image(Channels::Three, SampleType::U8);
        assert_eq!(any_u8.following(&RGB16), rgb8);
        assert_eq!(PortType::Table.following(&RGB16), PortType::Table);
        assert_eq!(RGB16.following(&PortType::Raw), RGB16);
        assert!(RGB16.is_concrete() && PortType::Raw.is_concrete());
        assert!(!PortType::ANY_IMAGE.is_concrete() && !any_u8.is_concrete());
        assert!(PortType::Mask.is_raster() && !PortType::Scalar.is_raster());
    }

    #[test]
    fn types_read_as_phrases_and_round_trip_through_json() {
        let jpeg = PortType::Encoded {
            format: Encoding::Jpeg,
        };
        let grey = PortType::Image {
            channels: Some(Channels::One),
            sample: None,
        };
        let floats = PortType::Image {
            channels: None,
            sample: Some(SampleType::F32),
        };
        let cases = [
            (PortType::Raw, "a raw mosaic", r#"{"kind":"raw"}"#),
            (PortType::Mask, "a mask", r#"{"kind":"mask"}"#),
            (PortType::Scalar, "a scalar", r#"{"kind":"scalar"}"#),
            (PortType::Table, "a table", r#"{"kind":"table"}"#),
            (
                jpeg,
                "a JPEG image",
                r#"{"kind":"encoded","format":"jpeg"}"#,
            ),
            (PortType::ANY_IMAGE, "an image", r#"{"kind":"image"}"#),
            (
                RGB16,
                "an image of 3 channels of u16",
                r#"{"kind":"image","channels":3,"sample":"u16"}"#,
            ),
            (
                grey,
                "an image of 1 channel",
                r#"{"kind":"image","channels":1}"#,
            ),
            (
                floats,
                "an image of f32",
                r#"{"kind":"image","sample":"f32"}"#,
            ),
        ];
        for (ty, phrase, json) in cases {
            assert_eq!(ty.to_string(), phrase);
            assert_eq!(serde_json::to_string(&ty).unwrap(), json);
            assert_eq!(serde_json::from_str::<PortType>(json).unwrap(), ty);
        }
        let two = serde_json::from_str::<PortType>(r#"{"kind":"image","channels":2}"#);
        let err = two.unwrap_err().to_string();
        assert!(
            err.contains("an image has 1, 3 or 4 channels, not 2"),
            "{err}"
        );
        assert_eq!((SampleType::U16.bytes(), Channels::Four.count()), (2, 4));
    }

    #[test]
    fn a_port_follows_an_input_by_name() {
        let out = PortSpec::new("image", PortType::ANY_IMAGE, "it, smaller").following("image");
        assert_eq!(out.follows.as_deref(), Some("image"));
        let json = serde_json::to_value(&out).unwrap();
        assert_eq!(json["type"]["kind"], "image");
        let back: PortSpec = serde_json::from_value(json).unwrap();
        assert_eq!(back, out);
    }
}
