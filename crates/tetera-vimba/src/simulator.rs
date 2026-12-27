//! Vimba X's Camera Simulator TL (P0.05's spike, `vimba.rs`;
//! [docs/hardware/allied-vision.md](../../../docs/hardware/allied-vision.md)): whether VmbC
//! loaded it, and how to load it when it didn't; where it is installed; and a copy of it in a
//! folder of one's own, with cameras of one's own, such as cameras that show a test's own
//! image.
//!
//! - **On as installed.** Vimba X's installer has `VmbC.xml` load the transport layers of its
//!   `cti` folder, the simulator's among them, and its three cameras, `DEV_Cam1` to
//!   `DEV_Cam3`, are set in `VimbaCameraSimulatorTL.xml` beside it.
//! - **Vimba X's own files are never edited:** they are the machine's, and an uninstall
//!   deletes the edits. A camera of one's own comes from a [`copy`] of the transport layer
//!   and its presets in a folder of one's own, with its own settings, given to
//!   [`VimbaX::start`](crate::VimbaX::start) in place of `VmbC.xml`'s transport layers.

use crate::vimba::Transport;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use tetera_core::{Error, Result};
use tetera_genicam::{SdkError, Search};

/// The Camera Simulator TL's file, in Vimba X's `cti` folder.
pub const SIMULATOR: &str = "VimbaCameraSimulatorTL.cti";
/// The models its cameras may take, beside it.
pub const PRESETS: &str = "VimbaCameraSimulatorTLPresets.json";
/// Its settings, its cameras among them, beside it.
pub const SETTINGS: &str = "VimbaCameraSimulatorTL.xml";

/// The simulator among the transport layers `loaded`, or how to turn it on, with Vimba X
/// installed at `home`.
pub(crate) fn loaded<'a>(
    transports: &'a [Transport],
    home: &Path,
) -> Result<&'a Transport, SdkError> {
    let is_it = |t: &&Transport| t.path.to_lowercase().ends_with(&SIMULATOR.to_lowercase());
    if let Some(found) = transports.iter().find(is_it) {
        return Ok(found);
    }
    let cti = home.join("cti");
    let file = cti.join(SIMULATOR);
    let names: Vec<&str> = transports.iter().map(|t| t.name.as_str()).collect();
    let loaded = if names.is_empty() {
        "none".to_owned()
    } else {
        names.join(", ")
    };
    let how = if file.is_file() {
        format!(
            "VmbC loaded no Camera Simulator TL (it loaded {loaded}). Add {} to the CtiPaths in \
             {}, as its installer does, with a TlRule that allows the vendor AVT; or start Vimba \
             X with the simulator's own file, {}",
            cti.display(),
            home.join(r"api\bin\VmbC.xml").display(),
            file.display()
        )
    } else {
        format!(
            "there is no {} (VmbC loaded {loaded}): it comes with Vimba X, so install it again",
            file.display()
        )
    };
    Err(SdkError::NoSimulator {
        sdk: crate::load::SDK,
        how,
    })
}

/// The installed simulator's transport layer, as this process's environment finds Vimba X:
/// beside the first `VmbC.dll` [`Search::vimba`] finds, in its home's `cti` folder. Found
/// without loading VmbC. [`ErrorKind::NotFound`](tetera_core::ErrorKind::NotFound) if
/// Vimba X isn't installed, or its simulator isn't there.
pub fn installed() -> Result<PathBuf> {
    installed_from(&tetera_genicam::env)
}

/// As [`installed`], with the variables `var` gives.
pub fn installed_from(var: &impl Fn(&str) -> Option<OsString>) -> Result<PathBuf> {
    let found = Search::vimba(var).load(var, |path| Ok(path.to_path_buf()))?;
    let home = found.path.ancestors().nth(3).unwrap_or(Path::new(""));
    let file = home.join("cti").join(SIMULATOR);
    if file.is_file() {
        Ok(file)
    } else {
        Err(Error::not_found(format!(
            "Vimba X's Camera Simulator TL isn't at {}: it comes with Vimba X, so install it \
             again",
            file.display()
        )))
    }
}

/// A camera of the simulator's, as its settings define one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimulatedCamera {
    /// Its name, which VmbC's ID for it carries: `Ours` is `DEV_Ours`.
    pub name: String,
    /// The model it takes, one of the presets', such as `G1-510c`, a colour camera of
    /// 2464 × 2064; a 1024 × 768 colour camera without one.
    pub preset: Option<String>,
    /// What it shows in place of its test pattern: a 24-bit colour or 8-bit grey BMP, a
    /// folder of them, or a text file listing them. The first image's size becomes its
    /// largest.
    pub images: Option<PathBuf>,
}

impl SimulatedCamera {
    /// A camera named `name`, of the preset `preset`.
    pub fn new(name: &str, preset: Option<&str>) -> Self {
        Self {
            name: name.to_owned(),
            preset: preset.map(str::to_owned),
            images: None,
        }
    }

    /// Shows `images` in place of its test pattern.
    pub fn showing(mut self, images: impl Into<PathBuf>) -> Self {
        self.images = Some(images.into());
        self
    }

    /// VmbC's ID for it.
    pub fn id(&self) -> String {
        format!("DEV_{}", self.name)
    }

    /// Its element in the simulator's settings.
    fn element(&self) -> String {
        let preset = (self.preset.as_deref())
            .map(|p| format!(" preset=\"{}\"", escape(p)))
            .unwrap_or_default();
        let name = escape(&self.name);
        match &self.images {
            Some(images) => format!(
                "        <Camera name=\"{name}\"{preset}><CustomImagesPath>{}</CustomImagesPath></Camera>",
                escape(&images.display().to_string())
            ),
            None => format!("        <Camera name=\"{name}\"{preset}/>"),
        }
    }
}

/// `text` as XML's text and attributes take it.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// A copy of the simulator's transport layer `simulator`, and its presets, in `folder`, with
/// its own `cameras`, and `synchronize` for whether a camera one process opens is refused to
/// the others (which P0.05 found it isn't, either way). Vimba X's own files are left as they
/// are. Gives the copy's `.cti`, to start Vimba X with.
pub fn copy(
    simulator: &Path,
    folder: &Path,
    cameras: &[SimulatedCamera],
    synchronize: bool,
) -> std::io::Result<PathBuf> {
    let from = simulator.parent().unwrap_or(Path::new(""));
    std::fs::create_dir_all(folder)?;
    for file in [SIMULATOR, PRESETS] {
        std::fs::copy(from.join(file), folder.join(file))?;
    }
    let xml = std::fs::read_to_string(from.join(SETTINGS))?;
    let elements: Vec<String> = cameras.iter().map(SimulatedCamera::element).collect();
    let xml = rewrite(&xml, &elements.join("\n"), synchronize).ok_or_else(|| {
        let message = format!("{SETTINGS} has no <Cameras> or <SynchronizeOpenState>");
        std::io::Error::new(std::io::ErrorKind::InvalidData, message)
    })?;
    std::fs::write(folder.join(SETTINGS), xml)?;
    Ok(folder.join(SIMULATOR))
}

/// The simulator's settings `xml`, with its cameras replaced by `cameras` and its
/// `SynchronizeOpenState` set to `synchronize`: the last such element, as the comments
/// before it hold examples of it.
fn rewrite(xml: &str, cameras: &str, synchronize: bool) -> Option<String> {
    let replace = |xml: &str, open: &str, close: &str, with: &str| -> Option<String> {
        let start = xml.find(open)? + open.len();
        let end = start + xml[start..].find(close)?;
        Some(format!("{}{with}{}", &xml[..start], &xml[end..]))
    };
    let xml = replace(
        xml,
        "<Cameras>",
        "</Cameras>",
        &format!("\n{cameras}\n    "),
    )?;
    let state = if synchronize { "True" } else { "False" };
    let tag = "<SynchronizeOpenState>";
    let at = xml.rfind(tag)?;
    let tail = replace(&xml[at..], tag, "</SynchronizeOpenState>", state)?;
    Some(format!("{}{tail}", &xml[..at]))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of its own under the system's temporary folder, removed when dropped.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            let path = std::env::temp_dir()
                .join(format!("tetera-vimba-sim-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&path).expect("a scratch folder");
            Scratch(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn transport(name: &str, path: &str) -> Transport {
        Transport {
            id: name.into(),
            name: name.into(),
            vendor: "Allied Vision".into(),
            version: "1.0".into(),
            path: path.into(),
        }
    }

    #[test]
    fn without_its_transport_layer_the_simulator_says_how_to_turn_it_on() {
        let scratch = Scratch::new("off");
        let cti = scratch.0.join("cti");
        std::fs::create_dir_all(&cti).expect("a folder");
        std::fs::write(cti.join(SIMULATOR), "").expect("written");
        let usb = transport("AVT USB3 TL", r"C:\x\cti\VimbaUSBTL.cti");
        let off = loaded(std::slice::from_ref(&usb), &scratch.0).expect_err("off");
        let message = off.to_string();
        assert!(
            message.starts_with("Vimba X's simulated cameras are off"),
            "{message}"
        );
        assert!(message.contains("(it loaded AVT USB3 TL)"), "{message}");
        assert!(
            message.contains(&format!("Add {} to the CtiPaths", cti.display())),
            "{message}"
        );
        assert!(message.contains(r"api\bin\VmbC.xml"), "{message}");
        assert!(
            message.contains(&cti.join(SIMULATOR).display().to_string()),
            "{message}"
        );
        let on = transport(
            "AVT Camera Simulator TL",
            &cti.join(SIMULATOR).display().to_string(),
        );
        let both = [usb, on.clone()];
        assert_eq!(loaded(&both, &scratch.0), Ok(&on));
        let error = Error::from(off);
        assert_eq!(error.kind(), tetera_core::ErrorKind::NotFound);
    }

    #[test]
    fn without_its_file_the_simulator_says_to_install_vimba_x_again() {
        let scratch = Scratch::new("none");
        let off = loaded(&[], &scratch.0).expect_err("off").to_string();
        assert!(off.contains("VmbC loaded none"), "{off}");
        assert!(
            off.contains("it comes with Vimba X, so install it again"),
            "{off}"
        );
    }

    #[test]
    fn a_copy_of_the_simulators_settings_gets_its_own_cameras() {
        let xml = "<Settings>\n<!-- An example: <SynchronizeOpenState>True</SynchronizeOpenState> -->\n\
                   <Cameras>\n<Camera name=\"Cam1\"/>\n</Cameras>\n\
                   <SynchronizeOpenState>True</SynchronizeOpenState>\n</Settings>";
        let ours = SimulatedCamera::new("Ours", Some("G1-510c")).element();
        let copy = rewrite(xml, &ours, false).expect("rewritten");
        assert!(
            copy.contains("<Cameras>\n        <Camera name=\"Ours\" preset=\"G1-510c\"/>\n"),
            "{copy}"
        );
        assert!(!copy.contains("Cam1"), "{copy}");
        assert!(
            copy.contains("<SynchronizeOpenState>False</SynchronizeOpenState>\n</Settings>"),
            "{copy}"
        );
        assert!(
            copy.contains("An example: <SynchronizeOpenState>True<"),
            "{copy}"
        );
        assert_eq!(rewrite("<Settings/>", &ours, true), None);
    }

    #[test]
    fn a_camera_of_ones_own_is_written_as_the_simulator_reads_it() {
        let plain = SimulatedCamera::new("Cam9", None);
        assert_eq!(plain.element(), "        <Camera name=\"Cam9\"/>");
        assert_eq!(plain.id(), "DEV_Cam9");
        let showing = SimulatedCamera::new("A&B", Some("G1-040m")).showing(r"C:\x\ours <1>.bmp");
        assert_eq!(
            showing.element(),
            "        <Camera name=\"A&amp;B\" preset=\"G1-040m\"><CustomImagesPath>C:\\x\\ours \
             &lt;1&gt;.bmp</CustomImagesPath></Camera>"
        );
    }

    #[test]
    fn a_copy_is_made_in_its_folder_and_vimba_xs_own_files_are_left_alone() {
        let scratch = Scratch::new("copy");
        let installed = scratch.0.join("Vimba X").join("cti");
        std::fs::create_dir_all(&installed).expect("a folder");
        let settings = "<Settings><Cameras><Camera name=\"Cam1\"/></Cameras>\
                        <SynchronizeOpenState>True</SynchronizeOpenState></Settings>";
        for (file, text) in [(SIMULATOR, "a TL"), (PRESETS, "{}"), (SETTINGS, settings)] {
            std::fs::write(installed.join(file), text).expect("written");
        }
        let ours = scratch.0.join("ours");
        let cameras = [SimulatedCamera::new("Ours", Some("G1-510c")).showing(r"C:\ours.bmp")];
        let cti = copy(&installed.join(SIMULATOR), &ours, &cameras, true).expect("copied");
        assert_eq!(cti, ours.join(SIMULATOR));
        assert_eq!(std::fs::read_to_string(&cti).unwrap(), "a TL");
        assert_eq!(std::fs::read_to_string(ours.join(PRESETS)).unwrap(), "{}");
        let written = std::fs::read_to_string(ours.join(SETTINGS)).unwrap();
        assert!(!written.contains("Cam1"), "{written}");
        assert!(
            written.contains(r"<CustomImagesPath>C:\ours.bmp<"),
            "{written}"
        );
        assert_eq!(
            std::fs::read_to_string(installed.join(SETTINGS)).unwrap(),
            settings
        );
        // A settings file it can't read is said.
        std::fs::write(installed.join(SETTINGS), "<Settings/>").expect("written");
        let refused = copy(&installed.join(SIMULATOR), &ours, &cameras, true).expect_err("bad");
        assert_eq!(refused.kind(), std::io::ErrorKind::InvalidData);
    }

    #[test]
    fn the_installed_simulator_is_found_beside_vmbc_or_said_missing() {
        let scratch = Scratch::new("installed");
        let home = scratch.0.join("Vimba X");
        let var = |name: &str| (name == "VIMBA_X_HOME").then(|| home.clone().into_os_string());
        let missing = installed_from(&var).expect_err("no Vimba X");
        assert_eq!(missing.kind(), tetera_core::ErrorKind::NotFound);
        assert!(
            missing.to_string().contains("Vimba X isn't installed"),
            "{missing}"
        );
        std::fs::create_dir_all(home.join(r"api\bin")).unwrap();
        std::fs::write(home.join(r"api\bin\VmbC.dll"), "").unwrap();
        let no_simulator = installed_from(&var).expect_err("no simulator");
        assert!(
            no_simulator
                .to_string()
                .contains("Camera Simulator TL isn't at"),
            "{no_simulator}"
        );
        std::fs::create_dir_all(home.join("cti")).unwrap();
        std::fs::write(home.join("cti").join(SIMULATOR), "").unwrap();
        assert_eq!(
            installed_from(&var).unwrap(),
            home.join("cti").join(SIMULATOR)
        );
    }
}
