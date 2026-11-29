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
    "--no-warn-dirty",
];
const COMMON_OPTIONS: &[&str] = &["--log-format"];

#[derive(Debug, PartialEq)]
enum Plan {
    Build {
        installables: Vec<usize>,
    },
    Raw {
        installable: usize,
    },
    Json {
        installable: usize,
    },
    Print {
        installable: usize,
        apply: Option<usize>,
    },
    Develop {
        installable: Option<usize>,
        insert_at: usize,
    },
    Run {
        installable: Option<usize>,
        program_args: usize,
    },
}

#[derive(Clone, Copy, PartialEq)]
enum Subcommand {
    Build,
    Shell,
    Develop,
    Run,
    Eval,
    PrintDevEnv,
    PathInfo,
    Log,
}

const SHELL_SWITCHES: &[&str] = &[
    "-L",
    "--print-build-logs",
    "--keep-going",
    "-K",
    "--keep-failed",
    "--fallback",
    "--ignore-environment",
];
const SHELL_OPTIONS: &[&str] = &["-j", "--max-jobs", "--cores", "--keep", "--unset"];
const DEVELOP_SWITCHES: &[&str] = &[
    "-L",
    "--print-build-logs",
    "--keep-going",
    "-K",
    "--keep-failed",
    "--fallback",
    "--ignore-environment",
    "--unpack",
    "--configure",
    "--build",
    "--check",
    "--install",
    "--installcheck",
];
const PRINT_DEV_ENV_SWITCHES: &[&str] = &["--json"];
const PRINT_DEV_ENV_OPTIONS: &[&str] = &["--profile"];
const PATH_INFO_SWITCHES: &[&str] = &[
    "--json",
    "-r",
    "--recursive",
    "-s",
    "--size",
    "-S",
    "--closure-size",
    "-h",
    "--human-readable",
    "--sigs",
];
const DEVELOP_OPTIONS: &[&str] = &[
    "-j",
    "--max-jobs",
    "--cores",
    "--keep",
    "--unset",
    "--phase",
];

fn neutral_features(value: &str) -> bool {
    value
        .split_whitespace()
        .all(|feature| feature == "nix-command" || feature == "flakes")
}

fn flake_installable(target: &str) -> bool {
    (target == "." || target.contains('#'))
        && !target.contains('^')
        && !target.starts_with("/nix/store/")
}

/// What to do, and where the `--override-input INPUT FLAKE` triples are.
fn plan(args: &[String]) -> Option<(Plan, Vec<usize>)> {
    let mut i = 0;
    loop {
        match args.get(i).map(String::as_str) {
            Some("--extra-experimental-features") if neutral_features(args.get(i + 1)?) => i += 2,
            Some("--no-warn-dirty") => i += 1,
            Some("--option") if client::NEUTRAL_SETTINGS.contains(&args.get(i + 1)?.as_str()) => {
                args.get(i + 2)?;
                i += 3;
            }
            Some("--extra-experimental-features" | "--option") => return None,
            _ => break,
        }
    }
    let mut overrides = Vec::new();
    let subcommand = match args.get(i)?.as_str() {
        "build" => Subcommand::Build,
        "shell" => Subcommand::Shell,
        "develop" => Subcommand::Develop,
        "run" => Subcommand::Run,
        "eval" => Subcommand::Eval,
        "print-dev-env" => Subcommand::PrintDevEnv,
        "path-info" => Subcommand::PathInfo,
        "log" => Subcommand::Log,
        _ => return None,
    };
    let (switches, options): (&[&str], &[&str]) = match subcommand {
        Subcommand::Build => (BUILD_SWITCHES, BUILD_OPTIONS),
        Subcommand::Shell => (SHELL_SWITCHES, SHELL_OPTIONS),
        Subcommand::Develop => (DEVELOP_SWITCHES, DEVELOP_OPTIONS),
        Subcommand::PrintDevEnv => (PRINT_DEV_ENV_SWITCHES, PRINT_DEV_ENV_OPTIONS),
        Subcommand::PathInfo => (PATH_INFO_SWITCHES, &[]),
        Subcommand::Eval => (&[], &["--apply"]),
        Subcommand::Run | Subcommand::Log => (&[], &[]),
    };
    i += 1;
    let mut installables = Vec::new();
    let mut output = None;
    let mut apply = None;
    let mut command_at = None;
    let mut program_args = None;
    while i < args.len() {
        let arg = args[i].as_str();
        let takes_command = matches!(subcommand, Subcommand::Shell | Subcommand::Develop);
        if takes_command && (arg == "-c" || arg == "--command") {
            args.get(i + 1)?;
            command_at = Some(i);
            break;
        }
        if subcommand == Subcommand::Run && !installables.is_empty() {
            program_args = Some(if arg == "--" { i + 1 } else { i });
            if arg != "--" && args[i..].iter().any(|a| a.starts_with('-')) {
                return None;
            }
            break;
        }
        if arg == "--" {
            if matches!(subcommand, Subcommand::Build | Subcommand::Eval) {
                if i + 2 != args.len() || !installables.is_empty() {
                    return None;
                }
                installables.push(i + 1);
                break;
            }
            return None;
        }
        if arg == "--extra-experimental-features" {
            if !neutral_features(args.get(i + 1)?) {
                return None;
            }
            i += 2;
            continue;
        }
        if arg == "--option" {
            if !client::NEUTRAL_SETTINGS.contains(&args.get(i + 1)?.as_str()) {
                return None;
            }
            args.get(i + 2)?;
            i += 3;
            continue;
        }
        if arg == "--override-input" && subcommand != Subcommand::Run {
            args.get(i + 2)?;
            overrides.push(i);
            i += 3;
            continue;
        }
        if subcommand == Subcommand::Eval && arg == "--apply" {
            args.get(i + 1)?;
            if apply.replace(i + 1).is_some() {
                return None;
            }
            i += 2;
            continue;
        }
        if COMMON_OPTIONS.contains(&arg) || options.contains(&arg) {
            args.get(i + 1)?;
            i += 2;
            continue;
        }
        if COMMON_SWITCHES.contains(&arg) || switches.contains(&arg) {
        } else if subcommand == Subcommand::Eval && (arg == "--raw" || arg == "--json") {
            if output.replace(arg).is_some() {
                return None;
            }
        } else if arg.starts_with('-') {
            return None;
        } else {
            installables.push(i);
        }
        i += 1;
    }
    if !installables.iter().all(|&ix| flake_installable(&args[ix])) {
        return None;
    }
    let plan = match subcommand {
        Subcommand::Build => Some(Plan::Build { installables }),
        Subcommand::Shell if !installables.is_empty() => Some(Plan::Build { installables }),
        Subcommand::Shell => None,
        Subcommand::Develop if installables.len() <= 1 => Some(Plan::Develop {
            installable: installables.first().copied(),
            insert_at: command_at.unwrap_or(args.len()),
        }),
        Subcommand::Develop => None,
        Subcommand::Run if installables.len() <= 1 => Some(Plan::Run {
            installable: installables.first().copied(),
            program_args: program_args.unwrap_or(args.len()),
        }),
        Subcommand::Run => None,
        Subcommand::Eval => match (installables.as_slice(), output, apply) {
            ([installable], Some("--raw"), None) => Some(Plan::Raw {
                installable: *installable,
            }),
            ([installable], Some("--json"), None) => Some(Plan::Json {
                installable: *installable,
            }),
            ([installable], None, apply) if overrides.is_empty() => Some(Plan::Print {
                installable: *installable,
                apply,
            }),
            _ => None,
        },
        Subcommand::PrintDevEnv if installables.len() <= 1 => Some(Plan::Develop {
            installable: installables.first().copied(),
            insert_at: args.len(),
        }),
        Subcommand::PrintDevEnv => None,
        Subcommand::PathInfo if !installables.is_empty() => Some(Plan::Build { installables }),
        Subcommand::Log if installables.len() == 1 => Some(Plan::Build { installables }),
        Subcommand::PathInfo | Subcommand::Log => None,
    };
    plan.map(|plan| (plan, overrides))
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

fn resolve_many(
    mode: &str,
    overrides: &[(&str, &str)],
    installables: &[&str],
) -> Vec<client::Resolved> {
    let Some(user) = sudo_user() else {
        return client::resolve_many(mode, overrides, installables);
    };
    let pass = |reason: &str| {
        installables
            .iter()
            .map(|_| client::Resolved::Pass(reason.into()))
            .collect()
    };
    let Ok(exe) = std::env::current_exe() else {
        return pass("no executable path");
    };
    let mut command = Command::new(exe);
    command
        .args(["--penix-resolve", mode, &overrides.len().to_string()])
        .args(overrides.iter().flat_map(|(input, flake)| [input, flake]))
        .args(installables)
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
            let answers: Vec<client::Resolved> = String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(client::Resolved::decode)
                .collect();
            if answers.len() == installables.len() {
                answers
            } else {
                pass("resolving as the sudo user gave the wrong number of answers")
            }
        }
        _ => pass("resolving as the sudo user failed"),
    }
}

fn resolve(mode: &str, overrides: &[(&str, &str)], installable: &str) -> client::Resolved {
    resolve_many(mode, overrides, &[installable])
        .pop()
        .unwrap_or_else(|| client::Resolved::Pass("no answer".into()))
}

/// The arguments without the `--override-input` triples at `overrides`.
fn without_overrides(args: &[String], overrides: &[usize]) -> Vec<String> {
    args.iter()
        .enumerate()
        .filter(|(i, _)| !overrides.iter().any(|&o| (o..o + 3).contains(i)))
        .map(|(_, arg)| arg.clone())
        .collect()
}

fn accelerated() -> bool {
    std::env::var_os("PENIX_EVALD").is_none_or(|v| v != "0")
        && std::env::var("NIX_CONFIG").map_or(true, |config| client::neutral_config(&config))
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
    if let [flag, mode, count, rest @ ..] = args.as_slice()
        && flag == "--penix-resolve"
    {
        let Some(count) = count.parse::<usize>().ok().filter(|&n| rest.len() >= 2 * n) else {
            return ExitCode::from(2);
        };
        let (pairs, installables) = rest.split_at(2 * count);
        let overrides: Vec<(&str, &str)> = pairs
            .chunks(2)
            .map(|pair| (pair[0].as_str(), pair[1].as_str()))
            .collect();
        let installables: Vec<&str> = installables.iter().map(String::as_str).collect();
        for answer in client::resolve_many(mode, &overrides, &installables) {
            println!("{}", answer.encode());
        }
        return ExitCode::SUCCESS;
    }
    let Some((plan, override_at)) = accelerated().then(|| plan(&args)).flatten() else {
        return real_nix(&args);
    };
    let overrides: Vec<(&str, &str)> = override_at
        .iter()
        .map(|&i| (args[i + 1].as_str(), args[i + 2].as_str()))
        .collect();
    let overrides = overrides.as_slice();
    match plan {
        Plan::Build { installables } => {
            let mut built = args.clone();
            let targets: Vec<Option<usize>> = if installables.is_empty() {
                vec![None]
            } else {
                installables.into_iter().map(Some).collect()
            };
            let names: Vec<&str> = targets
                .iter()
                .map(|target| target.map_or(".", |ix| args[ix].as_str()))
                .collect();
            let mut derived = Vec::new();
            for (target, answer) in targets.iter().zip(resolve_many("build", overrides, &names)) {
                match answer {
                    client::Resolved::Build { drv, outputs } => {
                        derived.push((*target, format!("{drv}^{outputs}")))
                    }
                    _ => return real_nix(&args),
                }
            }
            for (target, path) in derived {
                match target {
                    Some(ix) => built[ix] = path,
                    None => built.push(path),
                }
            }
            real_nix(&without_overrides(&built, &override_at))
        }
        Plan::Raw { installable } => match resolve("raw", overrides, &args[installable]) {
            client::Resolved::Raw(value) => print_out(&value),
            _ => real_nix(&args),
        },
        Plan::Print { installable, apply } => {
            match client::print(&args[installable], apply.map(|ix| args[ix].as_str())) {
                client::Resolved::Raw(value) => print_out(&format!("{value}\n")),
                _ => real_nix(&args),
            }
        }
        Plan::Json { installable } => match resolve("json", overrides, &args[installable]) {
            client::Resolved::Raw(value) => print_out(&format!("{value}\n")),
            _ => real_nix(&args),
        },
        Plan::Develop {
            installable,
            insert_at,
        } => {
            let target = installable.map_or(".", |ix| args[ix].as_str());
            match resolve("develop", overrides, target) {
                client::Resolved::Build { drv, .. } => {
                    let mut built = args.clone();
                    match installable {
                        Some(ix) => built[ix] = drv,
                        None => built.insert(insert_at, drv),
                    }
                    real_nix(&without_overrides(&built, &override_at))
                }
                _ => real_nix(&args),
            }
        }
        Plan::Run {
            installable,
            program_args,
        } => {
            let target = installable.map_or(".", |ix| args[ix].as_str());
            let client::Resolved::Run { program, context } = resolve("run", overrides, target)
            else {
                return real_nix(&args);
            };
            if !context.is_empty() {
                let features: Vec<&String> = args
                    .windows(2)
                    .take_while(|pair| pair[0] != "run")
                    .filter(|pair| pair[0] == "--extra-experimental-features")
                    .flat_map(|pair| pair.iter())
                    .collect();
                let status = Command::new(REAL_NIX)
                    .arg0("nix")
                    .args(features)
                    .args(["build", "--no-link"])
                    .args(&context)
                    .status();
                match status {
                    Ok(status) if status.success() => {}
                    Ok(status) => return ExitCode::from(status.code().unwrap_or(1) as u8),
                    Err(_) => return real_nix(&args),
                }
            }
            let error = Command::new(&program)
                .arg0(&program)
                .args(&args[program_args.min(args.len())..])
                .exec();
            eprintln!("error: unable to execute '{program}': {error}");
            ExitCode::from(1)
        }
    }
}

fn print_out(text: &str) -> ExitCode {
    let mut stdout = std::io::stdout().lock();
    if stdout
        .write_all(text.as_bytes())
        .and_then(|()| stdout.flush())
        .is_err()
    {
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::Plan;

    fn args(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_owned).collect()
    }

    fn plan(args: &[String]) -> Option<Plan> {
        super::plan(args).map(|(plan, _)| plan)
    }

    #[test]
    fn commands_are_resolved_only_with_flake_installables_and_neutral_flags() {
        assert_eq!(
            plan(&args("build .#hello --no-link -o out -L")),
            Some(Plan::Build {
                installables: vec![1]
            })
        );
        assert_eq!(
            plan(&args("build")),
            Some(Plan::Build {
                installables: vec![]
            })
        );
        assert_eq!(
            plan(&args("build .#a .#b")),
            Some(Plan::Build {
                installables: vec![1, 2]
            })
        );
        assert_eq!(
            plan(&args("shell nixpkgs#jq nixpkgs#git -c jq --version")),
            Some(Plan::Build {
                installables: vec![1, 2]
            })
        );
        assert_eq!(
            plan(&args("eval --raw nixpkgs#hello.name")),
            Some(Plan::Raw { installable: 2 })
        );
        assert_eq!(
            plan(&args("eval --json .#x")),
            Some(Plan::Json { installable: 2 })
        );
        assert_eq!(
            plan(&args("develop")),
            Some(Plan::Develop {
                installable: None,
                insert_at: 1
            })
        );
        assert_eq!(
            plan(&args("develop .#rust -c cargo build --release")),
            Some(Plan::Develop {
                installable: Some(1),
                insert_at: 2
            })
        );
        assert_eq!(
            plan(&args("develop -c make")),
            Some(Plan::Develop {
                installable: None,
                insert_at: 1
            })
        );
        assert_eq!(
            plan(&args("run .#tool -- --flag x")),
            Some(Plan::Run {
                installable: Some(1),
                program_args: 3
            })
        );
        assert_eq!(
            plan(&args("run nixpkgs#hello world")),
            Some(Plan::Run {
                installable: Some(1),
                program_args: 2
            })
        );
        assert_eq!(
            plan(&args("run .#a .#b")),
            Some(Plan::Run {
                installable: Some(1),
                program_args: 2
            })
        );
        assert_eq!(
            plan(&args("run")),
            Some(Plan::Run {
                installable: None,
                program_args: 1
            })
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
                installables: vec![6]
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
        let deploy = args(
            "build --no-link --print-out-paths --option connect-timeout 10 --override-input cfg path:/tmp/c /etc/nixos#nixosConfigurations.nixos.config.system.build.toplevel",
        );
        assert_eq!(
            super::plan(&deploy),
            Some((
                Plan::Build {
                    installables: vec![9]
                },
                vec![6]
            ))
        );
        assert_eq!(
            super::without_overrides(&deploy, &[6]),
            args(
                "build --no-link --print-out-paths --option connect-timeout 10 /etc/nixos#nixosConfigurations.nixos.config.system.build.toplevel"
            )
        );
        let tool = |line: &[&str]| plan(&line.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>());
        assert_eq!(
            tool(&[
                "--extra-experimental-features",
                "nix-command flakes",
                "build",
                "--print-out-paths",
                "/etc/nixos#nixosConfigurations.\"host\".config.system.build.toplevel",
                "--no-link",
            ]),
            Some(Plan::Build {
                installables: vec![4]
            }),
            "nixos-rebuild"
        );
        assert_eq!(
            tool(&[
                "build",
                "/home/u/.config/home-manager#homeConfigurations.\"u@h\".activationPackage",
                "--out-link",
                "/tmp/gen",
                "--print-build-logs",
            ]),
            Some(Plan::Build {
                installables: vec![1]
            }),
            "home-manager build"
        );
        assert_eq!(
            tool(&[
                "eval",
                "/home/u/.config/home-manager#homeConfigurations",
                "--apply",
                "x: x ? \"u@h\"",
            ]),
            Some(Plan::Print {
                installable: 1,
                apply: Some(3)
            }),
            "home-manager's configuration lookup"
        );
        assert_eq!(
            tool(&[
                "--no-warn-dirty",
                "--extra-experimental-features",
                "nix-command flakes",
                "print-dev-env",
                "--profile",
                "/tmp/profile",
                ".#",
            ]),
            Some(Plan::Develop {
                installable: Some(6),
                insert_at: 7
            }),
            "nix-direnv"
        );
        assert_eq!(
            plan(&args("eval .#x")),
            Some(Plan::Print {
                installable: 1,
                apply: None
            })
        );
        assert_eq!(
            plan(&args("path-info -S .#a .#b")),
            Some(Plan::Build {
                installables: vec![2, 3]
            })
        );
        assert_eq!(
            plan(&args("log .#a")),
            Some(Plan::Build {
                installables: vec![1]
            })
        );
        for passed in [
            "eval --raw .#x --apply f",
            "eval .#x --apply f --apply g",
            "eval --override-input a b .#x",
            "print-dev-env .#a .#b",
            "path-info --derivation .#a",
            "path-info",
            "log .#a .#b",
            "flake check",
            "build .#a -- .#b",
            "build --",
            "eval --raw --json .#x",
            "build --impure .#a",
            "build -f . hello",
            "build .#a^dev",
            "build /nix/store/abc-x.drv^out",
            "build nixpkgs",
            "build -o",
            "shell",
            "shell -k HOME nixpkgs#jq",
            "shell -c",
            "develop .#a .#b",
            "develop --impure",
            "develop --redirect .#a /tmp",
            "run .#tool --flag",
            "run --impure .#a",
            "--option x y build .#a",
            "build --option pure-eval false .#a",
            "run --override-input nixpkgs . .#a",
            "profile install .#a",
        ] {
            assert_eq!(plan(&args(passed)), None, "{passed}");
        }
    }
}
