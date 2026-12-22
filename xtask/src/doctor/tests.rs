//! Each check passes and fails against made-up answers. Nothing here reads the machine.
//!
//! The tables of answers and cases keep a line each, so rustfmt is told to leave them.

use super::Status::{Missing, Ok as Fine, Warn};
use super::*;
use std::collections::HashMap;

const ROOT: &str = r"D:\repos\tetera3";
const VS: &str = r"C:\Program Files\Microsoft Visual Studio\18\Community";
const PYLON: &str = r"C:\Program Files\Basler\pylon";
const VIMBA: &str = r"C:\Program Files\Allied Vision\Vimba X";
const EMULATOR: &str = r"C:\Program Files\Basler\pylon\Runtime\x64\PylonCamEmu_v12_TL.dll";
const VMBC_XML: &str = r"C:\Program Files\Allied Vision\Vimba X\api\bin\VmbC.xml";

/// What this laptop's commands answer when everything is there: the needle a command line
/// holds, and its answer.
#[rustfmt::skip]
const ANSWERS: &[(&str, &str)] = &[
    ("rustc -vV", "release: 1.100.0\nhost: x86_64-pc-windows-msvc\n"),
    ("rustfmt --version", "rustfmt 1.11.0-stable"),
    ("cargo-clippy --version", "clippy 0.1.100"),
    ("cargo-deny --version", "cargo-deny 0.22.3"),
    ("cmake --version", "cmake version 4.3.1\n\nCMake suite"),
    ("nasm -v", "NASM version 3.01"),
    ("node --version", "v26.13.1"),
    ("npm.cmd --version", "11.20.0"),
    ("gh --version", "gh version 2.80.0"),
    ("gh auth status", "github.com\n  ✓ Logged in to github.com account owner\n"),
    ("sccache --version", "sccache 0.12.0"),
    ("python --version", "Python 3.13.9"),
    ("--query-gpu=name", "RTX 3070 Ti Laptop GPU, 621.24, 8192, 192, 210, 1635, P8"),
    ("nvidia-smi --version", "CUDA version : Deprecated\nCUDA UMD version : 13.5"),
    ("nvcc --version", "Cuda compilation tools, release 13.5, V13.5.37"),
    ("PowerOnline", "True"),
    ("powercfg", "Power Scheme GUID: 381b4222-f694-41f0-9685-ff5bb260df2e  (Balanced)"),
    ("ActiveOverlayAcPowerScheme", "  x  REG_SZ  ded574b5-45a0-4f42-8737-46345c09c238"),
    ("Win32_OperatingSystem", "16470780\n9000000"),
    ("Get-Volume -DriveLetter D", "ReFS 990568570880"),
    ("LongPathsEnabled", "    LongPathsEnabled    REG_DWORD    0x1"),
    ("core.longpaths", "true\n"),
    ("TUCam.dll').VersionInfo", "2.0.7.0"),
    ("PylonC_v10.dll').VersionInfo", "10.1.4.1565"),
    ("VmbC.dll').VersionInfo", "1.3.2.11274"),
    (devices::MICHROME_20, r"OK|MIChrome 20|\_SB.PC00.XHCI.RHUB.SS02"),
    ("SERIALCOMM", r"    \Device\Serial0    REG_SZ    COM3"),
];

/// A machine made of answers. A command gets the answer of the first needle its command line
/// holds, and `None` is a command that fails; a file is there when it has a text.
#[derive(Default)]
struct Fake {
    answers: Vec<(String, Option<String>)>,
    env: HashMap<String, String>,
    files: HashMap<PathBuf, String>,
    load: Option<Result<Vec<String>, String>>,
}

impl Probe for Fake {
    fn run(&self, program: &str, args: &[&str]) -> Option<String> {
        let line = format!("{program} {}", args.join(" "));
        let answer = self
            .answers
            .iter()
            .find(|(needle, _)| line.contains(needle.as_str()));
        answer.and_then(|(_, answer)| answer.clone())
    }
    fn env(&self, name: &str) -> Option<String> {
        self.env.get(name).cloned()
    }
    fn read(&self, path: &Path) -> Option<String> {
        self.files.get(path).cloned()
    }
    fn exists(&self, path: &Path) -> bool {
        self.files.contains_key(path)
    }
    fn list(&self, dir: &Path) -> Vec<String> {
        let inside = self.files.keys().filter(|p| p.parent() == Some(dir));
        inside
            .map(|p| p.file_name().unwrap().to_string_lossy().into())
            .collect()
    }
    fn under_load(&self) -> Result<Vec<String>, String> {
        self.load.clone().unwrap_or(Err("no load here".into()))
    }
}

impl Fake {
    fn on(mut self, needle: &str, answer: &str) -> Self {
        self.answers.insert(0, (needle.into(), Some(answer.into())));
        self
    }
    fn off(mut self, needle: &str) -> Self {
        self.answers.insert(0, (needle.into(), None));
        self
    }
    fn set(mut self, name: &str, value: &str) -> Self {
        self.env.insert(name.into(), value.into());
        self
    }
    fn unset(mut self, name: &str) -> Self {
        self.env.remove(name);
        self
    }
    fn file(mut self, path: &str, text: &str) -> Self {
        self.files.insert(path.into(), text.into());
        self
    }
    fn rm(mut self, path: &str) -> Self {
        self.files.remove(Path::new(path));
        self
    }
    fn loaded(mut self, samples: &[&str]) -> Self {
        self.load = Some(Ok(samples.iter().map(|s| s.to_string()).collect()));
        self
    }
}

/// This laptop as it should be, with everything there.
#[rustfmt::skip]
fn laptop() -> Fake {
    let vswhere = format!("installationPath: {VS}\ndisplayName: Visual Studio Community 2026\n\
                           catalog_productDisplayVersion: 18.12.1\n");
    let fake = ANSWERS.iter().fold(Fake::default(), |f, (needle, answer)| f.on(needle, answer));
    fake.on("vswhere.exe -latest", &vswhere)
        .set("ProgramFiles", r"C:\Program Files")
        .set("ProgramFiles(x86)", r"C:\Program Files (x86)")
        .set("CUDA_PATH", r"C:\Program Files\NVIDIA GPU Computing Toolkit\CUDA\v13.5")
        .set("PYLON_CAMEMU", "2")
        .set(devices::TUCSEN_SDK, r"C:\Tucsen\SDK")
        .file(r"D:\repos\tetera3\rust-toolchain.toml", "[toolchain]\nchannel = \"1.100.0\"")
        .file(r"C:\Tucsen\SDK\TUCam.dll", "")
        .file(&format!(r"{PYLON}\Runtime\x64\PylonC_v10.dll"), "")
        .file(EMULATOR, "")
        .file(&format!(r"{PYLON}\VersionInfo.txt"), "26.11.2.1")
        .file(&format!(r"{VIMBA}\api\bin\VmbC.dll"), "")
        .file(VMBC_XML, &format!("<CtiPaths><Path>{VIMBA}\\cti</Path></CtiPaths>"))
        .file(&format!(r"{VIMBA}\cti\VimbaCameraSimulatorTL.cti"), "")
        .file(r"D:\repos\tetera3\spikes\grbl-probe\sim\grblHAL_sim.exe", "")
}

fn all(probe: &Fake, root: &str, load: bool) -> Vec<Check> {
    let groups = checks(probe, Path::new(root), load);
    groups.into_iter().flat_map(|(_, checks)| checks).collect()
}

/// That `check` came out as `status`, and says `words`.
fn is(check: &Check, status: Status, words: &str) {
    assert_eq!(check.status, status, "{check:?}");
    assert!(
        check.detail.contains(words),
        "{check:?} doesn't say {words:?}"
    );
}

/// That the check `name`, on `probe` without `--load`, came out as `status` and says `words`.
fn expect(probe: &Fake, name: &str, status: Status, words: &str) {
    let all = all(probe, ROOT, false);
    is(
        &all.into_iter().find(|c| c.name == name).expect("a check"),
        status,
        words,
    );
}

#[test]
#[rustfmt::skip]
fn a_laptop_with_everything_passes_every_check() {
    let checks = all(&laptop(), ROOT, false);
    let names: Vec<&str> = checks.iter().map(|c| c.name).collect();
    assert_eq!(names, [
        "rust", "rustfmt", "clippy", "cargo-deny", "msvc", "cmake", "nasm", "node", "npm", "gh",
        "sccache", "python", "gpu", "cuda driver", "cuda toolkit", "gpu clock", "mains",
        "power plan", "memory", "disk", "build folder", "long paths", "tucsen sdk",
        "michrome 20", "pylon", "pylon emulator", "vimba x", "vimba simulator",
        "grbl simulator", "serial ports",
    ]);
    for check in &checks {
        assert_eq!(check.status, Fine, "{check:?}");
    }
    is(&checks[4], Fine, r"Visual Studio Community 2026 18.12.1, C:\Program Files");
    is(&checks[12], Fine, "RTX 3070 Ti Laptop GPU, 8192 MiB, 8000 free");
    is(&checks[13], Fine, "621.24, for CUDA 13.5");
    is(&checks[17], Fine, "Balanced, power mode Best performance");
    is(&checks[18], Fine, "8.6 of 15.7 GB free");
    is(&checks[19], Fine, "923 GB free on D:");
    is(&checks[22], Fine, r"C:\Tucsen\SDK\TUCam.dll, 2.0.7.0");
    is(&checks[24], Fine, r"26.11.2.1, PylonC_v10.dll 10.1.4.1565, C:\Program Files");
    assert!(passes(&checks));
}

#[test]
fn a_bare_machine_lacks_everything_and_says_what_to_do_for_each() {
    let checks = all(&Fake::default(), ROOT, true);
    for check in &checks {
        assert_ne!(check.status, Fine, "{check:?}");
        assert!(check.detail.len() > 10, "{check:?} says too little");
    }
    let report = report(&[("Tools", checks)]);
    let lacking = "Needed now and missing: rust, rustfmt, clippy, cargo-deny, msvc, node, npm, gh.";
    assert!(report.ends_with(&format!("{lacking}\n")), "{report}");
    assert!(report.contains("(needed from P1.05)"), "{report}");
}

#[test]
fn only_what_is_needed_now_and_missing_fails() {
    let later = Of("python", Need::From("M2")).missing("none");
    let report = report(&[(
        "Tools",
        vec![later.clone(), Of("disk", Need::Now).warn("low")],
    )]);
    let python = "  MISSING  python           none (needed from M2)\n";
    let disk = "  warn     disk             low\n";
    assert_eq!(
        report,
        format!("Tools\n{python}{disk}\nEverything needed now is here.\n")
    );
    assert!(passes(std::slice::from_ref(&later)));
    assert!(!passes(&[later, Of("node", Need::Now).missing("none")]));
}

#[test]
fn the_doctor_takes_load_and_nothing_else() {
    assert_eq!(parse(&[]), Ok(false));
    assert_eq!(parse(&["--load".to_string()]), Ok(true));
    assert!(parse(&["--fast".to_string()]).is_err());
}

#[test]
#[rustfmt::skip]
fn the_tools_say_what_is_wrong_with_each() {
    let old = laptop().on("rustc -vV", "release: 1.99.0\nhost: x86_64-pc-windows-msvc");
    expect(&old, "rust", Warn, "pins 1.100.0: `rustup toolchain install 1.100.0`");
    let gnu = laptop().on("rustc -vV", "release: 1.100.0\nhost: x86_64-pc-windows-gnu");
    expect(&gnu, "rust", Warn, "default-host");
    let vs_only = laptop().off("cmake --version").on(r"CMake\bin\cmake.exe", "cmake 4.3.1-msvc1");
    expect(&vs_only, "cmake", Warn, &format!(r"isn't on PATH: set CMAKE={VS}\Common7\IDE"));
    let set = vs_only.set("CMAKE", r"C:\cmake.exe").on(r"C:\cmake.exe", "cmake 4");
    expect(&set, "cmake", Fine, r"CMAKE=C:\cmake.exe");
    let off_path = laptop().off("nasm -v").file(r"C:\Program Files\NASM\nasm.exe", "");
    expect(&off_path, "nasm", Warn, r"add C:\Program Files\NASM to PATH");
    expect(&laptop().off("nasm -v"), "nasm", Missing, "`winget install NASM.NASM`");
    expect(&laptop().on("node", "v22.1.0"), "node", Warn, "24 or newer");
    expect(&laptop().off("gh auth"), "gh", Missing, "not signed in: `gh auth login`");
    expect(&laptop().off("gh "), "gh", Missing, "`winget install GitHub.cli`");
    expect(&laptop().off("python"), "python", Missing, "Store alias doesn't count");
    expect(&laptop().off("sccache"), "sccache", Missing, "RUSTC_WRAPPER=sccache");
    assert!(passes(&all(&laptop().off("python").off("sccache"), ROOT, false)));
}

#[test]
#[rustfmt::skip]
fn the_gpu_cuda_and_power_say_what_is_wrong_with_each() {
    let old_driver = laptop().on("nvidia-smi --version", "CUDA version : 13.0");
    expect(&old_driver, "cuda toolkit", Warn, "the driver runs CUDA 13.0 at most");
    expect(&laptop().off("nvidia-smi"), "gpu clock", Missing, "install NVIDIA's driver");
    expect(&laptop().off("nvcc"), "cuda toolkit", Missing, "install CUDA's toolkit");
    expect(&laptop(), "gpu clock", Fine, "210 of 1635 MHz at rest, P8; `--load`");
    let clock = |fake: Fake| all(&fake, ROOT, true).swap_remove(15);
    let busy = laptop().loaded(&["1590, 1635, P0", "1605, 1635, P0", "1600, 1635, P0"]);
    is(&clock(busy), Fine, "under load a median 1600 of 1635 MHz");
    let held = laptop().loaded(&["600, 1635, P2", "1600, 1635, P0", "500, 1635, P2"]);
    is(&clock(held), Warn, "a median 600 of 1635 MHz: held low");
    is(&clock(laptop().loaded(&[])), Warn, "the load gave no samples");
    is(&clock(laptop()), Warn, "no load: no load here");
    expect(&laptop().on("PowerOnline", "False"), "mains", Warn, "on battery: plug");
    expect(&laptop().on("PowerOnline", "\n"), "mains", Fine, "no battery");
    expect(&laptop().off("ActiveOverlay"), "power plan", Fine, "power mode Balanced");
    expect(&laptop().off("powercfg"), "power plan", Warn, "says nothing");
}

#[test]
#[rustfmt::skip]
fn memory_disk_and_the_build_folder_say_what_is_wrong_with_each() {
    let low = laptop().on("Win32_OperatingSystem", "16470780\n2000000");
    expect(&low, "memory", Warn, "1.9 of 15.7 GB free: a build at CARGO_BUILD_JOBS=4");
    let full = laptop().on("Get-Volume", "NTFS 10737418240");
    expect(&full, "disk", Warn, "10 GB free on D:, where the targets go; a checkpoint wants 40");
    let elsewhere = laptop().set("CARGO_TARGET_DIR", r"E:\targets");
    expect(&elsewhere, "disk", Warn, "Get-Volume says nothing of E:");
    let defender = |answer: Option<&str>| match answer {
        Some(answer) => laptop().on("Get-Volume", "NTFS 1").on("Get-MpComputerStatus", answer),
        None => laptop().on("Get-Volume", "NTFS 1").off("Get-MpComputerStatus"),
    };
    let admin = defender(Some("True\nN/A: Must be an administrator to view exclusions"));
    expect(&admin, "build folder", Warn, r"as administrator `Add-MpPreference -ExclusionPath");
    expect(&admin, "build folder", Warn, r"-ExclusionPath 'D:\repos\tetera3'` (the owner's)");
    let excluded = defender(Some("True\nC:\\other\nd:\\repos\\"));
    expect(&excluded, "build folder", Fine, r"Defender excludes d:\repos\");
    let scanned = defender(Some("True\nC:\\other"));
    expect(&scanned, "build folder", Warn, r"Defender scans D:\repos\tetera3\target");
    expect(&defender(Some("False")), "build folder", Fine, "real-time scanning is off");
    expect(&defender(None), "build folder", Warn, "Defender doesn't answer");
    let off = laptop().on("LongPathsEnabled", "REG_DWORD 0x0").off("longpaths");
    expect(&off, "long paths", Warn, r"`New-ItemProperty -Path 'HKLM:\SYSTEM\CurrentControl");
    expect(&off, "long paths", Warn, "`git config --global core.longpaths true`");
}

#[test]
#[rustfmt::skip]
fn the_devices_say_what_is_wrong_with_each() {
    let unset = laptop().unset(devices::TUCSEN_SDK);
    expect(&unset, "tucsen sdk", Missing, "set TETERA_TUCSEN_SDK to its folder");
    let on_path = unset.on("where.exe TUCam.dll", "C:\\Windows\\TUCam.dll\r\n");
    expect(&on_path, "tucsen sdk", Fine, r"C:\Windows\TUCam.dll, 2.0.7.0");
    let port = |answer: &str| laptop().on(devices::MICHROME_20, answer);
    let usb2 = port(r"OK|MIChrome 20|\_SB.PC00.XHCI.RHUB.HS04");
    expect(&usb2, "michrome 20", Warn, "on USB 2 port HS04: plug it into a USB 3 socket");
    expect(&port("OK|MIChrome 20|"), "michrome 20", Warn, "a hub between?");
    expect(&port("Error|MIChrome 20|"), "michrome 20", Warn, "Windows says Error");
    let absent = laptop().off(devices::MICHROME_20);
    expect(&absent, "michrome 20", Missing, "no USB device 5453:EC0B");
    let unset = laptop().unset("PYLON_CAMEMU");
    expect(&unset, "pylon emulator", Warn, "PylonCamEmu_v12_TL.dll is there, but PYLON_CAMEMU");
    expect(&laptop().rm(EMULATOR), "pylon emulator", Missing, "no PylonCamEmu");
    expect(&laptop().unset("ProgramFiles"), "pylon", Missing, "install pylon");
    let unloaded = laptop().file(VMBC_XML, "<CtiPaths/>");
    expect(&unloaded, "vimba simulator", Warn, "add the folder to VmbC.xml's CtiPaths");
    let gentl = unloaded.set("GENICAM_GENTL64_PATH", &format!(r"{VIMBA}\cti;C:\x"));
    expect(&gentl, "vimba simulator", Fine, "on GENICAM_GENTL64_PATH");
    let sim = r"D:\repos\tetera3\spikes\grbl-probe\sim\grblHAL_sim.exe";
    is(&all(&laptop(), r"D:\repos\tetera3\.claude\worktrees\p", false)[28], Fine, sim);
    is(&all(&laptop(), r"E:\tetera3", false)[28], Missing, "grblHAL's Web Builder");
    expect(&laptop().off("SERIALCOMM"), "serial ports", Missing, "none");
}
