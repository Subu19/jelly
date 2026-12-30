//! Names the build: the release it is made for (`JELLY_TAG`, from
//! `dev/release`), else `git describe` where the repository is at hand, else
//! the crate's version.

fn main() {
    let described = std::process::Command::new("git")
        .args(["describe", "--tags", "--always", "--dirty"])
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .filter(|name| !name.is_empty());
    let version = std::env::var("JELLY_TAG")
        .ok()
        .filter(|tag| !tag.is_empty())
        .or(described)
        .unwrap_or_else(|| std::env::var("CARGO_PKG_VERSION").unwrap_or_default());
    println!("cargo:rustc-env=JELLY_VERSION={version}");
    println!("cargo:rerun-if-env-changed=JELLY_TAG");
    println!("cargo:rerun-if-changed=../.git/HEAD");
    println!("cargo:rerun-if-changed=../.git/refs");
}
