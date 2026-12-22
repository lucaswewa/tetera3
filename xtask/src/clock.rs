//! The clock rule (plan §4.6): no crate but `tetera-core` reads the system's clock
//! directly. Everything else takes the time from a `Clock`, so that tests and the simulator
//! can drive it.

use crate::{Findings, workspace};
use std::path::Path;

/// The calls the rule refuses.
const CALLS: [&str; 2] = ["Instant::now", "SystemTime::now"];

/// The folders whose Rust files the rule covers.
const FOLDERS: [&str; 2] = ["crates", "extensions"];

/// The one crate that may call them.
const EXEMPT: &str = "crates/tetera-core/";

/// Checks every Rust file in the workspace's crates and extensions.
pub fn check_workspace(root: &Path) -> Result<Findings, String> {
    let mut problems = Vec::new();
    let mut files = 0;
    for folder in FOLDERS {
        for file in workspace::rust_files(root, folder) {
            if file.starts_with(EXEMPT) {
                continue;
            }
            files += 1;
            problems.extend(scan(&file, &workspace::read(&root.join(&file))?));
        }
    }
    Ok(Findings::new(format!("{files} files"), problems))
}

/// The refused calls in one file's text, each with its line.
pub fn scan(path: &str, text: &str) -> Vec<String> {
    let mut problems = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let code = code_part(line);
        for call in CALLS {
            if contains_call(code, call) {
                problems.push(format!(
                    "{path}:{}: `{call}` outside tetera-core: take the time from a `Clock` (plan §4.6)",
                    index + 1
                ));
            }
        }
    }
    problems
}

/// The line up to a `//` comment that isn't inside a string.
fn code_part(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut in_string = false;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' if in_string => i += 1,
            b'"' => in_string = !in_string,
            b'/' if !in_string && bytes.get(i + 1) == Some(&b'/') => return &line[..i],
            _ => {}
        }
        i += 1;
    }
    line
}

/// Whether `code` holds `call` as a whole path, not as part of a longer name.
fn contains_call(code: &str, call: &str) -> bool {
    code.match_indices(call).any(|(at, _)| {
        let before = code[..at].chars().next_back();
        let after = code[at + call.len()..].chars().next();
        !before.is_some_and(is_identifier) && !after.is_some_and(is_identifier)
    })
}

fn is_identifier(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_calls_are_refused_with_their_line() {
        let text =
            "fn f() {\n    let t = std::time::Instant::now();\n    let u = SystemTime::now();\n}\n";
        let found = scan("crates/tetera-hal/src/lib.rs", text);
        assert_eq!(found.len(), 2);
        assert!(found[0].starts_with("crates/tetera-hal/src/lib.rs:2: `Instant::now`"));
        assert!(found[1].starts_with("crates/tetera-hal/src/lib.rs:3: `SystemTime::now`"));
    }

    #[test]
    fn comments_and_documentation_may_mention_them() {
        let text = "/// Unlike `Instant::now`, this can be driven.\n// Instant::now()\nlet x = 1; // not SystemTime::now\n//! Instant::now\n";
        assert_eq!(scan("a.rs", text), Vec::<String>::new());
    }

    #[test]
    fn a_comment_marker_inside_a_string_is_not_a_comment() {
        let text = "let url = \"http://localhost\"; let t = Instant::now();\n";
        assert_eq!(scan("a.rs", text).len(), 1);
    }

    #[test]
    fn longer_names_are_not_the_call() {
        let text = "let a = MyInstant::now(); let b = Instant::now_or_never();\n";
        assert_eq!(scan("a.rs", text), Vec::<String>::new());
    }

    #[test]
    fn a_path_through_another_crate_is_still_the_call() {
        let text = "let t = tokio::time::Instant::now();\n";
        assert_eq!(scan("a.rs", text).len(), 1);
    }
}
