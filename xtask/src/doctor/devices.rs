//! The devices and their stand-ins: Tucsen's SDK and the MIChrome 20, pylon and its camera
//! emulator, Vimba X and its Camera Simulator TL, grblHAL's simulator, and the serial ports.

use super::probe::{file_version, powershell};
use super::{Check, Need, Of, Probe, checkout, first_line};
use std::path::{Path, PathBuf};

const TUCSEN: Need = Need::From("P0.04");
const GENICAM: Need = Need::From("P0.05");
const SDK: Of = Of("tucsen sdk", TUCSEN);
const CAMERA: Of = Of("michrome 20", TUCSEN);
const PYLON: Of = Of("pylon", GENICAM);
const EMULATOR: Of = Of("pylon emulator", GENICAM);
const VIMBA: Of = Of("vimba x", GENICAM);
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
    vec![
        tucsen_sdk(probe),
        michrome(probe),
        library(probe, PYLON, &pylon, r"Runtime\x64\PylonC_v10.dll"),
        pylon_emulator(probe, &pylon.join(r"Runtime\x64")),
        library(probe, VIMBA, &vimba, r"api\bin\VmbC.dll"),
        vimba_simulator(probe, &vimba),
        grbl_simulator(probe, root),
        serial_ports(probe),
    ]
}

fn tucsen_sdk(probe: &dyn Probe) -> Check {
    let set = probe.env(TUCSEN_SDK).map(PathBuf::from);
    let set = set.map(|dir| dir.join("TUCam.dll"));
    let where_is = || probe.run("where.exe", &["TUCam.dll"]);
    let on_path = || where_is().map(|t| PathBuf::from(first_line(&t)));
    let Some(dll) = set.filter(|dll| probe.exists(dll)).or_else(on_path) else {
        let fix = format!("install Tucsen's Windows SDK, and set {TUCSEN_SDK} to its folder");
        return SDK.missing(format!("no TUCam.dll: {fix}"));
    };
    let version = file_version(probe, &dll).unwrap_or("version unread".into());
    SDK.ok(format!("{}, {version}", dll.display()))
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
    let port = parts.get(2).and_then(|p| p.rsplit('.').next());
    let port = port.unwrap_or_default();
    let usb2 = "plug it into a USB 3 socket, with a USB 3 cable";
    let hub = "a hub between?";
    match port.get(..2) {
        _ if status != "OK" => CAMERA.warn(format!("{what}, but Windows says {status}")),
        Some("SS") => CAMERA.ok(format!("{what}, on SuperSpeed port {port}")),
        Some("HS") => CAMERA.warn(format!("{what}, on USB 2 port {port}: {usb2}")),
        _ => CAMERA.warn(format!("{what}, on a port Windows doesn't name: {hub}")),
    }
}

/// An SDK's C library, `dll` under its folder `dir`: the library's version, and the package's
/// when its `VersionInfo.txt` says.
fn library(probe: &dyn Probe, of: Of, dir: &Path, dll: &str) -> Check {
    let dll = dir.join(dll);
    if !probe.exists(&dll) {
        return of.missing(format!("no {}: install {}", dll.display(), of.0));
    }
    let version = file_version(probe, &dll).unwrap_or("version unread".into());
    let found = format!("{}, {version}", dll.display());
    match probe.read(&dir.join("VersionInfo.txt")) {
        Some(package) => of.ok(format!("{}, {found}", package.trim())),
        None => of.ok(found),
    }
}

fn pylon_emulator(probe: &dyn Probe, runtime: &Path) -> Check {
    let mut names = probe.list(runtime).into_iter();
    let tl = names.find(|f| f.starts_with("PylonCamEmu"));
    let set = "set it to how many cameras to emulate (the owner's)";
    match (tl, probe.env("PYLON_CAMEMU")) {
        (Some(tl), Some(n)) => EMULATOR.ok(format!("{tl}, PYLON_CAMEMU={n}")),
        (Some(tl), None) => EMULATOR.warn(format!("{tl} is there, but PYLON_CAMEMU isn't: {set}")),
        (None, _) => EMULATOR.missing("no PylonCamEmu transport layer: add pylon's emulator"),
    }
}

fn vimba_simulator(probe: &dyn Probe, vimba: &Path) -> Check {
    let cti = vimba.join("cti");
    if !probe.exists(&cti.join("VimbaCameraSimulatorTL.cti")) {
        return SIMULATOR.missing("no VimbaCameraSimulatorTL.cti: it comes with Vimba X");
    }
    let folder = cti.display().to_string().to_lowercase();
    let config = probe.read(&vimba.join(r"api\bin\VmbC.xml"));
    let config = config.unwrap_or_default().to_lowercase();
    let gentl = probe.env("GENICAM_GENTL64_PATH").unwrap_or_default();
    if config.contains(&format!(">{folder}<")) {
        SIMULATOR.ok("VimbaCameraSimulatorTL.cti, in VmbC.xml's CtiPaths")
    } else if gentl.to_lowercase().contains(&folder) {
        SIMULATOR.ok("VimbaCameraSimulatorTL.cti, on GENICAM_GENTL64_PATH")
    } else {
        let add = "add it to VmbC.xml's CtiPaths";
        SIMULATOR.warn(format!("VmbC loads nothing from {}: {add}", cti.display()))
    }
}

fn grbl_simulator(probe: &dyn Probe, root: &Path) -> Check {
    let dirs = [root.join(GRBL_SIM), checkout(root).join(GRBL_SIM)];
    let exe = |dir: &PathBuf| {
        let mut names = probe.list(dir).into_iter();
        let name = names.find(|f| f.to_lowercase().ends_with(".exe"))?;
        Some(dir.join(name))
    };
    match dirs.iter().find_map(exe) {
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
