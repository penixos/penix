#[path = "../client.rs"]
#[allow(dead_code)]
mod client;

use std::process::{Command, ExitCode, Stdio};
use std::time::Instant;

const USAGE: &str = "\
usage: penixos-rebuild <action> [--flake REF] [--host NAME]

actions:
  switch        build, make it the boot default and activate it now
  boot          build and make it the boot default
  test          build and activate it now, without changing the boot default
  build         build only and print the system path
  dry-activate  build and show what activating it would change
  rollback      switch to the previous system generation

  --flake REF   configuration flake (default: /etc/penixos)
  --host NAME   nixosConfigurations attribute (default: this machine's hostname)

Evaluation goes through penix-evald, which keeps nixpkgs evaluated between
rebuilds; if it cannot be reached, plain `nix` evaluates instead. Run as root
on a configuration directory someone else owns, evaluation runs as its owner
and only building and activating run as root.
";

const PROFILE: &str = "/nix/var/nix/profiles/system";

fn run(program: &str, args: &[&str]) -> Result<(), String> {
    let status = Command::new(program)
        .args(args)
        .status()
        .map_err(|e| format!("{program}: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{program} {} failed ({status})", args.join(" ")))
    }
}

fn output(program: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(program)
        .args(args)
        .stderr(Stdio::inherit())
        .output()
        .map_err(|e| format!("{program}: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
    } else {
        Err(format!(
            "{program} {} failed ({})",
            args.join(" "),
            out.status
        ))
    }
}

fn hostname() -> Result<String, String> {
    let mut buf = [0u8; 256];
    let rc = unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) };
    if rc != 0 {
        return Err("cannot read the hostname; pass --host".into());
    }
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    Ok(String::from_utf8_lossy(&buf[..end]).into_owned())
}

struct Owner {
    uid: libc::uid_t,
    gid: libc::gid_t,
    name: std::ffi::CString,
    home: std::ffi::OsString,
}

fn flake_owner(flake: &str) -> Option<Owner> {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
    if unsafe { libc::getuid() } != 0 {
        return None;
    }
    let dir = flake
        .strip_prefix("path:")
        .or_else(|| flake.strip_prefix("git+file://"))
        .unwrap_or(flake);
    let uid = std::fs::metadata(dir).ok()?.uid();
    if uid == 0 {
        return None;
    }
    let entry = unsafe { libc::getpwuid(uid) };
    if entry.is_null() {
        return None;
    }
    let entry = unsafe { &*entry };
    let name = unsafe { std::ffi::CStr::from_ptr(entry.pw_name) }.to_owned();
    let home = unsafe { std::ffi::CStr::from_ptr(entry.pw_dir) };
    Some(Owner {
        uid,
        gid: entry.pw_gid,
        name,
        home: std::ffi::OsStr::from_bytes(home.to_bytes()).to_owned(),
    })
}

fn as_owner(command: &mut Command, owner: &Owner) {
    use std::os::unix::process::CommandExt;
    let runtime = format!("/run/user/{}", owner.uid);
    command
        .env("HOME", &owner.home)
        .env("USER", owner.name.to_string_lossy().as_ref());
    if std::path::Path::new(&runtime).is_dir() {
        command.env("XDG_RUNTIME_DIR", runtime);
    } else {
        command.env_remove("XDG_RUNTIME_DIR");
    }
    let (uid, gid, name) = (owner.uid, owner.gid, owner.name.clone());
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
}

fn evaluate_as(owner: &Owner, installable: &str) -> Result<String, String> {
    let evald = std::env::current_exe()
        .map_err(|e| e.to_string())?
        .with_file_name("penix-evald");
    let mut command = Command::new(evald);
    command.args(["eval", installable]).stderr(Stdio::inherit());
    as_owner(&mut command, owner);
    let out = command.output().map_err(|e| format!("penix-evald: {e}"))?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned());
    }
    eprintln!("penixos-rebuild: evaluating with nix instead");
    let mut command = Command::new("nix");
    command
        .args(["path-info", "--derivation", installable])
        .stderr(Stdio::inherit());
    as_owner(&mut command, owner);
    let out = command.output().map_err(|e| format!("nix: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
    } else {
        Err(format!(
            "nix path-info --derivation {installable} failed ({})",
            out.status
        ))
    }
}

fn evaluate(flake: &str, installable: &str) -> Result<String, String> {
    if let Some(owner) = flake_owner(flake) {
        return evaluate_as(&owner, installable);
    }
    match client::eval(installable) {
        Ok(drv) => Ok(drv),
        Err(e) if e.contains("evaluator did not start") || e.contains("starting the evaluator") => {
            eprintln!("penixos-rebuild: {e}; evaluating with nix instead");
            output("nix", &["path-info", "--derivation", installable])
        }
        Err(e) => Err(e),
    }
}

fn rebuild(action: &str, flake: &str, host: &str) -> Result<(), String> {
    if action == "rollback" {
        run("nix-env", &["--profile", PROFILE, "--rollback"])?;
        let system = std::fs::canonicalize(PROFILE).map_err(|e| format!("{PROFILE}: {e}"))?;
        let switch = system.join("bin/switch-to-configuration");
        return run(&switch.to_string_lossy(), &["switch"]);
    }
    let installable =
        format!("{flake}#nixosConfigurations.\"{host}\".config.system.build.toplevel");
    let started = Instant::now();
    let drv = evaluate(flake, &installable)?;
    let evaluated = Instant::now();
    let system = output(
        "nix",
        &[
            "build",
            "--no-link",
            "--print-out-paths",
            &format!("{drv}^*"),
        ],
    )?;
    let built = Instant::now();
    if matches!(action, "switch" | "boot") {
        run("nix-env", &["--profile", PROFILE, "--set", &system])?;
    }
    if action != "build" {
        run(&format!("{system}/bin/switch-to-configuration"), &[action])?;
    } else {
        println!("{system}");
    }
    let done = Instant::now();
    eprintln!(
        "penixos-rebuild: eval {:.2} s, build {:.2} s, {action} {:.2} s",
        (evaluated - started).as_secs_f64(),
        (built - evaluated).as_secs_f64(),
        (done - built).as_secs_f64()
    );
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(action) = args.first() else {
        eprint!("{USAGE}");
        return ExitCode::from(2);
    };
    if !matches!(
        action.as_str(),
        "switch" | "boot" | "test" | "build" | "dry-activate" | "rollback"
    ) {
        eprint!("{USAGE}");
        return ExitCode::from(2);
    }
    let mut flake = "/etc/penixos".to_owned();
    let mut host = None;
    let mut rest = args[1..].iter();
    while let Some(arg) = rest.next() {
        match (arg.as_str(), rest.next()) {
            ("--flake", Some(value)) => flake = value.clone(),
            ("--host", Some(value)) => host = Some(value.clone()),
            _ => {
                eprint!("{USAGE}");
                return ExitCode::from(2);
            }
        }
    }
    let result = host
        .map_or_else(hostname, Ok)
        .and_then(|host| rebuild(action, &flake, &host));
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("penixos-rebuild: {e}");
            ExitCode::from(1)
        }
    }
}
