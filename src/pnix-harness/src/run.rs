use std::fs::{self, File};
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub struct Nix {
    pub label: &'static str,
    pub bin: PathBuf,
}

impl Nix {
    pub fn new(label: &'static str, bin: PathBuf) -> Result<Self, String> {
        if !bin.join("nix").is_file() {
            return Err(format!(
                "{label}: {} does not contain a nix binary",
                bin.display()
            ));
        }
        Ok(Self { label, bin })
    }

    pub fn command(&self, tool: &str, conf: &Path, cache: &Path) -> Command {
        let mut command = Command::new(self.bin.join(tool));
        command
            .env("NIX_PATH", "")
            .env("NIX_USER_CONF_FILES", conf)
            .env("XDG_CACHE_HOME", cache)
            .env_remove("NIX_CONFIG")
            .stdin(Stdio::null());
        command
    }
}

pub fn write_conf(dir: &Path) -> Result<PathBuf, String> {
    let path = dir.join("nix.conf");
    fs::write(
        &path,
        "experimental-features = nix-command flakes\nflake-registry =\nwarn-dirty = false\n",
    )
    .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

pub struct Measured {
    pub wall: Duration,
    pub user: Duration,
    pub system: Duration,
    pub max_rss: u64,
    pub code: Option<i32>,
}

impl Measured {
    pub fn success(&self) -> bool {
        self.code == Some(0)
    }

    pub fn cpu(&self) -> Duration {
        self.user + self.system
    }
}

pub fn measure(command: &mut Command, stdout: &Path, stderr: &Path) -> Result<Measured, String> {
    let open = |path: &Path| File::create(path).map_err(|e| format!("{}: {e}", path.display()));
    let start = Instant::now();
    let child = command
        .stdout(open(stdout)?)
        .stderr(open(stderr)?)
        .spawn()
        .map_err(|e| format!("{}: {e}", command.get_program().to_string_lossy()))?;
    let pid = child.id() as libc::pid_t;
    let mut status: libc::c_int = 0;
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    loop {
        let reaped = unsafe { libc::wait4(pid, &mut status, 0, &mut usage) };
        if reaped == pid {
            break;
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(format!("wait4: {error}"));
        }
    }
    let wall = start.elapsed();
    drop(child);
    Ok(Measured {
        wall,
        user: timeval(usage.ru_utime),
        system: timeval(usage.ru_stime),
        max_rss: max_rss_bytes(usage.ru_maxrss),
        code: libc::WIFEXITED(status).then(|| libc::WEXITSTATUS(status)),
    })
}

pub fn checked(command: &mut Command, logs: &Path, name: &str) -> Result<Measured, String> {
    let stdout = logs.join(format!("{name}.out"));
    let stderr = logs.join(format!("{name}.err"));
    let measured = measure(command, &stdout, &stderr)?;
    if measured.success() {
        Ok(measured)
    } else {
        Err(format!(
            "{name} failed ({}): {}\n{}",
            measured
                .code
                .map_or("killed by a signal".into(), |c| format!("exit {c}")),
            describe(command),
            tail(&stderr, 20)
        ))
    }
}

pub fn describe(command: &Command) -> String {
    std::iter::once(command.get_program())
        .chain(command.get_args())
        .map(|a| a.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn tail(path: &Path, lines: usize) -> String {
    let text = fs::read_to_string(path).unwrap_or_default();
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

pub fn remove_tree(path: &Path) -> Result<(), String> {
    fn writable(path: &Path) -> io::Result<()> {
        let meta = fs::symlink_metadata(path)?;
        if meta.is_dir() {
            let mut perms = meta.permissions();
            perms.set_mode(perms.mode() | 0o700);
            fs::set_permissions(path, perms)?;
            for entry in fs::read_dir(path)? {
                writable(&entry?.path())?;
            }
        }
        Ok(())
    }
    if fs::symlink_metadata(path).is_err() {
        return Ok(());
    }
    writable(path)
        .and_then(|()| fs::remove_dir_all(path))
        .map_err(|e| format!("removing {}: {e}", path.display()))
}

pub fn default_jobs() -> usize {
    let pages = unsafe { libc::sysconf(libc::_SC_PHYS_PAGES) };
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    let memory = (pages.max(0) as u64) * (page.max(0) as u64);
    let cpus = std::thread::available_parallelism().map_or(1, usize::from);
    ((memory >> 30) as usize / 6).clamp(1, cpus)
}

fn timeval(t: libc::timeval) -> Duration {
    Duration::from_secs(t.tv_sec.max(0) as u64) + Duration::from_micros(t.tv_usec.max(0) as u64)
}

#[cfg(target_os = "macos")]
fn max_rss_bytes(value: libc::c_long) -> u64 {
    value.max(0) as u64
}

#[cfg(not(target_os = "macos"))]
fn max_rss_bytes(value: libc::c_long) -> u64 {
    value.max(0) as u64 * 1024
}
