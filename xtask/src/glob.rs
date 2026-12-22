//! Path and name patterns, for `docs/phases/owners.toml` and `xtask/layers.toml`.
//!
//! - `*` matches any run of characters within one path segment, and `?` one character;
//! - a `**` segment matches any number of segments, none included;
//! - a pattern ending in `/` is a folder, and matches every path beneath it.
//!
//! Paths are relative to the workspace's root, with `/` between segments.

/// Whether `path` matches `pattern`.
pub fn path_matches(pattern: &str, path: &str) -> bool {
    let segments: Vec<&str> = path.split('/').collect();
    match pattern.strip_suffix('/') {
        Some(folder) => {
            let pattern: Vec<&str> = folder.split('/').collect();
            (1..segments.len()).any(|end| segments_match(&pattern, &segments[..end]))
        }
        None => {
            let pattern: Vec<&str> = pattern.split('/').collect();
            segments_match(&pattern, &segments)
        }
    }
}

fn segments_match(pattern: &[&str], segments: &[&str]) -> bool {
    match pattern.split_first() {
        None => segments.is_empty(),
        Some((&"**", rest)) => {
            (0..=segments.len()).any(|skip| segments_match(rest, &segments[skip..]))
        }
        Some((first, rest)) => match segments.split_first() {
            Some((segment, others)) => name_matches(first, segment) && segments_match(rest, others),
            None => false,
        },
    }
}

/// Whether one name, a path segment or a crate's name, matches a pattern of `*` and `?`.
pub fn name_matches(pattern: &str, name: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let name: Vec<char> = name.chars().collect();
    let (mut p, mut n) = (0, 0);
    // Where the last `*` was, and how much of the name it has taken, to backtrack to.
    let mut star: Option<(usize, usize)> = None;
    while n < name.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == name[n]) {
            p += 1;
            n += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some((p, n));
            p += 1;
        } else if let Some((star_at, taken)) = star {
            p = star_at + 1;
            n = taken + 1;
            star = Some((star_at, taken + 1));
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|&c| c == '*')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_matches_itself_only() {
        assert!(path_matches("CLAUDE.md", "CLAUDE.md"));
        assert!(!path_matches("CLAUDE.md", "docs/CLAUDE.md"));
        assert!(!path_matches("docs/plan.md", "docs/plan.md.bak"));
    }

    #[test]
    fn a_folder_matches_everything_beneath_it_but_not_itself_or_its_neighbours() {
        assert!(path_matches(
            "crates/tetera-hal/",
            "crates/tetera-hal/src/lib.rs"
        ));
        assert!(path_matches(
            "crates/tetera-hal/",
            "crates/tetera-hal/Cargo.toml"
        ));
        assert!(!path_matches("crates/tetera-hal/", "crates/tetera-hal"));
        assert!(!path_matches(
            "crates/tetera-hal/",
            "crates/tetera-hal-extra/src/lib.rs"
        ));
    }

    #[test]
    fn stars_stay_within_a_segment() {
        assert!(path_matches("web/tsconfig*.json", "web/tsconfig.app.json"));
        assert!(path_matches("web/*", "web/package.json"));
        assert!(!path_matches("web/*", "web/src/main.ts"));
        assert!(path_matches("docs/adr/0008-*", "docs/adr/0008-the-hal.md"));
        assert!(!path_matches("docs/adr/0008-*", "docs/adr/0009-nodes.md"));
    }

    #[test]
    fn double_stars_cross_segments() {
        assert!(path_matches(
            "web/**/*.spec.ts",
            "web/src/ui/button.spec.ts"
        ));
        assert!(path_matches("web/**/*.spec.ts", "web/a.spec.ts"));
        assert!(path_matches("**", "anything/at/all"));
        assert!(!path_matches("web/**/*.spec.ts", "web/src/ui/button.ts"));
    }

    #[test]
    fn names_match_stars_and_question_marks() {
        assert!(name_matches("tetera-api-*", "tetera-api-core"));
        assert!(name_matches("tetera-api-*", "tetera-api-"));
        assert!(!name_matches("tetera-api-*", "tetera-hal"));
        assert!(name_matches("*-api", "tetera-ext-api"));
        assert!(name_matches("a*b*c", "a-x-b-y-c"));
        assert!(!name_matches("a*b*c", "a-x-c"));
        assert!(name_matches("P?.01", "P0.01"));
        assert!(name_matches("*", ""));
        assert!(!name_matches("?", ""));
    }
}
