//! The host's health (P2.16, ADR-0032): the data root's disk, the memory, and the GPU when
//! CUDA is the backend, each read from Windows' own programs every [`EVERY`], and judged
//! against Tetera's thresholds, which its `status.rs` set for WSL.
//!
//! | Check | Read by | Degraded | Fault |
//! |---|---|---|---|
//! | the data root's disk | `fsutil volume diskfree` | below [`DISK_LOW`] free, or a twentieth; or it can't be read | below [`DISK_FULL`], or a hundredth |
//! | the memory | PowerShell: `Win32_OperatingSystem` | physical memory below a tenth free, or committed memory within a tenth of its limit; or it can't be read | below a thirtieth, of either |
//! | the GPU, with CUDA | `nvidia-smi` | from [`GPU_WARM_C`]; its memory [`GPU_MEMORY_FULL`] in use | from [`GPU_HOT_C`] |
//!
//! Windows adds committed memory to Tetera's checks: an allocation fails once the commit
//! limit is reached, however much memory is free. A GPU `nvidia-smi` doesn't answer is
//! healthy, and says so, as CUDA works without it. The server's tests set
//! [`HOST_HEALTH`] to `0`, which leaves the host unread: their status would follow the
//! laptop's memory while the gates build.

use crate::programs::{Command, FakePrograms, POWERSHELL, Printed, Programs, system_folder};
use crate::status::{HostCheck, Level};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tetera_core::{Error, Result};

/// How often the host is read: PowerShell takes most of a second to start.
pub const EVERY: Duration = Duration::from_secs(30);
/// A disk's free space below which it is degraded, in bytes.
pub const DISK_LOW: u64 = 10 << 30;
/// A disk's free space below which it is a fault, in bytes.
pub const DISK_FULL: u64 = 1 << 30;
/// The GPU's temperature from which it is degraded, in °C.
pub const GPU_WARM_C: f64 = 85.0;
/// The GPU's temperature from which it is a fault, in °C.
pub const GPU_HOT_C: f64 = 95.0;
/// The share of the GPU's memory in use from which it is degraded.
pub const GPU_MEMORY_FULL: f64 = 0.95;
/// The variable that, set to `0`, leaves the host unread, and its checks out of the status.
pub const HOST_HEALTH: &str = "TETERA_HOST_HEALTH";

/// How long a program that reads the host may take before it is stopped.
const READ_WITHIN: Duration = Duration::from_secs(20);

/// What PowerShell is asked for the memory: the operating system's, in KiB, as JSON.
const MEMORY_QUERY: &str = "Get-CimInstance -ClassName Win32_OperatingSystem | Select-Object \
     FreePhysicalMemory,TotalVisibleMemorySize,FreeVirtualMemory,TotalVirtualMemorySize | \
     ConvertTo-Json -Compress";

/// What `nvidia-smi` is asked: the first GPU's temperature, its memory in use and in all, in
/// MiB, and its name.
const GPU_QUERY: &str = "--query-gpu=temperature.gpu,memory.used,memory.total,name";

/// Whether the host is read: unless [`HOST_HEALTH`] is `0`.
pub(crate) fn reads_the_host() -> bool {
    read_unless(std::env::var_os(HOST_HEALTH).as_deref())
}

/// Whether the host is read, its variable [`HOST_HEALTH`] being `value`: unless it is `0`.
fn read_unless(value: Option<&std::ffi::OsStr>) -> bool {
    value.is_none_or(|value| value != "0")
}

/// A volume's free space, and its size, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Disk {
    pub(crate) free: u64,
    pub(crate) total: u64,
}

/// The memory, in bytes: physical memory available and in all, and the committed memory's
/// room left and its limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Memory {
    pub(crate) available: u64,
    pub(crate) total: u64,
    pub(crate) commit_free: u64,
    pub(crate) commit_limit: u64,
}

/// What `nvidia-smi` says of the first GPU.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct GpuNow {
    pub(crate) temperature_c: f64,
    pub(crate) used_mib: f64,
    pub(crate) total_mib: f64,
    pub(crate) name: Option<String>,
}

fn gib(bytes: u64) -> f64 {
    bytes as f64 / f64::from(1u32 << 30)
}

/// The volume's free space and size, from what `fsutil volume diskfree` printed: its first
/// two lines, the free bytes and the bytes, each after its `:` and before its `(`, the
/// digits alone, so that the labels' language and the digits' separators don't matter.
pub(crate) fn disk_of(printed: &str) -> Option<Disk> {
    let mut numbers = printed.lines().filter_map(|line| {
        let (_, value) = line.split_once(':')?;
        let value = value.split('(').next()?;
        let digits: String = value.chars().filter(char::is_ascii_digit).collect();
        digits.parse::<u64>().ok()
    });
    let (free, total) = (numbers.next()?, numbers.next()?);
    (total > 0 && free <= total).then_some(Disk { free, total })
}

/// The operating system's memory, as PowerShell's `ConvertTo-Json` says it, in KiB.
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct OperatingSystem {
    free_physical_memory: u64,
    total_visible_memory_size: u64,
    free_virtual_memory: u64,
    total_virtual_memory_size: u64,
}

/// The memory, from what PowerShell printed of `Win32_OperatingSystem`.
pub(crate) fn memory_of(printed: &str) -> Option<Memory> {
    let os: OperatingSystem = serde_json::from_str(printed.trim()).ok()?;
    let bytes = |kib: u64| kib.saturating_mul(1024);
    let memory = Memory {
        available: bytes(os.free_physical_memory),
        total: bytes(os.total_visible_memory_size),
        commit_free: bytes(os.free_virtual_memory),
        commit_limit: bytes(os.total_virtual_memory_size),
    };
    let sound = memory.total > 0
        && memory.available <= memory.total
        && memory.commit_limit > 0
        && memory.commit_free <= memory.commit_limit;
    sound.then_some(memory)
}

/// The first GPU's line of what `nvidia-smi --query-gpu=temperature.gpu,memory.used,
/// memory.total,name --format=csv,noheader,nounits` printed.
pub(crate) fn gpu_of(printed: &str) -> Option<GpuNow> {
    let line = printed.lines().next()?;
    let mut fields = line.splitn(4, ',').map(str::trim);
    let mut number = || fields.next()?.parse::<f64>().ok().filter(|n| n.is_finite());
    let (temperature_c, used_mib, total_mib) = (number()?, number()?, number()?);
    let name = fields
        .next()
        .filter(|name| !name.is_empty())
        .map(str::to_owned);
    Some(GpuNow {
        temperature_c,
        used_mib,
        total_mib,
        name,
    })
}

/// A check's judgement: its level, why it is less than healthy, the worst first, and what it
/// read, in words.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Judged {
    pub(crate) level: Level,
    pub(crate) reasons: Vec<String>,
    pub(crate) reading: String,
}

impl Judged {
    /// What `said`, each reason at its level, makes of what was read, `reading`.
    fn of(reading: String, mut said: Vec<(Level, String)>) -> Self {
        said.sort_by_key(|(level, _)| std::cmp::Reverse(*level));
        Self {
            level: said.first().map_or(Level::Healthy, |(level, _)| *level),
            reasons: said.into_iter().map(|(_, why)| why).collect(),
            reading,
        }
    }
}

/// Whether `part` is below `1 / of` of `whole`, exactly.
fn below(part: u64, whole: u64, of: u64) -> bool {
    u128::from(part) * u128::from(of) < u128::from(whole)
}

/// The data root's disk, `root`, as `read`: degraded below [`DISK_LOW`] free or a twentieth,
/// a fault below [`DISK_FULL`] or a hundredth; degraded if it can't be read.
pub(crate) fn disk(root: &Path, read: &Result<Disk>) -> Judged {
    let disk = match read {
        Ok(disk) => disk,
        Err(e) => {
            let why = format!("the data root's disk can't be read: {e}");
            return Judged::of(format!("can't be read: {e}"), vec![(Level::Degraded, why)]);
        }
    };
    let free = format!(
        "{}: {:.1} GiB free of {:.1} GiB",
        root.display(),
        gib(disk.free),
        gib(disk.total)
    );
    let mut said = Vec::new();
    if disk.free < DISK_FULL || below(disk.free, disk.total, 100) {
        said.push((Level::Fault, format!("{free}, nearly full")));
    } else if disk.free < DISK_LOW || below(disk.free, disk.total, 20) {
        said.push((Level::Degraded, format!("{free}, low")));
    }
    Judged::of(free, said)
}

/// The memory, as `read`: degraded with physical memory below a tenth free, or committed
/// memory within a tenth of its limit; a fault below a thirtieth, of either; degraded if it
/// can't be read.
pub(crate) fn memory(read: &Result<Memory>) -> Judged {
    let memory = match read {
        Ok(memory) => memory,
        Err(e) => {
            let why = format!("the memory can't be read: {e}");
            return Judged::of(format!("can't be read: {e}"), vec![(Level::Degraded, why)]);
        }
    };
    let free = format!(
        "{:.1} GiB of {:.1} GiB free",
        gib(memory.available),
        gib(memory.total)
    );
    let left = format!(
        "{:.1} GiB of the {:.1} GiB commit limit left",
        gib(memory.commit_free),
        gib(memory.commit_limit)
    );
    let mut said = Vec::new();
    if below(memory.available, memory.total, 30) {
        said.push((Level::Fault, format!("memory nearly gone: {free}")));
    } else if below(memory.available, memory.total, 10) {
        said.push((Level::Degraded, format!("memory low: {free}")));
    }
    if below(memory.commit_free, memory.commit_limit, 30) {
        said.push((
            Level::Fault,
            format!("committed memory at its limit: {left}"),
        ));
    } else if below(memory.commit_free, memory.commit_limit, 10) {
        said.push((
            Level::Degraded,
            format!("committed memory near its limit: {left}"),
        ));
    }
    Judged::of(format!("{free}; {left}"), said)
}

/// The GPU, as `read`: degraded from [`GPU_WARM_C`] or with its memory
/// [`GPU_MEMORY_FULL`] in use, a fault from [`GPU_HOT_C`]; healthy if `nvidia-smi` doesn't
/// answer, saying so.
pub(crate) fn gpu(read: &Result<GpuNow>) -> Judged {
    let gpu = match read {
        Ok(gpu) => gpu,
        Err(e) => return Judged::of(format!("nvidia-smi doesn't answer: {e}"), Vec::new()),
    };
    let t = gpu.temperature_c;
    let used = format!("{:.0} of {:.0} MiB in use", gpu.used_mib, gpu.total_mib);
    let name = gpu.name.as_deref().unwrap_or("the GPU");
    let mut said = Vec::new();
    if t >= GPU_HOT_C {
        said.push((Level::Fault, format!("{t:.0} °C, hot")));
    } else if t >= GPU_WARM_C {
        said.push((Level::Degraded, format!("{t:.0} °C, warm")));
    }
    if gpu.used_mib / gpu.total_mib.max(1.0) >= GPU_MEMORY_FULL {
        said.push((Level::Degraded, format!("memory nearly full: {used}")));
    }
    Judged::of(format!("{name}: {t:.0} °C, {used}"), said)
}

/// `nvidia-smi`: in Windows' system folder, where the NVIDIA driver puts it, or in the
/// NVIDIA folder of Program Files, where older drivers did.
fn nvidia_smi() -> PathBuf {
    let system = system_folder().join("nvidia-smi.exe");
    let files = std::env::var_os("ProgramFiles")
        .map_or_else(|| PathBuf::from(r"C:\Program Files"), PathBuf::from);
    let older = files.join(r"NVIDIA Corporation\NVSMI\nvidia-smi.exe");
    if !system.is_file() && older.is_file() {
        return older;
    }
    system
}

/// What reads the host: its programs, the data root, and whether the GPU is read, as it is
/// with CUDA.
#[derive(Debug, Clone)]
pub(crate) struct Reader {
    programs: Programs,
    root: PathBuf,
    gpu: bool,
}

impl Reader {
    /// A reader of the host through `programs`: the data root `root`'s disk, the memory, and
    /// the GPU if `gpu`.
    pub(crate) fn new(programs: Programs, root: PathBuf, gpu: bool) -> Self {
        Self {
            programs,
            root,
            gpu,
        }
    }

    /// Each check, as read now, in order: the disk, the memory, and the GPU if it is read.
    pub(crate) fn read(&self) -> Vec<(HostCheck, Judged)> {
        let mut read = vec![
            (HostCheck::Disk, disk(&self.root, &self.disk())),
            (HostCheck::Memory, memory(&self.memory())),
        ];
        if self.gpu {
            read.push((HostCheck::Gpu, gpu(&self.gpu_now())));
        }
        read
    }

    /// What `command` printed, if it ended well, made into a reading by `of`.
    fn reading<T>(&self, command: &Command, of: fn(&str) -> Option<T>) -> Result<T> {
        let printed = self.programs.read(command, READ_WITHIN)?.checked(command)?;
        of(&printed).ok_or_else(|| {
            Error::internal(format!("`{command}` said what can't be read: {printed:?}"))
        })
    }

    fn disk(&self) -> Result<Disk> {
        let root = self.root.display().to_string();
        let command = Command::system("fsutil.exe", &["volume", "diskfree", &root]);
        self.reading(&command, disk_of)
    }

    fn memory(&self) -> Result<Memory> {
        let args = [
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            MEMORY_QUERY,
        ];
        self.reading(&Command::system(POWERSHELL, &args), memory_of)
    }

    fn gpu_now(&self) -> Result<GpuNow> {
        let args = [GPU_QUERY, "--format=csv,noheader,nounits"];
        self.reading(&Command::at(nvidia_smi(), &args), gpu_of)
    }
}

/// `n`, its digits grouped in threes by commas, as Windows writes a number in English.
fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

impl FakePrograms {
    /// A host with room on its disk and in its memory, a cool GPU, and no service `Tetera`
    /// installed: a healthy one's readings, in a console.
    pub fn healthy() -> Self {
        let fake = Self::new();
        fake.disk(300 << 30, 500 << 30);
        fake.memory(8 << 30, 16 << 30, 20 << 30, 40 << 30);
        fake.gpu(45.0, 1_024.0, 8_192.0);
        fake.service(None);
        fake
    }

    /// The data root's disk, as `fsutil volume diskfree` says it: `free` bytes of `total`.
    pub fn disk(&self, free: u64, total: u64) {
        let line = |label: &str, n: u64| format!("{label:<23} : {} ({:.1} GB)", grouped(n), gib(n));
        let printed = [
            line("Total free bytes", free),
            line("Total bytes", total),
            line("Total quota free bytes", free),
            line("Unavailable pool bytes", 0),
        ];
        self.answer("fsutil.exe", Printed::ok(printed.join("\n")));
    }

    /// The memory, as PowerShell says `Win32_OperatingSystem`'s: `available` bytes of `total`
    /// free, and `commit_free` bytes left of the commit limit, `commit_limit`.
    pub fn memory(&self, available: u64, total: u64, commit_free: u64, commit_limit: u64) {
        let printed = serde_json::json!({
            "FreePhysicalMemory": available / 1024,
            "TotalVisibleMemorySize": total / 1024,
            "FreeVirtualMemory": commit_free / 1024,
            "TotalVirtualMemorySize": commit_limit / 1024,
        });
        self.answer("Win32_OperatingSystem", Printed::ok(printed.to_string()));
    }

    /// The GPU, as `nvidia-smi` says it: at `temperature_c`, with `used_mib` of its
    /// `total_mib` in use.
    pub fn gpu(&self, temperature_c: f64, used_mib: f64, total_mib: f64) {
        let name = "NVIDIA GeForce RTX 3070 Ti Laptop GPU";
        let printed = format!("{temperature_c:.2}, {used_mib:.0}, {total_mib:.0}, {name}");
        self.answer("nvidia-smi", Printed::ok(printed));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// What `fsutil volume diskfree D:\` printed on the laptop, with Windows 11's labels.
    const FSUTIL: &str = "Total free bytes                :  415,892,926,464 (387.3 GB)
Total bytes                     :  998,857,961,472 (930.3 GB)
Total quota free bytes          :  415,892,926,464 (387.3 GB)
Unavailable pool bytes          :                0 (  0.0 KB)
Quota unavailable pool bytes    :                0 (  0.0 KB)
Used bytes                      :  580,826,247,168 (540.9 GB)
Total Reserved bytes            :    2,138,787,840 (  2.0 GB)";

    #[test]
    fn fsutil_says_a_volumes_free_space_in_any_language() {
        let disk = Disk {
            free: 415_892_926_464,
            total: 998_857_961_472,
        };
        assert_eq!(disk_of(FSUTIL), Some(disk));
        // Windows 10's older labels, with no size after the number.
        let older = "Total # of free bytes        : 415892926464\nTotal # of bytes             : \
                     998857961472\nTotal # of avail free bytes  : 415892926464";
        assert_eq!(disk_of(older), Some(disk));
        // German labels, and points between the digits.
        let german = "Gesamtanzahl freier Bytes : 415.892.926.464 (387,3 GB)\nGesamtanzahl Bytes : \
                      998.857.961.472 (930,3 GB)";
        assert_eq!(disk_of(german), Some(disk));
        for bad in [
            "",
            "Error:  The system cannot find the path specified.",
            "a : 2\nb : 1",
            "a : 0\nb : 0",
        ] {
            assert_eq!(disk_of(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn powershell_says_the_memory_and_the_commit_limit() {
        let printed = r#"{"FreePhysicalMemory":1171608,"TotalVisibleMemorySize":16470780,"FreeVirtualMemory":9526872,"TotalVirtualMemorySize":49755772}"#;
        assert_eq!(
            memory_of(printed),
            Some(Memory {
                available: 1_171_608 * 1024,
                total: 16_470_780 * 1024,
                commit_free: 9_526_872 * 1024,
                commit_limit: 49_755_772 * 1024,
            })
        );
        let more = printed.replace('}', r#","Other":"kept"}"#);
        assert!(
            memory_of(&more).is_some(),
            "what isn't asked for is passed over"
        );
        let more_free = printed.replace("1171608", "99999999");
        for bad in [
            "",
            "null",
            "{}",
            r#"{"FreePhysicalMemory":"lots"}"#,
            more_free.as_str(),
        ] {
            assert_eq!(memory_of(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn nvidia_smi_says_the_gpus_temperature_memory_and_name() {
        assert_eq!(
            gpu_of("54.78, 1234, 12282, NVIDIA RTX A2000\n61, 10, 8192, Another GPU\n"),
            Some(GpuNow {
                temperature_c: 54.78,
                used_mib: 1_234.0,
                total_mib: 12_282.0,
                name: Some("NVIDIA RTX A2000".into()),
            }),
            "the first GPU"
        );
        assert_eq!(gpu_of("54, 1234, 12282").unwrap().name, None, "no name");
        let named = gpu_of("54, 1, 2, A GPU, with a comma").unwrap();
        assert_eq!(named.name.as_deref(), Some("A GPU, with a comma"));
        for bad in ["", "54, 1234", "[N/A], 1, 2", "hot, 1, 2", "inf, 1, 2"] {
            assert_eq!(gpu_of(bad), None, "{bad:?}");
        }
    }

    fn disk_of_gib(free_gib: f64, total_gib: f64) -> Result<Disk> {
        let bytes = |gib: f64| (gib * f64::from(1u32 << 30)) as u64;
        Ok(Disk {
            free: bytes(free_gib),
            total: bytes(total_gib),
        })
    }

    #[test]
    fn a_disk_is_degraded_low_and_a_fault_nearly_full() {
        // Broken on purpose: a disk judged with its free and total swapped failed this.
        let root = Path::new(r"C:\ProgramData\Tetera");
        let level = |free: f64, total: f64| disk(root, &disk_of_gib(free, total)).level;
        assert_eq!(level(50.0, 100.0), Level::Healthy);
        // Below 10 GiB, or a twentieth.
        assert_eq!(level(10.0, 100.0), Level::Healthy);
        assert_eq!(level(9.9, 100.0), Level::Degraded);
        assert_eq!(level(40.0, 1_000.0), Level::Degraded, "4 %");
        // Below 1 GiB, or a hundredth.
        assert_eq!(level(1.0, 50.0), Level::Degraded);
        assert_eq!(level(0.9, 50.0), Level::Fault);
        assert_eq!(level(15.0, 2_000.0), Level::Fault, "0.75 %");
        // At the shares themselves: a hundredth is degraded, not a fault; a twentieth is fine.
        assert_eq!(level(20.0, 2_000.0), Level::Degraded, "1 %");
        assert_eq!(level(50.0, 1_000.0), Level::Healthy, "5 %");
        let fine = disk(root, &disk_of_gib(500.0, 1_000.0));
        assert_eq!(
            fine.reading,
            r"C:\ProgramData\Tetera: 500.0 GiB free of 1000.0 GiB"
        );
        assert!(fine.reasons.is_empty(), "{fine:?}");
        let full = disk(root, &disk_of_gib(0.5, 100.0));
        assert_eq!(
            full.reasons,
            [r"C:\ProgramData\Tetera: 0.5 GiB free of 100.0 GiB, nearly full"]
        );
        let low = disk(root, &disk_of_gib(5.0, 100.0));
        assert!(low.reasons[0].ends_with(", low"), "{low:?}");
        let unread = disk(root, &Err(Error::hardware("fsutil failed")));
        assert_eq!(unread.level, Level::Degraded);
        assert_eq!(
            unread.reasons,
            ["the data root's disk can't be read: fsutil failed"]
        );
    }

    #[test]
    fn the_memory_is_degraded_short_and_a_fault_nearly_gone_and_so_is_the_commit() {
        // Broken on purpose: memory judged on its commit alone failed this.
        let mib = |n: u64| n << 20;
        let read_as = |available: u64, commit_free: u64| {
            Ok(Memory {
                available: mib(available),
                total: mib(1_000),
                commit_free: mib(commit_free),
                commit_limit: mib(1_000),
            })
        };
        let level = |available, commit_free| memory(&read_as(available, commit_free)).level;
        assert_eq!(level(500, 500), Level::Healthy);
        assert_eq!(level(100, 500), Level::Healthy, "a tenth");
        assert_eq!(level(99, 500), Level::Degraded);
        assert_eq!(level(34, 500), Level::Degraded);
        assert_eq!(level(33, 500), Level::Fault, "below a thirtieth");
        assert_eq!(
            level(500, 100),
            Level::Healthy,
            "a tenth of the commit limit left"
        );
        assert_eq!(level(500, 99), Level::Degraded);
        assert_eq!(level(500, 33), Level::Fault);
        let thirtieth = Ok(Memory {
            available: mib(100),
            total: mib(3_000),
            commit_free: mib(1_500),
            commit_limit: mib(3_000),
        });
        assert_eq!(
            memory(&thirtieth).level,
            Level::Degraded,
            "a thirtieth itself"
        );
        let both = memory(&read_as(99, 33));
        assert_eq!(both.level, Level::Fault);
        assert_eq!(
            both.reasons,
            [
                "committed memory at its limit: 0.0 GiB of the 1.0 GiB commit limit left",
                "memory low: 0.1 GiB of 1.0 GiB free",
            ],
            "the worst first"
        );
        let fine = memory(&read_as(500, 500));
        assert_eq!(
            fine.reading,
            "0.5 GiB of 1.0 GiB free; 0.5 GiB of the 1.0 GiB commit limit left"
        );
        let unread = memory(&Err(Error::timeout("PowerShell didn't end")));
        assert_eq!(unread.level, Level::Degraded);
        assert_eq!(
            unread.reasons,
            ["the memory can't be read: PowerShell didn't end"]
        );
    }

    #[test]
    fn the_gpu_is_degraded_warm_or_full_and_a_fault_hot_and_healthy_unanswered() {
        let at = |t: f64, used: f64| {
            Ok(GpuNow {
                temperature_c: t,
                used_mib: used,
                total_mib: 1_000.0,
                name: Some("NVIDIA RTX A2000".into()),
            })
        };
        let fine = gpu(&at(84.9, 940.0));
        assert_eq!(fine.level, Level::Healthy, "{fine:?}");
        assert_eq!(
            fine.reading,
            "NVIDIA RTX A2000: 85 °C, 940 of 1000 MiB in use"
        );
        assert_eq!(gpu(&at(85.0, 10.0)).level, Level::Degraded);
        assert_eq!(gpu(&at(85.0, 10.0)).reasons, ["85 °C, warm"]);
        let hot = gpu(&at(95.0, 10.0));
        assert_eq!(
            (hot.level, hot.reasons.as_slice()),
            (Level::Fault, &["95 °C, hot".to_owned()][..])
        );
        let full = gpu(&at(40.0, 950.0));
        assert_eq!(full.level, Level::Degraded);
        assert_eq!(full.reasons, ["memory nearly full: 950 of 1000 MiB in use"]);
        let both = gpu(&at(96.0, 990.0));
        assert_eq!(both.reasons.len(), 2);
        assert_eq!(both.reasons[0], "96 °C, hot", "the worst first");
        let silent = gpu(&Err(Error::hardware("it won't start")));
        assert_eq!(silent.level, Level::Healthy);
        assert_eq!(silent.reading, "nvidia-smi doesn't answer: it won't start");
        let nameless = Ok(GpuNow {
            name: None,
            ..at(40.0, 10.0).unwrap()
        });
        assert!(gpu(&nameless).reading.starts_with("the GPU: "));
    }

    #[test]
    fn the_reader_reads_each_check_through_the_programs_and_the_gpu_only_if_asked() {
        let fake = Arc::new(FakePrograms::healthy());
        let root = PathBuf::from(r"C:\ProgramData\Tetera");
        let reader = Reader::new(Programs::new(fake.clone()), root.clone(), true);
        let read = reader.read();
        let checks: Vec<HostCheck> = read.iter().map(|(check, _)| *check).collect();
        assert_eq!(checks, [HostCheck::Disk, HostCheck::Memory, HostCheck::Gpu]);
        assert!(
            read.iter()
                .all(|(_, judged)| judged.level == Level::Healthy),
            "{read:#?}"
        );
        assert_eq!(
            read[0].1.reading,
            r"C:\ProgramData\Tetera: 300.0 GiB free of 500.0 GiB"
        );
        assert_eq!(
            read[1].1.reading,
            "8.0 GiB of 16.0 GiB free; 20.0 GiB of the 40.0 GiB commit limit left"
        );
        assert_eq!(
            read[2].1.reading,
            "NVIDIA GeForce RTX 3070 Ti Laptop GPU: 45 °C, 1024 of 8192 MiB in use"
        );
        let ran = fake.ran();
        assert_eq!(ran.len(), 3, "{ran:#?}");
        let system = system_folder().display().to_string();
        assert_eq!(
            ran[0],
            format!(r"{system}\fsutil.exe volume diskfree C:\ProgramData\Tetera")
        );
        assert!(
            ran[1].starts_with(&format!(
                r"{system}\{POWERSHELL} -NoLogo -NoProfile -NonInteractive -Command "
            )),
            "{}",
            ran[1]
        );
        assert!(ran[2].contains("nvidia-smi.exe --query-gpu="), "{}", ran[2]);

        // What a program says that isn't a reading, or a program that fails, degrades its
        // check, saying why.
        fake.answer("fsutil.exe", Printed::ok("nothing like it"));
        fake.answer("Win32_OperatingSystem", Printed::failed(1, "CIM is broken"));
        fake.refuse("nvidia-smi", "no NVIDIA driver");
        let read = Reader::new(Programs::new(fake.clone()), root, true).read();
        assert_eq!(read[0].1.level, Level::Degraded);
        assert!(
            read[0].1.reasons[0].contains("said what can't be read: \"nothing like it\""),
            "{:?}",
            read[0]
        );
        assert!(
            read[1].1.reasons[0].contains("exit code 1: CIM is broken"),
            "{:?}",
            read[1]
        );
        assert_eq!(read[2].1.level, Level::Healthy, "a GPU unanswered");
        assert!(read[2].1.reading.contains("no NVIDIA driver"));

        let cpu = Reader::new(
            Programs::new(fake.clone()),
            PathBuf::from(r"D:\Tetera"),
            false,
        );
        assert_eq!(cpu.read().len(), 2, "no GPU read without CUDA");
    }

    #[test]
    fn the_host_is_read_unless_its_variable_is_0() {
        use std::ffi::OsStr;
        assert!(read_unless(None), "read unless it is said");
        assert!(!read_unless(Some(OsStr::new("0"))));
        for value in ["1", "", "false", " 0"] {
            assert!(read_unless(Some(OsStr::new(value))), "{value:?}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_says_the_disk_and_the_memory_as_this_reads_them() {
        // Windows' own programs, which only read: what they print must read, whatever it says
        // of this machine. No test's verdict depends on how full it is.
        let reader = Reader::new(Programs::windows(), std::env::temp_dir(), false);
        let disk = reader.disk().unwrap();
        assert!(disk.total > 0 && disk.free <= disk.total, "{disk:?}");
        let memory = reader.memory().unwrap();
        assert!(memory.total > 0 && memory.commit_limit > 0, "{memory:?}");
    }

    #[test]
    fn nvidia_smi_answers_on_a_gpu() {
        // The GPU's, only in a run that asks for it, as the hardware's tests are.
        let asked = std::env::var("TETERA_CUDA").unwrap_or_default();
        if !["1", "true", "yes", "on"].contains(&asked.trim().to_ascii_lowercase().as_str()) {
            return;
        }
        let reader = Reader::new(Programs::windows(), std::env::temp_dir(), true);
        let gpu = reader.gpu_now().unwrap();
        assert!(
            gpu.total_mib > 0.0 && gpu.used_mib <= gpu.total_mib,
            "{gpu:?}"
        );
        assert!((0.0..120.0).contains(&gpu.temperature_c), "{gpu:?}");
        assert!(gpu.name.is_some(), "{gpu:?}");
    }

    #[test]
    fn numbers_are_grouped_as_windows_writes_them() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(1_000), "1,000");
        assert_eq!(grouped(415_892_926_464), "415,892,926,464");
    }
}
