//! The cameras pylon finds, for writing a configuration: each one's serial number, device
//! class, model and name, as the device `pylon`'s settings take them, and whether pylon's
//! emulator is on. It opens none.
//!
//! ```powershell
//! $env:PYLON_CAMEMU = '2'   # pylon's emulator, with two cameras; leave it out for none
//! cargo run -p tetera-pylon --example list
//! ```

use std::process::ExitCode;
use tetera_ext_api::core::Result;
use tetera_genicam::GenicamSdk;
use tetera_pylon::{CAMEMU, KIND, Pylon, PylonSdk};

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
    let pylon = Pylon::load()?;
    let version = pylon.version().unwrap_or_else(|| "of no version".into());
    println!("pylon {version}, at {}", pylon.path().display());
    match pylon.emulator() {
        Ok(count) => println!("its emulator: on, with {count} cameras, as {CAMEMU} says"),
        Err(off) => println!("its emulator: {off}"),
    }
    let sdk = PylonSdk::with(pylon)?;
    let cameras = sdk.cameras()?;
    if cameras.is_empty() {
        println!("\npylon finds no camera.");
        return Ok(());
    }
    let width = |of: fn(&tetera_genicam::CameraInfo) -> &str, title: &str| {
        (cameras.iter().map(|c| of(c).len())).fold(title.len(), usize::max)
    };
    let (serial, class) = (
        width(|c| &c.serial, "serial"),
        width(|c| &c.transport, "device_class"),
    );
    println!("\n{:serial$}  {:class$}  camera", "serial", "device_class");
    for c in &cameras {
        // pylon's friendly name has the maker and model in it, as the emulator's has.
        let named = match c.name.as_str() {
            "" => c.maker_and_model(),
            name if name.contains(&c.model) => name.to_owned(),
            name => format!("{}, {name}", c.maker_and_model()),
        };
        println!("{:serial$}  {:class$}  {named}", c.serial, c.transport);
    }
    println!(
        "\nThe device `{KIND}` opens the camera its settings' `serial` names, of the \
         `device_class` they name: the first pylon finds, if they name none."
    );
    Ok(())
}
