//! The devices and their stand-ins: Tucsen's SDK and the MIChrome 20, pylon and its camera
//! emulator, Vimba X and its Camera Simulator TL, grblHAL's simulator, and the serial ports.

use super::probe::{file_version, powershell};
use super::{Check, Need, Of, Probe, checkout, first_line};
use std::path::{Path, PathBuf};

const TUCSEN: Need = Need::From("P0.04");
const GENICAM: Need = Need::From("P0.05");
const SDK: Of = Of("tucsen sdk", TUCSEN);
const CAMERA: Of = Of("michrome 20", TUCSEN);
const EMULATOR: Of = Of("pylon emulator", GENICAM);
const SIMULATOR: Of = Of("vimba simulator", GENICAM);
const GRBL: Of = Of("grbl simulator", Need::From("P0.06"));
const SERIAL: Of = Of("serial ports", Need::From("P2.20"));
/// Tetera's variable for the folder of Tucsen's SDK.
pub const TUCSEN_SDK: &str = "TETERA_TUCSEN_SDK";
/// The MIChrome 20's USB vendor and product ids, as Windows names its device.
pub const MICHROME_20: &str = "VID_5453&PID_EC0B";
/// Where P0.06 unpacks grblHAL's simulator, which git ignores.
pub const GRBL_SIM: &str = r"spikes\grbl-probe\sim";

/// The devices' checks.
pub fn checks(probe: &dyn Probe, root: &Path) -> Vec<Check> {
    let programs = PathBuf::from(probe.env("ProgramFiles").unwrap_or_default());
    let pylon = programs.join(r"Basler\pylon");
    let vimba = probe.env("VIMBA_X_HOME").map(PathBuf::from);
    let vimba = vimba.unwrap_or_else(|| programs.join(r"Allied Vision\Vimba X"));
    let pylon_c = pylon.join(r"Runtime\x64\PylonC_v10.dll");
    let vmb_c = vimba.join(r"api\bin\VmbC.dll");
    vec![
        tucsen_sdk(probe),
        michrome(probe),
        library(
            probe,
            Of("pylon", GENICAM),
            &pylon_c,
            &pylon.join("VersionInfo.txt"),
        ),
        pylon_emulator(probe, &pylon.join(r"Runtime\x64")),
        library(
            probe,
            Of("vimba x", GENICAM),
            &vmb_c,
            &vimba.join("VersionInfo.txt"),
        ),
        vimba_simulator(probe, &vimba),
        grbl_simulator(probe, root),
        serial_ports(probe),
    ]
}

fn tucsen_sdk(probe: &dyn Probe) -> Check {
    let set = probe
        .env(TUCSEN_SDK)
        .map(|dir| PathBuf::from(dir).join("TUCam.dll"));
    let on_path = || {
        Some(PathBuf::from(first_line(
            &probe.run("where.exe", &["TUCam.dll"])?,
        )))
    };
    match set.filter(|dll| probe.exists(dll)).or_else(on_path) {
        Some(dll) => {
            let version = file_version(probe, &dll).unwrap_or("version unread".into());
            SDK.ok(format!("{}, {version}", dll.display()))
        }
        None => SDK.missing(format!(
            "no TUCam.dll: install Tucsen's Windows SDK, and set {TUCSEN_SDK} to its folder"
        )),
    }
}

fn michrome(probe: &dyn Probe) -> Check {
    let script = format!(
        "Get-PnpDevice -PresentOnly | Where-Object InstanceId -like 'USB\\{MICHROME_20}\\*' | \
         ForEach-Object {{ '{{0}}|{{1}}|{{2}}' -f $_.Status, $_.FriendlyName, \
         (Get-PnpDeviceProperty -InstanceId $_.InstanceId \
         -KeyName DEVPKEY_Device_BiosDeviceName).Data }}"
    );
    let found = powershell(probe, &script).unwrap_or_default();
    let Some(line) = found.lines().find(|l| l.contains('|')) else {
        return CAMERA.missing("no USB device 5453:EC0B: the owner moves the camera here in P0.04");
    };
    let parts: Vec<&str> = line.split('|').map(str::trim).collect();
    let (status, what) = (parts[0], format!("{}, 5453:EC0B", parts[1]));
    // The root hub's port, as ACPI names it: SSnn for SuperSpeed, HSnn for USB 2.
    let port = parts
        .get(2)
        .and_then(|p| p.rsplit('.').next())
        .unwrap_or_default();
    match port.get(..2) {
        _ if status != "OK" => CAMERA.warn(format!(
            "{what}, but Windows says {status}: install \
                                                    the driver that comes with Tucsen's SDK"
        )),
        Some("SS") => CAMERA.ok(format!("{what}, on SuperSpeed port {port}")),
        Some("HS") => CAMERA.warn(format!(
            "{what}, on USB 2 port {port}: plug it into a USB 3 socket, with a USB 3 cable"
        )),
        _ => CAMERA.warn(format!(
            "{what}, on a port Windows doesn't name: a hub between?"
        )),
    }
}

/// An SDK's C library, its version, and its package's version file when it has one.
fn library(probe: &dyn Probe, of: Of, dll: &Path, info: &Path) -> Check {
    if !probe.exists(dll) {
        return of.missing(format!("no {}: install {}", dll.display(), of.0));
    }
    let package = probe
        .read(info)
        .map(|v| format!("{}, ", v.trim()))
        .unwrap_or_default();
    let version = file_version(probe, dll).unwrap_or("version unread".into());
    let name = dll.file_name().unwrap_or_default().to_string_lossy();
    of.ok(format!(
        "{package}{name} {version}, {}",
        dll.parent().unwrap_or(dll).display()
    ))
}

fn pylon_emulator(probe: &dyn Probe, runtime: &Path) -> Check {
    let tl = probe
        .list(runtime)
        .into_iter()
        .find(|f| f.starts_with("PylonCamEmu"));
    match (tl, probe.env("PYLON_CAMEMU")) {
        (Some(tl), Some(n)) => EMULATOR.ok(format!("{tl}, PYLON_CAMEMU={n}")),
        (Some(tl), None) => EMULATOR.warn(format!(
            "{tl} is there, but PYLON_CAMEMU isn't set: set it to how many cameras to emulate \
             (the owner's)"
        )),
        (None, _) => EMULATOR.missing("no PylonCamEmu transport layer: add pylon's emulator"),
    }
}

fn vimba_simulator(probe: &dyn Probe, vimba: &Path) -> Check {
    let cti = vimba.join("cti");
    if !probe.exists(&cti.join("VimbaCameraSimulatorTL.cti")) {
        return SIMULATOR.missing("no VimbaCameraSimulatorTL.cti: it comes with Vimba X");
    }
    let folder = cti.display().to_string().to_lowercase();
    let config = probe
        .read(&vimba.join(r"api\bin\VmbC.xml"))
        .unwrap_or_default();
    let gentl = probe.env("GENICAM_GENTL64_PATH").unwrap_or_default();
    if config.to_lowercase().contains(&format!(">{folder}<")) {
        SIMULATOR.ok("VimbaCameraSimulatorTL.cti, in VmbC.xml's CtiPaths")
    } else if gentl.to_lowercase().contains(&folder) {
        SIMULATOR.ok("VimbaCameraSimulatorTL.cti, on GENICAM_GENTL64_PATH")
    } else {
        SIMULATOR.warn(format!(
            "VimbaCameraSimulatorTL.cti is there, but VmbC loads nothing from {}: add the \
             folder to VmbC.xml's CtiPaths (the owner's)",
            cti.display()
        ))
    }
}

fn grbl_simulator(probe: &dyn Probe, root: &Path) -> Check {
    let dirs = [root.join(GRBL_SIM), checkout(root).join(GRBL_SIM)];
    let exe = dirs.iter().find_map(|dir| {
        let exe = probe
            .list(dir)
            .into_iter()
            .find(|f| f.to_lowercase().ends_with(".exe"));
        Some(dir.join(exe?))
    });
    match exe {
        Some(exe) => GRBL.ok(exe.display().to_string()),
        None => GRBL.missing(format!(
            "no .exe in {GRBL_SIM}: the owner builds it with grblHAL's Web Builder \
             (driver Simulator, board Windows)"
        )),
    }
}

fn serial_ports(probe: &dyn Probe) -> Check {
    let key = r"HKLM\HARDWARE\DEVICEMAP\SERIALCOMM";
    let ports = probe.run("reg", &["query", key]).unwrap_or_default();
    let ports = ports.lines().filter(|l| l.contains("REG_SZ"));
    let ports: Vec<&str> = ports.filter_map(|l| l.split_whitespace().last()).collect();
    match ports.join(", ") {
        none if none.is_empty() => SERIAL.missing("none: the stage's controller isn't connected"),
        ports => SERIAL.ok(ports),
    }
}
