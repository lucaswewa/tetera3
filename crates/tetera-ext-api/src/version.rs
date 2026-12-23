//! The extension API's version, and the check of an extension's range against it.
//!
//! The API is versioned with semver. P0.14 froze it at `1.0.0-alpha.1` on 2026-12-22,
//! with what it re-exports, the contracts and `tetera-core`: from then on, each change to
//! them is a phase of its own that bumps this version (plan §7.5), until M2's close
//! freezes it as 1.0. An extension says which versions it works with as a range, which
//! this one must be in.
//!
//! Its changes since the freeze:
//!
//! - **`1.0.0-alpha.2`,** on 2026-12-22: a project's or an artifact's name can't be one of
//!   the device names newer Windows keeps, `COM0`, `LPT0`, and `COM` and `LPT` with a
//!   superscript 1, 2 or 3 (`tetera-data-api`'s `name::check_file_name`).
//!
//! **A prerelease is in a range only if the range names one of the same version.** So
//! during the alpha an extension asks for `^1.0.0-alpha.1` or a later alpha, which takes
//! this version and every later 1.x; `^1.0`, which names no prerelease, waits for 1.0.0 itself, as `semver`
//! and Cargo have it. [`compatible`] is the range an extension built against this API asks
//! for.

use semver::{Version, VersionReq};
use tetera_core::{Error, Result};

/// The extension API's version, as text.
pub const API: &str = "1.0.0-alpha.2";

/// The extension API's version.
pub fn version() -> Version {
    Version::parse(API).expect("the API's version is one")
}

/// The range an extension built against this API asks for: this version, and every later
/// one of the same major version.
pub fn compatible() -> VersionReq {
    VersionReq::parse(&format!("^{API}")).expect("the API's range is one")
}

/// Whether this API is in `range`: [`ErrorKind::InvalidArgument`](tetera_core::ErrorKind)
/// naming both if not, "it needs the extension API ^1.0, and this Tetera offers
/// 1.0.0-alpha.2".
pub fn check(range: &VersionReq) -> Result<()> {
    if range.matches(&version()) {
        return Ok(());
    }
    Err(Error::invalid_argument(format!(
        "it needs the extension API {range}, and this Tetera offers {API}"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn range(text: &str) -> VersionReq {
        VersionReq::parse(text).unwrap()
    }

    #[test]
    fn ranges_that_name_this_prerelease_or_an_earlier_one_take_it() {
        for ok in [
            "^1.0.0-alpha.1",
            "^1.0.0-alpha.2",
            "=1.0.0-alpha.2",
            ">=1.0.0-alpha.1, <2",
            "^1.0.0-alpha",
        ] {
            check(&range(ok)).unwrap_or_else(|e| panic!("{ok}: {e}"));
        }
        check(&compatible()).unwrap();
        assert!(compatible().matches(&Version::parse("1.4.2").unwrap()));
        assert!(!compatible().matches(&Version::parse("2.0.0").unwrap()));
    }

    #[test]
    fn ranges_that_exclude_it_are_refused_naming_both_versions() {
        for refused in [
            "^1.0",
            "^1.0.0",
            ">=1.0.0",
            "*",
            "^1.0.0-alpha.3",
            "=1.0.0-alpha.1",
            "^0.9",
            "^2",
        ] {
            let e = check(&range(refused)).unwrap_err();
            assert_eq!(e.kind(), tetera_core::ErrorKind::InvalidArgument);
            let says = format!(
                "it needs the extension API {}, and this Tetera offers 1.0.0-alpha.2",
                range(refused)
            );
            assert_eq!(e.message(), says);
        }
    }
}
