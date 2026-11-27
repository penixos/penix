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
        Some(std::env::temp_dir()),
        Some(PathBuf::from("/tmp")),
    ]
    .into_iter()
    .flatten()
    .map(|dir| dir.join(&name))
    .find(|path| path.as_os_str().len() < MAX_SOCKET_PATH)
    .unwrap_or_else(|| PathBuf::from("/tmp").join(name))
}

fn server_executable() -> Result<PathBuf, String> {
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
