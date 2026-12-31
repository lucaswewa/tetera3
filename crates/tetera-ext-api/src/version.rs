//! The extension API's version, and the check of an extension's range against it.
//!
//! The API is versioned with semver. P0.14 froze it at `1.0.0-alpha.1` on 2026-12-22, with
//! what it re-exports, the contracts and `tetera-core`, P2.23 made it `1.0.0` at M2's close
//! (ADR-0035), and P4.11 `1.1.0` (ADR-0047). **What an extension builds against 1.0.0 keeps
//! working through every 1.x:** a 1.x adds to the API, and never changes or takes away what
//! it has. A change that would break an extension waits for 2.0. Each change is still a
//! phase of its own that bumps this version and updates every caller with it (plan §7.5):
//! the minor version for an addition, the patch for a fix.
//!
//! An extension says which versions it works with as a range, which this one must be in.
//! [`compatible`] is the range an extension built against this API asks for, `^1.1`: this
//! version and every later 1.x. One built against 1.0.0 asks for `^1.0`, which this takes;
//! a 1.0.0 host refuses `^1.1`, naming both versions, as the extension may use what 1.1.0
//! added.
//!
//! **A range that names a prerelease is refused,** by [`check`] as by semver. Semver takes
//! `1.1.0` into `^1.0.0-alpha.2`, which is `>=1.0.0-alpha.2, <2.0.0`; but an extension built
//! for an alpha is built for an API that 1.0.0 changed, and must be built again, for `^1.1`.
//! The words name both versions: "it needs the extension API ^1.0.0-alpha.2, and this
//! Tetera offers 1.1.0: it is built for a prerelease, and must be built again for ^1.1".
//!
//! Its versions:
//!
//! - **`1.0.0-alpha.2`,** on 2026-12-22: a project's or an artifact's name can't be one of
//!   the device names newer Windows keeps, `COM0`, `LPT0`, and `COM` and `LPT` with a
//!   superscript 1, 2 or 3 (`tetera-data-api`'s `name::check_file_name`).
//! - **`1.0.0`,** on 2026-12-27, frozen for 1.x (ADR-0035): no card type a registry or a
//!   manifest takes has a standard type's name ([`cards::check`](crate::cards::check)); a
//!   device's [`Setup`](crate::devices::Setup) is made by its `new`, so that a 1.x can lend
//!   it more; what a 1.x may add to is `#[non_exhaustive]`: a panel's place, a permission,
//!   what the registrar lists and its kinds, and a manifest and what it provides; so are
//!   the contracts' lists that a new device, driver or kind of workflow adds to: a pixel
//!   format, a camera's triggers and its reasons for dropped frames, the HAL's events, a
//!   device's role and its kind, a workflow's category, and a job's and the lock's events,
//!   with [`Role::ORDER`](crate::workflow::Role::ORDER) and
//!   [`Category::ALL`](crate::workflow::Category::ALL) slices, so that they can grow too;
//!   and a range that names a prerelease is refused.
//! - **`1.1.0`,** on 2026-12-31 (ADR-0047), by additions alone. Artifacts in parts, too large
//!   to hand over as one buffer, such as a deep-zoom pyramid: `data::parts`, with
//!   [`Parts`](crate::data::Parts) and [`Part`](crate::data::Part);
//!   [`DatasetWriter::attach_parts`](crate::data::DatasetWriter::attach_parts) and its
//!   [`PartsWriter`](crate::data::PartsWriter); and the reader's
//!   [`parts`](crate::data::DatasetReader::parts),
//!   [`artifact_parts`](crate::data::DatasetReader::artifact_parts) and
//!   [`artifact_part`](crate::data::DatasetReader::artifact_part). Each method has a default
//!   body, so that a store built against 1.0 builds as it is, keeping no parts. A part's
//!   name, checked by `data::name::check_part_name`. The workflow category
//!   [`Process`](crate::workflow::Category::Process), last in `Category::ALL`. ABI 1's calls
//!   of the parts, which only a library built against 1.1's glue makes, and a Python
//!   workflow's.

use semver::{Version, VersionReq};
use tetera_core::{Error, Result};

/// The extension API's version, as text.
pub const API: &str = "1.1.0";

/// The extension API's version.
pub fn version() -> Version {
    Version::parse(API).expect("the API's version is one")
}

/// The range an extension built against this API asks for: this version, and every later
/// one of the same major version, `^1.1`.
pub fn compatible() -> VersionReq {
    compatible_with(&version())
}

/// The range an extension built against `api` asks for: `^<major>.<minor>` for a release,
/// and `^<api>` for a prerelease, which takes no other version's prereleases.
fn compatible_with(api: &Version) -> VersionReq {
    let range = if api.pre.is_empty() {
        format!("^{}.{}", api.major, api.minor)
    } else {
        format!("^{api}")
    };
    VersionReq::parse(&range).expect("the API's range is one")
}

/// Whether this API is in `range`, as [`check_for`] has it.
pub fn check(range: &VersionReq) -> Result<()> {
    check_for(range, &version())
}

/// Whether the extension API `api` is in `range`:
/// [`ErrorKind::InvalidArgument`](tetera_core::ErrorKind) naming both if not, "it needs the
/// extension API ^2.0, and this Tetera offers 1.1.0".
///
/// A release is in no range that names a prerelease, though semver's own
/// [`VersionReq::matches`] may take it: "it needs the extension API ^1.0.0-alpha.2, and
/// this Tetera offers 1.1.0: it is built for a prerelease, and must be built again for
/// ^1.1". A prerelease is in a range only as semver has it, if the range names a
/// prerelease of the same version.
pub fn check_for(range: &VersionReq, api: &Version) -> Result<()> {
    let needs = || format!("it needs the extension API {range}, and this Tetera offers {api}");
    if !range.matches(api) {
        return Err(Error::invalid_argument(needs()));
    }
    if api.pre.is_empty() && range.comparators.iter().any(|c| !c.pre.is_empty()) {
        return Err(Error::invalid_argument(format!(
            "{}: it is built for a prerelease, and must be built again for {}",
            needs(),
            compatible_with(api)
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_core::ErrorKind;

    fn range(text: &str) -> VersionReq {
        VersionReq::parse(text).unwrap()
    }

    fn api(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    #[test]
    fn this_is_1_1_0_and_its_range_is_every_later_1_x() {
        assert_eq!(version(), Version::new(1, 1, 0));
        assert_eq!(compatible().to_string(), "^1.1");
        check(&compatible()).unwrap();
        assert!(compatible().matches(&api("1.4.2")));
        assert!(
            !compatible().matches(&api("1.0.0")),
            "a 1.0 host refuses it"
        );
        assert!(!compatible().matches(&api("2.0.0")));
        assert!(!compatible().matches(&api("0.9.9")));
        assert_eq!(compatible_with(&api("1.3.2")).to_string(), "^1.3");
        assert_eq!(
            compatible_with(&api("2.0.0-alpha.1")).to_string(),
            "^2.0.0-alpha.1"
        );
    }

    /// An extension built against 1.0.0 asks for `^1.0`, and is taken: 1.1.0 only adds.
    #[test]
    fn ranges_that_take_1_1_0_and_name_no_prerelease_take_it() {
        for ok in [
            "^1.0",
            "^1",
            "^1.0.0",
            "^1.1",
            "~1.1",
            "=1.1.0",
            ">=1.0.0",
            ">=0.9, <2",
            "*",
        ] {
            check(&range(ok)).unwrap_or_else(|e| panic!("{ok}: {e}"));
        }
    }

    #[test]
    fn ranges_that_exclude_it_are_refused_naming_both_versions() {
        for refused in [
            "^1.2",
            "^2",
            "^0.9",
            "~1.0",
            "=1.0.0",
            "=1.0.0-alpha.2",
            "<1.1.0",
            ">1.1.0, <2",
        ] {
            let e = check(&range(refused)).unwrap_err();
            assert_eq!(e.kind(), ErrorKind::InvalidArgument);
            let says = format!(
                "it needs the extension API {}, and this Tetera offers 1.1.0",
                range(refused)
            );
            assert_eq!(e.message(), says);
        }
    }

    /// What an extension built against 1.1.0 asks for, a 1.0.0 host refuses, naming both.
    #[test]
    fn a_1_0_host_refuses_what_1_1_builds() {
        let e = check_for(&compatible(), &api("1.0.0")).unwrap_err();
        assert_eq!(
            e.message(),
            "it needs the extension API ^1.1, and this Tetera offers 1.0.0"
        );
    }

    /// The alpha's ranges take 1.1.0 by semver's own rule, which is why the check has a
    /// rule of its own for them.
    #[test]
    fn semver_takes_1_1_0_into_an_alphas_range() {
        for alpha in [
            "^1.0.0-alpha.2",
            "^1.0.0-alpha.1",
            "^1.0.0-alpha",
            ">=1.0.0-alpha.1",
        ] {
            assert!(range(alpha).matches(&version()), "{alpha}");
        }
    }

    #[test]
    fn an_alphas_range_is_refused_naming_both_versions() {
        for alpha in [
            "^1.0.0-alpha.2",
            "^1.0.0-alpha.1",
            "^1.0.0-alpha",
            ">=1.0.0-alpha.1, <2",
            "^1.0, >=1.0.0-alpha.2",
        ] {
            let e = check(&range(alpha)).unwrap_err();
            assert_eq!(e.kind(), ErrorKind::InvalidArgument);
            assert_eq!(
                e.message(),
                format!(
                    "it needs the extension API {}, and this Tetera offers 1.1.0: it is built \
                     for a prerelease, and must be built again for ^1.1",
                    range(alpha)
                )
            );
        }
    }

    /// A later 1.x takes what 1.0's extensions ask for, and refuses the alpha's as 1.0.0
    /// does; a prerelease, if one is ever made, takes a range only as semver has it.
    #[test]
    fn other_versions_are_checked_by_the_same_rules() {
        check_for(&range("^1.0"), &api("1.3.0")).unwrap();
        let e = check_for(&range("^1.0.0-alpha.2"), &api("1.3.0")).unwrap_err();
        assert_eq!(
            e.message(),
            "it needs the extension API ^1.0.0-alpha.2, and this Tetera offers 1.3.0: it is \
             built for a prerelease, and must be built again for ^1.3"
        );
        check_for(&range("^1.0.0-alpha.1"), &api("1.0.0-alpha.2")).unwrap();
        let e = check_for(&range("^1.0"), &api("1.0.0-alpha.2")).unwrap_err();
        assert_eq!(
            e.message(),
            "it needs the extension API ^1.0, and this Tetera offers 1.0.0-alpha.2"
        );
        check_for(&range("^2.0.0-beta.1"), &api("2.0.0-beta.2")).unwrap();
        check_for(&range("^1.0"), &api("2.0.0")).unwrap_err();
    }
}
