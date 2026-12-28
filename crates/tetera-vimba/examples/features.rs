//! Every feature of one camera Vimba X finds, as the driver reads it: its type, whether it
//! reads and writes now, its value, and its range or choices, as a table. It opens the
//! camera for full access and writes nothing: a camera another program holds is refused.
//!
//! ```text
//! cargo run -p tetera-vimba --example features -- DEV_1AB22C00CBC8
//! ```
//!
//! The camera is named by Vimba X's ID for it or its serial number. Given a transport layer's
//! `.cti` file, or a folder of them, after it, it starts Vimba X with those in place of
//! `VmbC.xml`'s, as the `list` example does:
//!
//! ```text
//! cargo run -p tetera-vimba --example features -- DEV_Cam1 "C:\Program Files\Allied Vision\Vimba X\cti\VimbaCameraSimulatorTL.cti"
//! ```

use std::path::PathBuf;
use std::process::ExitCode;
use tetera_core::{Error, Result};
use tetera_genicam::{FeatureInfo, FeatureType, GenicamSdk, Lost};
use tetera_vimba::{Vimba, VimbaX};

fn main() -> ExitCode {
    match features() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

/// A feature's range or choices, as the table shows them.
fn range(info: &FeatureInfo) -> String {
    match &info.kind {
        FeatureType::Integer { min, max, inc } => format!("{min} to {max}, step {inc}"),
        FeatureType::Float {
            min,
            max,
            inc,
            unit,
        } => {
            let unit = if unit.is_empty() {
                String::new()
            } else {
                format!(" {unit}")
            };
            match inc {
                Some(inc) => format!("{min} to {max}{unit}, step {inc}"),
                None => format!("{min} to {max}{unit}, no step given"),
            }
        }
        FeatureType::Enumeration { choices } => choices.join(", "),
        FeatureType::Text { max_len: Some(n) } => format!("at most {n} characters"),
        FeatureType::Text { max_len: None } => "no longest given".into(),
        FeatureType::Other(what) => what.clone(),
        FeatureType::Boolean | FeatureType::Command => String::new(),
    }
}

/// Its type, as the table names it.
fn type_name(kind: &FeatureType) -> &'static str {
    match kind {
        FeatureType::Integer { .. } => "integer",
        FeatureType::Float { .. } => "float",
        FeatureType::Enumeration { .. } => "enumeration",
        FeatureType::Boolean => "boolean",
        FeatureType::Command => "command",
        FeatureType::Text { .. } => "string",
        FeatureType::Other(_) => "other",
    }
}

fn features() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let id = args
        .next()
        .ok_or_else(|| Error::invalid_argument("name the camera: its ID or serial number"))?;
    let transport = args.next().map(PathBuf::from);
    let session = VimbaX::load()?.start(transport.as_deref())?;
    let sdk = Vimba::new(session);
    let cameras = sdk.cameras()?;
    let info = (cameras.iter())
        .find(|c| c.id == id || c.serial == id)
        .ok_or_else(|| Error::not_found(format!("Vimba X finds no camera {id}")))?;
    let device = sdk.open(info, Lost::new(|why| eprintln!("lost: {why}")))?;
    println!(
        "{}: {}, serial number {}, through {}\n",
        info.id, info.model, info.serial, info.transport
    );
    println!("| Feature | Type | Access | Value | Range or choices |");
    println!("|---|---|---|---|---|");
    let names = device.names()?;
    for name in &names {
        let info = match device.feature(name) {
            Ok(Some(info)) => info,
            Ok(None) => continue,
            Err(e) => {
                println!("| `{name}` | | | unreadable: {e} | |");
                continue;
            }
        };
        let access = match (info.readable, info.writable) {
            (true, true) => "RW",
            (true, false) => "RO",
            (false, true) => "WO",
            (false, false) => "none now",
        };
        let value = match info.kind {
            FeatureType::Command | FeatureType::Other(_) => String::new(),
            _ if !info.readable => String::new(),
            _ => match device.get(name) {
                Ok(value) => value.to_string().trim_matches('"').to_owned(),
                Err(e) => format!("unreadable: {e}"),
            },
        };
        println!(
            "| `{name}` | {} | {access} | {value} | {} |",
            type_name(&info.kind),
            range(&info)
        );
    }
    println!("\n{} features", names.len());
    Ok(())
}
