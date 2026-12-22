//! How the doctor reads the machine: the [`Probe`] its checks ask, and [`System`], which asks
//! Windows' own tools (`vswhere`, `nvidia-smi`, `powercfg`, `reg`, PowerShell's CIM queries).

use super::target_dir;
use super::tools::visual_studio;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

/// What the checks ask of the machine. Tests answer with a fake.
pub trait Probe {
    /// What `program args` printed, when it ran and succeeded: its output, or its errors when
    /// it printed nothing else.
    fn run(&self, program: &str, args: &[&str]) -> Option<String>;
    /// An environment variable, when set and not empty.
    fn env(&self, name: &str) -> Option<String>;
    /// A file's text.
    fn read(&self, path: &Path) -> Option<String>;
    /// Whether a file or folder is there.
    fn exists(&self, path: &Path) -> bool;
    /// The names in a folder; none when it isn't there.
    fn list(&self, dir: &Path) -> Vec<String>;
    /// The GPU's clocks sampled while a load runs on it, each as `nvidia-smi` answers
    /// `--query-gpu=clocks.gr,clocks.max.gr,pstate` in [`CSV`]: "1590, 1635, P0".
    fn under_load(&self) -> Result<Vec<String>, String>;
}

/// `nvidia-smi`'s answers as plain values.
pub const CSV: &str = "--format=csv,noheader,nounits";

/// PowerShell's answer to `script`, which quotes with `'` only.
pub fn powershell(probe: &dyn Probe, script: &str) -> Option<String> {
    let args = ["-NoProfile", "-NonInteractive", "-Command", script];
    probe.run("powershell", &args)
}

/// A file's version, from its version resource.
pub fn file_version(probe: &dyn Probe, path: &Path) -> Option<String> {
    let path = path.display().to_string().replace('\'', "''");
    let script = format!("(Get-Item -LiteralPath '{path}').VersionInfo.FileVersion");
    let version = powershell(probe, &script)?;
    Some(version.trim().to_string()).filter(|v| !v.is_empty())
}

/// The machine itself, with commands run in the workspace's root.
pub struct System(PathBuf);

impl System {
    /// The machine, for the workspace at `root`.
    pub fn new(root: &Path) -> Self {
        System(root.to_path_buf())
    }
}

impl Probe for System {
    fn run(&self, program: &str, args: &[&str]) -> Option<String> {
        let mut command = Command::new(program);
        command.args(args).current_dir(&self.0);
        let output = command.stdin(Stdio::null()).output().ok();
        let output = output.filter(|output| output.status.success())?;
        let text = if output.stdout.is_empty() {
            output.stderr
        } else {
            output.stdout
        };
        Some(String::from_utf8_lossy(&text).into_owned())
    }

    fn env(&self, name: &str) -> Option<String> {
        std::env::var(name).ok().filter(|value| !value.is_empty())
    }

    fn read(&self, path: &Path) -> Option<String> {
        fs::read_to_string(path).ok()
    }

    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }

    fn list(&self, dir: &Path) -> Vec<String> {
        let entries = fs::read_dir(dir).into_iter().flatten().flatten();
        entries
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect()
    }

    /// Builds [`LOAD`] in `target\doctor` with nvcc, unless built already, and samples the
    /// clocks while it runs for [`LOAD_SECONDS`].
    fn under_load(&self) -> Result<Vec<String>, String> {
        let ccbin = compiler(self)?;
        let dir = target_dir(self, &self.0).join("doctor");
        let (source, exe) = (dir.join("load.cu"), dir.join("load.exe"));
        if self.read(&source).as_deref() != Some(LOAD) || !exe.exists() {
            fs::create_dir_all(&dir).map_err(io(&dir))?;
            fs::write(&source, LOAD).map_err(io(&source))?;
            let [cc, out, cu] = [&ccbin, &exe, &source].map(|p| p.display().to_string());
            let built = self.run("nvcc", &["-ccbin", &cc, "-o", &out, &cu]);
            let why = format!("nvcc failed: `nvcc -ccbin \"{cc}\" \"{cu}\"` says why");
            built.ok_or(why)?;
        }
        let mut load = Command::new(&exe);
        load.arg(LOAD_SECONDS.to_string());
        let mut load = load.spawn().map_err(io(&exe))?;
        let mut samples = Vec::new();
        while load.try_wait().map_err(io(&exe))?.is_none() {
            let clocks = self.run("nvidia-smi", &[CLOCKS, CSV]);
            samples.extend(clocks.map(|s| s.trim().to_string()));
            thread::sleep(Duration::from_millis(500));
        }
        match load.wait().map_err(io(&exe))? {
            status if status.success() => Ok(samples),
            status => Err(format!("the load ended with {status}")),
        }
    }
}

/// `nvidia-smi`'s query of the graphics clock, its most, and the performance state.
pub const CLOCKS: &str = "--query-gpu=clocks.gr,clocks.max.gr,pstate";

/// How long the load runs, in seconds.
pub const LOAD_SECONDS: u32 = 15;

/// The load: a CUDA kernel of fused multiply-adds, launched again and again until as many
/// seconds as its argument have passed.
pub const LOAD: &str = r"#include <cstdlib>
#include <ctime>
__global__ void spin(float *out, int n) {
    int i = blockIdx.x * blockDim.x + threadIdx.x;
    float x = i * 1e-6f, y = 1.0f;
    for (int k = 0; k < n; ++k) { y = fmaf(y, x, 0.999f); x = fmaf(x, y, 0.001f); }
    out[i] = x + y;
}
int main(int argc, char **argv) {
    time_t end = time(0) + (argc > 1 ? atoi(argv[1]) : 1);
    float *out;
    if (cudaMalloc(&out, sizeof(float) << 22) != cudaSuccess) return 1;
    while (time(0) < end) {
        spin<<<(1 << 22) / 256, 256>>>(out, 4096);
        if (cudaDeviceSynchronize() != cudaSuccess) return 2;
    }
    return cudaFree(out) == cudaSuccess ? 0 : 3;
}
";

/// The folder of MSVC's x64 compiler, for nvcc's `-ccbin`; or what is missing to build the
/// load, and how to get it.
pub fn compiler(probe: &dyn Probe) -> Result<PathBuf, String> {
    let nvcc = probe.run("nvcc", &["--version"]);
    nvcc.ok_or("no `nvcc` on PATH to build the load: install CUDA's toolkit")?;
    let vs = visual_studio(probe).ok_or("no Visual Studio with C++ for nvcc: install it")?;
    let tools = vs.path.join(r"VC\Tools\MSVC");
    let newest = probe.list(&tools).into_iter().max();
    let bin = newest.map(|version| tools.join(version).join(r"bin\Hostx64\x64"));
    let missing = || format!("no cl.exe under {}: add MSVC's x64 tools", tools.display());
    bin.filter(|bin| probe.exists(&bin.join("cl.exe")))
        .ok_or_else(missing)
}

/// An I/O error, with what it happened to.
fn io(what: &Path) -> impl Fn(std::io::Error) -> String + '_ {
    move |e| format!("{}: {e}", what.display())
}
