//! Where a worker runs: its environment's own Python, with no launcher between, in its
//! extension's folder, with the SDK the host carries and nothing of the user's; and an
//! environment made once, then used as it is.

use super::{ID, environments, fixture, installed, load, load_with, run, settings};
use serde_json::json;
use std::path::{Path, PathBuf};
use tetera_core::ErrorKind;
use tetera_ext_python::Settings;
use tetera_node_api::{Table, Value};

/// Where the fixture's node `fixture.where` runs, as it says.
fn where_it_runs() -> (Table, u32) {
    let (_, module) = load("behaviour");
    let registrar = installed(&module);
    match &run(&registrar, "fixture.where", json!({}), &[0.0.into()]).unwrap()[..] {
        [Value::Table(table)] => (table.clone(), module.worker().unwrap()),
        other => panic!("not a table: {other:?}"),
    }
}

/// The path `key` of `table`.
fn path(table: &Table, key: &str) -> PathBuf {
    PathBuf::from(
        table[key]
            .as_str()
            .unwrap_or_else(|| panic!("no `{key}` in {table:?}")),
    )
}

/// Whether `a` and `b` are the same path, as Windows compares them.
fn same(a: &Path, b: &Path) -> bool {
    let plain = |p: &Path| p.to_string_lossy().replace('/', "\\").to_lowercase();
    plain(a) == plain(b)
}

/// Whether `inner` is within `outer`, as Windows compares them.
fn within(inner: &Path, outer: &Path) -> bool {
    inner.ancestors().any(|a| same(a, outer))
}

#[test]
fn a_worker_is_its_environments_python_with_nothing_between() {
    let (table, worker) = where_it_runs();
    // The process the host started and holds in its job is Python itself.
    assert_eq!(table["pid"].as_u64(), Some(u64::from(worker)));
    let prefix = path(&table, "prefix");
    assert!(within(&prefix, &environments().join(ID)), "{prefix:?}");
    assert!(prefix.join("tetera-environment.json").is_file());
    // As the environment's launcher would start it: its Python, its prefix and its packages.
    let executable = path(&table, "executable");
    assert!(
        same(&executable, &prefix.join("Scripts").join("python.exe")),
        "{executable:?}"
    );
    assert!(!same(&path(&table, "base_prefix"), &prefix));
    assert_eq!(table["launcher"], json!(null));
    assert_eq!(table["numpy"], json!("2.5.5"));
    assert!(same(&path(&table, "cwd"), &fixture()));
    // The SDK the host carries first, then the extension's folder; nothing of the user's.
    let paths: Vec<PathBuf> = (table["path"].as_array().unwrap().iter())
        .map(|p| PathBuf::from(p.as_str().unwrap()))
        .collect();
    assert!(within(&paths[0], &environments().join("sdk")), "{paths:?}");
    assert!(paths[0].join("tetera_ext").join("worker.py").is_file());
    assert!(same(&paths[1], &fixture()), "{paths:?}");
    let site = prefix.join("Lib").join("site-packages");
    assert!(paths.iter().any(|p| same(p, &site)), "{paths:?}");
    let users = paths
        .iter()
        .filter(|p| !within(p, &prefix) && !within(p, &path(&table, "base_prefix")));
    let users: Vec<_> = users
        .filter(|p| !same(p, &fixture()) && !within(p, &environments()))
        .collect();
    assert!(users.is_empty(), "{users:?}");
}

#[test]
fn an_environment_once_made_is_used_as_it_is_without_uv() {
    let (table, _) = where_it_runs();
    let made = path(&table, "prefix");
    let settings = Settings {
        uv: Some(PathBuf::from(r"C:\nowhere\uv.exe")),
        ..settings()
    };
    let (_, module) = load_with(&settings, "kinds");
    assert!(module.worker().is_some());
    // Made again, uv would be needed, and it can't be found.
    let elsewhere = tempfile_folder("elsewhere");
    let clock = std::sync::Arc::new(tetera_core::ManualClock::default());
    let python = tetera_ext_python::Python::new(&settings, &elsewhere, clock);
    let e = python
        .load(super::about(), &fixture(), "kinds")
        .unwrap_err();
    assert_eq!(e.kind(), ErrorKind::NotFound);
    assert_eq!(
        e.to_string(),
        format!(
            "extension `{ID}`'s environment: `[python] uv` names C:\\nowhere\\uv.exe, which \
             isn't a file"
        )
    );
    assert!(made.is_dir());
}

/// A folder of the tests' own, `name`, empty.
fn tempfile_folder(name: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("python-empty")
        .join(name);
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}
