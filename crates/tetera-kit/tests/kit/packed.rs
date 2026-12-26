//! Packages of each language, with their extension's files and no others, the same each time;
//! a Rust one's library as cargo's messages say it built it; what can't be packed, and why,
//! the package that was there kept; and a package checked as the server checks one.

use super::{Scratch, library, names};
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use tetera_ext_host::{Extensions, Package};
use tetera_kit::{Template, Tools, check, create, pack};

/// The library that the Rust extensions here are packed with: the Rust sample's, which the
/// gates build. A package takes any x86-64 DLL; only loading it says whose it is.
fn a_library() -> PathBuf {
    library("ext-hello")
}

/// Changes `file`'s `from` to `to` while `run` runs.
fn changed<T>(file: &Path, from: &str, to: &str, run: impl FnOnce() -> T) -> T {
    let text = fs::read_to_string(file).unwrap();
    assert!(text.contains(from), "{from} in {text}");
    fs::write(file, text.replace(from, to)).unwrap();
    let done = run();
    fs::write(file, text).unwrap();
    done
}

#[test]
fn a_rust_extensions_package_has_its_manifest_readme_licence_and_library_and_installs() {
    let scratch = Scratch::new();
    let folder = create(Template::Rust, "org.example.my-own", &scratch.group("mine")).unwrap();
    fs::write(folder.join("LICENSE-MIT"), "A licence.").unwrap();
    fs::create_dir_all(folder.join("notes")).unwrap();
    fs::write(folder.join("notes").join("todo.txt"), "Not packed.").unwrap();
    let tools = Tools {
        library: Some(a_library()),
        ..Tools::default()
    };
    let packed = pack(&folder, None, &tools).unwrap();
    let dist = folder.join("dist");
    assert_eq!(packed.path, dist.join("org.example.my-own-0.1.0.tetx"));
    assert_eq!(
        (&*packed.id, &*packed.version),
        ("org.example.my-own", "0.1.0")
    );
    assert_eq!(
        names(&packed.files),
        [
            "LICENSE-MIT",
            "README.md",
            "lib/ext_my_own.dll",
            "manifest.toml"
        ]
    );
    let library_bytes = fs::metadata(a_library()).unwrap().len();
    assert_eq!(packed.files[2].1, library_bytes);
    let bytes = fs::read(&packed.path).unwrap();
    let read = Package::read(Cursor::new(&bytes)).unwrap();
    assert_eq!(read.sha256_hex(), packed.sha256);
    assert_eq!(bytes.len() as u64, packed.bytes);
    assert_eq!(fs::read_dir(&dist).unwrap().count(), 1, "no part left");

    // It installs, for the next start.
    let root = scratch.0.join("data").join("extensions");
    let extensions = Extensions::open(&root).unwrap();
    extensions.install(Cursor::new(&bytes)).unwrap();
    let pending = extensions.pending().unwrap();
    assert_eq!(pending.len(), 1, "{pending:?}");
    assert_eq!(pending[0].id, "org.example.my-own");

    // Packed again, elsewhere, it is the same, byte for byte.
    let again = pack(&folder, Some(&scratch.0.join("packages")), &tools).unwrap();
    assert_eq!(again.sha256, packed.sha256);
    assert_eq!(
        again.path,
        scratch
            .0
            .join("packages")
            .join("org.example.my-own-0.1.0.tetx")
    );
}

#[test]
fn a_rust_extensions_library_is_the_one_cargo_says_it_built_for_its_crate() {
    let scratch = Scratch::new();
    let folder = create(Template::Rust, "org.example.built", &scratch.group("mine")).unwrap();
    let dll = a_library();
    // What cargo says, in JSON, of a build: another crate's library first, then this one's.
    let message = |manifest: &Path, files: &[&Path]| {
        serde_json::json!({
            "reason": "compiler-artifact",
            "manifest_path": manifest,
            "filenames": files,
        })
        .to_string()
    };
    let other = scratch.0.join("other").join("Cargo.toml");
    fs::create_dir_all(other.parent().unwrap()).unwrap();
    fs::write(&other, "").unwrap();
    let ours = folder.join("Cargo.toml");
    let lib = dll.with_extension("dll.lib");
    let messages = [
        r#"{"reason":"build-script-executed"}"#.to_owned(),
        message(&other, &[Path::new("C:\\elsewhere\\other.dll")]),
        message(&ours, &[&lib, &dll]),
        r#"{"reason":"build-finished","success":true}"#.to_owned(),
    ];
    let said = scratch.0.join("messages.json");
    fs::write(&said, messages.join("\n")).unwrap();
    let typed = format!("type \"{}\"", said.display());
    let cargo = scratch.program("cargo", &[&typed, "exit /b 0"]);
    let tools = Tools {
        cargo: Some(cargo),
        ..Tools::default()
    };
    let packed = pack(&folder, None, &tools).unwrap();
    assert_eq!(packed.files[1].0, "lib/ext_built.dll");
    assert_eq!(packed.files[1].1, fs::metadata(&dll).unwrap().len());

    // A crate that builds no DLL; cargo failing; and no cargo at all.
    fs::write(&said, message(&ours, &[&dll.with_extension("rlib")])).unwrap();
    let why = pack(&folder, None, &tools).unwrap_err();
    assert!(
        why.contains("it builds no library that the server can load"),
        "{why}"
    );
    let failing = Tools {
        cargo: Some(scratch.program("failing-cargo", &["exit /b 101"])),
        ..Tools::default()
    };
    let why = pack(&folder, None, &failing).unwrap_err();
    assert_eq!(why, "cargo can't build it: its messages say why");
    let none = Tools {
        cargo: Some(scratch.0.join("no-cargo.exe")),
        ..Tools::default()
    };
    let why = pack(&folder, None, &none).unwrap_err();
    assert!(
        why.starts_with("cargo, which builds a Rust extension, doesn't start"),
        "{why}"
    );
}

#[test]
fn what_cant_be_packed_says_why_and_the_package_that_was_there_stays() {
    let scratch = Scratch::new();
    let folder = create(Template::Rust, "org.example.kept", &scratch.group("mine")).unwrap();
    let tools = Tools {
        library: Some(a_library()),
        ..Tools::default()
    };
    let packed = pack(&folder, None, &tools).unwrap();
    let manifest = folder.join("manifest.toml");
    let api = tetera_ext_api::version::compatible().to_string();
    for (from, to, said) in [
        (
            api.as_str(),
            "^9",
            "extension `org.example.kept`: it needs the extension API ^9",
        ),
        ("[rust]", "[cobol]", "the manifest is wrong"),
        ("lib/ext_kept.dll", "lib/ext_kept.so", "a `.dll`"),
    ] {
        fs::write(&packed.path, "kept").unwrap();
        let why = changed(&manifest, from, to, || pack(&folder, None, &tools)).unwrap_err();
        assert!(why.contains(said), "{why}: {said}");
        assert_eq!(fs::read(&packed.path).unwrap(), b"kept");
    }
    // A package that can't be written, as its part can't: the one there stays.
    let part = packed.path.with_extension("tetx.part");
    fs::create_dir(&part).unwrap();
    let why = pack(&folder, None, &tools).unwrap_err();
    assert!(why.starts_with("writing "), "{why}");
    assert_eq!(fs::read(&packed.path).unwrap(), b"kept");
    fs::remove_dir(&part).unwrap();
    // A library that isn't a DLL for x86-64 is refused as its package is read back, by the
    // guard the server's install would refuse it by.
    let text = scratch.0.join("not-a-library.dll");
    fs::write(&text, "MZ, but no more").unwrap();
    let not = Tools {
        library: Some(text),
        ..Tools::default()
    };
    let why = pack(&folder, None, &not).unwrap_err();
    assert!(why.starts_with("its package wouldn't install: "), "{why}");
    assert!(why.ends_with("(the `platform` guard)"), "{why}");
    assert_eq!(fs::read(&packed.path).unwrap(), b"kept");
    let why = pack(&scratch.0, None, &tools).unwrap_err();
    assert!(why.starts_with("reading "), "{why}");
    assert!(why.contains("manifest.toml"), "{why}");
}

#[test]
fn a_python_package_has_the_extensions_files_and_no_others() {
    let scratch = Scratch::new();
    let folder = create(Template::Python, "org.example.mine", &scratch.group("mine")).unwrap();
    for (name, text) in [
        ("tables/levels.csv", "1,2"),
        ("tables/__pycache__/levels.pyc", "."),
        ("tables/tests/kept.py", "pass"),
        (".venv/Scripts/python.exe", "."),
        ("__pycache__/ext_mine.pyc", "."),
        (".pytest_cache/README.md", "."),
        ("dist/old.txt", "."),
        ("old-0.1.0.tetx", "."),
    ] {
        let path = folder.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    let tools = Tools {
        uv: Some(scratch.agreeing_uv()),
        ..Tools::default()
    };
    let packed = pack(&folder, None, &tools).unwrap();
    assert_eq!(
        names(&packed.files),
        [
            "README.md",
            "ext_mine.py",
            "manifest.toml",
            "pyproject.toml",
            "tables/levels.csv",
            "tables/tests/kept.py",
            "uv.lock",
        ]
    );
    assert_eq!(packed.files[4].1, 3);

    // uv says the lock is behind the project; uv isn't there.
    let refusing = Tools {
        uv: Some(scratch.program(
            "refusing-uv",
            &["echo The lockfile needs updating 1>&2", "exit /b 1"],
        )),
        ..Tools::default()
    };
    let why = pack(&folder, None, &refusing).unwrap_err();
    assert_eq!(
        why,
        "its uv.lock isn't what its pyproject.toml asks for: run `uv lock` in its folder. uv \
         says: The lockfile needs updating"
    );
    let none = Tools {
        uv: Some(scratch.0.join("no-uv.exe")),
        ..Tools::default()
    };
    let why = pack(&folder, None, &none).unwrap_err();
    assert!(
        why.starts_with("uv, which checks a Python extension's lock, doesn't start"),
        "{why}"
    );

    // Without its lock, it wouldn't install.
    fs::rename(folder.join("uv.lock"), scratch.0.join("uv.lock")).unwrap();
    let why = pack(&folder, None, &tools).unwrap_err();
    assert!(why.ends_with("(the `missing` guard)"), "{why}");
    fs::rename(scratch.0.join("uv.lock"), folder.join("uv.lock")).unwrap();

    // A link, which a package can't hold: a junction, which needs no privilege to make.
    let link = folder.join("tables").join("elsewhere");
    let made = std::process::Command::new("cmd")
        .args(["/d", "/c", "mklink", "/J"])
        .arg(&link)
        .arg(&scratch.0)
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
    let why = pack(&folder, None, &tools).unwrap_err();
    assert!(
        why.ends_with("elsewhere: it is a link, which a package can't hold"),
        "{why}"
    );
    fs::remove_dir(&link).unwrap();
}

#[test]
fn a_package_is_checked_as_the_server_checks_one() {
    let scratch = Scratch::new();
    let folder = create(
        Template::PythonWorkflow,
        "org.example.walk",
        &scratch.group("mine"),
    );
    let folder = folder.unwrap();
    let tools = Tools {
        uv: Some(scratch.agreeing_uv()),
        ..Tools::default()
    };
    let packed = pack(&folder, None, &tools).unwrap();
    let checked = check(&packed.path).unwrap();
    assert_eq!(checked.manifest.id(), "org.example.walk");
    assert_eq!(checked.files, packed.files);
    assert_eq!(
        (checked.bytes, &checked.sha256),
        (packed.bytes, &packed.sha256)
    );
    let permissions = &checked.manifest.extension.permissions;
    assert_eq!(permissions, &[tetera_ext_api::Permission::Instrument]);

    // What isn't a package; and none at all.
    let junk = scratch.0.join("junk.tetx");
    fs::write(&junk, "not a zip at all").unwrap();
    let why = check(&junk).unwrap_err();
    assert!(why.starts_with("the server would refuse it: "), "{why}");
    assert!(why.ends_with("(the `zip` guard)"), "{why}");
    let why = check(&scratch.0.join("none.tetx")).unwrap_err();
    assert!(why.starts_with("reading "), "{why}");
}
