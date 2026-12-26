//! A new extension, from a template.
//!
//! **Where:** in a group folder of a Tetera workspace's `extensions`, `extensions\<group>`.
//! The workspace builds a Rust extension, a member as `extensions/*/ext-*`, with its own
//! libraries, `tetera-ext-api` and `tetera-ext-sdk`, and its lints; a Python extension's
//! tests find the SDK, `python\tetera_ext`, three folders up. Its folder is named after the
//! ID's last label: `ext-<name>` for Rust, `py-<name>` for Python, as the layer check wants.
//!
//! **What:** each template is a sample's (`extensions/samples`), as this makes it:
//!
//! - [`Template::Rust`], `ext-hello`'s: a library with a node that multiplies an image's
//!   samples by a gain and may run in the live view, and a workflow that takes frames along
//!   x into a dataset, each setting's unit in its panel.
//! - [`Template::Python`], `py-threshold`'s: a module with a node for the live view, which
//!   keeps the samples above a level.
//! - [`Template::PythonWorkflow`], `py-spiral-scan`'s: a module with a workflow, which takes
//!   frames along a spiral into a dataset.
//!
//! **Its names** come from the ID's labels: with `org.example.my-scan`, the node is
//! `example.my_scan`, the workflow `example_my_scan`, the Python module `ext_my_scan`, the
//! extension's name "My scan" and its publisher "Example". The manifest is checked as the
//! server checks one before anything is written, so an ID that can't be an extension's, or a
//! name the server would refuse, makes nothing.
//!
//! It needs no network: a Python extension's lock pins what the SDK's pins, NumPy and pytest,
//! which uv's cache holds once the SDK's tests have run.

use crate::at;
use std::fs;
use std::path::{Path, PathBuf};
use tetera_ext_host::Manifest;

/// What a new extension is made from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Template {
    /// A Rust library: a node that may run in the live view, and a workflow.
    Rust,
    /// A Python module with a node that may run in the live view.
    Python,
    /// A Python module with a workflow.
    PythonWorkflow,
}

/// A template's files: each one's path in the extension's folder, and its text. The names in
/// braces are filled in, the paths' too.
type Files = &'static [(&'static str, &'static str)];

/// The Rust library's.
const RUST: Files = &[
    (
        "manifest.toml",
        include_str!("../templates/rust/manifest.toml"),
    ),
    (
        "Cargo.toml",
        include_str!("../templates/rust/Cargo.toml.in"),
    ),
    ("README.md", include_str!("../templates/rust/README.md")),
    ("src/lib.rs", include_str!("../templates/rust/src/lib.rs")),
    (
        "src/tests.rs",
        include_str!("../templates/rust/src/tests.rs"),
    ),
    (".gitignore", "/dist\n"),
];

/// The Python node's.
const PYTHON: Files = &[
    (
        "manifest.toml",
        include_str!("../templates/python/manifest.toml"),
    ),
    ("pyproject.toml", PYPROJECT),
    ("uv.lock", LOCK),
    ("README.md", include_str!("../templates/python/README.md")),
    ("{module}.py", include_str!("../templates/python/node.py")),
    (
        "tests/test_{module}.py",
        include_str!("../templates/python/test_node.py"),
    ),
    (".gitignore", GITIGNORE),
];

/// The Python workflow's.
const PYTHON_WORKFLOW: Files = &[
    (
        "manifest.toml",
        include_str!("../templates/python-workflow/manifest.toml"),
    ),
    ("pyproject.toml", PYPROJECT),
    ("uv.lock", LOCK),
    (
        "README.md",
        include_str!("../templates/python-workflow/README.md"),
    ),
    (
        "{module}.py",
        include_str!("../templates/python-workflow/workflow.py"),
    ),
    (
        "tests/test_{module}.py",
        include_str!("../templates/python-workflow/test_workflow.py"),
    ),
    (".gitignore", GITIGNORE),
];

/// A Python extension's `pyproject.toml`: its libraries, and how its tests run.
const PYPROJECT: &str = include_str!("../templates/python/pyproject.toml.in");

/// A Python extension's lock: what the SDK's pins, NumPy, and pytest for the tests.
pub(crate) const LOCK: &str = include_str!("../templates/python/uv.lock.in");

/// What a Python extension's folder holds that git leaves out: what uv and pytest make in it,
/// and the packages.
const GITIGNORE: &str = "/.venv\n/.pytest_cache\n/dist\n__pycache__\n";

/// Every name a template has in braces.
pub const PLACEHOLDERS: [&str; 9] = [
    "{api}",
    "{id}",
    "{group}",
    "{folder}",
    "{module}",
    "{node}",
    "{workflow}",
    "{name}",
    "{publisher}",
];

impl Template {
    /// Its files.
    fn files(self) -> Files {
        match self {
            Template::Rust => RUST,
            Template::Python => PYTHON,
            Template::PythonWorkflow => PYTHON_WORKFLOW,
        }
    }

    /// Its name, as the command line takes it: `rust`, `python` or `python-workflow`.
    pub fn name(self) -> &'static str {
        match self {
            Template::Rust => "rust",
            Template::Python => "python",
            Template::PythonWorkflow => "python-workflow",
        }
    }

    /// Whether it is in Rust.
    pub fn is_rust(self) -> bool {
        self == Template::Rust
    }

    /// The prefix of an extension's folder made from it: `ext-` for a crate, `py-` for a
    /// Python package.
    fn prefix(self) -> &'static str {
        match self {
            Template::Rust => "ext-",
            Template::Python | Template::PythonWorkflow => "py-",
        }
    }
}

/// The names a template fills in for an extension.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Names {
    /// The range of the extension API it asks for: this one's, and every later one of the
    /// same major version.
    pub api: String,
    /// Its ID, as `org.example.my-scan`.
    pub id: String,
    /// The group folder of the workspace's `extensions` it is in, by name: `mine`.
    pub group: String,
    /// Its folder, the crate's or the Python project's name: `ext-my-scan` or `py-my-scan`.
    pub folder: String,
    /// Its Python module, or its library's file without `.dll`: `ext_my_scan`.
    pub module: String,
    /// Its node's ID: `example.my_scan`.
    pub node: String,
    /// Its workflow's ID: `example_my_scan`.
    pub workflow: String,
    /// Its name, for people: "My scan".
    pub name: String,
    /// Its publisher: "Example".
    pub publisher: String,
}

impl Names {
    /// The names for extension `id` made from `template` in the group folder `group`. An ID
    /// that isn't one gives names that the manifest's check then refuses.
    pub fn of(template: Template, id: &str, group: &str) -> Self {
        let labels: Vec<&str> = id.split('.').collect();
        let last = labels.last().copied().unwrap_or_default();
        let before = match labels.len() {
            0 | 1 => "",
            n => labels[n - 2],
        };
        // Reverse DNS: the organisation is the second label, unless there are two alone.
        let organisation = labels.get(usize::from(labels.len() > 2)).copied();
        let word = last.replace('-', "_");
        let provider = before.replace('-', "_");
        Self {
            api: tetera_ext_api::version::compatible().to_string(),
            id: id.to_owned(),
            group: group.to_owned(),
            folder: format!("{}{last}", template.prefix()),
            module: format!("ext_{word}"),
            node: format!("{provider}.{word}"),
            workflow: format!("{provider}_{word}"),
            name: title(last),
            publisher: title(organisation.unwrap_or_default()),
        }
    }

    /// `text`, each name in braces filled in.
    pub fn fill(&self, text: &str) -> String {
        let names = [
            ("{api}", &self.api),
            ("{id}", &self.id),
            ("{group}", &self.group),
            ("{folder}", &self.folder),
            ("{module}", &self.module),
            ("{node}", &self.node),
            ("{workflow}", &self.workflow),
            ("{name}", &self.name),
            ("{publisher}", &self.publisher),
        ];
        let each = |text: String, (name, value): &(&str, &String)| text.replace(name, value);
        names.iter().fold(text.to_owned(), each)
    }
}

/// Makes extension `id` from `template` in a new folder of `into`, which is a group folder of
/// a Tetera workspace's `extensions`, made if it isn't there: the new folder.
///
/// Refused, with nothing written: an `into` that is anywhere else; an ID that the server
/// would refuse, or that gives a name it would refuse; and a folder that is there. A file
/// that can't be written takes the new folder with it.
pub fn create(template: Template, id: &str, into: &Path) -> Result<PathBuf, String> {
    workspace_of(into)?;
    let full = std::path::absolute(into).map_err(|e| at("finding", into, e))?;
    let group = full.file_name().unwrap_or_default().to_string_lossy();
    let names = Names::of(template, id, &group);
    let files: Vec<(String, String)> = (template.files().iter())
        .map(|&(path, text)| (names.fill(path), names.fill(text)))
        .collect();
    // The server's own check of a manifest: the ID, and what it provides by name.
    let manifest = &files[0].1;
    Manifest::parse(manifest).map_err(|why| format!("`{id}` won't do: {}", why.reason))?;

    let folder = into.join(&names.folder);
    fs::create_dir_all(into).map_err(|e| at("making the folder", into, e))?;
    fs::create_dir(&folder).map_err(|e| at("making the folder", &folder, e))?;
    for (path, text) in &files {
        let path = folder.join(path);
        let made = match path.parent() {
            Some(parent) => fs::create_dir_all(parent),
            None => Ok(()),
        };
        if let Err(e) = made.and_then(|()| fs::write(&path, text)) {
            let _ = fs::remove_dir_all(&folder);
            return Err(at("writing", &path, e));
        }
    }
    Ok(folder)
}

/// The root of the Tetera workspace whose `extensions` holds the group folder `into`, which
/// need not be there yet. Refused, saying where a new extension goes, if `into` is anywhere
/// else.
pub fn workspace_of(into: &Path) -> Result<PathBuf, String> {
    let full = std::path::absolute(into).map_err(|e| at("finding", into, e))?;
    let extensions = (full.parent()).filter(|parent| {
        (parent.file_name()).is_some_and(|name| name.eq_ignore_ascii_case("extensions"))
    });
    match extensions.and_then(Path::parent) {
        Some(root) if is_workspace(root) => Ok(root.to_owned()),
        _ => Err(format!(
            "{} isn't a group folder of a Tetera workspace's extensions: a new extension is \
             made in `extensions\\<group>` of a checkout of Tetera, whose workspace builds it \
             and whose SDK its tests use, such as `--into extensions\\mine`",
            full.display()
        )),
    }
}

/// Whether `root` holds a Cargo workspace: a `Cargo.toml` with a `[workspace]` table.
fn is_workspace(root: &Path) -> bool {
    let text = fs::read_to_string(root.join("Cargo.toml")).unwrap_or_default();
    (text.parse::<toml::Table>()).is_ok_and(|table| table.contains_key("workspace"))
}

/// `label` as a title: `spiral-scan` is `Spiral scan`.
fn title(label: &str) -> String {
    let words = label.replace('-', " ");
    let mut chars = words.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => words,
    }
}
