use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub fn socket_path() -> PathBuf {
    const MAX_SOCKET_PATH: usize = 100;
    let uid = unsafe { libc::getuid() };
    let name = format!("penix-evald-{uid}.sock");
    [
        std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from),
        user_temp_dir(),
        Some(std::env::temp_dir()),
        Some(PathBuf::from("/tmp")),
    ]
    .into_iter()
    .flatten()
    .map(|dir| dir.join(&name))
    .find(|path| path.as_os_str().len() < MAX_SOCKET_PATH)
    .unwrap_or_else(|| PathBuf::from("/tmp").join(name))
}

#[cfg(target_os = "macos")]
fn user_temp_dir() -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let mut buf = vec![0u8; 1024];
    let n = unsafe {
        libc::confstr(
            libc::_CS_DARWIN_USER_TEMP_DIR,
            buf.as_mut_ptr().cast(),
            buf.len(),
        )
    };
    if n == 0 || n > buf.len() {
        return None;
    }
    buf.truncate(n - 1);
    Some(PathBuf::from(std::ffi::OsStr::from_bytes(&buf)))
}

#[cfg(not(target_os = "macos"))]
fn user_temp_dir() -> Option<PathBuf> {
    None
}

fn server_executable() -> Result<PathBuf, String> {
    if let Some(server) = option_env!("PENIX_EVALD_SERVER") {
        return Ok(PathBuf::from(server));
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    if exe.file_name().is_some_and(|n| n == "penix-evald") {
        Ok(exe)
    } else {
        Ok(exe.with_file_name("penix-evald"))
    }
}

fn connect_or_spawn(socket: &Path) -> Result<UnixStream, String> {
    if let Ok(stream) = UnixStream::connect(socket) {
        return Ok(stream);
    }
    let log_path = socket.with_extension("log");
    let log =
        std::fs::File::create(&log_path).map_err(|e| format!("{}: {e}", log_path.display()))?;
    let mut command = Command::new(server_executable()?);
    command
        .arg("serve")
        .arg(socket)
        .stdin(Stdio::null())
        .stdout(log.try_clone().map_err(|e| e.to_string())?)
        .stderr(log);
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    command
        .spawn()
        .map_err(|e| format!("starting the evaluator: {e}"))?;
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        if let Ok(stream) = UnixStream::connect(socket) {
            return Ok(stream);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Err(format!(
        "the evaluator did not start; see {}",
        log_path.display()
    ))
}

pub fn request(socket: &Path, line: &str) -> Result<String, String> {
    let mut stream = connect_or_spawn(socket)?;
    stream
        .write_all(line.as_bytes())
        .map_err(|e| e.to_string())?;
    let mut reply = String::new();
    stream
        .read_to_string(&mut reply)
        .map_err(|e| e.to_string())?;
    let reply = reply.trim_end_matches('\n');
    match reply.split_once('\t') {
        Some(("ok", value)) => Ok(value.to_owned()),
        Some(("err", message)) => Err(message.replace('\u{1f}', "\n")),
        _ => Err(format!("unexpected reply from the evaluator: '{reply}'")),
    }
}

pub fn eval(installable: &str) -> Result<String, String> {
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let cwd = cwd.to_string_lossy();
    request(&socket_path(), &format!("eval\t{cwd}\t{installable}\n"))
}

pub enum Resolved {
    Build {
        drv: String,
        outputs: String,
    },
    Raw(String),
    Run {
        program: String,
        context: Vec<String>,
    },
    Pass(String),
}

pub fn resolve(mode: &str, installable: &str) -> Resolved {
    let Ok(cwd) = std::env::current_dir() else {
        return Resolved::Pass("no working directory".into());
    };
    let line = format!(
        "resolve\t{}\t{mode}\t{installable}\n",
        cwd.to_string_lossy()
    );
    let reply = match request(&socket_path(), &line) {
        Ok(reply) => reply,
        Err(e) => return Resolved::Pass(e),
    };
    Resolved::decode(&reply)
}

impl Resolved {
    pub fn encode(&self) -> String {
        match self {
            Resolved::Build { drv, outputs } => format!("build\t{drv}\t{outputs}"),
            Resolved::Raw(value) => format!("raw\t{}", escape(value)),
            Resolved::Run { program, context } => {
                format!("run\t{}\t{}", escape(program), escape(&context.join("\n")))
            }
            Resolved::Pass(reason) => format!("pass\t{}", escape(reason)),
        }
    }

    pub fn decode(line: &str) -> Resolved {
        let fields: Vec<&str> = line.splitn(3, '\t').collect();
        match fields.as_slice() {
            ["build", drv, outputs] => Resolved::Build {
                drv: (*drv).to_owned(),
                outputs: (*outputs).to_owned(),
            },
            ["raw", value] => Resolved::Raw(unescape(value)),
            ["run", program, context] => Resolved::Run {
                program: unescape(program),
                context: unescape(context)
                    .lines()
                    .filter(|line| !line.is_empty())
                    .map(str::to_owned)
                    .collect(),
            },
            ["pass", reason] => Resolved::Pass(unescape(reason)),
            _ => Resolved::Pass(format!("unexpected reply '{line}'")),
        }
    }
}

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\t', "\\t")
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}
