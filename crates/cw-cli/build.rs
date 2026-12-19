//! Embeds the git commit into the binary (for `selftest`).

fn main() {
    let commit = std::process::Command::new("git")
        .args(["rev-parse", "--short", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    println!("cargo:rustc-env=CW_GIT_COMMIT={commit}");
    // re-run when HEAD moves: the branch ref file changes on every commit
    for path in ["HEAD", "packed-refs", "refs/heads"] {
        println!("cargo:rerun-if-changed=../../.git/{path}");
    }
    if let Some(r) = std::process::Command::new("git")
        .args(["symbolic-ref", "-q", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    {
        println!("cargo:rerun-if-changed=../../.git/{r}");
    }
}
