//! `tetera-kit`: makes, packs and checks extensions of Tetera3 (P2.13). Run it in the
//! workspace as `cargo run -p tetera-kit -- <command>`; `--help` says how, and
//! `docs/extensions/README.md` when.

use clap::{Parser, Subcommand};
use std::path::PathBuf;
use std::process::ExitCode;
use tetera_ext_api::version;
use tetera_ext_host::Code;
use tetera_kit::{Checked, Packed, Template, Tools, check, create, pack};

/// Makes, packs and checks extensions of Tetera3.
#[derive(Parser)]
#[command(name = "tetera-kit", version)]
struct Cli {
    #[command(subcommand)]
    task: Task,
}

#[derive(Subcommand)]
enum Task {
    /// Makes a new extension from a template
    New {
        /// What it is made from: a Rust library with a node and a workflow, or a Python
        /// module with a node, or with a workflow
        template: Template,
        /// Its ID, such as `org.example.mine`
        id: String,
        /// The group folder of the workspace's `extensions` to make its folder in, such as
        /// `extensions/mine`
        #[arg(long, default_value = ".")]
        into: PathBuf,
    },
    /// Builds each extension in Rust, and packs each into a `.tetx`, read back as the server
    /// reads one
    Pack {
        /// Their folders
        #[arg(required = true)]
        folders: Vec<PathBuf>,
        /// The folder to write the packages to: by default, each extension's own `dist`
        #[arg(long)]
        into: Option<PathBuf>,
        /// A Rust extension's library built already, packed in place of building one: for
        /// one extension
        #[arg(long)]
        library: Option<PathBuf>,
    },
    /// Reads packages as the server reads one it is given, and says what each holds
    Check {
        /// The packages, `.tetx` files
        #[arg(required = true)]
        packages: Vec<PathBuf>,
    },
}

fn main() -> ExitCode {
    match run(Cli::parse().task) {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("{why}");
            ExitCode::FAILURE
        }
    }
}

fn run(task: Task) -> Result<(), String> {
    match task {
        Task::New { template, id, into } => {
            let folder = create(template, &id, &into)?;
            let crate_name = folder.file_name().unwrap_or_default().to_string_lossy();
            println!("Made {id} in {}", folder.display());
            match template.is_rust() {
                true => println!("Test it:  cargo test -p {crate_name}"),
                false => println!("Test it there:  uv run pytest"),
            }
            let pack = "cargo run -p tetera-kit -- pack";
            println!("Pack it:  {pack} {}", folder.display());
        }
        Task::Pack {
            folders,
            into,
            library,
        } => {
            if library.is_some() && folders.len() > 1 {
                return Err("`--library` is one extension's library: pack one at a time".into());
            }
            let tools = Tools {
                library,
                ..Tools::default()
            };
            for folder in folders {
                let packed = pack(&folder, into.as_deref(), &tools)
                    .map_err(|why| format!("{}: {why}", folder.display()))?;
                show_packed(&packed);
            }
        }
        Task::Check { packages } => {
            for package in packages {
                let checked =
                    check(&package).map_err(|why| format!("{}: {why}", package.display()))?;
                show_checked(&checked);
            }
        }
    }
    Ok(())
}

fn show_packed(packed: &Packed) {
    println!("Packed {} {}:", packed.id, packed.version);
    for (name, bytes) in &packed.files {
        println!("  {name}: {bytes} bytes");
    }
    println!("  SHA-256 {}", packed.sha256);
    println!("  {}: {} bytes", packed.path.display(), packed.bytes);
}

fn show_checked(checked: &Checked) {
    let extension = &checked.manifest.extension;
    println!(
        "{}: {} {}, \"{}\" by {}, {}",
        checked.path.display(),
        extension.id,
        extension.version,
        extension.name,
        extension.publisher,
        extension.license
    );
    match &checked.manifest.code {
        Code::Rust { library } => println!("  A Rust library: {library}"),
        Code::Python {
            entry,
            requires_python,
        } => println!("  A Python module: {entry}, on Python {requires_python}"),
    }
    let range = &extension.extension_api;
    println!(
        "  For the extension API {range}: this Tetera offers {}",
        version::API
    );
    let provides = &extension.provides;
    for (what, ids) in [
        ("Devices", &provides.devices),
        ("Nodes", &provides.nodes),
        ("Workflows", &provides.workflows),
        ("Panels", &provides.panels),
        ("Card types", &provides.card_types),
    ] {
        if !ids.is_empty() {
            println!("  {what}: {}", ids.join(", "));
        }
    }
    let permissions: Vec<&str> = (extension.permissions.iter())
        .map(|permission| permission.name())
        .collect();
    match permissions.is_empty() {
        true => println!("  Permissions: none"),
        false => println!("  Permissions: {}", permissions.join(", ")),
    }
    for (name, bytes) in &checked.files {
        println!("  {name}: {bytes} bytes");
    }
    println!("  SHA-256 {}", checked.sha256);
    println!("  The server would install it, and load it at its next start");
}
