//! Builds NixOS's `etc` tree from a spec, producing the same tree as the
//! shell script in nixpkgs' `nixos/modules/system/etc/etc.nix` in one process
//! instead of several per entry.
//!
//! The spec (`$specPath`) is a sequence of fields, each written as its length
//! in bytes, a `:` and the bytes, so a field can hold any string. Every five
//! fields are one entry, `SRC TARGET MODE USER GROUP`, applied in order; each
//! does what the script's `makeEtcEntry SRC TARGET MODE USER GROUP` does:
//!
//! - SRC containing `*`: `mkdir -p $out/etc/TARGET`, then for each word of SRC
//!   (split on whitespace) and each path the word expands to as a bash glob
//!   (sorted bytewise, the word itself when nothing matches), `ln -s PATH
//!   $out/etc/TARGET/`.
//! - Otherwise: `mkdir -p $out/etc/$(dirname TARGET)`; if `$out/etc/TARGET`
//!   does not exist (following links), `ln -s SRC $out/etc/TARGET`, else
//!   report the duplicate; then, unless MODE is `symlink`, write MODE, USER
//!   and GROUP to `TARGET.mode`, `.uid` and `.gid`.

use std::env;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

type Result<T = ()> = std::result::Result<T, String>;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("pnix-etc: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result {
    let spec_path = env::var_os("specPath").ok_or("specPath is not set")?;
    let out = PathBuf::from(env::var_os("out").ok_or("out is not set")?);
    let spec = fs::read_to_string(&spec_path).map_err(|e| format!("reading the spec: {e}"))?;
    let fields = fields(&spec)?;
    let etc = out.join("etc");
    mkdir_p(&etc)?;
    for record in fields.chunks(5) {
        match record {
            [src, target, mode, user, group] => entry(&etc, src, target, mode, user, group)?,
            _ => return Err(format!("the spec ends in a partial entry: {record:?}")),
        }
    }
    Ok(())
}

/// Splits a spec into its fields, each written as `LENGTH:BYTES`.
fn fields(mut spec: &str) -> Result<Vec<&str>> {
    let mut fields = Vec::new();
    while !spec.is_empty() {
        let (length, rest) = spec
            .split_once(':')
            .ok_or_else(|| format!("no length before {spec:?}"))?;
        let length: usize = length
            .parse()
            .map_err(|_| format!("bad field length {length:?}"))?;
        let field = rest
            .get(..length)
            .ok_or_else(|| format!("field shorter than {length} bytes: {rest:?}"))?;
        fields.push(field);
        spec = &rest[length..];
    }
    Ok(fields)
}

fn mkdir_p(path: &Path) -> Result {
    fs::create_dir_all(path).map_err(|e| format!("mkdir -p {}: {e}", path.display()))
}

fn ln_s(src: &Path, dest: &Path) -> Result {
    symlink(src, dest).map_err(|e| format!("ln -s {} {}: {e}", src.display(), dest.display()))
}

/// What `dirname` prints for a relative path.
fn dirname(target: &str) -> &str {
    let trimmed = target.trim_end_matches('/');
    if trimmed.is_empty() {
        return if target.is_empty() { "." } else { "/" };
    }
    match trimmed.rfind('/') {
        None => ".",
        Some(i) => {
            let parent = trimmed[..i].trim_end_matches('/');
            if parent.is_empty() { "/" } else { parent }
        }
    }
}

fn entry(etc: &Path, src: &str, target: &str, mode: &str, user: &str, group: &str) -> Result {
    let dest = etc.join(target);
    if src.contains('*') {
        mkdir_p(&dest)?;
        for word in src.split_ascii_whitespace() {
            for path in glob(word) {
                let name = Path::new(&path)
                    .file_name()
                    .ok_or_else(|| format!("ln -s {path} into {}: no file name", dest.display()))?;
                ln_s(Path::new(&path), &dest.join(name))?;
            }
        }
        return Ok(());
    }
    mkdir_p(&etc.join(dirname(target)))?;
    if fs::metadata(&dest).is_err() {
        ln_s(Path::new(src), &dest)?;
    } else {
        println!("duplicate entry {target} -> {src}");
        let existing = fs::read_link(&dest).unwrap_or_default();
        if existing.as_os_str().as_bytes() != src.as_bytes() {
            println!(
                "mismatched duplicate entry {} <-> {src}",
                existing.display()
            );
        }
    }
    if mode != "symlink" {
        for (suffix, value) in [("mode", mode), ("uid", user), ("gid", group)] {
            let path = etc.join(format!("{target}.{suffix}"));
            fs::write(&path, format!("{value}\n"))
                .map_err(|e| format!("writing {}: {e}", path.display()))?;
        }
    }
    Ok(())
}

fn has_magic(component: &str) -> bool {
    component.contains(['*', '?', '['])
}

/// Bash pathname expansion of one word: the matching paths sorted bytewise,
/// or the word itself when nothing matches.
fn glob(word: &str) -> Vec<String> {
    if !has_magic(word) {
        return vec![word.to_owned()];
    }
    let absolute = word.starts_with('/');
    let components: Vec<&str> = word.split('/').filter(|c| !c.is_empty()).collect();
    let mut found = vec![if absolute {
        "/".to_owned()
    } else {
        String::new()
    }];
    for component in &components {
        let mut next = Vec::new();
        for base in &found {
            let join = |name: &str| {
                if base.is_empty() {
                    name.to_owned()
                } else if base.ends_with('/') {
                    format!("{base}{name}")
                } else {
                    format!("{base}/{name}")
                }
            };
            if !has_magic(component) {
                let path = join(component);
                if fs::symlink_metadata(&path).is_ok() {
                    next.push(path);
                }
                continue;
            }
            let dir = if base.is_empty() { "." } else { base.as_str() };
            let Ok(entries) = fs::read_dir(dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let name = entry.file_name();
                let Some(name) = name.to_str() else {
                    continue;
                };
                if name.starts_with('.') && !component.starts_with('.') {
                    continue;
                }
                if fnmatch(component.as_bytes(), name.as_bytes()) {
                    next.push(join(name));
                }
            }
        }
        found = next;
    }
    let trailing_slash = word.ends_with('/') && word.len() > 1;
    let mut found: Vec<String> = found
        .into_iter()
        .filter(|p| !trailing_slash || fs::metadata(p).is_ok_and(|m| m.is_dir()))
        .map(|p| if trailing_slash { format!("{p}/") } else { p })
        .collect();
    if found.is_empty() || components.is_empty() {
        return vec![word.to_owned()];
    }
    found.sort_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
    found
}

/// Bash pattern matching of one path component: `*`, `?` and bracket
/// expressions with ranges and `!`/`^` negation; `\` quotes the next byte.
fn fnmatch(pattern: &[u8], name: &[u8]) -> bool {
    match pattern.split_first() {
        None => name.is_empty(),
        Some((b'*', rest)) => (0..=name.len()).any(|i| fnmatch(rest, &name[i..])),
        Some((b'?', rest)) => !name.is_empty() && fnmatch(rest, &name[1..]),
        Some((b'[', rest)) => match bracket(rest) {
            Some((set, after)) => match name.split_first() {
                Some((&c, tail)) => set(c) && fnmatch(after, tail),
                None => false,
            },
            None => name.first() == Some(&b'[') && fnmatch(rest, &name[1..]),
        },
        Some((b'\\', rest)) if !rest.is_empty() => {
            name.first() == Some(&rest[0]) && fnmatch(&rest[1..], &name[1..])
        }
        Some((&c, rest)) => name.first() == Some(&c) && fnmatch(rest, &name[1..]),
    }
}

/// A bracket expression after its `[`: the byte test and the rest of the
/// pattern, or None when it is not closed (then `[` matches itself).
fn bracket(pattern: &[u8]) -> Option<(impl Fn(u8) -> bool, &[u8])> {
    let (negated, mut i) = match pattern.first() {
        Some(b'!' | b'^') => (true, 1),
        _ => (false, 0),
    };
    let mut ranges: Vec<(u8, u8)> = Vec::new();
    let mut first = true;
    loop {
        let c = *pattern.get(i)?;
        if c == b']' && !first {
            break;
        }
        first = false;
        if pattern.get(i + 1) == Some(&b'-') && pattern.get(i + 2).is_some_and(|&e| e != b']') {
            ranges.push((c, pattern[i + 2]));
            i += 3;
        } else {
            ranges.push((c, c));
            i += 1;
        }
    }
    let matches = move |b: u8| ranges.iter().any(|&(lo, hi)| lo <= b && b <= hi) != negated;
    Some((matches, &pattern[i + 1..]))
}

#[cfg(test)]
mod tests {
    use super::{dirname, fields, fnmatch};

    #[test]
    fn fields_hold_any_string() {
        assert_eq!(
            fields("3:a\tb0:4:x:y\n2:é").unwrap(),
            ["a\tb", "", "x:y\n", "é"]
        );
        assert!(fields("4:abc").is_err());
    }

    #[test]
    fn dirname_matches_coreutils() {
        assert_eq!(dirname("a"), ".");
        assert_eq!(dirname("a/b/c"), "a/b");
        assert_eq!(dirname("a//b/"), "a");
        assert_eq!(dirname("a/"), ".");
    }

    #[test]
    fn patterns_match_like_bash() {
        assert!(fnmatch(b"*.conf", b"x.conf"));
        assert!(!fnmatch(b"*.conf", b"x.confx"));
        assert!(fnmatch(b"a?c", b"abc"));
        assert!(fnmatch(b"[a-c]x", b"bx"));
        assert!(!fnmatch(b"[!a-c]x", b"bx"));
        assert!(fnmatch(b"[]]", b"]"));
        assert!(fnmatch(b"[x", b"[x"));
    }
}
