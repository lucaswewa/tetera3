//! The cameras Vimba X finds, with Vimba X installed: its version, the transport layers VmbC
//! loaded, and each camera, with the transport layer that found it. It opens none.
//!
//! ```text
//! cargo run -p tetera-vimba --example cameras
//! ```
//!
//! Given a transport layer's `.cti` file, or a folder of them, it starts Vimba X with those
//! in place of `VmbC.xml`'s: the Camera Simulator TL's own file finds its cameras alone.
//!
//! ```text
//! cargo run -p tetera-vimba --example cameras -- "C:\Program Files\Allied Vision\Vimba X\cti\VimbaCameraSimulatorTL.cti"
//! ```

use std::path::PathBuf;
use std::process::ExitCode;
use tetera_core::Result;
use tetera_vimba::VimbaX;

fn main() -> ExitCode {
    match list() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn list() -> Result<()> {
    let transport = std::env::args_os().nth(1).map(PathBuf::from);
    let vimba = VimbaX::load()?;
    let version = vimba.version()?;
    let file = version.file.as_deref().unwrap_or("of no file version");
    println!(
        "Vimba X {file}, its C API {}, at {}",
        version.api,
        vimba.path().display()
    );
    let session = vimba.start(transport.as_deref())?;
    let transports = session.transports()?;
    match session.transport() {
        Some(path) => println!(
            "{} transport layers, from {}:",
            transports.len(),
            path.display()
        ),
        None => println!(
            "{} transport layers, as VmbC.xml names them:",
            transports.len()
        ),
    }
    for t in &transports {
        println!("  {} {}, by {}: {}", t.name, t.version, t.vendor, t.path);
    }
    let cameras = session.cameras()?;
    println!("{} cameras:", cameras.len());
    for c in &cameras {
        println!(
            "  {}: {}, serial number {}, {}, through {}",
            c.id, c.model, c.serial, c.name, c.transport
        );
    }
    Ok(())
}
