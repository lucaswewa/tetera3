//! The machine: the GPU, CUDA and power; memory, disk and the build folder; long paths.

use super::probe::{CSV, powershell};
use super::{Check, Need, Of, Probe, checkout, first_line, target_dir};
use std::path::Path;

const NOW: Need = Need::Now;
/// CUDA, from the compute backends.
const CUDA: Need = Need::From("P1.03");
const GPU: Of = Of("gpu", CUDA);
const DRIVER: Of = Of("cuda driver", CUDA);
const TOOLKIT: Of = Of("cuda toolkit", CUDA);
const CLOCK: Of = Of("gpu clock", CUDA);
const MAINS: Of = Of("mains", NOW);
const PLAN: Of = Of("power plan", NOW);
const MEMORY: Of = Of("memory", NOW);
const DISK: Of = Of("disk", NOW);
const FOLDER: Of = Of("build folder", NOW);
const LONG_PATHS: Of = Of("long paths", NOW);
/// Free memory below this, in GB, holds back the next build (plan §7.4).
pub const LOW_MEMORY_GB: f64 = 4.0;
/// Free disk below this, in GB, where the targets go, is worth a warning.
pub const LOW_DISK_GB: f64 = 40.0;
/// A gigabyte, as Windows counts them.
const GB: f64 = 1024.0 * 1024.0 * 1024.0;
/// `nvidia-smi`'s query of the GPU.
const QUERY: &str =
    "--query-gpu=name,driver_version,memory.total,memory.used,clocks.gr,clocks.max.gr,pstate";

/// The GPU's, CUDA's and the power's checks; `load` measures the clock under load.
pub fn gpu_and_power(probe: &dyn Probe, load: bool) -> Vec<Check> {
    let gpu = probe
        .run("nvidia-smi", &[QUERY, CSV])
        .map(|t| fields(first_line(&t)));
    let cuda = probe.run("nvidia-smi", &["--version"]).and_then(|text| {
        let values = text.lines().filter(|l| l.starts_with("CUDA"));
        let mut values = values.filter_map(|l| Some(l.split_once(':')?.1.trim().to_string()));
        values.find(|v| version(v).is_some())
    });
    let mut out = match gpu.filter(|f| f.len() == 7) {
        Some(g) => vec![
            GPU.ok(format!(
                "{}, {} MiB, {:.0} free",
                g[0],
                g[2],
                number(&g[2]) - number(&g[3])
            )),
            DRIVER.ok(format!(
                "{}, for CUDA {}",
                g[1],
                cuda.as_deref().unwrap_or("?")
            )),
            toolkit(probe, cuda.as_deref()),
            clock(probe, &g[4..7], load),
        ],
        None => {
            let fix = "`nvidia-smi` answers nothing: install NVIDIA's driver";
            vec![
                GPU.missing(fix),
                DRIVER.missing(fix),
                toolkit(probe, None),
                CLOCK.missing(fix),
            ]
        }
    };
    out.extend([mains(probe), plan(probe)]);
    out
}

fn toolkit(probe: &dyn Probe, driver: Option<&str>) -> Check {
    let release = probe.run("nvcc", &["--version"]).and_then(|text| {
        let (_, rest) = text.split_once("release ")?;
        Some(rest.split(',').next()?.trim().to_string())
    });
    let Some(release) = release else {
        return TOOLKIT.missing("no `nvcc` on PATH: install CUDA's toolkit, 13.5 here (plan §3)");
    };
    let found = format!(
        "{release}, {}",
        probe.env("CUDA_PATH").unwrap_or("CUDA_PATH unset".into())
    );
    match (version(&release), driver.and_then(version)) {
        (Some(kit), Some(runs)) if kit > runs => TOOLKIT.warn(format!(
            "{found}, but the driver runs CUDA {} at most: update the driver",
            driver.unwrap_or_default()
        )),
        _ => TOOLKIT.ok(found),
    }
}

/// The clock now, from `now` (graphics, most, state), and with `load`, under a load.
fn clock(probe: &dyn Probe, now: &[String], load: bool) -> Check {
    let at_rest = format!("{} of {} MHz at rest, {}", now[0], now[1], now[2]);
    if !load {
        return CLOCK.ok(format!("{at_rest}; `--load` measures it under load"));
    }
    let samples = match probe.under_load() {
        Ok(samples) => samples,
        Err(why) => return CLOCK.warn(format!("{at_rest}; no load: {why}")),
    };
    let mut clocks: Vec<f64> = samples.iter().map(|s| number(&fields(s)[0])).collect();
    clocks.retain(|c| !c.is_nan());
    clocks.sort_by(f64::total_cmp);
    let (Some(median), most) = (clocks.get(clocks.len() / 2), number(&now[1])) else {
        return CLOCK.warn(format!("{at_rest}; the load gave no samples"));
    };
    let detail = format!("{at_rest}; under load a median {median:.0} of {most:.0} MHz");
    if *median < most / 2.0 {
        CLOCK.warn(format!(
            "{detail}: held low, as Windows' power mode may say (the owner's)"
        ))
    } else {
        CLOCK.ok(detail)
    }
}

fn mains(probe: &dyn Probe) -> Check {
    let script = "(Get-CimInstance -Namespace root/wmi -ClassName BatteryStatus).PowerOnline";
    match powershell(probe, script).as_deref().map(str::trim) {
        Some("") => MAINS.ok("no battery"),
        Some(online) if online.lines().any(|l| l.trim() == "True") => MAINS.ok("on mains"),
        Some(_) => MAINS.warn("on battery: plug the laptop in, for builds and measurements"),
        None => MAINS.warn("Windows doesn't say whether it is on mains"),
    }
}

fn plan(probe: &dyn Probe) -> Check {
    let scheme = probe
        .run("powercfg", &["/getactivescheme"])
        .unwrap_or_default();
    let scheme = scheme
        .split_once('(')
        .and_then(|(_, rest)| rest.split_once(')'));
    let key = r"HKLM\SYSTEM\CurrentControlSet\Control\Power\User\PowerSchemes";
    let overlay = probe.run("reg", &["query", key, "/v", "ActiveOverlayAcPowerScheme"]);
    let mode = match overlay.as_deref().and_then(|t| t.split_whitespace().last()) {
        Some("ded574b5-45a0-4f42-8737-46345c09c238") => "Best performance",
        Some("961cc777-2547-4f9d-8174-7d86181b8a7a") => "Best power efficiency",
        _ => "Balanced",
    };
    match scheme {
        Some((name, _)) => PLAN.ok(format!("{name}, power mode {mode} on mains")),
        None => PLAN.warn("`powercfg /getactivescheme` says nothing"),
    }
}

/// Free memory, free disk where the targets go, the build folder's scanning, long paths.
pub fn memory_and_disk(probe: &dyn Probe, root: &Path) -> Vec<Check> {
    let script = "$o = Get-CimInstance Win32_OperatingSystem; \
                  $o.TotalVisibleMemorySize; $o.FreePhysicalMemory";
    let kib = powershell(probe, script).unwrap_or_default();
    let gb: Vec<f64> = kib.lines().map(|l| number(l) * 1024.0 / GB).collect();
    let memory = match gb[..] {
        [total, free] if free < LOW_MEMORY_GB => MEMORY.warn(format!(
            "{free:.1} of {total:.1} GB free: a build at CARGO_BUILD_JOBS=4 wants about \
             {LOW_MEMORY_GB:.0}, so hold the next one back (plan §7.4)"
        )),
        [total, free] => MEMORY.ok(format!("{free:.1} of {total:.1} GB free")),
        _ => MEMORY.warn("Win32_OperatingSystem says nothing"),
    };
    let target = target_dir(probe, root);
    let drive = target.to_string_lossy().chars().next().unwrap_or('C');
    let script = format!(
        "Get-Volume -DriveLetter {drive} | \
         ForEach-Object {{ '{{0}} {{1}}' -f $_.FileSystemType, $_.SizeRemaining }}"
    );
    let volume = powershell(probe, &script).unwrap_or_default();
    let (fs, free) = volume.trim().split_once(' ').unwrap_or(("?", "?"));
    let free = number(free) / GB;
    let disk = format!("{free:.0} GB free on {drive}:, where the targets go");
    let disk = match free {
        f if f.is_nan() => DISK.warn(format!("Get-Volume says nothing of {drive}:")),
        f if f < LOW_DISK_GB => DISK.warn(format!("{disk}; a checkpoint wants {LOW_DISK_GB:.0}")),
        _ => DISK.ok(disk),
    };
    let folder = build_folder(probe, fs, &target, checkout(root));
    vec![memory, disk, folder, long_paths(probe)]
}

/// Whether Defender's scans spare the build folder: a Dev Drive, or an exclusion.
fn build_folder(probe: &dyn Probe, fs: &str, target: &Path, checkout: &Path) -> Check {
    if fs == "ReFS" {
        return FOLDER.ok("on ReFS, as a Dev Drive is");
    }
    let add = format!(
        "a Dev Drive, or as administrator `Add-MpPreference -ExclusionPath '{}'` (the owner's)",
        checkout.display()
    );
    let script = "(Get-MpComputerStatus).RealTimeProtectionEnabled; \
                  (Get-MpPreference).ExclusionPath";
    let Some(text) = powershell(probe, script) else {
        return FOLDER.warn("Defender doesn't answer");
    };
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    if lines.next() != Some("True") {
        return FOLDER.ok("Defender's real-time scanning is off");
    }
    let exclusions: Vec<&str> = lines.collect();
    if exclusions.iter().any(|e| e.starts_with("N/A")) {
        return FOLDER.warn(format!(
            "{fs}, not a Dev Drive, and only an administrator reads Defender's exclusions \
             (`Get-MpPreference`); if none covers the targets, {add}"
        ));
    }
    let lower = target.to_string_lossy().to_lowercase();
    let covers = |e: &&&str| lower.starts_with(&e.trim_end_matches('\\').to_lowercase());
    match exclusions.iter().find(covers) {
        Some(e) => FOLDER.ok(format!("Defender excludes {e}")),
        None => FOLDER.warn(format!("Defender scans {}: {add}", target.display())),
    }
}

fn long_paths(probe: &dyn Probe) -> Check {
    let key = r"SYSTEM\CurrentControlSet\Control\FileSystem";
    let windows = probe.run(
        "reg",
        &["query", &format!(r"HKLM\{key}"), "/v", "LongPathsEnabled"],
    );
    let git = probe.run("git", &["config", "--get", "core.longpaths"]);
    let mut fixes = Vec::new();
    if !windows.is_some_and(|t| t.split_whitespace().last() == Some("0x1")) {
        fixes.push(format!(
            "Windows' are off: as administrator, `New-ItemProperty -Path 'HKLM:\\{key}' \
             -Name LongPathsEnabled -Value 1 -PropertyType DWord -Force`"
        ));
    }
    if !git.is_some_and(|t| t.trim() == "true") {
        fixes.push("git's are off: `git config --global core.longpaths true`".to_string());
    }
    match fixes.join("; ") {
        none if none.is_empty() => LONG_PATHS.ok("on, in Windows and in git"),
        fixes => LONG_PATHS.warn(format!("{fixes} (the owner's)")),
    }
}

/// A CSV line's fields, trimmed.
fn fields(line: &str) -> Vec<String> {
    line.split(',').map(|f| f.trim().to_string()).collect()
}

fn number(text: &str) -> f64 {
    text.trim().parse().unwrap_or(f64::NAN)
}

/// A version's major and minor numbers, such as (13, 5) from "13.5".
fn version(text: &str) -> Option<(u32, u32)> {
    let (major, minor) = text.trim().split_once('.')?;
    Some((major.parse().ok()?, minor.split('.').next()?.parse().ok()?))
}
