//! Each check passes and fails against made-up answers. Nothing here reads the machine.
//!
//! The tables of answers and cases keep a line each, so rustfmt is told to leave them.

use super::Status::{Missing, Ok as Fine, Warn};
use super::*;
use std::collections::HashMap;

const ROOT: &str = r"D:\repos\tetera3";
const VS: &str = r"C:\Program Files\Microsoft Visual Studio\18\Community";
const MSVC: &str = r"C:\Program Files\Microsoft Visual Studio\18\Community\VC\Tools\MSVC";
const PYLON: &str = r"C:\Program Files\Basler\pylon";
const VIMBA: &str = r"C:\Program Files\Allied Vision\Vimba X";
const EMULATOR: &str = r"C:\Program Files\Basler\pylon\Runtime\x64\PylonCamEmu_v12_TL.dll";
const VMBC_XML: &str = r"C:\Program Files\Allied Vision\Vimba X\api\bin\VmbC.xml";

/// What this laptop's commands answer when all is there: a needle in the command, the answer.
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

/// A machine made of answers, seen from a checkout at `root`. A command gets the answer of the
/// first needle its command line holds, and `None` is a command that fails; a file is there
/// when it has a text. With a `load`, the checks run as `--load`.
#[derive(Default)]
struct Fake {
    answers: Vec<(String, Option<String>)>,
    env: HashMap<String, String>,
    files: HashMap<PathBuf, String>,
    load: Option<Result<Vec<String>, String>>,
    root: Option<&'static str>,
}

#[rustfmt::skip]
impl Probe for Fake {
    fn run(&self, program: &str, args: &[&str]) -> Option<String> {
        let line = format!("{program} {}", args.join(" "));
        let answer = self.answers.iter().find(|(n, _)| line.contains(n.as_str()));
        answer.and_then(|(_, answer)| answer.clone())
    }
    fn env(&self, name: &str) -> Option<String> { self.env.get(name).filter(|v| !v.is_empty()).cloned() }
    fn read(&self, path: &Path) -> Option<String> { self.files.get(path).cloned() }
    fn exists(&self, path: &Path) -> bool { self.files.contains_key(path) }
    fn list(&self, dir: &Path) -> Vec<String> {
        let inside = self.files.keys().filter(|p| p.parent() == Some(dir));
        inside.map(|p| p.file_name().unwrap().to_string_lossy().into()).collect()
    }
    fn under_load(&self) -> Result<Vec<String>, String> { self.load.clone().expect("a load") }
}

/// Changes to the laptop, each giving it back changed.
#[rustfmt::skip]
impl Fake {
    fn on(self, needle: &str, answer: &str) -> Self { self.answer(needle, Some(answer)) }
    fn off(self, needle: &str) -> Self { self.answer(needle, None) }
    fn answer(mut self, needle: &str, answer: Option<&str>) -> Self {
        self.answers.insert(0, (needle.into(), answer.map(String::from)));
        self
    }
    fn set(mut self, name: &str, value: &str) -> Self { self.env.insert(name.into(), value.into()); self }
    fn file(mut self, path: &str, text: &str) -> Self { self.files.insert(path.into(), text.into()); self }
    fn rm(mut self, path: &str) -> Self { self.files.remove(Path::new(path)); self }
    fn at(mut self, root: &'static str) -> Self { self.root = Some(root); self }
    fn loaded(mut self, samples: Result<&[&str], &str>) -> Self {
        let owned = |s: &[&str]| s.iter().map(|s| s.to_string()).collect();
        self.load = Some(samples.map(owned).map_err(String::from));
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
        .file(&format!(r"{MSVC}\14.44.35207"), "")
        .file(&format!(r"{MSVC}\14.52.37025"), "")
        .file(&format!(r"{MSVC}\14.52.37025\bin\Hostx64\x64\cl.exe"), "")
        .file(r"C:\Tucsen\SDK\TUCam.dll", "")
        .file(&format!(r"{PYLON}\Runtime\x64\PylonC_v10.dll"), "")
        .file(EMULATOR, "")
        .file(&format!(r"{PYLON}\VersionInfo.txt"), "26.11.2.1")
        .file(&format!(r"{VIMBA}\api\bin\VmbC.dll"), "")
        .file(VMBC_XML, &format!("<CtiPaths><Path>{VIMBA}\\cti</Path></CtiPaths>"))
        .file(&format!(r"{VIMBA}\cti\VimbaCameraSimulatorTL.cti"), "")
        .file(r"D:\repos\tetera3\spikes\grbl-probe\sim\grblHAL_sim.exe", "")
}

fn all(probe: &Fake) -> Vec<Check> {
    let root = Path::new(probe.root.unwrap_or(ROOT));
    let groups = checks(probe, root, probe.load.is_some());
    groups.into_iter().flat_map(|(_, checks)| checks).collect()
}

/// A check's name; the machine it runs on; and the status it should come out as, saying what.
type Case = (&'static str, Fake, Status, &'static str);

/// Runs every case, and fails naming each that came out otherwise.
fn verify(cases: Vec<Case>) {
    let wrong = cases.into_iter().filter_map(|(name, fake, status, words)| {
        let check = all(&fake).into_iter().find(|c| c.name == name).expect(name);
        let right = check.status == status && check.detail.contains(words);
        (!right).then(|| format!("{check:?}, not {status:?} saying {words:?}"))
    });
    let wrong: Vec<String> = wrong.collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
#[rustfmt::skip]
fn a_laptop_with_everything_passes_every_check() {
    let checks = all(&laptop());
    let names: Vec<&str> = checks.iter().map(|c| c.name).collect();
    assert_eq!(names, [
        "rust", "rustfmt", "clippy", "cargo-deny", "msvc", "cmake", "nasm", "node", "npm", "gh",
        "sccache", "python", "gpu", "cuda driver", "cuda toolkit", "gpu clock", "mains",
        "power plan", "memory", "disk", "build folder", "long paths", "tucsen sdk",
        "michrome 20", "pylon", "pylon emulator", "vimba x", "vimba simulator",
        "grbl simulator", "serial ports",
    ]);
    let wrong: Vec<&Check> = checks.iter().filter(|c| c.status != Fine).collect();
    assert!(wrong.is_empty(), "{wrong:?}");
}

#[test]
fn a_bare_machine_lacks_everything_and_says_what_to_do_for_each() {
    let checks = all(&Fake::default().loaded(Err("no load")));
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
    let checks = vec![later.clone(), Of("disk", Need::Now).warn("low")];
    let python = "  MISSING  python           none (needed from M2)\n";
    let disk = "  warn     disk             low\n";
    let all_here = "\nEverything needed now is here.\n";
    assert_eq!(
        report(&[("Tools", checks)]),
        format!("Tools\n{python}{disk}{all_here}")
    );
    assert!(passes(std::slice::from_ref(&later)));
    assert!(!passes(&[later, Of("node", Need::Now).missing("none")]));
    assert!(passes(&all(&laptop().off("python").off("sccache"))));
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
    let vs_cmake = || laptop().off("cmake --version").on(r"CMake\bin\cmake.exe", "cmake 4.3.1-msvc1");
    verify(vec![
        ("rust", laptop(), Fine, "1.100.0, x86_64-pc-windows-msvc, as rust-toolchain.toml pins"),
        ("rust", laptop().on("rustc -vV", "release: 1.99.0\nhost: x86_64-pc-windows-msvc"), Warn,
            "pins 1.100.0: `rustup toolchain install 1.100.0`"),
        ("rust", laptop().on("rustc -vV", "release: 1.100.0\nhost: x86_64-pc-windows-gnu"), Warn,
            "`rustup set default-host x86_64-pc-windows-msvc`"),
        ("rust", laptop().rm(r"D:\repos\tetera3\rust-toolchain.toml"), Warn, "pins nothing"),
        ("rust", laptop().off("rustc"), Missing, "`winget install Rustlang.Rustup`"),
        ("cargo-deny", laptop().off("cargo-deny"), Missing, "`cargo install cargo-deny --locked`"),
        ("msvc", laptop(), Fine, r"Visual Studio Community 2026 18.12.1, C:\Program Files"),
        ("msvc", laptop().off("vswhere"), Missing, "no Visual Studio with C++: install it"),
        ("cmake", vs_cmake(), Warn, r"isn't on PATH: set CMAKE=C:\Program Files\Microsoft Visual"),
        ("cmake", vs_cmake().set("CMAKE", r"C:\c.exe").on(r"C:\c.exe", "cmake 4"), Fine, r"CMAKE=C:\c.exe"),
        ("nasm", laptop().off("nasm -v").file(r"C:\Program Files\NASM\nasm.exe", ""), Warn,
            r"add C:\Program Files\NASM to PATH"),
        ("nasm", laptop().off("nasm -v"), Missing, "`winget install NASM.NASM`"),
        ("node", laptop().on("node", "v22.1.0"), Warn, "the app needs 24 or newer"),
        ("node", laptop().off("node"), Missing, "`winget install OpenJS.NodeJS.LTS`"),
        ("npm", laptop().off("npm"), Missing, "it comes with Node"),
        ("gh", laptop(), Fine, "signed in to github.com account owner"),
        ("gh", laptop().off("gh auth"), Missing, "not signed in: `gh auth login`"),
        ("gh", laptop().off("gh "), Missing, "`winget install GitHub.cli`"),
        ("sccache", laptop().off("sccache"), Missing, "RUSTC_WRAPPER=sccache"),
        ("python", laptop().off("python"), Missing, "the Store's alias isn't one"),
    ]);
}

#[test]
#[rustfmt::skip]
fn the_gpu_cuda_and_power_say_what_is_wrong_with_each() {
    let busy: &[&str] = &["1590, 1635, P0", "1605, 1635, P0", "1600, 1635, P0"];
    let held: &[&str] = &["600, 1635, P2", "1600, 1635, P0", "500, 1635, P2"];
    verify(vec![
        ("gpu", laptop(), Fine, "RTX 3070 Ti Laptop GPU, 8192 MiB, 8000 free"),
        ("gpu", laptop().off("nvidia-smi"), Missing, "`nvidia-smi` answers nothing"),
        ("cuda driver", laptop(), Fine, "621.24, for CUDA 13.5"),
        ("cuda toolkit", laptop().on("nvidia-smi --version", "CUDA version : 13.0"), Warn,
            "newer than the driver's CUDA 13.0: update it"),
        ("cuda toolkit", laptop().off("nvcc"), Missing, "install CUDA's toolkit"),
        ("gpu clock", laptop(), Fine, "210 of 1635 MHz at rest, P8; `--load`"),
        ("gpu clock", laptop().off("nvidia-smi"), Missing, "install NVIDIA's driver"),
        ("gpu clock", laptop().loaded(Ok(busy)), Fine, "under load a median 1600 of 1635 MHz"),
        ("gpu clock", laptop().loaded(Ok(held)), Warn, "a median 600 of 1635 MHz: held low"),
        ("gpu clock", laptop().loaded(Ok(&[])), Warn, "the load gave no samples"),
        ("gpu clock", laptop().loaded(Err("no cl.exe")), Warn, "at rest, P8; no load: no cl.exe"),
        ("mains", laptop(), Fine, "on mains"),
        ("mains", laptop().on("PowerOnline", "False"), Warn, "on battery: plug the laptop in"),
        ("mains", laptop().on("PowerOnline", "\n"), Fine, "no battery"),
        ("mains", laptop().off("PowerOnline"), Warn, "doesn't say whether it is on mains"),
        ("power plan", laptop(), Fine, "Balanced, power mode Best performance"),
        ("power plan", laptop().off("ActiveOverlay"), Fine, "power mode Balanced"),
        ("power plan", laptop().off("powercfg"), Warn, "says nothing"),
    ]);
}

#[test]
#[rustfmt::skip]
fn memory_disk_and_the_build_folder_say_what_is_wrong_with_each() {
    let ntfs = || laptop().on("Get-Volume", "NTFS 1");
    let defender = |answer: &str| ntfs().on("Get-MpComputerStatus", answer);
    let admin = "True\nN/A: Must be an administrator to view exclusions";
    verify(vec![
        ("memory", laptop(), Fine, "8.6 of 15.7 GB free"),
        ("memory", laptop().on("Win32_OperatingSystem", "16470780\n2000000"), Warn,
            "1.9 of 15.7 GB free: a build at CARGO_BUILD_JOBS=4"),
        ("memory", laptop().off("Win32_OperatingSystem"), Warn, "says nothing"),
        ("disk", laptop(), Fine, "923 GB free on D:"),
        ("disk", laptop().on("Get-Volume", "NTFS 10737418240"), Warn,
            "10 GB free on D:, where the targets go; a checkpoint wants 40"),
        ("disk", laptop().set("CARGO_TARGET_DIR", r"E:\targets"), Warn, "says nothing of E:"),
        ("build folder", laptop(), Fine, "on ReFS, as a Dev Drive is"),
        ("build folder", defender(admin), Warn,
            r"as administrator `Add-MpPreference -ExclusionPath 'D:\repos\tetera3'` (the owner's)"),
        ("build folder", defender("True\nC:\\other\nd:\\repos\\"), Fine, r"Defender excludes d:\repos\"),
        ("build folder", defender("True\nC:\\other"), Warn, r"Defender scans D:\repos\tetera3\target"),
        ("build folder", defender("False"), Fine, "real-time scanning is off"),
        ("build folder", ntfs().off("Get-MpComputerStatus"), Warn, "Defender doesn't answer"),
        ("long paths", laptop(), Fine, "on, in Windows and in git"),
        ("long paths", laptop().on("LongPathsEnabled", "REG_DWORD 0x0"), Warn,
            r"`New-ItemProperty -Path 'HKLM:\SYSTEM\CurrentControlSet\Control\FileSystem'"),
        ("long paths", laptop().off("longpaths"), Warn, "`git config --global core.longpaths true`"),
    ]);
}

#[test]
#[rustfmt::skip]
fn the_devices_say_what_is_wrong_with_each() {
    let unset = || laptop().set(devices::TUCSEN_SDK, "");
    let port = |answer: &str| laptop().on(devices::MICHROME_20, answer);
    let unloaded = || laptop().file(VMBC_XML, "<CtiPaths/>");
    let gentl = r"C:\Program Files\Allied Vision\Vimba X\cti;C:\x";
    let sim = r"D:\repos\tetera3\spikes\grbl-probe\sim\grblHAL_sim.exe";
    verify(vec![
        ("tucsen sdk", laptop(), Fine, r"C:\Tucsen\SDK\TUCam.dll, 2.0.7.0"),
        ("tucsen sdk", unset(), Missing, "Windows SDK, and set TETERA_TUCSEN_SDK to its folder"),
        ("tucsen sdk", unset().on("where.exe", "C:\\W\\TUCam.dll\r\n"), Fine, r"C:\W\TUCam.dll, 2.0.7.0"),
        ("michrome 20", laptop(), Fine, "MIChrome 20, 5453:EC0B, on SuperSpeed port SS02"),
        ("michrome 20", port(r"OK|MIChrome 20|\_SB.PC00.XHCI.RHUB.HS04"), Warn,
            "on USB 2 port HS04: plug it into a USB 3 socket"),
        ("michrome 20", port("OK|MIChrome 20|"), Warn, "a hub between?"),
        ("michrome 20", port("Error|MIChrome 20|"), Warn, "but Windows says Error"),
        ("michrome 20", laptop().off(devices::MICHROME_20), Missing, "no USB device 5453:EC0B"),
        ("pylon", laptop(), Fine, r"26.11.2.1, C:\Program Files\Basler\pylon\Runtime\x64\PylonC_v10.dll, 10.1"),
        ("pylon", laptop().set("ProgramFiles", ""), Missing, "install pylon"),
        ("pylon emulator", laptop(), Fine, "PylonCamEmu_v12_TL.dll, PYLON_CAMEMU=2"),
        ("pylon emulator", laptop().set("PYLON_CAMEMU", ""), Warn, "is there, but PYLON_CAMEMU isn't: set it"),
        ("pylon emulator", laptop().rm(EMULATOR), Missing, "no PylonCamEmu"),
        ("vimba x", laptop(), Fine, r"Vimba X\api\bin\VmbC.dll, 1.3.2.11274"),
        ("vimba simulator", laptop(), Fine, "in VmbC.xml's CtiPaths"),
        ("vimba simulator", unloaded(), Warn, "add it to VmbC.xml's CtiPaths"),
        ("vimba simulator", unloaded().set("GENICAM_GENTL64_PATH", gentl), Fine, "on GENICAM_GENTL64_PATH"),
        ("grbl simulator", laptop().at(r"D:\repos\tetera3\.claude\worktrees\p"), Fine, sim),
        ("grbl simulator", laptop().at(r"E:\tetera3"), Missing, "grblHAL's Web Builder"),
        ("serial ports", laptop(), Fine, "COM3"),
        ("serial ports", laptop().off("SERIALCOMM"), Missing, "none"),
    ]);
}

#[test]
#[rustfmt::skip]
fn the_load_says_what_it_lacks_to_be_built() {
    let cl = format!(r"{MSVC}\14.52.37025\bin\Hostx64\x64");
    assert_eq!(probe::compiler(&laptop()), Ok(PathBuf::from(&cl)));
    let cases = [
        (laptop().off("nvcc"), "no `nvcc` on PATH to build the load: install CUDA's toolkit"),
        (laptop().off("vswhere"), "no Visual Studio with C++ for nvcc: install it"),
        (laptop().rm(&format!(r"{cl}\cl.exe")), r"MSVC: add MSVC's x64 tools"),
    ];
    for (fake, words) in cases {
        let why = probe::compiler(&fake).expect_err(words);
        assert!(why.contains(words), "{why:?} doesn't say {words:?}");
    }
}
