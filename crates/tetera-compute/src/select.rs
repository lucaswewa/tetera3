//! Choosing a backend (ADR-0017): CUDA when a driver and a device are there, the CPU
//! otherwise, or when `TETERA_FORCE_CPU` asks. The choice is a function of what a [`Probe`]
//! reports, so a test can fake any machine.

use std::fmt;

/// Which backend does the work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BackendKind {
    /// The CPU, with rayon: the reference, and the fallback.
    Cpu,
    /// An NVIDIA GPU, through CUDA.
    Cuda,
}

impl fmt::Display for BackendKind {
    /// Its name, as the host's `Backend` gives it: `cpu` or `cuda`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(match self {
            Self::Cpu => "cpu",
            Self::Cuda => "cuda",
        })
    }
}

/// The oldest CUDA a driver must run: the major version of `cudarc`'s bindings and of
/// NVRTC's DLL, `nvrtc64_130_0.dll`.
pub const MIN_DRIVER_CUDA: (u32, u32) = (13, 0);

/// The oldest compute capability a device may have: CUDA 13 compiles for none before 7.5.
pub const MIN_COMPUTE_CAPABILITY: (u32, u32) = (7, 5);

/// CUDA's driver, as it loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Driver {
    /// The DLL that loaded: `nvcuda.dll`.
    pub library: String,
    /// The newest CUDA it runs, major and minor.
    pub cuda: (u32, u32),
}

/// A CUDA device, as detection finds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    /// Its number, from 0.
    pub ordinal: usize,
    /// Its name, such as `NVIDIA GeForce RTX 3070 Ti Laptop GPU`.
    pub name: String,
    /// Its compute capability, major and minor.
    pub compute_capability: (u32, u32),
    /// Its memory, in bytes.
    pub total_memory: u64,
}

impl DeviceInfo {
    /// Its memory, in GiB, to one place: `8.0 GiB`.
    pub fn memory(&self) -> String {
        format!(
            "{:.1} GiB",
            self.total_memory as f64 / f64::from(1u32 << 30)
        )
    }
}

/// What a machine offers, as far as choosing a backend goes.
pub trait Probe {
    /// Whether the CPU is asked for, whatever else is there.
    fn force_cpu(&self) -> bool;
    /// CUDA's driver, or why there is none to ask.
    fn driver(&self) -> Result<Driver, String>;
    /// The CUDA devices, or why they can't be listed. Asked only of a driver that loads and
    /// is new enough.
    fn devices(&self) -> Result<Vec<DeviceInfo>, String>;
}

/// A backend chosen, with the device or the reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Selection {
    /// The CPU, and why, in words: "the CPU, as TETERA_FORCE_CPU asks".
    Cpu {
        /// Why not CUDA.
        reason: String,
    },
    /// CUDA, on this device, through this driver.
    Cuda {
        /// The device.
        device: DeviceInfo,
        /// The driver.
        driver: Driver,
    },
}

/// Chooses a backend from what `probe` reports. Among the devices new enough, it takes the
/// one with the most memory, the lowest number first among equals.
pub fn select(probe: &dyn Probe) -> Selection {
    let cpu = |reason: String| Selection::Cpu { reason };
    if probe.force_cpu() {
        return cpu("the CPU, as TETERA_FORCE_CPU asks".to_owned());
    }
    let driver = match probe.driver() {
        Ok(driver) => driver,
        Err(why) => return cpu(format!("the CPU, as no CUDA driver loads: {why}")),
    };
    if driver.cuda < MIN_DRIVER_CUDA {
        return cpu(format!(
            "the CPU, as the driver runs CUDA up to {}, and Tetera needs {} or later",
            version(driver.cuda),
            version(MIN_DRIVER_CUDA)
        ));
    }
    let devices = match probe.devices() {
        Ok(devices) if devices.is_empty() => {
            return cpu("the CPU, as the driver finds no CUDA device".to_owned());
        }
        Ok(devices) => devices,
        Err(why) => return cpu(format!("the CPU, as CUDA's devices can't be listed: {why}")),
    };
    let chosen = devices
        .iter()
        .filter(|d| d.compute_capability >= MIN_COMPUTE_CAPABILITY)
        .max_by(|a, b| {
            a.total_memory
                .cmp(&b.total_memory)
                .then(b.ordinal.cmp(&a.ordinal))
        });
    match chosen {
        Some(device) => Selection::Cuda {
            device: device.clone(),
            driver,
        },
        None => {
            let each: Vec<String> = (devices.iter())
                .map(|d| format!("the {} is {}", d.name, version(d.compute_capability)))
                .collect();
            cpu(format!(
                "the CPU, as no CUDA device is of compute capability {} or later: {}",
                version(MIN_COMPUTE_CAPABILITY),
                each.join(", ")
            ))
        }
    }
}

/// A version, major and minor, as people write it: `13.5`.
pub fn version((major, minor): (u32, u32)) -> String {
    format!("{major}.{minor}")
}

/// Whether an environment variable's value turns a switch on: `1`, `true`, `yes` or `on`, in
/// any case.
pub fn env_flag(value: Option<&str>) -> bool {
    value.is_some_and(|v| {
        ["1", "true", "yes", "on"]
            .iter()
            .any(|on| v.trim().eq_ignore_ascii_case(on))
    })
}

/// Whether tests that need the GPU should run: `TETERA_CUDA=1` (CLAUDE.md, "Tests").
pub fn cuda_tests_enabled() -> bool {
    env_flag(std::env::var("TETERA_CUDA").ok().as_deref())
}

/// This machine, as it is: its driver and devices, and `TETERA_FORCE_CPU` from the
/// environment it was made with.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemProbe {
    force_cpu: bool,
}

impl SystemProbe {
    /// This machine, `TETERA_FORCE_CPU` read from the process's environment.
    pub fn new() -> Self {
        Self::from_env(|name| std::env::var(name).ok())
    }

    /// This machine, its environment read through `var`, so that a test can set a switch
    /// without changing the process's own.
    pub fn from_env(var: impl Fn(&str) -> Option<String>) -> Self {
        Self {
            force_cpu: env_flag(var("TETERA_FORCE_CPU").as_deref()),
        }
    }
}

impl Probe for SystemProbe {
    fn force_cpu(&self) -> bool {
        self.force_cpu
    }

    fn driver(&self) -> Result<Driver, String> {
        crate::cuda::library::driver()
    }

    fn devices(&self) -> Result<Vec<DeviceInfo>, String> {
        crate::cuda::devices()
    }
}

#[cfg(test)]
pub(crate) use tests::{FakeProbe, device as fake_device};

#[cfg(test)]
mod tests {
    use super::*;

    /// A machine described in a test.
    pub(crate) struct FakeProbe {
        pub force_cpu: bool,
        pub driver: Result<Driver, String>,
        pub devices: Result<Vec<DeviceInfo>, String>,
    }

    impl FakeProbe {
        /// A machine with a CUDA 13.5 driver and `devices`.
        pub(crate) fn with(devices: Result<Vec<DeviceInfo>, String>) -> Self {
            Self {
                force_cpu: false,
                driver: Ok(driver((13, 5))),
                devices,
            }
        }
    }

    impl Probe for FakeProbe {
        fn force_cpu(&self) -> bool {
            self.force_cpu
        }
        fn driver(&self) -> Result<Driver, String> {
            self.driver.clone()
        }
        fn devices(&self) -> Result<Vec<DeviceInfo>, String> {
            self.devices.clone()
        }
    }

    pub(crate) fn driver(cuda: (u32, u32)) -> Driver {
        Driver {
            library: "nvcuda.dll".to_owned(),
            cuda,
        }
    }

    pub(crate) fn device(ordinal: usize, total_gb: u64) -> DeviceInfo {
        DeviceInfo {
            ordinal,
            name: format!("GPU {ordinal}"),
            compute_capability: (8, 6),
            total_memory: total_gb << 30,
        }
    }

    fn reason(selection: Selection) -> String {
        match selection {
            Selection::Cpu { reason } => reason,
            Selection::Cuda { device, .. } => panic!("chose CUDA on {}", device.name),
        }
    }

    fn chosen(selection: Selection) -> DeviceInfo {
        match selection {
            Selection::Cuda { device, .. } => device,
            Selection::Cpu { reason } => panic!("chose the CPU: {reason}"),
        }
    }

    #[test]
    fn a_device_with_a_driver_gets_cuda() {
        assert_eq!(
            select(&FakeProbe::with(Ok(vec![device(0, 8)]))),
            Selection::Cuda {
                device: device(0, 8),
                driver: driver((13, 5))
            }
        );
    }

    #[test]
    fn the_cpu_is_chosen_and_says_why() {
        let forced = FakeProbe {
            force_cpu: true,
            ..FakeProbe::with(Ok(vec![device(0, 8)]))
        };
        assert_eq!(reason(select(&forced)), "the CPU, as TETERA_FORCE_CPU asks");
        let no_driver = FakeProbe {
            driver: Err("nvcuda.dll: the module wasn't found".into()),
            ..FakeProbe::with(Ok(vec![device(0, 8)]))
        };
        assert_eq!(
            reason(select(&no_driver)),
            "the CPU, as no CUDA driver loads: nvcuda.dll: the module wasn't found"
        );
        assert_eq!(
            reason(select(&FakeProbe::with(Ok(vec![])))),
            "the CPU, as the driver finds no CUDA device"
        );
        assert_eq!(
            reason(select(&FakeProbe::with(Err("cuInit: no device".into())))),
            "the CPU, as CUDA's devices can't be listed: cuInit: no device"
        );
    }

    #[test]
    fn a_driver_older_than_cuda_13_is_passed_over() {
        let old = FakeProbe {
            driver: Ok(driver((12, 9))),
            ..FakeProbe::with(Ok(vec![device(0, 8)]))
        };
        assert_eq!(
            reason(select(&old)),
            "the CPU, as the driver runs CUDA up to 12.9, and Tetera needs 13.0 or later"
        );
        let first = FakeProbe {
            driver: Ok(driver(MIN_DRIVER_CUDA)),
            ..FakeProbe::with(Ok(vec![device(0, 8)]))
        };
        assert_eq!(chosen(select(&first)), device(0, 8), "13.0 is enough");
    }

    #[test]
    fn devices_older_than_compute_capability_7_5_are_passed_over() {
        let mut old = device(0, 24);
        old.compute_capability = (6, 1);
        let mut turing = device(1, 4);
        turing.compute_capability = MIN_COMPUTE_CAPABILITY;
        assert_eq!(
            chosen(select(&FakeProbe::with(Ok(vec![
                old.clone(),
                turing.clone()
            ])))),
            turing,
            "the smaller one, as the larger is too old"
        );
        let mut volta = device(2, 16);
        volta.compute_capability = (7, 0);
        assert_eq!(
            reason(select(&FakeProbe::with(Ok(vec![old, volta])))),
            "the CPU, as no CUDA device is of compute capability 7.5 or later: \
             the GPU 0 is 6.1, the GPU 2 is 7.0"
        );
    }

    #[test]
    fn among_several_devices_the_largest_wins_then_the_first() {
        let three = FakeProbe::with(Ok(vec![device(0, 8), device(1, 24), device(2, 24)]));
        assert_eq!(chosen(select(&three)), device(1, 24));
        let equal = FakeProbe::with(Ok(vec![device(3, 8), device(1, 8)]));
        assert_eq!(chosen(select(&equal)), device(1, 8));
    }

    #[test]
    fn switches_turn_on_with_the_usual_words() {
        for on in ["1", "true", "TRUE", "yes", "On", " 1 "] {
            assert!(env_flag(Some(on)), "{on:?}");
        }
        for off in ["0", "false", "no", "", "2", "enabled"] {
            assert!(!env_flag(Some(off)), "{off:?}");
        }
        assert!(!env_flag(None));
    }

    #[test]
    fn the_system_probe_reads_the_switch_from_the_environment_it_is_given() {
        let forced = SystemProbe::from_env(|name| (name == "TETERA_FORCE_CPU").then(|| "1".into()));
        assert!(forced.force_cpu());
        assert_eq!(
            reason(select(&forced)),
            "the CPU, as TETERA_FORCE_CPU asks",
            "before the driver is asked"
        );
        assert!(!SystemProbe::from_env(|_| None).force_cpu());
        assert!(!SystemProbe::from_env(|_| Some("0".into())).force_cpu());
    }

    #[test]
    fn backends_print_their_names_and_devices_their_memory() {
        assert_eq!(format!("[{:<5}]", BackendKind::Cuda), "[cuda ]");
        assert_eq!(BackendKind::Cpu.to_string(), "cpu");
        assert_eq!(device(0, 8).memory(), "8.0 GiB");
        assert_eq!(version((13, 5)), "13.5");
    }
}
