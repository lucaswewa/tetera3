//! What the tests of the fixtures' libraries share: where a fixture's library is, as the
//! gates build it before the tests (P2.10), and the extensions' `About`.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use tetera_ext_api::About;
use tetera_node_api::Version;

/// The extension `id`, at 0.1.0, as its manifest says it.
pub fn about(id: &str) -> About {
    About::new(id, id, Version::new(0, 1, 0))
}

/// How many folders above the running test's are looked in for a library.
const ABOVE: usize = 5;

/// Fixture `name`'s library, as the gates build it before the tests, in the target folder
/// this test runs from. Its test fails, naming the command that builds it, if it isn't
/// built.
///
/// The workspace's libraries are in `target\<profile>`, and a test's binary below it: in
/// `build\<crate>\<hash>\out` as cargo lays the folder out now, in `deps` as it did before.
/// So a library is looked for in the running binary's folder and in each of the few above
/// it, as `tetera-testkit` looks for the server.
pub fn library(name: &str) -> PathBuf {
    let file = format!(
        "{}{}{}",
        std::env::consts::DLL_PREFIX,
        name.replace('-', "_"),
        std::env::consts::DLL_SUFFIX
    );
    let running = std::env::current_exe().expect("a test knows its own path");
    let folders = || running.ancestors().skip(1).take(ABOVE + 1);
    if let Some(found) = folders().map(|f| f.join(&file)).find(|path| path.is_file()) {
        return found;
    }
    // Where the build puts it: above the nearest `build` or `deps` folder.
    let profile = (folders())
        .find_map(|folder| match folder.file_name().and_then(OsStr::to_str) {
            Some("build" | "deps") => folder.parent(),
            _ => None,
        })
        .unwrap_or_else(|| running.parent().unwrap_or(Path::new(".")));
    let release = if profile.ends_with("release") {
        " --release"
    } else {
        ""
    };
    panic!(
        "{name}'s library isn't built, at {}: build it with `cargo build -p {name}{release}`, as \
         `cargo xtask gate quick` does before the tests",
        profile.join(file).display()
    );
}
