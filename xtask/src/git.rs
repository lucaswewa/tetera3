//! The few questions the gates ask git. The unit tests never call git: the checks take
//! what these return as plain values.

use std::path::Path;
use std::process::Command;

fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .args(["-c", "core.quotepath=off"])
        .args(args)
        .current_dir(root)
        .output()
        .map_err(|e| format!("couldn't run git: {e}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout)
            .trim_end()
            .to_string())
    } else {
        Err(format!(
            "`git {}` failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

/// The branch checked out, or `HEAD` when none is.
pub fn branch(root: &Path) -> Result<String, String> {
    git(root, &["rev-parse", "--abbrev-ref", "HEAD"])
}

/// The commit checked out, shortened.
pub fn head(root: &Path) -> Result<String, String> {
    git(root, &["rev-parse", "--short", "HEAD"])
}

/// Every file changed since the branch left `base`: committed, staged, unstaged or
/// untracked, deletions included, each once.
pub fn changed_files(root: &Path, base: &str) -> Result<Vec<String>, String> {
    let commit = format!("{base}^{{commit}}");
    if git(root, &["rev-parse", "--verify", "--quiet", &commit]).is_err() {
        return Err(format!(
            "the base `{base}` isn't known here: run `git fetch origin`, or pass --base"
        ));
    }
    let fork = git(root, &["merge-base", base, "HEAD"])?;
    let changed = git(root, &["diff", "--name-only", "--no-renames", &fork])?;
    let untracked = git(root, &["ls-files", "--others", "--exclude-standard"])?;
    let mut files: Vec<String> = changed
        .lines()
        .chain(untracked.lines())
        .filter(|line| !line.is_empty())
        .map(String::from)
        .collect();
    files.sort();
    files.dedup();
    Ok(files)
}
