//! What both SDKs' cameras give the probe: features by their GenICam names, read and
//! written as text, and frames. It is the seed of `tetera-genicam`'s `GenicamSdk` (P2.03).

use crate::SdkError;

/// A camera an SDK finds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CameraInfo {
    /// What the SDK opens it by: pylon's serial number, Vimba X's camera id.
    pub id: String,
    /// Its serial number.
    pub serial: String,
    /// Its model.
    pub model: String,
    /// Its name, as the SDK lists it: pylon's friendly name, Vimba X's camera name.
    pub name: String,
    /// Where the SDK found it: pylon's device class, Vimba X's transport layer.
    pub transport: String,
}

/// A feature's type, and the values it takes.
#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    /// A whole number, from `min` to `max` in steps of `inc`.
    Integer {
        /// The least.
        min: i64,
        /// The most.
        max: i64,
        /// The step.
        inc: i64,
    },
    /// A number, from `min` to `max`, in steps of `inc` where it has one.
    Float {
        /// The least.
        min: f64,
        /// The most.
        max: f64,
        /// The step, if any; pylon's C API doesn't say.
        inc: Option<f64>,
        /// Its unit, such as `us`.
        unit: String,
    },
    /// One of its choices, those available now.
    Enumeration {
        /// The choices, by their symbolic names.
        choices: Vec<String>,
    },
    /// True or false.
    Boolean,
    /// A command, run by `execute`.
    Command,
    /// Text.
    Text,
    /// Anything else: a category, raw data, a register.
    Other(String),
}

/// A feature as the camera describes it now.
#[derive(Debug, Clone, PartialEq)]
pub struct Feature {
    /// Its GenICam name.
    pub name: String,
    /// Its type and range.
    pub kind: Kind,
    /// Whether it reads now.
    pub readable: bool,
    /// Whether it writes now.
    pub writable: bool,
    /// Its value, as text, where it reads.
    pub value: Option<String>,
}

/// A frame as the camera sent it.
#[derive(Debug, Clone, Copy)]
pub struct Grabbed<'a> {
    /// Pixels across.
    pub width: u32,
    /// Pixels down.
    pub height: u32,
    /// Its pixel format's code in GenICam's pixel format naming convention (PFNC).
    pub pixel_format: u32,
    /// Bytes of padding after each row, as the SDK sent it.
    pub padding: usize,
    /// The camera's number for it: pylon's block id, Vimba X's frame id; `None` where the
    /// SDK says it gives none.
    pub frame_id: Option<u64>,
    /// The camera's timestamp, in its own ticks.
    pub timestamp: u64,
    /// Whether it came whole.
    pub complete: bool,
    /// Its pixels, row after row, without padding; empty when it didn't come whole.
    pub data: &'a [u8],
}

/// What a grab gives each frame to.
pub type Deliver = Box<dyn FnMut(Grabbed<'_>) + Send>;

/// A grab under way, until it's stopped or dropped.
pub trait Grabbing: Send {
    /// Stops it: once this returns, nothing more is delivered. Gives why the grab had
    /// stopped by itself, if it had.
    fn stop(self: Box<Self>) -> Result<(), SdkError>;
}

/// A camera opened through an SDK.
pub trait Camera: Send + Sync {
    /// Which camera it is.
    fn info(&self) -> &CameraInfo;
    /// The names of every feature it has, readable or not, categories left out.
    fn names(&self) -> Result<Vec<String>, SdkError>;
    /// The feature `name` as it is now, or `None` if the camera hasn't it.
    fn feature(&self, name: &str) -> Result<Option<Feature>, SdkError>;
    /// The feature `name`'s value, as text.
    fn get(&self, name: &str) -> Result<String, SdkError>;
    /// Sets the feature `name` from `value`: a number, `true` or `false`, or a choice.
    fn set(&self, name: &str, value: &str) -> Result<(), SdkError>;
    /// Runs the command `name`.
    fn execute(&self, name: &str) -> Result<(), SdkError>;
    /// Grabs into `buffers` buffers of its own, giving each frame to `deliver` on a thread
    /// of the SDK's or the grab's, until the grab is stopped. The format and size can't
    /// change meanwhile. It starts the acquisition, as the camera is set.
    fn grab(&self, buffers: usize, deliver: Deliver) -> Result<Box<dyn Grabbing>, SdkError>;
}

/// The bits a pixel of the PFNC format `code` takes, from the code itself: 8 for `Mono8`,
/// 16 for `Mono12`, 24 for `RGB8`.
pub fn bits_per_pixel(code: u32) -> u32 {
    (code >> 16) & 0xff
}

/// The bytes a row of `width` pixels of `code` takes, rounded up.
pub fn row_bytes(code: u32, width: u32) -> usize {
    (width as usize * bits_per_pixel(code) as usize).div_ceil(8)
}

/// Copies `rows` rows of `row` bytes, each followed by `padding`, into `packed` without
/// the padding, and gives the pixels: `raw` itself when there's no padding.
pub(crate) fn unpadded<'a>(
    raw: &'a [u8],
    row: usize,
    padding: usize,
    rows: usize,
    packed: &'a mut Vec<u8>,
) -> &'a [u8] {
    if padding == 0 {
        return &raw[..(row * rows).min(raw.len())];
    }
    packed.clear();
    let stride = row + padding;
    for line in raw.chunks(stride).take(rows) {
        packed.extend_from_slice(&line[..row.min(line.len())]);
    }
    packed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pixel_takes_the_bits_its_code_says() {
        // Mono8, Mono12, BayerRG8, BayerRG12, RGB8, BGRa8, Mono12p.
        let codes = [
            (0x0108_0001, 8),
            (0x0110_0005, 16),
            (0x0108_0009, 8),
            (0x0110_0011, 16),
            (0x0218_0014, 24),
            (0x0220_0017, 32),
            (0x010C_0047, 12),
        ];
        for (code, bits) in codes {
            assert_eq!(bits_per_pixel(code), bits, "{code:#x}");
        }
        assert_eq!(row_bytes(0x010C_0047, 5), 8);
        assert_eq!(row_bytes(0x0218_0014, 4), 12);
    }

    #[test]
    fn padding_is_taken_from_each_rows_end() {
        let raw = [1, 2, 9, 3, 4, 9, 5, 6, 9];
        let mut packed = Vec::new();
        assert_eq!(unpadded(&raw, 2, 1, 3, &mut packed), [1, 2, 3, 4, 5, 6]);
        let mut packed = Vec::new();
        assert_eq!(unpadded(&raw, 3, 0, 2, &mut packed), [1, 2, 9, 3, 4, 9]);
    }
}
