use std::process::Command;

const LIBRARIES: &str = "nix-flake-c nix-expr-c nix-fetchers-c nix-store-c nix-util-c";

fn main() {
    println!("cargo:rerun-if-env-changed=PKG_CONFIG_PATH");
    let output = Command::new(std::env::var("PKG_CONFIG").unwrap_or_else(|_| "pkg-config".into()))
        .args(["--libs"])
        .args(LIBRARIES.split(' '))
        .output()
        .expect("pkg-config must be available to locate the Nix C API");
    if !output.status.success() {
        panic!(
            "pkg-config could not find the Nix C API ({LIBRARIES}): {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    for flag in String::from_utf8_lossy(&output.stdout).split_whitespace() {
        if let Some(dir) = flag.strip_prefix("-L") {
            println!("cargo:rustc-link-search=native={dir}");
            println!("cargo:rustc-link-arg=-Wl,-rpath,{dir}");
        } else if let Some(lib) = flag.strip_prefix("-l") {
            println!("cargo:rustc-link-lib=dylib={lib}");
        }
    }
}
