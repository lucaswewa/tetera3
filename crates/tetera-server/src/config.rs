//! The server's configuration: a TOML file, `C:\ProgramData\Tetera\tetera.toml` unless the
//! command line names another (ADR-0015). Every key has a default, so a file names only
//! what it changes; a key the server doesn't know is refused, with its name. A relative
//! path in it is from the file's own folder; the app's folder, when no file names it, is
//! `web\dist` in the folder the server runs in.
//!
//! ```toml
//! [server]
//! port = 5000              # on the address [network] says: 127.0.0.1 by default
//!
//! [data]
//! root = 'C:\ProgramData\Tetera'
//!
//! [log]
//! filter = "info"          # as RUST_LOG says it; RUST_LOG is read over it
//! file = true              # logs\tetera-server.log in the data root
//!
//! [devices]                # the device provider that fills each role, by its kind
//! stage = "sim-stage"
//! camera = "sim-camera"
//!
//! [web]
//! root = '..\web\dist'      # the built app, served at /
//! ```
//!
//! A role the file doesn't name is left empty. A device's own settings aren't here: they
//! are kept in the settings store, under its owner, `device.<kind>`.
//!
//! M2's kickoff added a table for each of its phases that the configuration reaches, each
//! a type its phase owns, empty until that phase fills it in: `[network]`
//! ([`crate::network::Settings`], P2.21), `[service]` ([`crate::service::Settings`],
//! P2.15), `[power]` (`tetera_api_system::PowerSettings`, P2.16), `[extensions]`
//! (`tetera_ext_host::Settings`, P2.09) and `[python]` (`tetera_ext_python::Settings`,
//! P2.11b). Each derives `Debug`, `Clone`, `Default`, `PartialEq` and `Deserialize`, with
//! `#[serde(default, deny_unknown_fields)]`, so that a file names only what it changes, and
//! a key the server doesn't know is refused.

use serde::Deserialize;
use std::path::{Path, PathBuf};
use tetera_ext_api::core::{Error, Result};
use tetera_ext_api::devices::check_kind;
use tetera_ext_api::workflow::Role;
use tracing_subscriber::EnvFilter;

/// Where the configuration and the data are kept unless the configuration says otherwise.
pub const PROGRAM_DATA: &str = r"C:\ProgramData\Tetera";

/// The configuration file's name in [`PROGRAM_DATA`].
pub const FILE_NAME: &str = "tetera.toml";

/// The port the service listens on, as OpenFlexure's does (plan Q15).
pub const PORT: u16 = 5000;

/// Where the server listens: `[server]`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Server {
    /// The port, on the address the configuration's `[network]` says, this PC's loopback
    /// unless it names another (P2.21, plan Q4): 5000; 0 for one the system picks.
    pub port: u16,
}

impl Default for Server {
    fn default() -> Self {
        Self { port: PORT }
    }
}

/// Where the instrument keeps its files: `[data]`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Data {
    /// The data root: the log, the settings, the jobs' history, the datasets and the
    /// compiled kernels, each in a folder of its own ([`Folders`]). `C:\ProgramData\Tetera`.
    pub root: PathBuf,
}

impl Default for Data {
    fn default() -> Self {
        Self {
            root: PathBuf::from(PROGRAM_DATA),
        }
    }
}

/// Logging: `[log]`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Log {
    /// Which records are logged, as `RUST_LOG` says it, which is read over it: `info`.
    pub filter: String,
    /// Whether they go to a file too, `logs\tetera-server.log` in the data root: yes.
    pub file: bool,
}

impl Default for Log {
    fn default() -> Self {
        Self {
            filter: "info".to_owned(),
            file: true,
        }
    }
}

/// The device provider that fills each role, by its kind, as `sim-camera`: `[devices]`.
/// A role not named is left empty.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Devices {
    /// The stage's kind.
    pub stage: Option<String>,
    /// The objective turret's kind.
    pub objective: Option<String>,
    /// The illumination's kind.
    pub illumination: Option<String>,
    /// The camera's kind.
    pub camera: Option<String>,
}

impl Devices {
    /// The kind named for `role`, if one is.
    pub fn kind(&self, role: Role) -> Option<&str> {
        match role {
            Role::Stage => self.stage.as_deref(),
            Role::Objective => self.objective.as_deref(),
            Role::Illumination => self.illumination.as_deref(),
            Role::Camera => self.camera.as_deref(),
            // A role a later 1.x adds, which this table has no key for: left empty.
            _ => None,
        }
    }

    /// Each role named, in [`Role::ORDER`], with its kind: the order the devices are made
    /// in, so that the camera finds the stage it images through.
    pub fn named(&self) -> Vec<(Role, &str)> {
        (Role::ORDER.iter())
            .filter_map(|&role| self.kind(role).map(|kind| (role, kind)))
            .collect()
    }
}

/// The built app the server serves at `/`: `[web]` (ADR-0015).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Web {
    /// Its folder, which holds `index.html`, from the file's folder. None named,
    /// `web\dist` in the folder the server runs in: where `npm run build` in `web/` puts
    /// it, run from the repository's root. Without a build there, the server serves the
    /// API alone, and says so in its log.
    pub root: Option<PathBuf>,
}

impl Web {
    /// The app's folder: the one named, or `web\dist`.
    pub fn folder(&self) -> PathBuf {
        (self.root.clone()).unwrap_or_else(|| Path::new("web").join("dist"))
    }
}

/// The server's configuration.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Where it listens.
    pub server: Server,
    /// Where it keeps its files.
    pub data: Data,
    /// Logging.
    pub log: Log,
    /// Which device fills each role.
    pub devices: Devices,
    /// The built app.
    pub web: Web,
    /// The address it listens on, and who may call it (P2.21).
    pub network: crate::network::Settings,
    /// The Windows service (P2.15).
    pub service: crate::service::Settings,
    /// Restarting the service, and rebooting or shutting down the PC (P2.16).
    pub power: tetera_api_system::PowerSettings,
    /// The packages installed (P2.09).
    pub extensions: tetera_ext_host::Settings,
    /// Python, for the extensions written in it (P2.11b).
    pub python: tetera_ext_python::Settings,
}

impl Config {
    /// The configuration in `text`, its relative paths from `folder`.
    /// [`ErrorKind::InvalidArgument`](tetera_ext_api::core::ErrorKind) if it won't do,
    /// saying why.
    pub fn from_toml(text: &str, folder: &Path) -> Result<Self> {
        let mut config: Config = toml::from_str(text)
            .map_err(|e| Error::invalid_argument(format!("the configuration: {e}")))?;
        if config.data.root.is_relative() {
            // Resolved, so that the root is shown as where the data is, not as
            // `configs\..\target\checkpoint-a` (P1.30's notes). Windows resolves `..` from
            // the words alone, without the disk.
            let joined = folder.join(&config.data.root);
            config.data.root = std::path::absolute(&joined).unwrap_or(joined);
        }
        if let Some(root) = config.web.root.as_mut()
            && root.is_relative()
        {
            *root = folder.join(&*root);
        }
        for (role, kind) in config.devices.named() {
            check_kind(kind).map_err(|e| e.context(format!("the configuration's {role}")))?;
        }
        EnvFilter::try_new(&config.log.filter).map_err(|e| {
            Error::invalid_argument(format!(
                "the configuration's log filter `{}` won't do: {e}",
                config.log.filter
            ))
        })?;
        Ok(config)
    }

    /// The configuration in the file at `path`.
    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path).map_err(|e| {
            Error::not_found(format!(
                "the configuration {} won't open: {e}",
                path.display()
            ))
        })?;
        let folder = path.parent().unwrap_or(Path::new("."));
        Self::from_toml(&text, folder).map_err(|e| e.context(path.display().to_string()))
    }

    /// The configuration in `named` if given; otherwise in `C:\ProgramData\Tetera\tetera.toml`
    /// if it is there; otherwise the defaults. Also where it came from.
    pub fn find(named: Option<&Path>) -> Result<(Self, Option<PathBuf>)> {
        Self::find_in(named, Path::new(PROGRAM_DATA))
    }

    /// The same, with [`FILE_NAME`] looked for in `folder`.
    pub fn find_in(named: Option<&Path>, folder: &Path) -> Result<(Self, Option<PathBuf>)> {
        let default = folder.join(FILE_NAME);
        match named {
            Some(path) => Ok((Self::load(path)?, Some(path.to_path_buf()))),
            None if default.is_file() => Ok((Self::load(&default)?, Some(default))),
            None => Ok((Self::default(), None)),
        }
    }

    /// The folders in its data root.
    pub fn folders(&self) -> Folders {
        Folders::in_root(&self.data.root)
    }
}

/// The folders in the data root, each a crate's (ADR-0015).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folders {
    /// The data root itself.
    pub root: PathBuf,
    /// The server's log: `logs`.
    pub logs: PathBuf,
    /// The settings, per owner: `settings` (`tetera-api-system`).
    pub settings: PathBuf,
    /// The jobs' history: `jobs` (`tetera-jobs`).
    pub jobs: PathBuf,
    /// The datasets: `datasets` (`tetera-store`).
    pub datasets: PathBuf,
    /// The compiled kernels: `cache\kernels` (`tetera-compute`).
    pub kernels: PathBuf,
    /// The packages installed: `extensions` (`tetera-ext-host`).
    pub extensions: PathBuf,
    /// The Python extensions' environments: `cache\python` (`tetera-ext-python`).
    pub environments: PathBuf,
    /// The calibration sets' masters: `calibration` (`tetera-store`'s `calibration`, P3.06).
    pub calibration: PathBuf,
}

impl Folders {
    /// The folders in the data root `root`.
    pub fn in_root(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            logs: root.join("logs"),
            settings: root.join("settings"),
            jobs: root.join("jobs"),
            datasets: root.join("datasets"),
            kernels: root.join("cache").join("kernels"),
            extensions: root.join("extensions"),
            environments: root.join("cache").join("python"),
            calibration: root.join("calibration"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(text: &str) -> Result<Config> {
        Config::from_toml(text, Path::new(r"D:\lab"))
    }

    #[test]
    fn the_defaults_are_the_plans() {
        let c = Config::default();
        assert_eq!(c.server.port, 5000);
        assert_eq!(c.data.root, PathBuf::from(r"C:\ProgramData\Tetera"));
        assert_eq!(c.log.filter, "info");
        assert!(c.log.file);
        assert!(c.devices.named().is_empty());
        assert_eq!(parsed("").unwrap(), c, "an empty file");
    }

    #[test]
    fn a_file_names_only_what_it_changes() {
        let c = parsed("[server]\nport = 5003\n[devices]\ncamera = \"sim-camera\"\n").unwrap();
        assert_eq!(c.server.port, 5003);
        assert_eq!(c.log, Log::default());
        assert_eq!(c.devices.kind(Role::Camera), Some("sim-camera"));
        assert_eq!(c.devices.kind(Role::Stage), None);
    }

    #[test]
    fn devices_are_named_in_the_order_they_are_made() {
        let c = parsed(
            "[devices]\ncamera = \"sim-camera\"\nillumination = \"led\"\nstage = \"sim-stage\"\n",
        )
        .unwrap();
        assert_eq!(
            c.devices.named(),
            [
                (Role::Stage, "sim-stage"),
                (Role::Illumination, "led"),
                (Role::Camera, "sim-camera"),
            ]
        );
    }

    #[test]
    fn a_relative_data_root_is_from_the_files_folder() {
        let c = parsed("[data]\nroot = 'data'\n").unwrap();
        assert_eq!(c.data.root, Path::new(r"D:\lab").join("data"));
        // Resolved, as checkpoint-a.toml's `..\target\checkpoint-a` is.
        let c = parsed("[data]\nroot = '..\\target\\data'\n").unwrap();
        assert_eq!(c.data.root, PathBuf::from(r"D:\target\data"));
        let c = parsed("[data]\nroot = 'E:\\Tetera'\n").unwrap();
        assert_eq!(c.data.root, PathBuf::from(r"E:\Tetera"));
        assert_eq!(
            c.folders().kernels,
            PathBuf::from(r"E:\Tetera\cache\kernels")
        );
        assert_eq!(
            c.folders().extensions,
            PathBuf::from(r"E:\Tetera\extensions")
        );
        assert_eq!(
            c.folders().environments,
            PathBuf::from(r"E:\Tetera\cache\python")
        );
        assert_eq!(
            c.folders().calibration,
            PathBuf::from(r"E:\Tetera\calibration")
        );
    }

    #[test]
    fn m2s_tables_are_read_empty_and_refuse_what_they_dont_know() {
        let text = "[network]\n[service]\n[power]\n[extensions]\n[python]\n";
        assert_eq!(parsed(text).unwrap(), Config::default());
        for table in ["network", "service", "power", "extensions", "python"] {
            let e = parsed(&format!("[{table}]\nunheard = 1\n")).unwrap_err();
            assert!(e.message().contains("unheard"), "[{table}]: {e}");
        }
    }

    #[test]
    fn the_apps_folder_is_from_the_files_folder_or_where_the_server_runs() {
        let c = parsed("[web]\nroot = '..\\web\\dist'\n").unwrap();
        assert_eq!(c.web.root, Some(PathBuf::from(r"D:\lab\..\web\dist")));
        assert_eq!(c.web.folder(), PathBuf::from(r"D:\lab\..\web\dist"));
        let c = parsed("[web]\nroot = 'E:\\app'\n").unwrap();
        assert_eq!(c.web.folder(), PathBuf::from(r"E:\app"));
        // None named: `web\dist`, from where the server runs.
        assert_eq!(parsed("").unwrap().web.root, None);
        assert_eq!(Config::default().web.folder(), PathBuf::from(r"web\dist"));
        let e = parsed("[web]\nfolder = 'dist'\n").unwrap_err();
        assert!(e.message().contains("folder"), "{e}");
    }

    #[test]
    fn what_wont_do_is_refused_saying_why() {
        let e = parsed("[server]\nprot = 1\n").unwrap_err();
        assert!(e.message().contains("prot"), "{e}");
        let e = parsed("[devices]\ncamera = \"Sim Camera\"\n").unwrap_err();
        assert_eq!(
            e.contexts().collect::<Vec<_>>(),
            ["the configuration's camera"]
        );
        assert!(e.message().contains("isn't a device's kind"), "{e}");
        let e = parsed("[devices]\nmicroscope = \"x\"\n").unwrap_err();
        assert!(e.message().contains("microscope"), "{e}");
        let e = parsed("[log]\nfilter = \"tetera=loud\"\n").unwrap_err();
        assert!(e.message().contains("log filter"), "{e}");
        let e = parsed("[server]\nport = 70000\n").unwrap_err();
        assert!(e.message().contains("port"), "{e}");
    }

    #[test]
    fn a_file_named_is_read_and_one_that_isnt_there_is_refused() {
        let dir = std::env::temp_dir().join(format!("tetera-config-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("lab.toml");
        std::fs::write(&path, "[server]\nport = 5005\n").unwrap();
        let (c, from) = Config::find_in(Some(&path), &dir).unwrap();
        assert_eq!(
            (c.server.port, from.as_deref()),
            (5005, Some(path.as_path()))
        );
        // None named, and none in the folder: the defaults.
        let (c, from) = Config::find_in(None, &dir).unwrap();
        assert_eq!((c, from), (Config::default(), None));
        // None named, and one in the folder: it.
        std::fs::write(dir.join(FILE_NAME), "[server]\nport = 5006\n").unwrap();
        let (c, from) = Config::find_in(None, &dir).unwrap();
        assert_eq!((c.server.port, from), (5006, Some(dir.join(FILE_NAME))));
        let missing = dir.join("nowhere.toml");
        let e = Config::find_in(Some(&missing), &dir).unwrap_err();
        assert!(e.to_string().contains("nowhere.toml"), "{e}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The folder of the configurations the repository ships.
    fn configs() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("configs")
    }

    #[test]
    fn the_shipped_configurations_read() {
        let configs = configs();
        let simulated = Config::load(&configs.join("simulated.toml")).unwrap();
        assert_eq!(
            simulated.devices.named(),
            [(Role::Stage, "sim-stage"), (Role::Camera, "sim-camera")]
        );
        assert_eq!(simulated.server.port, 5000);
        // The app, as `npm run build` in `web/` makes it, wherever the server runs.
        let app = configs.join("..").join("web").join("dist");
        assert_eq!(simulated.web.folder(), app);
    }

    #[test]
    fn every_file_in_configs_reads() {
        // Each file there, whichever phase wrote it (P0.01's notes): a key that a change
        // renamed or took away is found here, not when someone starts the server with it.
        let mut read = Vec::new();
        for entry in std::fs::read_dir(configs()).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "toml") {
                Config::load(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
                read.push(path.file_name().unwrap().to_string_lossy().into_owned());
            }
        }
        // Every configuration shipped, each checkpoint's among them (P3.11's notes, Left).
        for shipped in [
            "simulated.toml",
            "lab.toml",
            "checkpoint-a.toml",
            "checkpoint-b.toml",
            "checkpoint-c.toml",
            "checkpoint-d.toml",
            "basler-emulated.toml",
            "allied-vision-simulated.toml",
            "allied-vision-alvium.toml",
            "grblhal-simulated.toml",
        ] {
            assert!(read.iter().any(|r| r == shipped), "{shipped} in {read:?}");
        }
    }

    #[test]
    fn each_device_stand_in_has_its_configuration() {
        // The configurations M2's devices are tried with on their SDKs' stand-ins (Q11, Q2).
        for (file, role, kind) in [
            ("basler-emulated.toml", Role::Camera, "pylon"),
            ("allied-vision-simulated.toml", Role::Camera, "vimba"),
            ("grblhal-simulated.toml", Role::Stage, "grbl"),
        ] {
            let config = Config::load(&configs().join(file)).unwrap();
            assert_eq!(config.devices.kind(role), Some(kind), "{file}");
        }
    }
}
