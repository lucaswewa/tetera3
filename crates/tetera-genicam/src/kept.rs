//! What a camera keeps through its power, which Tetera never sets or runs, so that nothing
//! set from Tetera outlives the camera's power (ADR-0038).
//!
//! A camera keeps a setting in its non-volatile memory, and reads it as it powers up; a
//! command writes that memory. [`KEPT`] names each by GenICam's name for it: SFNC's, its
//! standard features naming convention, or a vendor's own where a camera has shown one. Each
//! entry says where it came from.
//!
//! - The core offers a kept value as a vendor feature that is read only, and offers no
//!   command.
//! - Each SDK's [`GenicamDevice`](crate::GenicamDevice) refuses to set a kept value or run a
//!   kept command, by [`refuse`], so that no caller of a driver reaches one either.
//!
//! What only resets or loads, such as `DeviceReset`, `UserSetLoad` and the selectors, keeps
//! nothing, and isn't here.

use tetera_core::{Error, Result};

/// How a camera keeps what a [`Kept`] names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keeps {
    /// A value it reads as it powers up, or keeps by its purpose.
    Value,
    /// A command that writes what it keeps.
    Command,
}

/// A setting a camera keeps through its power, or a command that writes one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Kept {
    /// Its GenICam name.
    pub name: &'static str,
    /// Whether it is a value or a command.
    pub keeps: Keeps,
    /// Where it comes from.
    pub source: &'static str,
}

const fn value(name: &'static str, source: &'static str) -> Kept {
    Kept {
        name,
        keeps: Keeps::Value,
        source,
    }
}

const fn command(name: &'static str, source: &'static str) -> Kept {
    Kept {
        name,
        keeps: Keeps::Command,
        source,
    }
}

/// SFNC's User Set Control.
const USER_SETS: &str = "SFNC, User Set Control; on the Alvium 1800 U-507m (P2.26)";
/// SFNC's GigE Vision transport layer: a persistent IP configuration.
const PERSISTENT_IP: &str = "SFNC, Transport Layer Control: GigE Vision's persistent IP";
/// What P2.26 found on the Alvium 1800 U-507m, from each feature's description in VmbC.
const ALVIUM: &str = "Allied Vision's, on the Alvium 1800 U-507m (P2.26)";

/// Every setting and command the camera keeps through its power, which Tetera never sets or
/// runs.
pub const KEPT: &[Kept] = &[
    // Values read as the camera powers up.
    value("UserSetDefault", USER_SETS),
    value(
        "UserSetDefaultSelector",
        "SFNC, User Set Control: UserSetDefault's older name",
    ),
    value("CorrectionSetDefault", ALVIUM),
    // An identifier the user programs is of use only if the camera keeps it.
    value(
        "DeviceUserID",
        "SFNC, Device Control; on the Alvium 1800 U-507m (P2.26)",
    ),
    value("GevPersistentIPAddress", PERSISTENT_IP),
    value("GevPersistentSubnetMask", PERSISTENT_IP),
    value("GevPersistentDefaultGateway", PERSISTENT_IP),
    value("GevCurrentIPConfigurationPersistentIP", PERSISTENT_IP),
    value("GevCurrentIPConfigurationDHCP", PERSISTENT_IP),
    value("GevCurrentIPConfigurationLLA", PERSISTENT_IP),
    // Commands that write the camera's non-volatile memory.
    command("UserSetSave", USER_SETS),
    command("LUTSaveAll", ALVIUM),
    command("LensShadingSaveAll", ALVIUM),
    // Its Write and Delete change the camera's files: its firmware, its corrections and its
    // user sets, on the Alvium.
    command(
        "FileOperationExecute",
        "SFNC, File Access Control; on the Alvium 1800 U-507m (P2.26)",
    ),
    command(
        "SequencerSetSave",
        "SFNC, Sequencer Control; kept on the Alvium 1800 U-507m, whose files hold the sets (P2.26)",
    ),
    command("SequencerConfigurationReset", ALVIUM),
];

/// The entry for `name` on [`KEPT`], if it has one.
pub fn kept(name: &str) -> Option<&'static Kept> {
    KEPT.iter().find(|k| k.name == name)
}

/// `Ok`, unless `name` is on [`KEPT`]: then
/// [`ErrorKind::InvalidArgument`](tetera_core::ErrorKind::InvalidArgument), saying why. Each
/// SDK's device calls it before it sets a feature or runs a command.
pub fn refuse(name: &str) -> Result<()> {
    match kept(name).map(|k| k.keeps) {
        None => Ok(()),
        Some(Keeps::Value) => Err(Error::invalid_argument(format!(
            "{name} is kept by the camera through its power, so Tetera doesn't set it"
        ))),
        Some(Keeps::Command) => Err(Error::invalid_argument(format!(
            "{name} writes what the camera keeps through its power, so Tetera doesn't run it"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_core::ErrorKind;

    #[test]
    fn what_outlives_the_cameras_power_is_refused_and_the_rest_is_let_through() {
        for name in ["UserSetDefault", "DeviceUserID", "CorrectionSetDefault"] {
            let e = refuse(name).unwrap_err();
            assert_eq!(e.kind(), ErrorKind::InvalidArgument, "{name}");
            assert_eq!(
                e.message(),
                format!("{name} is kept by the camera through its power, so Tetera doesn't set it")
            );
        }
        let e = refuse("UserSetSave").unwrap_err();
        assert_eq!(
            (e.kind(), e.message()),
            (
                ErrorKind::InvalidArgument,
                "UserSetSave writes what the camera keeps through its power, so Tetera doesn't \
                 run it"
            )
        );
        // What resets, loads or selects keeps nothing.
        for name in [
            "UserSetLoad",
            "UserSetSelector",
            "DeviceReset",
            "LUTLoadAll",
            "FileSelector",
            "TriggerSoftware",
            "Gamma",
        ] {
            assert!(refuse(name).is_ok(), "{name}");
        }
    }

    #[test]
    fn each_kept_name_is_listed_once_and_says_where_it_came_from() {
        for (i, k) in KEPT.iter().enumerate() {
            assert!(!k.source.is_empty(), "{}", k.name);
            assert_eq!(kept(k.name), Some(&KEPT[i]), "{} is listed once", k.name);
        }
        // The spec's four, among them.
        for name in [
            "UserSetSave",
            "UserSetDefault",
            "DeviceUserID",
            "CorrectionSetDefault",
        ] {
            assert!(kept(name).is_some(), "{name}");
        }
    }
}
