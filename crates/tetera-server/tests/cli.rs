//! The binary, run as a user runs it: what it prints and the code it exits with. Nothing
//! here serves, so each run ends by itself; one that doesn't within its limit is killed,
//! and fails. Each run is on the CPU alone, unless the test run asks for the GPU.

mod common;

use common::{FORCE_CPU, Run, Scratch};
use serde_json::Value;
use std::ffi::OsStr;

/// The configuration of the simulated instrument, as shipped.
const SIMULATED: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../configs/simulated.toml");

#[test]
fn a_configuration_that_wont_do_is_exit_code_2_and_says_why() {
    let (status, _, said) = Run::start(&["--config", r"D:\nowhere\tetera.toml"]).finish();
    assert_eq!(status.code(), Some(2), "{said}");
    assert!(said.contains(r"D:\nowhere\tetera.toml"), "{said}");
    let scratch = Scratch::new("cli-bad");
    let bad = scratch.config("[server]\nprot = 1\n");
    let (status, _, said) = Run::start(&["--config", bad.to_str().unwrap()]).finish();
    assert_eq!(status.code(), Some(2), "{said}");
    assert!(said.contains("prot"), "{said}");
    let (status, _, _) = Run::start(&["--port", "port"]).finish();
    assert_eq!(status.code(), Some(2), "clap's own refusal");
}

#[test]
fn version_and_help_answer() {
    let (status, out, _) = Run::start(&["--version"]).finish();
    assert!(status.success());
    let out = String::from_utf8_lossy(&out);
    assert!(out.contains(env!("CARGO_PKG_VERSION")), "{out}");
    let (_, out, _) = Run::start(&["--help"]).finish();
    let out = String::from_utf8_lossy(&out);
    for option in ["--config", "--port", "--emit-api"] {
        assert!(out.contains(option), "{option}: {out}");
    }
}

#[test]
fn each_run_is_on_the_cpu_alone_unless_the_gpu_is_asked_for() {
    let command = Run::server(&["--version"]);
    let forced =
        (command.get_envs()).find_map(|(name, value)| (name == FORCE_CPU).then_some(value));
    let asked = common::on(std::env::var("TETERA_CUDA").ok().as_deref());
    let expected = (!asked).then(|| Some(OsStr::new("1")));
    assert_eq!(forced, expected, "TETERA_CUDA asks for the GPU: {asked}");
}

#[test]
fn a_switch_is_on_as_p1_03_reads_one() {
    for value in ["1", "true", "TRUE", " yes ", "On"] {
        assert!(common::on(Some(value)), "{value:?}");
    }
    for value in [
        None,
        Some(""),
        Some("0"),
        Some("false"),
        Some("off"),
        Some("2"),
    ] {
        assert!(!common::on(value), "{value:?}");
    }
}

#[test]
fn emit_api_writes_the_document_without_serving_and_the_same_each_time() {
    let run = Run::start(&["--config", SIMULATED, "--emit-api", "-"]);
    let pid = run.id();
    let (status, out, said) = run.finish();
    assert!(status.success(), "{said}");
    let document: Value = serde_json::from_slice(&out).expect("JSON");
    assert_eq!(document["openapi"], "3.1.0");
    assert_eq!(document["info"]["title"], "Tetera");
    assert_eq!(document["info"]["version"], env!("CARGO_PKG_VERSION"));
    // Its paths are the ones served: under the API's prefix, but for teta-wot's discovery.
    let paths: Vec<_> = (document["paths"].as_object())
        .expect("the document's paths")
        .keys()
        .collect();
    assert!(
        paths.contains(&&"/api/v1/action_invocations".to_owned()),
        "{paths:?}"
    );
    assert!(
        (paths.iter()).all(|p| p.starts_with("/api/v1/") || *p == "/.well-known/wot"),
        "{paths:?}"
    );
    // The instrument was assembled in a data root of its own, removed after.
    let own = std::env::temp_dir().join(format!("tetera-emit-api-{pid}"));
    assert!(!own.exists(), "{} was left", own.display());
    // To a file, in a folder that isn't there yet: the same document.
    let scratch = Scratch::new("cli-emit");
    let file = scratch.0.join("generated").join("openapi.json");
    let args = ["--config", SIMULATED, "--emit-api", file.to_str().unwrap()];
    let (status, printed, said) = Run::start(&args).finish();
    assert!(status.success(), "{said}");
    assert!(printed.is_empty(), "nothing on standard output");
    assert_eq!(std::fs::read(&file).unwrap(), out);
    // Nothing is listened on, and nothing is left in the data root the file names: the
    // instrument was assembled in a folder of its own.
    assert!(!String::from_utf8_lossy(&out).contains("listening"));
}
