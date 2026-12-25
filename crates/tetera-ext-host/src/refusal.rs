//! Why a package is refused, and by which guard (ADR-0028).

use std::fmt;
use tetera_ext_api::core::Error;

/// The guard that refused a package. The order they run in is the reader's, as
/// [`package`](crate::package) gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Guard {
    /// Not a ZIP that can be read from its first byte; or one whose local headers disagree
    /// with its central directory.
    Zip,
    /// More entries than the limit.
    Entries,
    /// More bytes unpacked than the limit, by what the entries say.
    Size,
    /// An entry that unpacks past the ratio's limit of its packed size, or entries whose data
    /// overlap: a ZIP bomb's.
    Ratio,
    /// An entry's name that leaves the package's folder: a `..` part, an absolute path or a
    /// drive.
    Traversal,
    /// An entry's name that isn't a plain relative path: not UTF-8, empty, with an empty or
    /// `.` part, a control character, or a part longer than Windows takes.
    Name,
    /// A name Windows keeps or reads as another: a device's, such as `CON` or `NUL`; one with
    /// a character Windows keeps, such as `:` or `*`; or one with a part ending in a dot or a
    /// space, which Windows drops.
    Reserved,
    /// Two entries of the same name, or names that differ by case alone, whether files' or
    /// folders'; or a file where another entry needs a folder.
    Duplicate,
    /// A symbolic link, a reparse point, or anything else that is neither a file nor a folder.
    Link,
    /// An encrypted entry.
    Encrypted,
    /// An entry compressed other than stored or deflated.
    Method,
    /// An entry that unpacks to more than it says.
    Overrun,
    /// An entry that fails its checksum, doesn't inflate, or unpacks to less than it says.
    Checksum,
    /// No manifest, or one that isn't sound.
    Manifest,
    /// A manifest whose range of the extension API excludes this Tetera's.
    Api,
    /// A file the manifest needs that isn't in the package.
    Missing,
    /// A Rust library that isn't a DLL for this platform: Windows on x86-64 (ADR-0002).
    Platform,
    /// The package couldn't be read.
    Io,
}

impl Guard {
    /// Every guard.
    pub const ALL: [Guard; 18] = [
        Guard::Zip,
        Guard::Entries,
        Guard::Size,
        Guard::Ratio,
        Guard::Traversal,
        Guard::Name,
        Guard::Reserved,
        Guard::Duplicate,
        Guard::Link,
        Guard::Encrypted,
        Guard::Method,
        Guard::Overrun,
        Guard::Checksum,
        Guard::Manifest,
        Guard::Api,
        Guard::Missing,
        Guard::Platform,
        Guard::Io,
    ];

    /// Its name, in lower case: `traversal`.
    pub fn name(self) -> &'static str {
        match self {
            Guard::Zip => "zip",
            Guard::Entries => "entries",
            Guard::Size => "size",
            Guard::Ratio => "ratio",
            Guard::Traversal => "traversal",
            Guard::Name => "name",
            Guard::Reserved => "reserved",
            Guard::Duplicate => "duplicate",
            Guard::Link => "link",
            Guard::Encrypted => "encrypted",
            Guard::Method => "method",
            Guard::Overrun => "overrun",
            Guard::Checksum => "checksum",
            Guard::Manifest => "manifest",
            Guard::Api => "api",
            Guard::Missing => "missing",
            Guard::Platform => "platform",
            Guard::Io => "io",
        }
    }
}

impl fmt::Display for Guard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.name())
    }
}

/// A package refused: by which guard, and why, in words for its author.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// The guard that refused it.
    pub guard: Guard,
    /// Why.
    pub reason: String,
}

impl Refusal {
    /// A refusal by `guard`, for `reason`.
    pub fn new(guard: Guard, reason: impl Into<String>) -> Self {
        Self {
            guard,
            reason: reason.into(),
        }
    }

    /// The refusal an error carries as its source, if it came from one: what a refused
    /// install's error says, for the `extensions` Thing to name the guard (P2.14).
    pub fn of(error: &Error) -> Option<&Refusal> {
        std::error::Error::source(error)?.downcast_ref::<Refusal>()
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.reason)
    }
}

impl std::error::Error for Refusal {}

impl From<Refusal> for Error {
    /// [`ErrorKind::InvalidArgument`](tetera_ext_api::core::ErrorKind), naming the guard and
    /// why, with the refusal as its source.
    fn from(refusal: Refusal) -> Self {
        let message = format!(
            "the package is refused by its {} guard: {}",
            refusal.guard, refusal.reason
        );
        Error::invalid_argument(message).with_source(refusal)
    }
}
