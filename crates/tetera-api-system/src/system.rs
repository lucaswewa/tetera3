//! The `system` Thing: the host it runs on, Tetera's version and the extension API's,
//! Windows' version, the GPUs, the compute backend, the data root, the port the server
//! listens on, and when it started.
//! After microscope's `system` Thing, which served the host's name, the version and the
//! operating system's; Tetera's `system` Thing added the compute backend.
//!
//! Windows' version and the GPUs are read from the registry, by `reg query`, once, the first
//! time they are asked for: Windows says its version in `CurrentVersion`, and each display
//! adapter its name, its driver and its memory in the display class. An adapter whose driver
//! doesn't say its memory, such as a DisplayLink dock or the remote desktop's, is no GPU.
//! Each value is asked for by its name, never a key's every value or its values of one type:
//! some drivers keep large binary values there. Every value at once took half a minute on the
//! laptop; and Windows' whole key, and the class's text values by their type, each took up to
//! five seconds while its memory was short, where a value by its name took a fraction of one.
//! The values are asked for all at once, each by a `reg` of its own, so that the reads take
//! about as long as the slowest of them: one after another, the eleven still kept a busy
//! machine's first read past five seconds.
//! And `reg` runs from the system folder: Windows leaves a killed server's children running,
//! and one would keep the folder it ran in from being removed.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, OnceLock};
use teta_wot::prelude::{FunctionalProperty, Thing, ThingCtx, ThingDefinition};
use tetera_api_core::{Host, units};
use tetera_core::{Clock, MonoTime, UtcTime};

/// The registry key Windows says its version in.
const CURRENT_VERSION: &str = r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion";

/// The registry key of the display adapters' class, under which each adapter's driver says
/// what it is.
const DISPLAY_ADAPTERS: &str =
    r"HKLM\SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";

/// The values of [`CURRENT_VERSION`] that say Windows' version, each asked for by its name.
const WINDOWS_VALUES: [&str; 6] = [
    "ProductName",
    "CurrentBuildNumber",
    "CurrentBuild",
    "DisplayVersion",
    "ReleaseId",
    "UBR",
];

/// The values that say what a display adapter is, each asked for by its name in the class and
/// every key under it: its name, its vendor and its driver, then the two that say its memory.
const GPU_VALUES: [&str; 5] = [
    "DriverDesc",
    "ProviderName",
    "DriverVersion",
    "HardwareInformation.qwMemorySize",
    "HardwareInformation.MemorySize",
];

/// The first build of Windows 11, which still calls itself Windows 10 in `ProductName`.
const WINDOWS_11: u32 = 22_000;

/// What the machine is: its name, its Windows and its GPUs. The `system` Thing reads it
/// from the machine, once; a host that has one among its services shows that instead, as a
/// test's does.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Machine {
    /// The machine's name on the network: `LAB-MICROSCOPE-2`.
    pub hostname: String,
    /// Its Windows, if the registry says.
    pub windows: Option<Windows>,
    /// Its GPUs, as the display adapters' drivers say them.
    pub gpus: Vec<Gpu>,
}

/// A version of Windows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Windows {
    /// Its name, as people know it: `Windows 11 Pro`.
    pub name: String,
    /// Its release, if it says: `24H2`.
    pub release: Option<String>,
    /// Its build, and its revision if it says: `26100.2894`.
    pub build: String,
}

/// A GPU, as its driver says it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Gpu {
    /// Its name: `NVIDIA GeForce RTX 3070 Ti Laptop GPU`.
    pub name: String,
    /// Who made its driver, if it says: `NVIDIA`.
    pub vendor: Option<String>,
    /// Its driver's version, if it says.
    pub driver: Option<String>,
    /// Its memory, in bytes.
    pub memory_bytes: u64,
}

impl Machine {
    /// This machine, as Windows says it: its name from `COMPUTERNAME`, the rest from the
    /// registry. What can't be read is left out, and logged.
    pub fn probe() -> Self {
        let hostname = std::env::var("COMPUTERNAME")
            .ok()
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "unknown".to_owned());
        let (windows, gpus) = machine_by(reg_query);
        if windows.is_none() {
            tracing::warn!("Windows' version can't be read from the registry: it isn't shown");
        }
        Self {
            hostname,
            windows,
            gpus,
        }
    }
}

/// `reg query` with `args`: `reg.exe` by its full path, run from the system folder. Windows
/// leaves a killed process's children running, and a running process keeps the folder it
/// runs in from being removed: a `reg` the server leaves holds none of the server's folders,
/// such as a test's data root.
fn reg(args: &[&str]) -> Command {
    let system = std::env::var_os("SystemRoot").map(|root| PathBuf::from(root).join("System32"));
    let mut command = match &system {
        Some(system) => Command::new(system.join("reg.exe")),
        None => Command::new("reg"),
    };
    command
        .arg("query")
        .args(args)
        .current_dir(system.unwrap_or_else(std::env::temp_dir))
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        /// No console window for `reg`, when the server has none.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// What `reg query` prints with `args`, if it runs and finds what they ask for. One that
/// asks for a value no key has fails, as one for `qwMemorySize` does where no driver says it.
fn reg_query(args: &[&str]) -> Option<String> {
    match reg(args).output() {
        Ok(output) if output.status.success() => {
            Some(String::from_utf8_lossy(&output.stdout).into_owned())
        }
        Ok(output) => {
            let args = args.join(" ");
            tracing::debug!("`reg query {args}` found nothing, {}", output.status);
            None
        }
        Err(e) => {
            let args = args.join(" ");
            tracing::warn!("`reg query {args}` won't run: {e}: what it reads isn't shown");
            None
        }
    }
}

/// One value `reg query` printed: its name, its type and its data, as text.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RegValue {
    name: String,
    kind: String,
    data: String,
}

impl RegValue {
    /// Its data as a number: a `REG_DWORD` or `REG_QWORD`, as `0x…`, or a `REG_BINARY` of
    /// up to eight bytes, least significant first.
    fn number(&self) -> Option<u64> {
        match self.kind.as_str() {
            "REG_DWORD" | "REG_QWORD" => {
                u64::from_str_radix(self.data.trim().trim_start_matches("0x"), 16).ok()
            }
            "REG_BINARY" => {
                let hex = self.data.trim();
                if hex.is_empty() || hex.len() > 16 || !hex.len().is_multiple_of(2) {
                    return None;
                }
                let bytes = (0..hex.len()).step_by(2).map(|i| {
                    hex.get(i..i + 2)
                        .and_then(|byte| u8::from_str_radix(byte, 16).ok())
                });
                let mut number = 0u64;
                for (i, byte) in bytes.enumerate() {
                    number |= u64::from(byte?) << (8 * i);
                }
                Some(number)
            }
            _ => None,
        }
    }
}

/// The keys `reg query` printed, each once with all its values, in the order first printed:
/// what several queries printed, one after another, reads as one.
fn keys_of(out: &str) -> Vec<(String, Vec<RegValue>)> {
    let mut keys: Vec<(String, Vec<RegValue>)> = Vec::new();
    // The place among `keys` of the key whose values follow.
    let mut current = None;
    for line in out.lines() {
        if line.starts_with("HKEY_") {
            let key = line.trim_end();
            let seen = keys.iter().position(|(k, _)| k.eq_ignore_ascii_case(key));
            current = Some(seen.unwrap_or_else(|| {
                keys.push((key.to_owned(), Vec::new()));
                keys.len() - 1
            }));
            continue;
        }
        let Some(value) = line.strip_prefix("    ") else {
            continue;
        };
        let mut parts = value.splitn(3, "    ");
        let (Some(name), Some(kind)) = (parts.next(), parts.next()) else {
            continue;
        };
        let data = parts.next().unwrap_or_default();
        if let Some((_, values)) = current.and_then(|at| keys.get_mut(at)) {
            values.push(RegValue {
                name: name.to_owned(),
                kind: kind.trim().to_owned(),
                data: data.trim_end().to_owned(),
            });
        }
    }
    keys
}

/// The value `name` among `values`.
fn value<'a>(values: &'a [RegValue], name: &str) -> Option<&'a RegValue> {
    values.iter().find(|v| v.name.eq_ignore_ascii_case(name))
}

/// The text of the value `name` among `values`, if it has any.
fn text(values: &[RegValue], name: &str) -> Option<String> {
    value(values, name)
        .map(|v| v.data.trim().to_owned())
        .filter(|data| !data.is_empty())
}

/// Windows' version, from what `reg query` printed of its `CurrentVersion` key.
fn windows_of(out: &str) -> Option<Windows> {
    let keys = keys_of(out);
    let (_, values) = keys.first()?;
    let product = text(values, "ProductName")?;
    let build = text(values, "CurrentBuildNumber").or_else(|| text(values, "CurrentBuild"))?;
    let number: u32 = build.parse().unwrap_or(0);
    let name = match product.strip_prefix("Windows 10") {
        Some(rest) if number >= WINDOWS_11 => format!("Windows 11{rest}"),
        _ => product,
    };
    let release = text(values, "DisplayVersion").or_else(|| text(values, "ReleaseId"));
    let build = match value(values, "UBR").and_then(RegValue::number) {
        Some(revision) => format!("{build}.{revision}"),
        None => build,
    };
    Some(Windows {
        name,
        release,
        build,
    })
}

/// Windows' version and the GPUs, as `query` reads the registry: every value of both asked
/// for at once.
fn machine_by(query: impl Fn(&[&str]) -> Option<String> + Sync) -> (Option<Windows>, Vec<Gpu>) {
    std::thread::scope(|scope| {
        let windows = scope.spawn(|| windows_by(&query));
        let gpus = gpus_by(&query);
        (joined(windows.join()), gpus)
    })
}

/// Windows' version, as `query` reads the registry: what it prints of each of
/// [`WINDOWS_VALUES`], where it finds it, all asked for at once, read as one in their order.
fn windows_by(query: impl Fn(&[&str]) -> Option<String> + Sync) -> Option<Windows> {
    let asked = WINDOWS_VALUES.map(|name| vec![CURRENT_VERSION, "/v", name]);
    windows_of(&at_once(&asked, &query))
}

/// The GPUs, as `query` reads the registry: what it prints of each of [`GPU_VALUES`], in the
/// class and every key under it, where it finds any, all asked for at once, read as one in
/// their order.
fn gpus_by(query: impl Fn(&[&str]) -> Option<String> + Sync) -> Vec<Gpu> {
    let asked = GPU_VALUES.map(|name| vec![DISPLAY_ADAPTERS, "/s", "/v", name]);
    gpus_of(&at_once(&asked, &query))
}

/// What `query` prints for each of `asked`, one after another in their order: each asked on a
/// thread of its own, all at once, so that the reads take about as long as the slowest.
fn at_once(asked: &[Vec<&str>], query: &(impl Fn(&[&str]) -> Option<String> + Sync)) -> String {
    std::thread::scope(|scope| {
        let reading: Vec<_> = (asked.iter())
            .map(|args| scope.spawn(move || query(&args[..])))
            .collect();
        (reading.into_iter())
            .filter_map(|read| joined(read.join()))
            .collect()
    })
}

/// What a thread of the reads gave, or its panic, again: a test's registry panics at a query
/// it doesn't answer.
fn joined<T>(read: std::thread::Result<T>) -> T {
    read.unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

/// The GPUs, from what `reg query` printed of the display adapters' class and the keys under
/// it: each adapter directly under it whose driver says its memory, once for each name.
fn gpus_of(out: &str) -> Vec<Gpu> {
    let class = DISPLAY_ADAPTERS.rsplit('\\').next().unwrap_or_default();
    let mut gpus: Vec<Gpu> = Vec::new();
    for (key, values) in keys_of(out) {
        let mut segments = key.rsplit('\\');
        let (Some(adapter), Some(parent)) = (segments.next(), segments.next()) else {
            continue;
        };
        let is_adapter = adapter.len() == 4 && adapter.bytes().all(|b| b.is_ascii_digit());
        if !is_adapter || !parent.eq_ignore_ascii_case(class) {
            continue;
        }
        let memory = value(&values, "HardwareInformation.qwMemorySize")
            .or_else(|| value(&values, "HardwareInformation.MemorySize"))
            .and_then(RegValue::number);
        let (Some(name), Some(memory_bytes)) = (text(&values, "DriverDesc"), memory) else {
            continue;
        };
        if gpus.iter().any(|gpu| gpu.name == name) {
            continue;
        }
        gpus.push(Gpu {
            name,
            vendor: text(&values, "ProviderName"),
            driver: text(&values, "DriverVersion"),
            memory_bytes,
        });
    }
    gpus
}

/// The compute backend, as the `system` Thing shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ComputeBackend {
    /// Its name: `cpu` or `cuda`.
    pub name: String,
    /// Why it was chosen, or what it is: the GPU it computes on, and its driver.
    pub why: String,
}

/// Where the server listens, for the `system` Thing's `port`: given to the host among its
/// services before the server is built, and said once the server is bound, as a port the
/// system picks is known only then.
#[derive(Debug, Default)]
pub struct Listening {
    /// The address, once it is said.
    address: OnceLock<SocketAddr>,
}

impl Listening {
    /// Not listening yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Listening on `address` already, as a server that binds before it assembles the host.
    pub fn on(address: SocketAddr) -> Self {
        let listening = Self::new();
        listening.set(address);
        listening
    }

    /// Says the server listens on `address`. The first address said is kept.
    pub fn set(&self, address: SocketAddr) {
        let _ = self.address.set(address);
    }

    /// Where the server listens, once it has said.
    pub fn address(&self) -> Option<SocketAddr> {
        self.address.get().copied()
    }
}

/// The `system` Thing.
pub(crate) struct SystemThing {
    /// The machine, once it is read, or as the host gave it.
    machine: OnceLock<Machine>,
    /// The compute backend.
    backend: ComputeBackend,
    /// The data root.
    data_root: String,
    /// Where the server listens, if the host has it among its services.
    listening: Option<Arc<Listening>>,
    /// The clock, which says how long it has run.
    clock: Arc<dyn Clock>,
    /// When it was made, as the server started.
    started: (MonoTime, UtcTime),
}

impl SystemThing {
    /// The Thing for `host`: its machine, as its services give it, or read from Windows
    /// once it is first asked for.
    pub(crate) fn new(host: &Host) -> Self {
        let machine = OnceLock::new();
        if let Some(given) = host.services().get::<Machine>() {
            let _ = machine.set((*given).clone());
        }
        let backend = host.backend();
        let clock = host.clock().clone();
        let started = (clock.now(), clock.utc());
        Self {
            machine,
            backend: ComputeBackend {
                name: backend.name.clone(),
                why: backend.why.clone(),
            },
            data_root: host.data_root().display().to_string(),
            listening: host.services().get::<Listening>(),
            clock,
            started,
        }
    }

    /// The machine, read the first time it is asked for.
    fn machine(&self) -> &Machine {
        self.machine.get_or_init(Machine::probe)
    }

    /// The port the server listens on, once it has said.
    fn port(&self) -> Option<u16> {
        let listening = self.listening.as_ref()?;
        listening.address().map(|address| address.port())
    }

    /// How long it has run, in ms.
    fn uptime_ms(&self) -> f64 {
        let ran = self.clock.now().saturating_since(self.started.0);
        ran.as_secs_f64() * 1_000.0
    }
}

/// A read-only property whose value `value` gives, from a thread that may wait.
fn read_only<V>(
    value: impl Fn(&SystemThing) -> V + Send + Sync + 'static,
) -> FunctionalProperty<SystemThing, V>
where
    V: teta_wot::PropValue,
{
    FunctionalProperty::<SystemThing, V>::blocking_getter(move |t| Ok(value(t))).read_only()
}

impl Thing for SystemThing {
    fn definition() -> ThingDefinition<Self> {
        let hostname = read_only(|t| t.machine().hostname.clone())
            .doc("The host's name.\n\nThe name of the machine Tetera runs on, on the network.");
        let version = read_only(|_| env!("CARGO_PKG_VERSION").to_owned())
            .doc("Tetera's version.\n\nThe version of the server, as `0.1.0`.");
        let extension_api = read_only(|_| tetera_ext_api::version::API.to_owned()).doc(
            "The extension API's version.\n\nThe version of the extension API this server \
             offers, which an extension's `extension_api` must allow.",
        );
        let windows = read_only(|t| t.machine().windows.clone()).doc(
            "Windows' version.\n\nIts name, its release and its build, as Windows says them; \
             null if it can't be read.",
        );
        let gpus = read_only(|t| t.machine().gpus.clone()).doc(
            "The GPUs.\n\nEach display adapter whose driver says its memory: its name, its \
             driver's maker and version, and its memory in bytes. Docks and remote displays \
             aren't GPUs, and aren't listed.",
        );
        let backend = read_only(|t| t.backend.clone()).doc(
            "The compute backend.\n\nWhat the server computes on, `cpu` or `cuda`, and why: \
             the GPU and its driver, or why not the GPU.",
        );
        let data_root = read_only(|t| t.data_root.clone())
            .doc("The data root.\n\nThe folder the server keeps its data, settings and log in.");
        let port = read_only(SystemThing::port).doc(
            "The server's port.\n\nThe port it listens on, on this PC's loopback address: \
             5000 unless its configuration says another. Null until the server says.",
        );
        let started =
            read_only(|t| t.started.1).doc("When the server started.\n\nIn UTC, as RFC 3339.");
        let uptime = read_only(SystemThing::uptime_ms)
            .unit(units::MS)
            .doc("How long the server has run.\n\nIn ms, since it started.");
        ThingDefinition::new("System")
            .description(
                "The host Tetera runs on: its name, Tetera's version, Windows', the GPUs, the \
                 compute backend, the data root and the port.",
            )
            .property("hostname", hostname)
            .property("version", version)
            .property("extension_api", extension_api)
            .property("windows", windows)
            .property("gpus", gpus)
            .property("backend", backend)
            .property("data_root", data_root)
            .property("port", port)
            .property("started", started)
            .property("uptime", uptime)
    }

    async fn start(self: Arc<Self>, _ctx: ThingCtx) -> anyhow::Result<()> {
        // Read the machine now, off the async threads, so that the first to ask doesn't wait
        // for it; one that asks first waits for this.
        tokio::task::spawn_blocking(move || {
            let _ = self.machine();
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Condvar, Mutex};
    use std::time::Duration;

    const CURRENT: &str = "\r
HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\r
    SystemRoot    REG_SZ    C:\\WINDOWS\r
    CurrentBuild    REG_SZ    26300\r
    CurrentBuildNumber    REG_SZ    26300\r
    DisplayVersion    REG_SZ    26H2\r
    EditionID    REG_SZ    Professional\r
    ProductName    REG_SZ    Windows 10 Pro\r
    ReleaseId    REG_SZ    2009\r
    UBR    REG_DWORD    0x280b\r
    InstallationType    REG_SZ    Client\r
    Empty    REG_SZ    \r
\r
";

    const ADAPTERS: &str = "\r
HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}\r
    Class    REG_SZ    Display\r
\r
HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}\\0000\r
    DriverDesc    REG_SZ    DisplayLink USB Device\r
    ProviderName    REG_SZ    DisplayLink\r
    DriverVersion    REG_SZ    11.5.6380.0\r
\r
HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}\\0002\r
    DriverDesc    REG_SZ    Intel(R) Iris(R) Xe Graphics\r
    ProviderName    REG_SZ    Intel Corporation\r
    DriverVersion    REG_SZ    30.0.101.1368\r
    HardwareInformation.MemorySize    REG_BINARY    00000040\r
\r
HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}\\0002\\Settings\r
    DriverDesc    REG_SZ    Not an adapter\r
    HardwareInformation.qwMemorySize    REG_QWORD    0x1\r
\r
HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}\\0002\\0001\r
    DriverDesc    REG_SZ    Below an adapter\r
    HardwareInformation.qwMemorySize    REG_QWORD    0x2\r
\r
HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}\\Properties\r
    DriverDesc    REG_SZ    The class's properties\r
    HardwareInformation.qwMemorySize    REG_QWORD    0x3\r
\r
HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}\\0003\r
    DriverDesc    REG_SZ    NVIDIA GeForce RTX 3070 Ti Laptop GPU\r
    ProviderName    REG_SZ    NVIDIA\r
    DriverVersion    REG_SZ    32.0.16.2124\r
    HardwareInformation.qwMemorySize    REG_QWORD    0x200000000\r
    HardwareInformation.MemorySize    REG_DWORD    0xfff00000\r
\r
HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}\\0006\r
    DriverDesc    REG_SZ    Microsoft Remote Display Adapter\r
    ProviderName    REG_SZ    Microsoft\r
\r
HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}\\0007\r
    DriverDesc    REG_SZ    NVIDIA GeForce RTX 3070 Ti Laptop GPU\r
    HardwareInformation.qwMemorySize    REG_QWORD    0x200000000\r
\r
";

    #[test]
    fn windows_11_is_named_as_it_is_whatever_product_name_says() {
        let windows = windows_of(CURRENT).unwrap();
        assert_eq!(
            windows,
            Windows {
                name: "Windows 11 Pro".into(),
                release: Some("26H2".into()),
                build: "26300.10251".into(),
            }
        );
        let ten = CURRENT.replace("26300", "19045");
        assert_eq!(windows_of(&ten).unwrap().name, "Windows 10 Pro");
        let server = CURRENT.replace("Windows 10 Pro", "Windows Server 2025 Datacenter");
        assert_eq!(
            windows_of(&server).unwrap().name,
            "Windows Server 2025 Datacenter"
        );
        let old = CURRENT
            .replace("DisplayVersion", "Other")
            .replace("    UBR", "    Not");
        let windows = windows_of(&old).unwrap();
        assert_eq!(windows.release.as_deref(), Some("2009"), "its release id");
        assert_eq!(windows.build, "26300", "no revision");
        assert_eq!(windows_of(""), None);
        assert_eq!(windows_of(&CURRENT.replace("ProductName", "Product")), None);
    }

    #[test]
    fn gpus_are_the_adapters_whose_drivers_say_their_memory_each_once() {
        let gpus = gpus_of(ADAPTERS);
        assert_eq!(
            gpus,
            [
                Gpu {
                    name: "Intel(R) Iris(R) Xe Graphics".into(),
                    vendor: Some("Intel Corporation".into()),
                    driver: Some("30.0.101.1368".into()),
                    memory_bytes: 1 << 30,
                },
                Gpu {
                    name: "NVIDIA GeForce RTX 3070 Ti Laptop GPU".into(),
                    vendor: Some("NVIDIA".into()),
                    driver: Some("32.0.16.2124".into()),
                    memory_bytes: 8 << 30,
                },
            ]
        );
        assert!(gpus_of("").is_empty());
    }

    /// What `reg query` prints with `args`, of a registry that holds what `all` prints, as
    /// the queries ask it: one value by its name, of the key asked for, or with `/s` of it and
    /// every key under it, and no key without it. None, as `reg` fails, where no key has it.
    /// Any other query, for a key's every value or its values of one type, panics.
    fn asked(all: &str, args: &[&str]) -> Option<String> {
        let (key, under, what) = match args {
            [key, "/v", what] => (key, false, what),
            [key, "/s", "/v", what] => (key, true, what),
            _ => panic!("asked for more than a value by its name: {args:?}"),
        };
        let key = key.replacen(r"HKLM\", r"HKEY_LOCAL_MACHINE\", 1);
        let (mut out, mut found) = (String::new(), 0);
        for (name, values) in keys_of(all) {
            let kept: Vec<_> = (values.iter())
                .filter(|v| v.name.eq_ignore_ascii_case(what))
                .collect();
            let at = if under {
                name.starts_with(&key)
            } else {
                name.eq_ignore_ascii_case(&key)
            };
            if !at || kept.is_empty() {
                continue;
            }
            out.push_str(&format!("\r\n{name}\r\n"));
            for v in &kept {
                out.push_str(&format!("    {}    {}    {}\r\n", v.name, v.kind, v.data));
            }
            found += kept.len();
        }
        if under {
            out.push_str(&format!("\r\nEnd of search: {found} match(es) found.\r\n"));
        }
        (found > 0).then_some(out)
    }

    #[test]
    fn windows_is_read_by_its_values_names_never_its_whole_key() {
        let queries = Mutex::new(Vec::new());
        let windows = windows_by(|args| {
            queries.lock().unwrap().push(args.join(" "));
            asked(CURRENT, args)
        });
        assert_eq!(windows, windows_of(CURRENT), "as the whole key says");
        let queries = queries.into_inner().unwrap();
        assert_eq!(queries.len(), WINDOWS_VALUES.len(), "{queries:#?}");
        // A value an older Windows doesn't say, as `DisplayVersion` and `UBR`, finds nothing
        // and fails, and the others still say what it is.
        let older = CURRENT
            .replace("DisplayVersion", "Other")
            .replace("UBR", "Another");
        let windows = windows_by(|args| asked(&older, args)).unwrap();
        assert_eq!(
            windows.release.as_deref(),
            Some("2009"),
            "as `ReleaseId` says"
        );
        assert_eq!(windows.build, "26300", "with no revision");
    }

    #[test]
    fn the_gpus_are_read_by_their_values_names_never_by_type_or_all_at_once() {
        let queries = Mutex::new(Vec::new());
        let gpus = gpus_by(|args| {
            queries.lock().unwrap().push(args.join(" "));
            asked(ADAPTERS, args)
        });
        assert_eq!(gpus.len(), 2, "{gpus:#?}");
        assert_eq!(
            gpus,
            gpus_of(ADAPTERS),
            "as every value at once says, in order"
        );
        let queries = queries.into_inner().unwrap();
        assert_eq!(queries.len(), GPU_VALUES.len(), "{queries:#?}");
        // Where no driver says `qwMemorySize`, the query for it finds nothing and fails, and
        // the others still find each GPU, by `MemorySize`.
        let older = ADAPTERS.replace("HardwareInformation.qwMemorySize", "Other");
        let quad = [
            DISPLAY_ADAPTERS,
            "/s",
            "/v",
            "HardwareInformation.qwMemorySize",
        ];
        assert_eq!(asked(&older, &quad), None);
        let gpus = gpus_by(|args| asked(&older, args));
        assert_eq!(gpus.len(), 2, "{gpus:#?}");
        assert_eq!(gpus[1].memory_bytes, 0xfff0_0000, "as `MemorySize` says");
    }

    /// The safety net of a test that waits on the threads of the reads: never a measure.
    const NET: Duration = Duration::from_secs(10);

    #[test]
    fn every_value_is_asked_for_at_once() {
        // Each query waits until all of them are asked. Asked one after another, the first
        // would wait alone, and fail at the net.
        let all = WINDOWS_VALUES.len() + GPU_VALUES.len();
        let (count, more) = (Mutex::new(0), Condvar::new());
        let registry = format!("{CURRENT}{ADAPTERS}");
        let (windows, gpus) = machine_by(|args| {
            let mut so_far = count.lock().unwrap();
            *so_far += 1;
            more.notify_all();
            let (so_far, net) = (more.wait_timeout_while(so_far, NET, |n| *n < all)).unwrap();
            assert!(
                !net.timed_out(),
                "{} of {all} values asked for at once",
                *so_far
            );
            drop(so_far);
            asked(&registry, args)
        });
        assert_eq!(windows, windows_of(CURRENT), "as the whole key says");
        assert_eq!(
            gpus,
            gpus_of(ADAPTERS),
            "as every value at once says, in order"
        );
    }

    #[test]
    fn keys_printed_again_read_as_one() {
        let again = format!("{ADAPTERS}{ADAPTERS}");
        assert_eq!(keys_of(&again).len(), keys_of(ADAPTERS).len());
        let (_, values) = &keys_of(&again)[2];
        assert_eq!(
            values.len(),
            2 * 4,
            "the Intel adapter's four values, twice"
        );
    }

    #[test]
    fn reg_runs_by_its_full_path_from_the_system_folder() {
        let command = reg(&[CURRENT_VERSION]);
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(args, ["query", CURRENT_VERSION]);
        let Some(root) = std::env::var_os("SystemRoot") else {
            let temp = std::env::temp_dir();
            assert_eq!(command.get_current_dir(), Some(temp.as_path()));
            return;
        };
        let system = PathBuf::from(root).join("System32");
        assert_eq!(command.get_program(), system.join("reg.exe"));
        assert_eq!(command.get_current_dir(), Some(system.as_path()));
    }

    #[test]
    fn registry_numbers_read_as_hex_and_little_endian_bytes() {
        let value = |kind: &str, data: &str| RegValue {
            name: "n".into(),
            kind: kind.into(),
            data: data.into(),
        };
        assert_eq!(value("REG_DWORD", "0x280b").number(), Some(0x280b));
        assert_eq!(value("REG_QWORD", "0x200000000").number(), Some(8 << 30));
        assert_eq!(value("REG_BINARY", "00000040").number(), Some(1 << 30));
        assert_eq!(value("REG_BINARY", "0100").number(), Some(1));
        assert_eq!(value("REG_BINARY", "zz").number(), None);
        assert_eq!(value("REG_BINARY", "010").number(), None, "half a byte");
        assert_eq!(value("REG_BINARY", &"00".repeat(9)).number(), None);
        assert_eq!(value("REG_SZ", "0x1").number(), None);
    }

    #[test]
    fn where_the_server_listens_is_none_until_it_says_and_the_first_said_is_kept() {
        let listening = Listening::new();
        assert_eq!(listening.address(), None);
        let first: SocketAddr = "127.0.0.1:5000".parse().unwrap();
        listening.set(first);
        listening.set("127.0.0.1:5001".parse().unwrap());
        assert_eq!(listening.address(), Some(first));
        assert_eq!(Listening::on(first).address(), Some(first));
    }
}
