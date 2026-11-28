#[path = "../../penix-evald/src/client.rs"]
#[allow(dead_code)]
mod client;

use std::io::Write;
use std::os::unix::process::CommandExt;
use std::process::{Command, ExitCode};

const REAL_NIX: &str = match option_env!("PENIX_REAL_NIX") {
    Some(path) => path,
    None => "/nix/var/nix/profiles/default/bin/nix",
};

const BUILD_SWITCHES: &[&str] = &[
    "--no-link",
    "--print-out-paths",
    "--json",
    "-L",
    "--print-build-logs",
    "-k",
    "--keep-going",
    "-K",
    "--keep-failed",
    "--rebuild",
    "--dry-run",
    "--fallback",
];
const BUILD_OPTIONS: &[&str] = &["-o", "--out-link", "-j", "--max-jobs", "--cores"];
const COMMON_SWITCHES: &[&str] = &[
    "-v",
    "-vv",
    "-vvv",
    "--verbose",
    "--quiet",
    "--show-trace",
    "--no-update-lock-file",
];
const COMMON_OPTIONS: &[&str] = &["--log-format"];

#[derive(Debug, PartialEq)]
enum Plan {
    Build { installable: Option<usize> },
    Raw { installable: usize },
}

fn neutral_features(value: &str) -> bool {
    value
        .split_whitespace()
        .all(|feature| feature == "nix-command" || feature == "flakes")
}

fn plan(args: &[String]) -> Option<Plan> {
    let mut i = 0;
    while args.get(i).map(String::as_str) == Some("--extra-experimental-features") {
        if !neutral_features(args.get(i + 1)?) {
            return None;
        }
        i += 2;
    }
    let build = match args.get(i)?.as_str() {
        "build" => true,
        "eval" => false,
        _ => return None,
    };
    i += 1;
    let mut installable = None;
    let mut raw = false;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "--" {
            if i + 2 != args.len() || installable.is_some() {
                return None;
            }
            installable = Some(i + 1);
            break;
        }
        if arg == "--extra-experimental-features" {
            if !neutral_features(args.get(i + 1)?) {
                return None;
            }
            i += 2;
            continue;
        }
        if COMMON_OPTIONS.contains(&arg) || (build && BUILD_OPTIONS.contains(&arg)) {
            args.get(i + 1)?;
            i += 2;
            continue;
        }
        if COMMON_SWITCHES.contains(&arg) || (build && BUILD_SWITCHES.contains(&arg)) {
        } else if !build && arg == "--raw" {
            raw = true;
        } else if arg.starts_with('-') || installable.replace(i).is_some() {
            return None;
        }
        i += 1;
    }
    if let Some(ix) = installable {
        let target = args[ix].as_str();
        let flake = target != "." && !target.contains('#');
        if flake || target.contains('^') || target.starts_with("/nix/store/") {
            return None;
        }
    }
    match (build, installable) {
        (true, installable) => Some(Plan::Build { installable }),
        (false, Some(installable)) if raw => Some(Plan::Raw { installable }),
        _ => None,
    }
}

struct SudoUser {
    uid: libc::uid_t,
    gid: libc::gid_t,
    name: std::ffi::CString,
    home: std::ffi::OsString,
}

fn sudo_user() -> Option<SudoUser> {
    use std::os::unix::ffi::OsStrExt;
    if unsafe { libc::geteuid() } != 0 {
        return None;
    }
    let uid: libc::uid_t = std::env::var("SUDO_UID").ok()?.parse().ok()?;
    if uid == 0 {
        return None;
    }
    let entry = unsafe { libc::getpwuid(uid) };
    if entry.is_null() {
        return None;
    }
    let entry = unsafe { &*entry };
    Some(SudoUser {
        uid,
        gid: entry.pw_gid,
        name: unsafe { std::ffi::CStr::from_ptr(entry.pw_name) }.to_owned(),
        home: std::ffi::OsStr::from_bytes(
            unsafe { std::ffi::CStr::from_ptr(entry.pw_dir) }.to_bytes(),
        )
        .to_owned(),
    })
}

fn resolve(mode: &str, installable: &str) -> client::Resolved {
    let Some(user) = sudo_user() else {
        return client::resolve(mode, installable);
    };
    let Ok(exe) = std::env::current_exe() else {
        return client::Resolved::Pass("no executable path".into());
    };
    let mut command = Command::new(exe);
    command
        .args(["--penix-resolve", mode, installable])
        .env("HOME", &user.home)
        .env("USER", user.name.to_string_lossy().as_ref())
        .env_remove("TMPDIR")
        .env_remove("XDG_RUNTIME_DIR")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let (uid, gid, name) = (user.uid, user.gid, user.name.clone());
    unsafe {
        command.pre_exec(move || {
            if libc::initgroups(name.as_ptr(), gid as _) != 0
                || libc::setgid(gid) != 0
                || libc::setuid(uid) != 0
            {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    match command.output() {
        Ok(out) if out.status.success() => {
            client::Resolved::decode(String::from_utf8_lossy(&out.stdout).trim_end_matches('\n'))
        }
        _ => client::Resolved::Pass("resolving as the sudo user failed".into()),
    }
}

fn accelerated() -> bool {
    std::env::var_os("PENIX_EVALD").is_none_or(|v| v != "0")
        && std::env::var_os("NIX_CONFIG").is_none_or(|v| v.is_empty())
}

fn real_nix(args: &[String]) -> ExitCode {
    let error = Command::new(REAL_NIX).arg0("nix").args(args).exec();
    eprintln!("penix: {REAL_NIX}: {error}");
    ExitCode::from(127)
}

fn main() -> ExitCode {
    let name = std::env::args_os()
        .next()
        .and_then(|arg0| {
            std::path::Path::new(&arg0)
                .file_name()
                .map(|name| name.to_owned())
        })
        .unwrap_or_default();
    if name != "nix" && name != "penix-nix" {
        let error = Command::new(REAL_NIX)
            .arg0(name)
            .args(std::env::args_os().skip(1))
            .exec();
        eprintln!("penix: {REAL_NIX}: {error}");
        return ExitCode::from(127);
    }
    let Some(args) = std::env::args_os()
        .skip(1)
        .map(|arg| arg.into_string().ok())
        .collect::<Option<Vec<String>>>()
    else {
        let args: Vec<_> = std::env::args_os().skip(1).collect();
        let error = Command::new(REAL_NIX).arg0("nix").args(args).exec();
        eprintln!("penix: {REAL_NIX}: {error}");
        return ExitCode::from(127);
    };
    if let [flag, mode, installable] = args.as_slice()
        && flag == "--penix-resolve"
    {
        println!("{}", client::resolve(mode, installable).encode());
        return ExitCode::SUCCESS;
    }
    let Some(plan) = accelerated().then(|| plan(&args)).flatten() else {
        return real_nix(&args);
    };
    match plan {
        Plan::Build { installable } => {
            let target = installable.map_or(".", |ix| args[ix].as_str());
            match resolve("build", target) {
                client::Resolved::Build { drv, outputs } => {
                    let mut args = args.clone();
                    let derived = format!("{drv}^{outputs}");
                    match installable {
                        Some(ix) => args[ix] = derived,
                        None => args.push(derived),
                    }
                    real_nix(&args)
                }
                _ => real_nix(&args),
            }
        }
        Plan::Raw { installable } => match resolve("raw", &args[installable]) {
            client::Resolved::Raw(value) => {
                let mut stdout = std::io::stdout().lock();
                if stdout
                    .write_all(value.as_bytes())
                    .and_then(|()| stdout.flush())
                    .is_err()
                {
                    return ExitCode::FAILURE;
                }
                ExitCode::SUCCESS
            }
            _ => real_nix(&args),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::{Plan, plan};

    fn args(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn only_flake_builds_and_raw_evals_with_evaluation_neutral_flags_are_resolved() {
        assert_eq!(
            plan(&args("build .#hello --no-link -o out -L")),
            Some(Plan::Build {
                installable: Some(1)
            })
        );
        assert_eq!(
            plan(&args("build")),
            Some(Plan::Build { installable: None })
        );
        assert_eq!(
            plan(&args("eval --raw nixpkgs#hello.name")),
            Some(Plan::Raw { installable: 2 })
        );
        let darwin_rebuild: Vec<String> = [
            "--extra-experimental-features",
            "nix-command flakes",
            "build",
            "--json",
            "--no-link",
            "--",
            "/etc/config#darwinConfigurations.mac.system",
        ]
        .map(str::to_owned)
        .to_vec();
        assert_eq!(
            plan(&darwin_rebuild),
            Some(Plan::Build {
                installable: Some(6)
            })
        );
        let other_feature: Vec<String> = [
            "--extra-experimental-features",
            "ca-derivations",
            "build",
            ".#a",
        ]
        .map(str::to_owned)
        .to_vec();
        assert_eq!(plan(&other_feature), None);
        for passed in [
            "build -- .#a .#b",
            "build .#a -- .#b",
            "build --",
            "eval nixpkgs#hello.name",
            "eval --json .#x",
            "build .#a .#b",
            "build --impure .#a",
            "build --override-input nixpkgs . .#a",
            "build -f . hello",
            "build .#a^dev",
            "build /nix/store/abc-x.drv^out",
            "build nixpkgs",
            "build -o",
            "run .#a",
            "--option x y build .#a",
        ] {
            assert_eq!(plan(&args(passed)), None, "{passed}");
        }
    }
}
