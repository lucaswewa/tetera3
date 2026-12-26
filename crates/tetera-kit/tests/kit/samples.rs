//! Each sample in `extensions/samples` is what `new` makes of its ID, file for file and byte
//! for byte. So the gates, which build the Rust sample's library before the tests and run each
//! sample's tests, build and test what `new` makes, as P2.13's Done when asks, though a test
//! never calls cargo. A sample that drifts from its template fails here, saying how to make it
//! again.

use super::{Scratch, files, workspace};
use clap::ValueEnum;
use tetera_kit::{Template, create};

/// Each sample: what it is made from, its ID, and its folder in `extensions/samples`.
pub const SAMPLES: [(Template, &str, &str); 3] = [
    (Template::Rust, "org.tetera.samples.hello", "ext-hello"),
    (
        Template::Python,
        "org.tetera.samples.threshold",
        "py-threshold",
    ),
    (
        Template::PythonWorkflow,
        "org.tetera.samples.spiral-scan",
        "py-spiral-scan",
    ),
];

#[test]
fn each_sample_is_what_new_makes_of_its_id() {
    let scratch = Scratch::new();
    for (template, id, folder) in SAMPLES {
        let made = create(template, id, &scratch.group("samples")).unwrap();
        assert!(made.ends_with(folder), "{}", made.display());
        let sample = workspace().join("extensions").join("samples").join(folder);
        let (made, sample) = (files(&made), files(&sample));
        let again = format!(
            "remove extensions/samples/{folder} and run `cargo run -p tetera-kit -- new {} {id} \
             --into extensions/samples`",
            template.name()
        );
        let listed = |files: &[(String, Vec<u8>)]| -> Vec<String> {
            files.iter().map(|(name, _)| name.clone()).collect()
        };
        assert_eq!(listed(&sample), listed(&made), "{folder}'s files: {again}");
        for ((name, ours), (_, theirs)) in made.iter().zip(&sample) {
            assert!(
                ours == theirs,
                "{folder}/{name} isn't what `new` makes: {again}"
            );
        }
    }
}

#[test]
fn the_templates_are_the_command_lines() {
    for template in Template::value_variants() {
        let named = template.to_possible_value().expect("each is named");
        assert_eq!(named.get_name(), template.name());
    }
}
