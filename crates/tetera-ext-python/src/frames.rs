//! A run's values as its messages say them (ADR-0030, rules 17 to 20).
//!
//! - **An input** that is a raster has its samples copied into a region of the worker's ring,
//!   its rows side by side, and the message names the region's mapping, with the mapping's
//!   whole length, so that the view the worker keeps serves the region whatever it is taken
//!   for next.
//! - **An output's memory** is a region the host gives when the worker asks for it, once for
//!   each output, for a raster of the type the output is: the worker copies its samples in.
//! - **An output the worker gives** must be in the memory given for it, for the raster it was
//!   given for; otherwise the host refuses it, so that a worker can't make the host read
//!   memory it chose. Its samples are read back into a value of the host's own.

use crate::channel::Message;
use serde_json::{Value as Json, json};
use tetera_core::{Error, ErrorKind, Result};
use tetera_node_api::{
    AnyImage, Channels, Descriptor, Image, Mask, Mosaic, PortType, Raster, RasterKind, SampleType,
    Sites, Value,
};
use tetera_shm::{Region, Ring};

/// The most bytes of a frame: 4 GiB.
const MOST: usize = 1 << 32;

/// The inputs of a run as its message says them, each raster's samples copied into a region
/// of `ring`; and the regions, to hold until the worker has answered.
pub(crate) fn lend(ring: &Ring, inputs: &[&Value]) -> Result<(Vec<Json>, Vec<Region>)> {
    let mut sent = Vec::with_capacity(inputs.len());
    let mut lent = Vec::new();
    for (i, input) in inputs.iter().enumerate() {
        let (raster, region) = match input {
            Value::Scalar(x) => {
                sent.push(json!({ "kind": "scalar", "value": number(*x) }));
                continue;
            }
            Value::Table(table) => {
                sent.push(json!({ "kind": "table", "value": table }));
                continue;
            }
            Value::Image(AnyImage::U8(image)) => (image.raster(), copied(ring, image)),
            Value::Image(AnyImage::U16(image)) => (image.raster(), copied(ring, image)),
            Value::Image(AnyImage::F32(image)) => (image.raster(), copied(ring, image)),
            Value::Raw(mosaic) => match mosaic.sites() {
                Sites::U8(sites) => (mosaic.raster(), copied(ring, sites)),
                Sites::U16(sites) => (mosaic.raster(), copied(ring, sites)),
            },
            Value::Mask(mask) => (mask.raster(), copied(ring, mask.image())),
            other => {
                return Err(Error::invalid_argument(format!(
                    "input {i} is {}, which a Python node can't take",
                    other.port_type()
                )));
            }
        };
        let region = region.map_err(|e| lending(e, i))?;
        sent.push(json!({
            "kind": "raster",
            "raster": raster,
            "mapping": { "name": region.name(), "length": region.capacity() },
            "offset": 0,
            "pitch": raster.row_bytes(),
        }));
        lent.push(region);
    }
    Ok((sent, lent))
}

/// Why input `i` couldn't be lent: a ring whose every region is held says how many there are.
fn lending(e: Error, i: usize) -> Error {
    match e.kind() {
        ErrorKind::Busy => Error::busy(format!(
            "input {i} can't be lent: a run takes and gives at most as many frames as its \
             worker's ring holds, and {}",
            e.message()
        )),
        _ => e.context(format!("lending input {i}")),
    }
}

/// A region of `ring` holding `image`'s rows, side by side.
fn copied<T>(ring: &Ring, image: &Image<T>) -> Result<Region>
where
    T: tetera_node_api::Sample + tetera_shm::Sample,
{
    let pitch = image.raster().row_bytes();
    let mut region = ring.take(bytes(&image.raster())?)?;
    for (y, row) in image.rows().enumerate() {
        region.write(y * pitch, row)?;
    }
    Ok(region)
}

/// The bytes of `raster`'s samples, its rows side by side: at most 4 GiB.
fn bytes(raster: &Raster) -> Result<usize> {
    raster
        .row_bytes()
        .checked_mul(raster.height as usize)
        .filter(|&n| n <= MOST)
        .ok_or_else(|| {
            Error::invalid_argument(format!(
                "a frame of {} × {} is larger than 4 GiB",
                raster.width, raster.height
            ))
        })
}

/// A scalar as a message says it: NaN and the infinities as text, as JSON hasn't them.
pub(crate) fn number(x: f64) -> Json {
    if x.is_nan() {
        "nan".into()
    } else if x == f64::INFINITY {
        "inf".into()
    } else if x == f64::NEG_INFINITY {
        "-inf".into()
    } else {
        x.into()
    }
}

/// A scalar a message says: a number, or `nan`, `inf` or `-inf`.
pub(crate) fn scalar(value: Option<&Json>) -> Option<f64> {
    match value? {
        Json::Number(n) => n.as_f64(),
        Json::String(s) => match s.as_str() {
            "nan" => Some(f64::NAN),
            "inf" => Some(f64::INFINITY),
            "-inf" => Some(f64::NEG_INFINITY),
            _ => None,
        },
        _ => None,
    }
}

/// The memory given for a run's outputs, as the worker asks for it: for each output, the
/// raster it was asked for and the region given.
pub(crate) struct Outputs<'a> {
    ring: &'a Ring,
    node: &'a Descriptor,
    expected: &'a [PortType],
    given: Vec<Option<(Raster, Region)>>,
}

impl<'a> Outputs<'a> {
    /// No memory given yet, for a run of `node` whose outputs are of the `expected` types,
    /// from `ring`.
    pub(crate) fn new(ring: &'a Ring, node: &'a Descriptor, expected: &'a [PortType]) -> Self {
        Self {
            ring,
            node,
            expected,
            given: expected.iter().map(|_| None).collect(),
        }
    }

    /// The host's answer to `question`, which the worker asks during the run: memory for an
    /// output, `output` with its `index` and `raster`, as the mapping's name and length, the
    /// offset of the samples in it, and the pitch of their rows. Anything else is refused.
    pub(crate) fn answer(&mut self, question: &Message) -> Result<Json> {
        let id = &self.node.id;
        if question.kind != "output" {
            return Err(Error::invalid_argument(format!(
                "the host answers no `{}` during a run",
                question.kind
            )));
        }
        let asked = question.fields.get("index");
        let index = (asked.and_then(Json::as_u64))
            .and_then(|i| usize::try_from(i).ok())
            .filter(|&i| i < self.expected.len())
            .ok_or_else(|| {
                Error::invalid_argument(format!(
                    "node `{id}` has {} outputs, and no output {}",
                    self.expected.len(),
                    asked.unwrap_or(&Json::Null)
                ))
            })?;
        let about = format!("node `{id}`'s output `{}`", self.node.outputs[index].name);
        if self.given[index].is_some() {
            return Err(Error::invalid_argument(format!(
                "{about} was given its memory already"
            )));
        }
        let raster = raster(question.fields.get("raster"))
            .map_err(|why| Error::invalid_argument(format!("{about}: {why}")))?;
        let (expected, given) = (&self.expected[index], raster.port_type());
        if !expected.accepts(&given) {
            return Err(Error::invalid_argument(format!(
                "{about} is {expected}, not {given}"
            )));
        }
        let region = self
            .ring
            .take(bytes(&raster)?)
            .map_err(|e| match e.kind() {
                ErrorKind::Busy => Error::busy(format!(
                    "{about} can't be given memory: a run takes and gives at most as many frames \
                 as its worker's ring holds, and {}",
                    e.message()
                )),
                _ => e.context(format!("giving {about} its memory")),
            })?;
        let answer = json!({
            "mapping": { "name": region.name(), "length": region.capacity() },
            "offset": 0,
            "pitch": raster.row_bytes(),
        });
        self.given[index] = Some((raster, region));
        Ok(answer)
    }

    /// The run's outputs, from the worker's answer to `run`: one for each of the node's
    /// outputs, each raster in the memory given for it, read back. Anything else is
    /// [`Internal`](ErrorKind::Internal): the worker's fault.
    pub(crate) fn take(self, answer: &Json) -> Result<Vec<Value>> {
        let id = &self.node.id;
        let Some(outputs) = answer.get("outputs").and_then(Json::as_array) else {
            return Err(Error::internal(format!(
                "the worker's answer for node `{id}` has no list of outputs"
            )));
        };
        if outputs.len() != self.expected.len() {
            return Err(Error::internal(format!(
                "node `{id}` gave {} outputs, not {}",
                outputs.len(),
                self.expected.len()
            )));
        }
        let mut given = self.given;
        let mut taken = Vec::with_capacity(outputs.len());
        for (i, output) in outputs.iter().enumerate() {
            let about = format!("node `{id}`'s output `{}`", self.node.outputs[i].name);
            let wrong = |why: &str| Error::internal(format!("{about} {why}"));
            let value = match output.get("kind").and_then(Json::as_str) {
                Some("raster") => {
                    let Some((raster, region)) = given[i].take() else {
                        return Err(wrong("is in memory it never asked for"));
                    };
                    in_given(output, &raster, &region).map_err(|why| wrong(&why))?;
                    read(&raster, &region).map_err(|e| wrong(&format!("can't be read: {e}")))?
                }
                Some("scalar") => match scalar(output.get("value")) {
                    Some(x) => Value::Scalar(x),
                    None => return Err(wrong("is a scalar of no number")),
                },
                Some("table") => match output.get("value") {
                    Some(Json::Object(table)) => Value::Table(table.clone()),
                    _ => return Err(wrong("is a table that isn't an object")),
                },
                other => {
                    return Err(wrong(&format!(
                        "is of a kind there is none of, {}",
                        other.map_or("none".to_owned(), |k| format!("`{k}`"))
                    )));
                }
            };
            if given[i].is_some() {
                return Err(wrong(&format!(
                    "was given memory for {}, and is {}",
                    self.expected[i],
                    value.port_type()
                )));
            }
            taken.push(value);
        }
        Ok(taken)
    }
}

/// The raster a message describes, as `tetera-node-api`'s `Raster`, of pixels, whose
/// samples fit in a frame, and which `tetera-node-api` holds: or why not.
fn raster(value: Option<&Json>) -> std::result::Result<Raster, String> {
    let raster: Raster = serde_json::from_value(value.cloned().unwrap_or(Json::Null))
        .map_err(|e| format!("what it asks memory for isn't a raster: {e}"))?;
    if raster.width == 0 || raster.height == 0 {
        return Err(format!(
            "a raster has pixels, not {} × {}",
            raster.width, raster.height
        ));
    }
    if let RasterKind::Raw {
        significant_bits,
        sample,
        ..
    } = raster.kind
    {
        let most = match sample {
            SampleType::U8 => 8,
            SampleType::U16 => 16,
            SampleType::F32 => return Err("a mosaic's sites are u8 or u16, not f32".to_owned()),
        };
        if !(1..=most).contains(&significant_bits) {
            return Err(format!(
                "a mosaic of {most}-bit sites has 1 to {most} significant bits, not \
                 {significant_bits}"
            ));
        }
    }
    bytes(&raster).map_err(|e| e.message().to_owned())?;
    Ok(raster)
}

/// Whether `output`, a raster the worker gave, is in `region`, which was given for `raster`:
/// the same raster, the same mapping, from its start, its rows side by side.
fn in_given(output: &Json, raster: &Raster, region: &Region) -> std::result::Result<(), String> {
    let said = serde_json::from_value::<Raster>(output.get("raster").cloned().unwrap_or_default());
    if said.ok().as_ref() != Some(raster) {
        return Err("isn't the raster its memory was given for".to_owned());
    }
    let mapping = output.get("mapping");
    let name = mapping.and_then(|m| m.get("name")).and_then(Json::as_str);
    let length = mapping.and_then(|m| m.get("length")).and_then(Json::as_u64);
    let offset = output.get("offset").and_then(Json::as_u64);
    let pitch = output.get("pitch").and_then(Json::as_u64);
    let given = (
        Some(region.name()),
        Some(region.capacity() as u64),
        Some(0),
        Some(raster.row_bytes() as u64),
    );
    if (name, length, offset, pitch) != given {
        return Err("isn't in the memory the host gave for it".to_owned());
    }
    Ok(())
}

/// `raster`'s samples, read from `region`, as a value of the host's own.
fn read(raster: &Raster, region: &Region) -> Result<Value> {
    Ok(match raster.kind {
        RasterKind::Image { channels, sample } => Value::Image(match sample {
            SampleType::U8 => AnyImage::U8(image(raster, channels, region)?),
            SampleType::U16 => AnyImage::U16(image(raster, channels, region)?),
            SampleType::F32 => AnyImage::F32(image(raster, channels, region)?),
        }),
        RasterKind::Raw {
            pattern,
            significant_bits,
            sample,
        } => {
            let sites: Sites = match sample {
                SampleType::U8 => image::<u8>(raster, Channels::One, region)?.into(),
                SampleType::U16 => image::<u16>(raster, Channels::One, region)?.into(),
                SampleType::F32 => {
                    return Err(Error::internal("a mosaic's sites are u8 or u16, not f32"));
                }
            };
            Value::Raw(Mosaic::new(pattern, significant_bits, sites)?)
        }
        RasterKind::Mask => Value::Mask(Mask::new(image(raster, Channels::One, region)?)?),
    })
}

/// An image of `raster`'s size, of `channels`, its samples read from `region`.
fn image<T>(raster: &Raster, channels: Channels, region: &Region) -> Result<Image<T>>
where
    T: tetera_node_api::Sample + tetera_shm::Sample + Default,
{
    let count = raster.width as usize * raster.height as usize * channels.count();
    let mut samples = vec![T::default(); count];
    region.read(0, &mut samples)?;
    Image::new(raster.width, raster.height, channels, samples)
}
