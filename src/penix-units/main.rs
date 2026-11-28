//! Builds a NixOS systemd unit directory from a spec, producing the same tree
//! as nixpkgs' `generateUnits` shell script in one process instead of one
//! process per symlink.
//!
//! The spec (`$specPath`) holds one tab-separated record per line, applied in
//! order:
//!
//! - `typedir NAME`: directory under `etc/systemd` and `lib/systemd` in packages
//! - `collisions deny`: fail instead of turning a second unit into a drop-in
//! - `upstream PATH`: link or copy an upstream unit
//! - `wants PATH`: copy an upstream `.wants` directory, dropping dangling links
//! - `packages PATH...`: link every unit the packages provide
//! - `detect UNITDIR`: add a unit, as a drop-in if one of that name exists
//! - `dropin UNITDIR`: add a unit as a drop-in
//! - `alias NAME ALIAS`: `ln -sfn NAME $out/ALIAS`
//! - `dep SUFFIX NAME OTHER`: link NAME into `OTHER.SUFFIX`
//! - `link TARGET PATH`: `ln -s TARGET $out/PATH`

use std::env;
use std::ffi::OsStr;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

type Result<T = ()> = std::result::Result<T, String>;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("penix-units: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result {
    let spec_path = env::var_os("specPath").ok_or("specPath is not set")?;
    let out = PathBuf::from(env::var_os("out").ok_or("out is not set")?);
    let spec = fs::read_to_string(&spec_path).map_err(|e| format!("reading the spec: {e}"))?;
    fs::create_dir_all(&out).map_err(|e| format!("creating {}: {e}", out.display()))?;

    let mut type_dir = String::from("system");
    let mut allow_collisions = true;
    for line in spec.lines().filter(|line| !line.is_empty()) {
        let fields: Vec<&str> = line.split('\t').collect();
        match fields.as_slice() {
            ["typedir", name] => type_dir = (*name).to_owned(),
            ["collisions", "deny"] => allow_collisions = false,
            ["upstream", unit] => upstream(&out, Path::new(unit))?,
            ["wants", dir] => wants(&out, Path::new(dir))?,
            ["packages", packages @ ..] => link_packages(&out, &type_dir, packages)?,
            ["detect", unit] => detect(&out, Path::new(unit), allow_collisions)?,
            ["dropin", unit] => {
                let name = unit_name(Path::new(unit))?;
                dropin(&out, Path::new(unit), &name)?
            }
            ["alias", name, alias] => force_link(Path::new(name), &out.join(alias))?,
            ["dep", suffix, name, other] => {
                let dir = out.join(format!("{other}.{suffix}"));
                mkdir_p(&dir)?;
                force_link(&Path::new("..").join(name), &dir.join(name))?
            }
            ["link", target, path] => link(Path::new(target), &out.join(path))?,
            _ => return Err(format!("unrecognised spec line: {line}")),
        }
    }
    Ok(())
}

fn upstream(out: &Path, unit: &Path) -> Result {
    if !unit.exists() {
        return Err(format!("missing {}", unit.display()));
    }
    let dest = out.join(file_name(unit)?);
    match fs::read_link(unit) {
        Ok(target) if target.as_os_str().as_encoded_bytes().starts_with(b"../") => {
            let resolved =
                fs::canonicalize(unit).map_err(|e| format!("{}: {e}", unit.display()))?;
            link(&resolved, &out.join(file_name(&resolved)?))
        }
        Ok(target) => link(&target, &dest),
        Err(_) => link(unit, &dest),
    }
}

fn wants(out: &Path, dir: &Path) -> Result {
    if !dir.exists() {
        return Err(format!("missing {}", dir.display()));
    }
    let dest = out.join(file_name(dir)?);
    fs::create_dir(&dest).map_err(|e| format!("mkdir {}: {e}", dest.display()))?;
    for entry in glob(dir) {
        let copy = dest.join(file_name(&entry)?);
        match fs::read_link(&entry) {
            Ok(target) => link(&target, &copy)?,
            Err(_) if entry.is_dir() => return Err(format!("{} is a directory", entry.display())),
            Err(_) => {
                fs::copy(&entry, &copy).map_err(|e| format!("copying {}: {e}", entry.display()))?;
            }
        }
        if !copy.exists() {
            fs::remove_file(&copy).map_err(|e| format!("removing {}: {e}", copy.display()))?;
        }
    }
    Ok(())
}

fn link_packages(out: &Path, type_dir: &str, packages: &[&str]) -> Result {
    for package in bash_assoc_order(packages) {
        let package = Path::new(package);
        let units = glob(&package.join("etc/systemd").join(type_dir))
            .into_iter()
            .chain(glob(&package.join("lib/systemd").join(type_dir)));
        for unit in units {
            if unit.as_os_str().as_encoded_bytes().ends_with(b"wants") {
                continue;
            }
            let dest = out.join(file_name(&unit)?);
            if unit.is_dir() {
                mkdir_p(&dest)?;
                lndir(&unit, &dest);
            } else {
                link(&unit, &dest)?;
            }
        }
    }
    Ok(())
}

fn detect(out: &Path, unit: &Path, allow_collisions: bool) -> Result {
    let name = unit_name(unit)?;
    let source = unit.join(&name);
    let dest = out.join(&name);
    if !dest.exists() {
        return force_link(&source, &dest);
    }
    if fs::canonicalize(&source).is_ok_and(|path| path == Path::new("/dev/null")) {
        return force_link(Path::new("/dev/null"), &dest);
    }
    if !allow_collisions {
        return Err(format!(
            "Found multiple derivations configuring {}!",
            name.display()
        ));
    }
    dropin(out, unit, &name)
}

fn dropin(out: &Path, unit: &Path, name: &OsStr) -> Result {
    let mut dir_name = name.to_owned();
    dir_name.push(".d");
    let dir = out.join(dir_name);
    mkdir_p(&dir)?;
    link(&unit.join(name), &dir.join("overrides.conf"))
}

fn unit_name(unit: &Path) -> Result<std::ffi::OsString> {
    let mut entries = glob(unit).into_iter();
    match (entries.next(), entries.next()) {
        (Some(only), None) => Ok(file_name(&only)?.to_owned()),
        _ => Err(format!(
            "{} must hold exactly one unit file",
            unit.display()
        )),
    }
}

fn lndir(from: &Path, to: &Path) {
    const SKIPPED: [&str; 8] = [
        ".git",
        ".hg",
        ".svn",
        "BitKeeper",
        "RCS",
        "SCCS",
        "CVS",
        "CVS.adm",
    ];
    let Ok(entries) = fs::read_dir(from) else {
        eprintln!("{}: Cannot opendir", from.display());
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if name.as_encoded_bytes().ends_with(b"~") {
            continue;
        }
        let source = from.join(&name);
        let dest = to.join(&name);
        let Ok(metadata) = fs::symlink_metadata(&source) else {
            continue;
        };
        if metadata.is_dir() {
            if SKIPPED.iter().any(|skipped| name == OsStr::new(skipped)) {
                continue;
            }
            match fs::symlink_metadata(&dest) {
                Ok(existing) if existing.is_dir() => lndir(&source, &dest),
                Ok(_) => eprintln!("{}: is a link instead of a directory", dest.display()),
                Err(_) => match fs::create_dir(&dest) {
                    Ok(()) => lndir(&source, &dest),
                    Err(e) => eprintln!("{}: {e}", dest.display()),
                },
            }
            continue;
        }
        if fs::symlink_metadata(&dest).is_ok_and(|existing| existing.is_symlink()) {
            continue;
        }
        let target = fs::read_link(&source).unwrap_or(source);
        if let Err(e) = symlink(&target, &dest) {
            eprintln!("{}: {e}", dest.display());
        }
    }
}

fn bash_assoc_order<'a>(keys: &[&'a str]) -> Vec<&'a str> {
    let mut buckets: Vec<Vec<&str>> = vec![Vec::new(); 1024];
    for &key in keys {
        let bucket = &mut buckets[(fnv1(key) & 1023) as usize];
        if !bucket.contains(&key) {
            bucket.insert(0, key);
        }
    }
    buckets.into_iter().flatten().collect()
}

fn fnv1(key: &str) -> u32 {
    key.bytes().fold(2_166_136_261, |hash: u32, byte| {
        hash.wrapping_mul(16_777_619) ^ u32::from(byte)
    })
}

fn glob(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .filter(|entry| !entry.file_name().as_encoded_bytes().starts_with(b"."))
        .map(|entry| entry.path())
        .collect();
    paths.sort_by(|a, b| {
        a.as_os_str()
            .as_encoded_bytes()
            .cmp(b.as_os_str().as_encoded_bytes())
    });
    paths
}

fn link(target: &Path, dest: &Path) -> Result {
    symlink(target, dest).map_err(|e| format!("ln -s {} {}: {e}", target.display(), dest.display()))
}

fn force_link(target: &Path, dest: &Path) -> Result {
    let dest = match fs::symlink_metadata(dest) {
        Ok(existing) if existing.is_dir() => dest.join(file_name(target)?),
        _ => dest.to_owned(),
    };
    match fs::remove_file(&dest) {
        Err(e) if e.kind() != ErrorKind::NotFound => {
            return Err(format!("removing {}: {e}", dest.display()));
        }
        _ => {}
    }
    link(target, &dest)
}

fn mkdir_p(dir: &Path) -> Result {
    fs::create_dir_all(dir).map_err(|e| format!("mkdir -p {}: {e}", dir.display()))
}

fn file_name(path: &Path) -> Result<&OsStr> {
    path.file_name()
        .ok_or_else(|| format!("{} has no file name", path.display()))
}
