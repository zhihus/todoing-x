use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=.git/HEAD");

    // Capture the current commit for provenance. Any git failure (no git
    // binary, no repository, packaged build) simply leaves the commit
    // unknown; the build must never fail because of provenance.
    if let Ok(output) = Command::new("git")
        .args(["rev-parse", "--short", "HEAD"])
        .output()
        && output.status.success()
    {
        let sha = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if !sha.is_empty() {
            println!("cargo:rustc-env=TODOING_BUILD_COMMIT={sha}");
        }
    }
}
