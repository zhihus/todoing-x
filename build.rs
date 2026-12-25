use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let value = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if value.is_empty() { None } else { Some(value) }
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // A new commit moves the current branch ref, not `.git/HEAD` (which only
    // changes on a branch switch), so watch both to keep the recorded commit
    // fresh. On failure (packaged build) these lines are skipped and the
    // commit simply stays unknown.
    if let Some(path) = git(&["rev-parse", "--git-path", "HEAD"]) {
        println!("cargo:rerun-if-changed={path}");
    }
    if let Some(reference) = git(&["symbolic-ref", "-q", "HEAD"])
        && let Some(path) = git(&["rev-parse", "--git-path", &reference])
    {
        println!("cargo:rerun-if-changed={path}");
    }

    // Capture the current commit for provenance. Any git failure (no git
    // binary, no repository, packaged build) simply leaves the commit
    // unknown; the build must never fail because of provenance.
    if let Some(sha) = git(&["rev-parse", "--short", "HEAD"]) {
        println!("cargo:rustc-env=TODOING_BUILD_COMMIT={sha}");
    }
}
