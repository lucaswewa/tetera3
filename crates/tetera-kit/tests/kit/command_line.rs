//! The kit's program: what it does, says and exits with.

use super::{Scratch, library};
use std::path::Path;
use std::process::{Command, Output};

/// The kit, run in `folder` with `args`, with a uv of `scratch`'s that says every lock is what
/// its project asks for.
fn kit(scratch: &Scratch, folder: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_tetera-kit"))
        .args(args)
        .env("TETERA_UV", scratch.agreeing_uv())
        .current_dir(folder)
        .output()
        .unwrap()
}

/// What `out` printed, and what it said was wrong.
fn said(out: &Output) -> (String, String) {
    let text = |bytes: &[u8]| String::from_utf8(bytes.to_vec()).unwrap();
    (text(&out.stdout), text(&out.stderr))
}

#[test]
fn it_makes_packs_and_checks_and_says_so() {
    let scratch = Scratch::new();
    let group = scratch.group("mine");
    for (template, id, folder, test) in [
        (
            "rust",
            "org.example.one",
            "ext-one",
            "Test it:  cargo test -p ext-one",
        ),
        (
            "python",
            "org.example.two",
            "py-two",
            "Test it there:  uv run pytest",
        ),
        (
            "python-workflow",
            "org.example.three",
            "py-three",
            "Test it there:  uv run pytest",
        ),
    ] {
        let made = kit(&scratch, &group, &["new", template, id]);
        let (out, err) = said(&made);
        assert!(made.status.success(), "{err}");
        let at = Path::new(".").join(folder);
        assert!(
            out.contains(&format!("Made {id} in {}\n", at.display())),
            "{out}"
        );
        assert!(out.contains(&format!("{test}\n")), "{out}");
        let pack = format!(
            "Pack it:  cargo run -p tetera-kit -- pack {}\n",
            at.display()
        );
        assert!(out.contains(&pack), "{out}");
    }
    assert!(group.join("ext-one").join("src").join("lib.rs").is_file());

    // Two at once, into a folder; then each checked.
    let packed = kit(
        &scratch,
        &group,
        &["pack", "py-two", "py-three", "--into", "packages"],
    );
    let (out, err) = said(&packed);
    assert!(packed.status.success(), "{err}");
    for id in ["org.example.two", "org.example.three"] {
        assert!(out.contains(&format!("Packed {id} 0.1.0:\n")), "{out}");
        let package = Path::new("packages").join(format!("{id}-0.1.0.tetx"));
        assert!(out.contains(&format!("  {}: ", package.display())), "{out}");
        let checked = kit(&scratch, &group, &["check", package.to_str().unwrap()]);
        let (out, err) = said(&checked);
        assert!(checked.status.success(), "{err}");
        assert!(
            out.starts_with(&format!("{}: {id} 0.1.0, ", package.display())),
            "{out}"
        );
        assert!(out.contains("  A Python module: ext_"), "{out}");
        assert!(out.ends_with("  The server would install it, and load it at its next start\n"));
        if id == "org.example.three" {
            let lent = "  Workflows: example_three\n  Permissions: instrument\n";
            assert!(out.contains(lent), "{out}");
        }
    }

    // A Rust one, with its library built already.
    let dll = library("ext-hello");
    let packed = kit(
        &scratch,
        &group,
        &["pack", "ext-one", "--library", dll.to_str().unwrap()],
    );
    let (out, err) = said(&packed);
    assert!(packed.status.success(), "{err}");
    assert!(out.contains("  lib/ext_one.dll: "), "{out}");
    assert!(
        group
            .join("ext-one")
            .join("dist")
            .join("org.example.one-0.1.0.tetx")
            .is_file()
    );
}

#[test]
fn what_it_cant_do_it_says_and_fails() {
    let scratch = Scratch::new();
    let group = scratch.group("mine");
    let dll = library("ext-hello");
    let dll = dll.to_str().unwrap();
    for (folder, args, why) in [
        (
            &scratch.0,
            &["new", "rust", "org.example.mine"][..],
            "isn't a group folder",
        ),
        (&group, &["new", "rust", "mine"][..], "`mine` won't do: "),
        (&group, &["pack", "nothing"][..], "nothing: reading "),
        (
            &group,
            &["pack", "a", "b", "--library", dll][..],
            "`--library` is one extension's",
        ),
        (&group, &["check", "none.tetx"][..], "none.tetx: reading "),
    ] {
        let failed = kit(&scratch, folder, args);
        let (out, err) = said(&failed);
        assert!(!failed.status.success(), "{args:?}: {out}");
        assert!(err.contains(why), "{args:?}: {err}");
    }
    std::fs::write(group.join("junk.tetx"), "not a zip").unwrap();
    let failed = kit(&scratch, &group, &["check", "junk.tetx"]);
    let (_, err) = said(&failed);
    assert!(
        err.starts_with("junk.tetx: the server would refuse it: "),
        "{err}"
    );
}
