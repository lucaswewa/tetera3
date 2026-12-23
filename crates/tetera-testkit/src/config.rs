//! The configuration a server is started with: `tetera.toml` in its folder, its paths from
//! there (ADR-0015).

use std::fmt::Write as _;
use std::path::PathBuf;

/// The data root's folder, from the configuration's.
pub(crate) const DATA: &str = "data";

/// The app's folder, unless the test names one: one that isn't there, so that the server
/// serves the API alone, whatever has been built.
pub(crate) const NO_APP: &str = "no-app";

/// What a server is configured with.
#[derive(Debug, Clone)]
pub(crate) struct Configuration {
    /// The device provider that fills each role, by its kind, as `sim-stage`.
    pub(crate) stage: Option<String>,
    pub(crate) objective: Option<String>,
    pub(crate) illumination: Option<String>,
    pub(crate) camera: Option<String>,
    /// Which records are logged, as `RUST_LOG` says it.
    pub(crate) log_filter: String,
    /// Whether they go to `logs\tetera-server.log` in the data root too.
    pub(crate) log_file: bool,
    /// The built app's folder, if it is to be served.
    pub(crate) app: Option<PathBuf>,
}

impl Default for Configuration {
    fn default() -> Self {
        Self {
            stage: None,
            objective: None,
            illumination: None,
            camera: None,
            log_filter: "info".to_owned(),
            log_file: true,
            app: None,
        }
    }
}

impl Configuration {
    /// The configuration as TOML: a port the system picks, and the data root beside it.
    pub(crate) fn to_toml(&self) -> String {
        let mut toml = String::from("# Written by tetera-testkit, for one test.\n");
        toml.push_str("\n[server]\nport = 0\n");
        let _ = write!(toml, "\n[data]\nroot = {}\n", string(DATA));
        let _ = write!(
            toml,
            "\n[log]\nfilter = {}\nfile = {}\n",
            string(&self.log_filter),
            self.log_file
        );
        toml.push_str("\n[devices]\n");
        let roles = [
            ("stage", &self.stage),
            ("objective", &self.objective),
            ("illumination", &self.illumination),
            ("camera", &self.camera),
        ];
        for (role, kind) in roles {
            if let Some(kind) = kind {
                let _ = writeln!(toml, "{role} = {}", string(kind));
            }
        }
        let app =
            (self.app.as_ref()).map_or_else(|| NO_APP.to_owned(), |a| a.display().to_string());
        let _ = write!(toml, "\n[web]\nroot = {}\n", string(&app));
        toml
    }
}

/// `text` as a TOML basic string, quoted and escaped.
fn string(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{:04X}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_name_no_device_and_no_app() {
        let toml = Configuration::default().to_toml();
        assert!(toml.contains("[server]\nport = 0\n"), "{toml}");
        assert!(toml.contains("[data]\nroot = \"data\"\n"), "{toml}");
        assert!(
            toml.contains("[log]\nfilter = \"info\"\nfile = true\n"),
            "{toml}"
        );
        assert!(
            toml.contains("[devices]\n\n[web]\nroot = \"no-app\"\n"),
            "{toml}"
        );
    }

    #[test]
    fn devices_and_paths_are_written_as_toml_reads_them() {
        let configuration = Configuration {
            stage: Some("sim-stage".into()),
            camera: Some("sim-camera".into()),
            app: Some(PathBuf::from(r#"D:\repos\tetera3\web\dist "x""#)),
            ..Configuration::default()
        };
        let toml = configuration.to_toml();
        assert!(
            toml.contains("stage = \"sim-stage\"\ncamera = \"sim-camera\"\n"),
            "{toml}"
        );
        assert!(
            toml.contains(r#"root = "D:\\repos\\tetera3\\web\\dist \"x\"""#),
            "{toml}"
        );
        assert_eq!(string("a\u{1}\tb"), "\"a\\u0001\\tb\"");
    }
}
