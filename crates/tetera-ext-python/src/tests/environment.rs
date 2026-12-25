//! Environments, made by a uv of the test's own, a batch file: once for each project and
//! lock, with uv's arguments as they must be, again over what a maker left, stopped on the
//! clock, and found where the settings, the variable, the path or uv's installer say.

use super::Scratch;
use crate::Settings;
use crate::environment::{self, Environment, RECORD, SYNC};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;
use tetera_core::{Clock, ErrorKind, ManualClock};

/// The fake uv: it writes its arguments to `args.txt` beside itself, fails if `fail` is
/// there, waits for an hour if `hang` is, and else makes an environment as uv lays one out,
/// with the Python in `home` beside it.
const UV: &str = "@echo off\r
echo %*>> \"%~dp0args.txt\"\r
if exist \"%~dp0fail\" (\r
  1>&2 echo resolving the lock\r
  1>&2 echo the cache has no numpy, and the network is off\r
  exit /b 2\r
)\r
if exist \"%~dp0hang\" (\r
  powershell -NoProfile -NonInteractive -Command \"Start-Sleep -Seconds 3600\"\r
  exit /b 0\r
)\r
mkdir \"%UV_PROJECT_ENVIRONMENT%\\Scripts\"\r
echo home = %~dp0home> \"%UV_PROJECT_ENVIRONMENT%\\pyvenv.cfg\"\r
type nul > \"%UV_PROJECT_ENVIRONMENT%\\Scripts\\python.exe\"\r
echo made\r
exit /b 0\r
";

/// A test's machine: a package, the fake uv, and the environments' folder.
struct Machine {
    scratch: Scratch,
}

impl Machine {
    fn new() -> Self {
        let scratch = Scratch::new();
        let machine = Self { scratch };
        fs::create_dir_all(machine.package()).unwrap();
        fs::write(
            machine.package().join("pyproject.toml"),
            "[project]\nname = \"x\"\n",
        )
        .unwrap();
        fs::write(machine.package().join("uv.lock"), "version = 1\n").unwrap();
        fs::create_dir_all(machine.tools().join("home")).unwrap();
        fs::write(machine.tools().join("home").join("python.exe"), "").unwrap();
        fs::write(machine.uv(), UV).unwrap();
        machine
    }

    fn package(&self) -> PathBuf {
        self.scratch.0.join("package")
    }

    fn tools(&self) -> PathBuf {
        self.scratch.0.join("tools")
    }

    fn uv(&self) -> PathBuf {
        self.tools().join("uv.cmd")
    }

    fn environments(&self) -> PathBuf {
        self.scratch.0.join("python")
    }

    /// The settings with this uv, and `offline`.
    fn settings(&self, offline: bool) -> Settings {
        Settings {
            uv: Some(self.uv()),
            offline,
            ..Settings::default()
        }
    }

    /// What uv was run with, a line each time.
    fn runs(&self) -> Vec<String> {
        let text = fs::read_to_string(self.tools().join("args.txt")).unwrap_or_default();
        text.lines().map(str::to_owned).collect()
    }

    /// Makes uv fail, or wait, if `what` is `fail` or `hang`, while `on`.
    fn make(&self, what: &str, on: bool) {
        let marker = self.tools().join(what);
        if on {
            fs::write(marker, "").unwrap();
        } else {
            fs::remove_file(marker).unwrap();
        }
    }

    /// The environment of the extension `id`, prepared with `settings` on `clock`.
    fn prepared(
        &self,
        settings: &Settings,
        clock: &Arc<ManualClock>,
        id: &str,
    ) -> tetera_core::Result<Environment> {
        let clock: Arc<dyn Clock> = clock.clone();
        environment::prepared(settings, &self.environments(), &clock, id, &self.package())
    }
}

/// uv's arguments as the batch file sees them, with `--offline` last if `offline`.
fn arguments(offline: bool) -> String {
    let mut args = SYNC.join(" ");
    if offline {
        args.push_str(" --offline");
    }
    args
}

#[test]
fn an_environment_is_made_once_with_uvs_arguments_and_then_used_as_it_is() {
    let machine = Machine::new();
    let clock = Arc::new(ManualClock::default());
    let settings = machine.settings(false);
    let made = machine
        .prepared(&settings, &clock, "org.example.blur")
        .unwrap();
    let project = fs::read(machine.package().join("pyproject.toml")).unwrap();
    let lock = fs::read(machine.package().join("uv.lock")).unwrap();
    let folder = (machine.environments().join("org.example.blur"))
        .join(environment::digest(&project, &lock));
    assert_eq!(
        made,
        Environment {
            folder: folder.clone(),
            python: machine.tools().join("home").join("python.exe"),
            launcher: folder.join("Scripts").join("python.exe"),
        }
    );
    let record: serde_json::Value =
        serde_json::from_slice(&fs::read(folder.join(RECORD)).unwrap()).unwrap();
    assert_eq!(record["python"], made.python.display().to_string());
    assert_eq!(record["lock"].as_str().map(str::len), Some(64));
    assert_eq!(machine.runs(), [arguments(false)]);
    // Used as it is from then on: uv isn't asked again, nor needed.
    let gone = Settings {
        uv: Some(machine.tools().join("gone.cmd")),
        ..settings
    };
    assert_eq!(
        machine.prepared(&gone, &clock, "org.example.blur").unwrap(),
        made
    );
    assert_eq!(machine.runs().len(), 1);
    // Offline, as the settings say, for another extension.
    let offline = machine.settings(true);
    let other = machine
        .prepared(&offline, &clock, "org.example.zoom")
        .unwrap();
    assert_ne!(other.folder, made.folder);
    assert_eq!(machine.runs(), [arguments(false), arguments(true)]);
}

#[test]
fn a_package_whose_project_or_lock_changes_has_an_environment_of_its_own() {
    let machine = Machine::new();
    let clock = Arc::new(ManualClock::default());
    let settings = machine.settings(false);
    let first = machine
        .prepared(&settings, &clock, "org.example.blur")
        .unwrap();
    fs::write(
        machine.package().join("uv.lock"),
        "version = 1\nrevision = 3\n",
    )
    .unwrap();
    let second = machine
        .prepared(&settings, &clock, "org.example.blur")
        .unwrap();
    fs::write(
        machine.package().join("pyproject.toml"),
        "[project]\nname = \"y\"\n",
    )
    .unwrap();
    let third = machine
        .prepared(&settings, &clock, "org.example.blur")
        .unwrap();
    assert_ne!(first.folder, second.folder);
    assert_ne!(second.folder, third.folder);
    assert!(
        first.folder.is_dir(),
        "an environment made is never changed"
    );
    assert_eq!(machine.runs().len(), 3);
    // The digest is of both, apart: what one holds can't stand for the other's.
    assert_ne!(
        environment::digest(b"ab", b"c"),
        environment::digest(b"a", b"bc")
    );
}

#[test]
fn uv_that_fails_says_why_and_an_environment_it_left_unfinished_is_made_again() {
    let machine = Machine::new();
    let clock = Arc::new(ManualClock::default());
    let settings = machine.settings(true);
    machine.make("fail", true);
    let e = machine
        .prepared(&settings, &clock, "org.example.blur")
        .unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Internal);
    assert_eq!(
        e.message(),
        format!(
            "uv couldn't make it from {}, and ended with exit code 2. uv said:\nresolving the \
             lock\nthe cache has no numpy, and the network is off",
            machine.package().display()
        )
    );
    // What a maker left, unfinished, with no record: made again, from nothing.
    let made = machine.environments().join("org.example.blur");
    let folder = fs::read_dir(&made)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.is_dir());
    let folder = folder.unwrap_or_else(|| {
        let project = fs::read(machine.package().join("pyproject.toml")).unwrap();
        let lock = fs::read(machine.package().join("uv.lock")).unwrap();
        made.join(environment::digest(&project, &lock))
    });
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("left.txt"), "half made").unwrap();
    machine.make("fail", false);
    let environment = machine
        .prepared(&settings, &clock, "org.example.blur")
        .unwrap();
    assert_eq!(environment.folder, folder);
    assert!(!folder.join("left.txt").exists());
    assert!(folder.join(RECORD).is_file());
    // One whose record has gone is made again too, over what is there.
    fs::remove_file(folder.join(RECORD)).unwrap();
    assert_eq!(
        machine
            .prepared(&settings, &clock, "org.example.blur")
            .unwrap(),
        environment
    );
    assert_eq!(machine.runs().len(), 3);
}

#[test]
fn uv_that_takes_longer_than_the_settings_allow_is_stopped_on_the_defaults() {
    let machine = Arc::new(Machine::new());
    let clock = Arc::new(ManualClock::default());
    machine.make("hang", true);
    let net = Duration::from_secs(120);
    let (tell, made) = mpsc::channel();
    {
        let (machine, clock) = (machine.clone(), clock.clone());
        thread::spawn(move || {
            let settings = machine.settings(false);
            tell.send(machine.prepared(&settings, &clock, "org.example.blur"))
        });
    }
    assert!(clock.wait_for_waiters(1, net));
    clock.advance(Settings::default().environment - Duration::from_millis(1));
    assert!(matches!(made.try_recv(), Err(mpsc::TryRecvError::Empty)));
    clock.advance(Duration::from_millis(1));
    // uv ended, its log closes, and the making ends: or the test fails rather than hangs.
    let e = made
        .recv_timeout(net)
        .expect("the making ends")
        .unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Timeout);
    assert_eq!(
        e.message(),
        "making it took longer than 600 s, and uv was stopped"
    );
    // And made, once it takes no longer.
    machine.make("hang", false);
    let settings = machine.settings(false);
    assert!(
        machine
            .prepared(&settings, &clock, "org.example.blur")
            .is_ok()
    );
}

#[test]
fn makers_at_once_make_an_environment_once() {
    let machine = Arc::new(Machine::new());
    let clock = Arc::new(ManualClock::default());
    let makers: Vec<_> = (0..4)
        .map(|_| {
            let (machine, clock) = (machine.clone(), clock.clone());
            thread::spawn(move || {
                let settings = machine.settings(false);
                machine
                    .prepared(&settings, &clock, "org.example.blur")
                    .unwrap()
            })
        })
        .collect();
    let made: Vec<_> = makers.into_iter().map(|m| m.join().unwrap()).collect();
    assert!(made.windows(2).all(|pair| pair[0] == pair[1]));
    assert_eq!(machine.runs().len(), 1);
}

#[test]
fn a_package_without_its_project_or_lock_has_no_environment() {
    let machine = Machine::new();
    let clock = Arc::new(ManualClock::default());
    fs::remove_file(machine.package().join("uv.lock")).unwrap();
    let e = machine
        .prepared(&machine.settings(false), &clock, "org.example.blur")
        .unwrap_err();
    assert_eq!(e.kind(), ErrorKind::NotFound);
    let lock = machine.package().join("uv.lock");
    assert!(
        e.message()
            .starts_with(&format!("{} can't be read: ", lock.display())),
        "{e}"
    );
    assert!(machine.runs().is_empty());
}

#[test]
fn an_environment_is_its_configurations_python_and_its_launcher_if_both_are_there() {
    let machine = Machine::new();
    let folder = machine.scratch.0.join("env");
    let e = Environment::of(&folder).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::NotFound);
    fs::create_dir_all(folder.join("Scripts")).unwrap();
    fs::write(folder.join("pyvenv.cfg"), "version = 3.13.17\r\n").unwrap();
    let e = Environment::of(&folder).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Internal);
    assert!(e.message().ends_with("pyvenv.cfg names no `home`"), "{e}");
    let home = machine.tools().join("home");
    let config = format!("home = {}\r\nversion = 3.13.17\r\n", home.display());
    fs::write(folder.join("pyvenv.cfg"), config).unwrap();
    let e = Environment::of(&folder).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::NotFound);
    let launcher = folder.join("Scripts").join("python.exe");
    assert_eq!(
        e.message(),
        format!(
            "{} isn't there, which the environment in {} runs",
            launcher.display(),
            folder.display()
        )
    );
    fs::write(&launcher, "").unwrap();
    assert_eq!(
        Environment::of(&folder).unwrap(),
        Environment {
            folder: folder.clone(),
            python: home.join("python.exe"),
            launcher,
        }
    );
}

/// uv as `environment::uv` finds it with the setting `given`, the variable `named`, a path of
/// `C:\first` and `C:\second`, and a home of `C:\Users\someone`, where `there` are files.
fn found(given: Option<&str>, named: Option<&str>, there: &[&str]) -> tetera_core::Result<PathBuf> {
    let path = std::env::join_paths([r"C:\first", r"C:\second"]).unwrap();
    let home = OsString::from(r"C:\Users\someone");
    let is_file = |p: &Path| there.iter().any(|t| Path::new(t) == p);
    environment::uv(
        given.map(Path::new),
        named.map(OsString::from),
        Some(path),
        Some(home),
        &is_file,
    )
}

#[test]
fn uv_is_the_settings_then_the_variables_then_on_the_path_then_where_its_installer_puts_it() {
    let (given, named) = (r"C:\given\uv.exe", r"C:\named\uv.exe");
    let (second, installed) = (r"C:\second\uv.exe", r"C:\Users\someone\.local\bin\uv.exe");
    let all = [given, named, second, installed];
    assert_eq!(
        found(Some(given), Some(named), &all).unwrap(),
        Path::new(given)
    );
    assert_eq!(found(None, Some(named), &all).unwrap(), Path::new(named));
    assert_eq!(found(None, None, &all).unwrap(), Path::new(second));
    assert_eq!(found(None, Some(""), &all).unwrap(), Path::new(second));
    assert_eq!(
        found(None, None, &[installed]).unwrap(),
        Path::new(installed)
    );
    // One named where it isn't is never looked for elsewhere.
    let e = found(Some(given), None, &[second]).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::NotFound);
    assert_eq!(
        e.message(),
        r"`[python] uv` names C:\given\uv.exe, which isn't a file"
    );
    let e = found(None, Some(named), &[second]).unwrap_err();
    assert_eq!(
        e.message(),
        r"TETERA_UV names C:\named\uv.exe, which isn't a file"
    );
    let e = found(None, None, &[]).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::NotFound);
    assert_eq!(
        e.message(),
        "uv isn't on this machine: install it (https://docs.astral.sh/uv/), or name it in \
         `[python] uv` or TETERA_UV"
    );
    let e = environment::uv(None, None, None, None, &|_| true).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::NotFound);
}
