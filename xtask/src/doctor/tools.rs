//! The tools: the pinned toolchain, Visual Studio's C++ and CMake, NASM, Node, gh, and those
//! later milestones need.

use super::{Check, Need, Of, Probe, first_line};
use std::path::{Path, PathBuf};

const NOW: Need = Need::Now;
/// libjpeg-turbo, built from source with its SIMD code, needs CMake and NASM.
const JPEG: Need = Need::From("P1.05");
const RUST: Of = Of("rust", NOW);
const MSVC: Of = Of("msvc", NOW);
const CMAKE: Of = Of("cmake", JPEG);
const NASM: Of = Of("nasm", JPEG);
const NODE: Of = Of("node", NOW);
const GH: Of = Of("gh", NOW);
const PYTHON: Of = Of("python", Need::From("M2"));
/// The compiler cache, shared by the worktrees from M1 (plan §7.4).
const LATER: Need = Need::From("M1");
/// The tools that answer `--version`: the check, the program, and what to run without it.
#[rustfmt::skip]
const VERSIONED: [(Of, &str, &str); 5] = [
    (Of("rustfmt", NOW), "rustfmt", "`rustup component add rustfmt`"),
    (Of("clippy", NOW), "cargo-clippy", "`rustup component add clippy`"),
    (Of("cargo-deny", NOW), "cargo-deny", "`cargo install cargo-deny --locked`"),
    (Of("npm", NOW), "npm.cmd", "it comes with Node"),
    (Of("sccache", LATER), "sccache", "`winget install Mozilla.sccache`, RUSTC_WRAPPER=sccache"),
];
/// vswhere's question: the newest Visual Studio with MSVC's x64 compiler, as `key: value`.
const VSWHERE: &str = "-latest -products * \
                       -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -format text";
/// Where Visual Studio keeps its own CMake.
const VS_CMAKE: &str = r"Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin\cmake.exe";

/// The tools' checks.
pub fn checks(probe: &dyn Probe, root: &Path) -> Vec<Check> {
    let vs = visual_studio(probe);
    let [rustfmt, clippy, deny, npm, sccache] = VERSIONED.map(|(of, program, fix)| {
        let missing = || of.missing(format!("`{program}` isn't on PATH: {fix}"));
        let found = probe.run(program, &["--version"]);
        found.map_or_else(missing, |v| of.ok(first_line(&v)))
    });
    let msvc = match &vs {
        Some(vs) => MSVC.ok(format!("{}, {}", vs.name, vs.path.display())),
        None => MSVC.missing("vswhere finds no Visual Studio with C++: install it, with C++"),
    };
    let python = match probe.run("python", &["--version"]) {
        Some(v) if v.starts_with("Python 3") => PYTHON.ok(first_line(&v)),
        _ => PYTHON.missing(
            "no Python 3 on PATH (the Store's alias isn't one): `winget install Python.Python.3.13`",
        ),
    };
    let (rust, cmake) = (rust(probe, root), cmake(probe, vs.as_ref()));
    let (nasm, node, gh) = (nasm(probe), node(probe), gh(probe));
    vec![
        rust, rustfmt, clippy, deny, msvc, cmake, nasm, node, npm, gh, sccache, python,
    ]
}

/// Visual Studio with MSVC, as vswhere finds it.
pub struct VisualStudio {
    /// Its folder.
    pub path: PathBuf,
    /// Its name and version, such as "Visual Studio Community 2026 18.12.1".
    pub name: String,
}

/// The newest Visual Studio with MSVC's x64 compiler.
pub fn visual_studio(probe: &dyn Probe) -> Option<VisualStudio> {
    let installer = PathBuf::from(probe.env("ProgramFiles(x86)")?);
    let vswhere = installer.join(r"Microsoft Visual Studio\Installer\vswhere.exe");
    let args: Vec<&str> = VSWHERE.split_whitespace().collect();
    let text = probe.run(&vswhere.to_string_lossy(), &args)?;
    let field = |key: &str| text.lines().find_map(|l| Some(l.strip_prefix(key)?.trim()));
    let name = field("displayName:").unwrap_or("Visual Studio");
    let version = field("catalog_productDisplayVersion:").unwrap_or_default();
    let path = field("installationPath:")?.into();
    let name = format!("{name} {version}");
    Some(VisualStudio { path, name })
}

fn rust(probe: &dyn Probe, root: &Path) -> Check {
    let toolchain = probe.read(&root.join("rust-toolchain.toml"));
    let toolchain = toolchain.and_then(|text| text.parse::<toml::Table>().ok());
    let pinned = toolchain.and_then(|t| Some(t.get("toolchain")?.get("channel")?.clone()));
    let pinned = pinned.as_ref().and_then(toml::Value::as_str);
    let Some(text) = probe.run("rustc", &["-vV"]) else {
        return RUST.missing("no rustc: `winget install Rustlang.Rustup`");
    };
    let field = |key: &str| text.lines().find_map(|l| Some(l.strip_prefix(key)?.trim()));
    let release = field("release:").unwrap_or("?");
    let host = field("host:").unwrap_or("?");
    let found = format!("{release}, {host}");
    let msvc = "`rustup set default-host x86_64-pc-windows-msvc`";
    match pinned {
        None => RUST.warn(format!("{found}; rust-toolchain.toml pins nothing")),
        Some(pin) if release != pin && !release.starts_with(&format!("{pin}.")) => {
            RUST.warn(format!(
                "{found}, but rust-toolchain.toml pins {pin}: `rustup toolchain install {pin}`"
            ))
        }
        Some(_) if !host.ends_with("-windows-msvc") => RUST.warn(format!("{found}: {msvc}")),
        Some(_) => RUST.ok(format!("{found}, as rust-toolchain.toml pins")),
    }
}

fn cmake(probe: &dyn Probe, vs: Option<&VisualStudio>) -> Check {
    let version = |program: &str| probe.run(program, &["--version"]);
    if let Some(found) = version("cmake") {
        return CMAKE.ok(format!("{}, on PATH", first_line(&found)));
    }
    if let Some(set) = probe.env("CMAKE")
        && let Some(found) = version(&set)
    {
        return CMAKE.ok(format!("{}, CMAKE={set}", first_line(&found)));
    }
    let exe = vs.map(|vs| vs.path.join(VS_CMAKE)).unwrap_or_default();
    let Some(found) = version(&exe.to_string_lossy()) else {
        return CMAKE.missing("add \"C++ CMake tools for Windows\" to Visual Studio");
    };
    let (found, exe) = (first_line(&found), exe.display());
    let off_path = format!("{found}, Visual Studio's, isn't on PATH: set CMAKE={exe}");
    CMAKE.warn(off_path)
}

fn nasm(probe: &dyn Probe) -> Check {
    if let Some(version) = probe.run("nasm", &["-v"]) {
        return NASM.ok(first_line(&version));
    }
    let folder = PathBuf::from(probe.env("ProgramFiles").unwrap_or_default()).join("NASM");
    let installed = probe.exists(&folder.join("nasm.exe"));
    let folder = folder.display();
    let add = format!("add {folder} to PATH");
    if installed {
        NASM.warn(format!("installed, but not on PATH: {add}"))
    } else {
        NASM.missing(format!("`winget install NASM.NASM`, then {add}"))
    }
}

fn node(probe: &dyn Probe) -> Check {
    let Some(text) = probe.run("node", &["--version"]) else {
        return NODE.missing("`winget install OpenJS.NodeJS.LTS`");
    };
    let version = first_line(&text);
    let major = version.trim_start_matches('v').split('.').next();
    match major.unwrap_or_default().parse::<u32>() {
        Ok(major) if major >= 24 => NODE.ok(version),
        _ => NODE.warn(format!("{version}; the app needs 24 or newer")),
    }
}

fn gh(probe: &dyn Probe) -> Check {
    if probe.run("gh", &["--version"]).is_none() {
        return GH.missing("`winget install GitHub.cli`, then `gh auth login`");
    }
    let Some(text) = probe.run("gh", &["auth", "status"]) else {
        return GH.missing("not signed in: `gh auth login`");
    };
    let mut lines = text.lines();
    let account = lines.find_map(|l| Some(l.split_once("Logged in to ")?.1.trim()));
    GH.ok(format!("signed in to {}", account.unwrap_or("github.com")))
}
