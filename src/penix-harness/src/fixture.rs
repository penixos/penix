use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const MINIMAL: &str = include_str!("../nix/minimal.nix");
const DESKTOP: &str = include_str!("../nix/desktop.nix");
const NIXOS_ORACLE: &str = include_str!("../nix/nixos-oracle.nix");

pub fn host_system() -> String {
    let arch = std::env::consts::ARCH;
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        other => other,
    };
    format!("{arch}-{os}")
}

pub fn linux_system(host: &str) -> String {
    let arch = host.split('-').next().unwrap_or("x86_64");
    format!("{arch}-linux")
}

fn write(path: &Path, contents: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    fs::write(path, contents).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn nixos_modules(dir: &Path) -> Result<PathBuf, String> {
    write(&dir.join("minimal.nix"), MINIMAL)?;
    write(&dir.join("desktop.nix"), DESKTOP)?;
    let oracle = dir.join("nixos-oracle.nix");
    write(&oracle, NIXOS_ORACLE)?;
    Ok(oracle)
}

pub enum NixpkgsInput {
    Tarball { url: String, nar_hash: String },
    Path(PathBuf),
}

impl NixpkgsInput {
    fn declaration(&self) -> String {
        match self {
            Self::Tarball { url, nar_hash } => format!(
                "inputs.nixpkgs = {{\n    type = \"tarball\";\n    url = \"{url}\";\n    narHash = \"{nar_hash}\";\n  }};"
            ),
            Self::Path(path) => format!("inputs.nixpkgs.url = \"path:{}\";", path.display()),
        }
    }
}

pub fn copy_flake(dir: &Path, nixpkgs: &Path) -> Result<(), String> {
    let input = NixpkgsInput::Path(nixpkgs.to_owned()).declaration();
    write(
        &dir.join("flake.nix"),
        &format!(
            "{{\n  {input}\n  outputs = {{ nixpkgs, ... }}: {{ version = nixpkgs.lib.version; }};\n}}\n"
        ),
    )
}

pub fn bench_flake(
    dir: &Path,
    nixpkgs: &NixpkgsInput,
    host: &str,
    linux: &str,
) -> Result<(), String> {
    write(&dir.join("desktop.nix"), DESKTOP)?;
    let input = nixpkgs.declaration();
    write(
        &dir.join("flake.nix"),
        &format!(
            r#"{{
  {input}
  outputs =
    {{ nixpkgs, ... }}:
    {{
      nixosConfigurations.bench = nixpkgs.lib.nixosSystem {{
        modules = [
          ./desktop.nix
          {{ nixpkgs.hostPlatform = "{linux}"; }}
        ];
      }};
      devShells.{host}.default =
        let
          pkgs = nixpkgs.legacyPackages.{host};
        in
        pkgs.mkShell {{
          packages = [
            pkgs.jq
            pkgs.ripgrep
          ];
        }};
    }};
}}
"#
        ),
    )
}

pub fn lock_inputs(dir: &Path, count: usize) -> Result<Vec<PathBuf>, String> {
    (0..count)
        .map(|i| {
            let repo = dir.join(format!("input-{i}"));
            if !repo.join(".git").is_dir() {
                write(
                    &repo.join("flake.nix"),
                    &format!("{{\n  outputs = _: {{ value = {i}; }};\n}}\n"),
                )?;
                git(&repo, &["init", "--quiet", "--initial-branch=main"])?;
                git(&repo, &["add", "flake.nix"])?;
                git(&repo, &["commit", "--quiet", "--message", "fixture"])?;
            }
            Ok(repo)
        })
        .collect()
}

pub fn lock_top(dir: &Path, inputs: &[PathBuf]) -> Result<(), String> {
    crate::run::remove_tree(dir)?;
    let mut flake = String::from("{\n  inputs = {\n");
    for (i, input) in inputs.iter().enumerate() {
        flake += &format!("    input-{i}.url = \"git+file://{}\";\n", input.display());
    }
    flake += "  };\n  outputs = _: { };\n}\n";
    write(&dir.join("flake.nix"), &flake)
}

fn git(repo: &Path, args: &[&str]) -> Result<(), String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args([
            "-c",
            "user.name=penix-harness",
            "-c",
            "user.email=penix-harness@localhost",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("git: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "git {} in {}: {}",
            args.join(" "),
            repo.display(),
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}
