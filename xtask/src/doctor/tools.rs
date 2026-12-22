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
/// The workload vswhere looks for: MSVC's x64 compiler.
const VC_TOOLS: &str = "Microsoft.VisualStudio.Component.VC.Tools.x86.x64";
/// Where Visual Studio keeps its own CMake.
const VS_CMAKE: &str = r"Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin\cmake.exe";

/// The tools' checks.
pub fn checks(probe: &dyn Probe, root: &Path) -> Vec<Check> {
    let vs = visual_studio(probe);
    let sccache = "`winget install Mozilla.sccache`, then set RUSTC_WRAPPER=sccache (plan §7.4)";
    vec![
        rust(probe, root),
        tool(
            probe,
            Of("rustfmt", NOW),
            "rustfmt",
            "`rustup component add rustfmt`",
        ),
        tool(
            probe,
            Of("clippy", NOW),
            "cargo-clippy",
            "`rustup component add clippy`",
        ),
        tool(
            probe,
            Of("cargo-deny", NOW),
            "cargo-deny",
            "`cargo install cargo-deny --locked`",
        ),
        match &vs {
            Some(vs) => MSVC.ok(format!("{}, {}", vs.name, vs.path.display())),
            None => MSVC.missing(
                "vswhere finds no Visual Studio with C++: install Visual Studio 2026 with its \
                 \"Desktop development with C++\"",
            ),
        },
        cmake(probe, vs.as_ref()),
        nasm(probe),
        node(probe),
        tool(probe, Of("npm", NOW), "npm.cmd", "it comes with Node"),
        gh(probe),
        tool(probe, Of("sccache", Need::From("M1")), "sccache", sccache),
        match probe.run("python", &["--version"]) {
            Some(v) if v.starts_with("Python 3") => PYTHON.ok(first_line(&v)),
            _ => PYTHON.missing(
                "no Python 3 on PATH, and Windows' Store alias doesn't count: \
                 `winget install Python.Python.3.13`",
            ),
        },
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
    let args = [
        "-latest",
        "-products",
        "*",
        "-requires",
        VC_TOOLS,
        "-format",
        "text",
    ];
    let text = probe.run(&vswhere.to_string_lossy(), &args)?;
    let field = |key: &str| {
        let prefix = format!("{key}: ");
        text.lines()
            .find_map(|l| l.strip_prefix(&prefix).map(str::trim))
    };
    let name = field("displayName").unwrap_or("Visual Studio");
    let version = field("catalog_productDisplayVersion").unwrap_or_default();
    Some(VisualStudio {
        path: field("installationPath")?.into(),
        name: format!("{name} {version}"),
    })
}

/// A tool that answers `--version`, and what to run when it isn't there.
fn tool(probe: &dyn Probe, of: Of, program: &str, fix: &str) -> Check {
    match probe.run(program, &["--version"]) {
        Some(version) => of.ok(first_line(&version)),
        None => of.missing(format!("`{program}` isn't on PATH: {fix}")),
    }
}

fn rust(probe: &dyn Probe, root: &Path) -> Check {
    let toolchain = probe.read(&root.join("rust-toolchain.toml"));
    let toolchain = toolchain.and_then(|text| text.parse::<toml::Table>().ok());
    let pinned: Option<String> =
        toolchain.and_then(|t| Some(t.get("toolchain")?.get("channel")?.as_str()?.into()));
    let Some(text) = probe.run("rustc", &["-vV"]) else {
        return RUST.missing("no rustc: `winget install Rustlang.Rustup`");
    };
    let field = |key: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(key))
            .map(str::trim)
    };
    let (release, host) = (
        field("release:").unwrap_or("?"),
        field("host:").unwrap_or("?"),
    );
    let found = format!("{release}, {host}");
    match pinned {
        None => RUST.warn(format!("{found}; rust-toolchain.toml pins nothing")),
        Some(pin) if release != pin && !release.starts_with(&format!("{pin}.")) => {
            RUST.warn(format!(
                "{found}, but rust-toolchain.toml pins {pin}: `rustup toolchain install {pin}`"
            ))
        }
        Some(_) if !host.ends_with("-windows-msvc") => RUST.warn(format!(
            "{found}: `rustup set default-host x86_64-pc-windows-msvc`"
        )),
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
    match version(&exe.to_string_lossy()) {
        Some(found) => CMAKE.warn(format!(
            "{}, Visual Studio's, isn't on PATH: set CMAKE={}",
            first_line(&found),
            exe.display()
        )),
        None => CMAKE.missing("add \"C++ CMake tools for Windows\" to Visual Studio"),
    }
}

fn nasm(probe: &dyn Probe) -> Check {
    if let Some(version) = probe.run("nasm", &["-v"]) {
        return NASM.ok(first_line(&version));
    }
    let folder = PathBuf::from(probe.env("ProgramFiles").unwrap_or_default()).join("NASM");
    let folder = folder.display();
    if probe.exists(&PathBuf::from(format!(r"{folder}\nasm.exe"))) {
        NASM.warn(format!("installed, but not on PATH: add {folder} to PATH"))
    } else {
        NASM.missing(format!(
            "`winget install NASM.NASM`, then add {folder} to PATH"
        ))
    }
}

fn node(probe: &dyn Probe) -> Check {
    let Some(text) = probe.run("node", &["--version"]) else {
        return NODE.missing("`winget install OpenJS.NodeJS.LTS`");
    };
    let version = first_line(&text);
    let major = version
        .trim_start_matches('v')
        .split('.')
        .next()
        .unwrap_or_default();
    match major.parse::<u32>() {
        Ok(major) if major >= 24 => NODE.ok(version),
        _ => NODE.warn(format!("{version}; the app needs 24 or newer")),
    }
}

fn gh(probe: &dyn Probe) -> Check {
    if probe.run("gh", &["--version"]).is_none() {
        return GH.missing("`winget install GitHub.cli`, then `gh auth login`");
    }
    match probe.run("gh", &["auth", "status"]) {
        Some(text) => {
            let account = text.lines().find_map(|l| l.split_once("Logged in to "));
            GH.ok(format!(
                "signed in to {}",
                account.map_or("github.com", |(_, a)| a.trim())
            ))
        }
        None => GH.missing("not signed in: `gh auth login`"),
    }
}
