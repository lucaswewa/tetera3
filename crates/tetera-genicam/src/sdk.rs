//! What a vendor's SDK gives the core: [`GenicamSdk`], its cameras listed and one opened, and
//! [`GenicamDevice`], an opened camera's features by their GenICam names and its stream. A
//! vendor's crate, `tetera-pylon` or `tetera-vimba`, implements the two over its C API, and
//! nothing more: [`GenicamCamera`](crate::GenicamCamera) does the rest.
//!
//! Every call returns a [`tetera_core::Error`]: a camera that refuses a value, or has gone,
//! is [`ErrorKind::Hardware`](tetera_core::ErrorKind::Hardware), and an SDK's own failure
//! converts from [`SdkError`](crate::SdkError).

use std::fmt;
use std::sync::Arc;
use tetera_core::{Error, Result};

/// A camera an SDK finds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CameraInfo {
    /// What the SDK opens it by: pylon's serial number, Vimba X's camera ID.
    pub id: String,
    /// Its serial number, which the core finds it by; empty where it gives none.
    pub serial: String,
    /// Its maker, such as `Basler`; empty where the SDK doesn't say.
    pub vendor: String,
    /// Its model, such as `acA1920-40um`.
    pub model: String,
    /// Its name, as the SDK lists it: pylon's friendly name, Vimba X's camera name.
    pub name: String,
    /// Where the SDK found it: pylon's device class, Vimba X's transport layer.
    pub transport: String,
}

impl CameraInfo {
    /// Its maker and model, as the HAL's capabilities name it: `Basler acA1920-40um`, or the
    /// model alone where it names its maker already or none is known.
    pub fn maker_and_model(&self) -> String {
        let (vendor, model) = (self.vendor.trim(), self.model.trim());
        if vendor.is_empty() || model.to_lowercase().starts_with(&vendor.to_lowercase()) {
            model.to_string()
        } else {
            format!("{vendor} {model}")
        }
    }
}

/// A feature's value, as GenICam types it.
#[derive(Debug, Clone, PartialEq)]
pub enum FeatureValue {
    /// An integer's.
    Integer(i64),
    /// A float's.
    Float(f64),
    /// An enumeration's: the symbolic name of its entry, such as `Mono12p`.
    Enumeration(String),
    /// A boolean's.
    Boolean(bool),
    /// A string's.
    Text(String),
}

impl fmt::Display for FeatureValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Integer(v) => write!(f, "{v}"),
            Self::Float(v) => write!(f, "{v}"),
            Self::Enumeration(v) | Self::Text(v) => write!(f, "{v:?}"),
            Self::Boolean(v) => write!(f, "{v}"),
        }
    }
}

impl FeatureValue {
    /// The number it holds, an integer's or a float's.
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Integer(v) => Some(*v as f64),
            Self::Float(v) => Some(*v),
            _ => None,
        }
    }

    /// The whole number it holds.
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Integer(v) => Some(*v),
            _ => None,
        }
    }

    /// The text it holds, an enumeration's entry or a string.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Enumeration(v) | Self::Text(v) => Some(v),
            _ => None,
        }
    }
}

/// A feature's type, and the values it takes now: a range can hang on other features, as
/// `Width`'s most does on `OffsetX` and the binning.
#[derive(Debug, Clone, PartialEq)]
pub enum FeatureType {
    /// A whole number from `min` to `max` in steps of `inc`.
    Integer {
        /// The least.
        min: i64,
        /// The most.
        max: i64,
        /// The step from the least up, 1 or more.
        inc: i64,
    },
    /// A number from `min` to `max`, in steps of `inc` where it has one.
    Float {
        /// The least.
        min: f64,
        /// The most.
        max: f64,
        /// The step, if the SDK says one; pylon's C API doesn't.
        inc: Option<f64>,
        /// Its unit, such as `us` or `dB`; empty where it has none.
        unit: String,
    },
    /// One of its entries, by their symbolic names: those available now.
    Enumeration {
        /// The entries.
        choices: Vec<String>,
    },
    /// True or false.
    Boolean,
    /// A command, run by [`GenicamDevice::execute`].
    Command,
    /// Text.
    Text {
        /// The most characters it holds, where the SDK says.
        max_len: Option<usize>,
    },
    /// Anything else, such as a register or a category: the core leaves it alone.
    Other(String),
}

/// A feature as the camera describes it now.
#[derive(Debug, Clone, PartialEq)]
pub struct FeatureInfo {
    /// Its GenICam name, such as `ExposureTime`.
    pub name: String,
    /// Its type, and the values it takes now.
    pub kind: FeatureType,
    /// Whether it reads now.
    pub readable: bool,
    /// Whether it writes now: a feature that changes the stream's layout doesn't while the
    /// camera streams.
    pub writable: bool,
    /// Its name for people, GenICam's display name, where the SDK gives one.
    pub label: Option<String>,
    /// What it does, GenICam's tool tip or description, where the SDK gives one.
    pub help: Option<String>,
}

/// A frame as the camera sent it, lent to [`Deliver`] for the call.
#[derive(Debug, Clone, Copy)]
pub struct Grabbed<'a> {
    /// Pixels across.
    pub width: u32,
    /// Pixels down.
    pub height: u32,
    /// Its pixel format's code in GenICam's pixel format naming convention (PFNC), as
    /// pylon's and Vimba X's grab results both give it: `0x01080001` for `Mono8`.
    pub pixel_format: u32,
    /// Bytes of padding after each row, as pylon's `PaddingX` says.
    pub padding: usize,
    /// The camera's number for it, which counts each frame it sent: pylon's block ID,
    /// Vimba X's frame ID; `None` where the SDK gives none.
    pub frame_id: Option<u64>,
    /// The camera's timestamp of it, in ticks of its own; 0 where it gives none.
    pub timestamp: u64,
    /// Whether it came whole.
    pub complete: bool,
    /// Its bytes, row after row, each row followed by its padding.
    pub data: &'a [u8],
}

/// What a grab gives [`Deliver`].
#[derive(Debug)]
pub enum Delivery<'a> {
    /// A frame, whole or not.
    Frame(Grabbed<'a>),
    /// The grab failed and has stopped: nothing more comes from it.
    Failed(Error),
}

/// What a grab hands each frame to, on a thread of the SDK's or the grab's own. It returns
/// soon: the core copies the frame out and queues nothing back to the SDK.
pub type Deliver = Box<dyn FnMut(Delivery<'_>) + Send>;

/// A grab under way, until it is stopped or dropped.
pub trait Grabbing: Send {
    /// Stops it, and the acquisition: once this returns, nothing more is delivered, no
    /// delivery is still running, and its [`Deliver`] has been dropped.
    fn stop(self: Box<Self>) -> Result<()>;
}

/// What the SDK calls when it finds an opened camera gone, from any thread: pylon's device
/// removal callback, Vimba X's camera discovery event. It says why. It never blocks: it
/// tells the core's keeper, which closes the camera and opens it again once it answers.
#[derive(Clone)]
pub struct Lost(Arc<dyn Fn(String) + Send + Sync>);

impl Lost {
    /// A notifier that calls `lost`.
    pub fn new(lost: impl Fn(String) + Send + Sync + 'static) -> Self {
        Self(Arc::new(lost))
    }

    /// Says the camera is gone, and why.
    pub fn lost(&self, why: impl Into<String>) {
        (self.0)(why.into())
    }
}

impl fmt::Debug for Lost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Lost")
    }
}

/// A camera opened through an SDK, by its features' GenICam names. The core calls it from
/// one thread at a time, and closes it by dropping it, once no grab of it runs.
pub trait GenicamDevice: Send {
    /// Which camera it is.
    fn info(&self) -> &CameraInfo;

    /// The names of every feature it has, readable or not, categories left out.
    fn names(&self) -> Result<Vec<String>>;

    /// The feature `name` as it is now, or `None` if the camera hasn't it.
    fn feature(&self, name: &str) -> Result<Option<FeatureInfo>>;

    /// The feature `name`'s value.
    fn get(&self, name: &str) -> Result<FeatureValue>;

    /// Sets the feature `name` to `value`, a value of its type: an integer's may be given
    /// a [`FeatureValue::Integer`] alone, a float's a [`FeatureValue::Float`] or an
    /// integer.
    fn set(&self, name: &str, value: &FeatureValue) -> Result<()>;

    /// Runs the command `name`.
    fn execute(&self, name: &str) -> Result<()>;

    /// How many ticks a second its frames' timestamps count, where the SDK knows: Vimba X's
    /// are nanoseconds. `None` if it doesn't, and the core asks the camera's
    /// `GevTimestampTickFrequency`; without that, the frames are stamped as they come.
    fn tick_hz(&self) -> Option<u64>;

    /// Grabs into `buffers` buffers the driver allocates, as the camera is set now, each
    /// lent to `deliver` for its call and queued again once it returns, until the grab is
    /// stopped: the SDK's stream grabber opened, its buffers queued, `AcquisitionStart`
    /// run. The format and the size don't change meanwhile.
    fn grab(&self, buffers: usize, deliver: Deliver) -> Result<Box<dyn Grabbing>>;
}

/// A vendor's SDK, loaded and started: its cameras, listed and opened.
pub trait GenicamSdk: Send + Sync {
    /// Its name, as its errors say it: `pylon`, `Vimba X`.
    fn name(&self) -> &str;

    /// The cameras it finds now.
    fn cameras(&self) -> Result<Vec<CameraInfo>>;

    /// Opens `camera`, one [`GenicamSdk::cameras`] gave, for this process alone; `lost` is
    /// what it calls if the camera goes. The core never opens a camera it holds open.
    fn open(&self, camera: &CameraInfo, lost: Lost) -> Result<Box<dyn GenicamDevice>>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_maker_is_named_once() {
        let info = |vendor: &str, model: &str| CameraInfo {
            id: "1".into(),
            serial: "1".into(),
            vendor: vendor.into(),
            model: model.into(),
            name: String::new(),
            transport: String::new(),
        };
        assert_eq!(
            info("Basler", "acA1920-40um").maker_and_model(),
            "Basler acA1920-40um"
        );
        assert_eq!(
            info("Allied Vision", "Allied Vision 1800 U-500c").maker_and_model(),
            "Allied Vision 1800 U-500c"
        );
        assert_eq!(info("", "Emulation").maker_and_model(), "Emulation");
    }

    #[test]
    fn a_value_says_what_it_holds() {
        assert_eq!(FeatureValue::Integer(3).as_f64(), Some(3.0));
        assert_eq!(FeatureValue::Float(2.5).as_i64(), None);
        assert_eq!(
            FeatureValue::Enumeration("Mono8".into()).as_str(),
            Some("Mono8")
        );
        assert_eq!(FeatureValue::Text("a".into()).to_string(), "\"a\"");
        let lost = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let said = lost.clone();
        let notifier = Lost::new(move |why| said.lock().unwrap().push(why));
        notifier.clone().lost("unplugged");
        assert_eq!(*lost.lock().unwrap(), ["unplugged"]);
    }
}
