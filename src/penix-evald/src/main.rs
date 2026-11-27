mod ffi;

use std::collections::VecDeque;
use std::ffi::{CStr, CString, c_char, c_uint, c_void};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::ptr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ffi::*;

const USAGE: &str = "\
usage: penix-evald <command>

  eval INSTALLABLE   print the .drv path of a flake attribute, evaluated by the
                     resident evaluator (started on demand)
  serve [SOCKET]     run the resident evaluator in the foreground
  stop               stop the resident evaluator

The evaluator keeps one evaluation state alive and memoises values passed to
`builtins.penixShare KEY VALUE`, so a package set keyed by everything that
determines it is evaluated once and reused by later evaluations.
";

const IDLE_EXIT: Duration = Duration::from_secs(30 * 60);
const MEMO_ENTRIES: usize = 4;

struct Memo {
    entries: VecDeque<(String, usize)>,
}

static MEMO: Mutex<Memo> = Mutex::new(Memo {
    entries: VecDeque::new(),
});

static LAST_ACTIVITY: AtomicU64 = AtomicU64::new(0);

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

unsafe extern "C" fn collect_string(start: *const c_char, n: c_uint, user_data: *mut c_void) {
    let bytes = unsafe { std::slice::from_raw_parts(start.cast::<u8>(), n as usize) };
    let out = unsafe { &mut *user_data.cast::<String>() };
    out.push_str(&String::from_utf8_lossy(bytes));
}

unsafe fn read_string(ctx: *mut nix_c_context, value: *const nix_value) -> Option<String> {
    let mut out = String::new();
    let rc =
        unsafe { nix_get_string(ctx, value, collect_string, (&mut out as *mut String).cast()) };
    (rc == NIX_OK).then_some(out)
}

unsafe extern "C" fn prim_share(
    _user_data: *mut c_void,
    ctx: *mut nix_c_context,
    state: *mut EvalState,
    args: *mut *mut nix_value,
    ret: *mut nix_value,
) {
    unsafe {
        let key_value = *args;
        let value = *args.add(1);
        if nix_value_force(ctx, state, key_value) != NIX_OK {
            return;
        }
        let Some(key) = read_string(ctx, key_value) else {
            return;
        };
        let cached = MEMO
            .lock()
            .expect("memo lock")
            .entries
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| *v);
        if let Some(cached) = cached {
            nix_copy_value(ctx, ret, cached as *const nix_value);
            return;
        }
        if nix_value_force(ctx, state, value) != NIX_OK {
            return;
        }
        nix_value_incref(ctx, value);
        {
            let mut memo = MEMO.lock().expect("memo lock");
            if memo.entries.len() >= MEMO_ENTRIES
                && let Some((_, old)) = memo.entries.pop_front()
            {
                nix_value_decref(ctx, old as *mut nix_value);
            }
            memo.entries.push_back((key, value as usize));
        }
        nix_copy_value(ctx, ret, value);
    }
}

struct Evaluator {
    ctx: *mut nix_c_context,
    store: *mut Store,
    state: *mut EvalState,
    fetch_settings: *mut nix_fetchers_settings,
    flake_settings: *mut nix_flake_settings,
}

fn cstring(s: &str) -> Result<CString, String> {
    CString::new(s).map_err(|_| format!("'{s}' contains a NUL byte"))
}

impl Evaluator {
    fn error(&self) -> String {
        unsafe {
            let msg = nix_err_msg(ptr::null_mut(), self.ctx, ptr::null_mut());
            let text = if msg.is_null() {
                "unknown Nix error".to_owned()
            } else {
                CStr::from_ptr(msg).to_string_lossy().into_owned()
            };
            nix_clear_err(self.ctx);
            text
        }
    }

    fn check(&self, rc: nix_err) -> Result<(), String> {
        if rc == NIX_OK {
            Ok(())
        } else {
            Err(self.error())
        }
    }

    fn nonnull<T>(&self, p: *mut T) -> Result<*mut T, String> {
        if p.is_null() {
            Err(self.error())
        } else {
            Ok(p)
        }
    }

    fn new() -> Result<Self, String> {
        unsafe {
            let ctx = nix_c_context_create();
            let mut ev = Evaluator {
                ctx,
                store: ptr::null_mut(),
                state: ptr::null_mut(),
                fetch_settings: ptr::null_mut(),
                flake_settings: ptr::null_mut(),
            };
            ev.check(nix_libutil_init(ctx))?;
            ev.check(nix_libstore_init(ctx))?;
            ev.check(nix_libexpr_init(ctx))?;
            let key = cstring("extra-experimental-features")?;
            let value = cstring("nix-command flakes")?;
            ev.check(nix_setting_set(ctx, key.as_ptr(), value.as_ptr()))?;

            let name = cstring("penixShare")?;
            let doc = cstring(
                "Return VALUE, evaluated once per KEY and shared by every later evaluation in this evaluator. KEY must determine VALUE completely.",
            )?;
            let arg_key = cstring("key")?;
            let arg_value = cstring("value")?;
            let mut arg_names = [arg_key.as_ptr(), arg_value.as_ptr(), ptr::null()];
            let primop = ev.nonnull(nix_alloc_primop(
                ctx,
                prim_share,
                2,
                name.as_ptr(),
                arg_names.as_mut_ptr(),
                doc.as_ptr(),
                ptr::null_mut(),
            ))?;
            ev.check(nix_register_primop(ctx, primop))?;

            ev.store = ev.nonnull(nix_store_open(ctx, ptr::null(), ptr::null_mut()))?;
            ev.fetch_settings = ev.nonnull(nix_fetchers_settings_new(ctx))?;
            ev.flake_settings = ev.nonnull(nix_flake_settings_new(ctx))?;
            let builder = ev.nonnull(nix_eval_state_builder_new(ctx, ev.store))?;
            ev.check(nix_eval_state_builder_load(ctx, builder))?;
            ev.check(nix_flake_settings_add_to_eval_state_builder(
                ctx,
                ev.flake_settings,
                builder,
            ))?;
            ev.state = ev.nonnull(nix_eval_state_build(ctx, builder))?;
            Ok(ev)
        }
    }

    fn eval(&mut self, cwd: &str, installable: &str) -> Result<String, String> {
        unsafe {
            let flags = self.nonnull(nix_flake_reference_parse_flags_new(
                self.ctx,
                self.flake_settings,
            ))?;
            let result = self.eval_with(flags, cwd, installable);
            nix_flake_reference_parse_flags_free(flags);
            result
        }
    }

    unsafe fn eval_with(
        &mut self,
        flags: *mut nix_flake_reference_parse_flags,
        cwd: &str,
        installable: &str,
    ) -> Result<String, String> {
        unsafe {
            self.check(nix_flake_reference_parse_flags_set_base_directory(
                self.ctx,
                flags,
                cwd.as_ptr().cast(),
                cwd.len(),
            ))?;
            let mut reference: *mut nix_flake_reference = ptr::null_mut();
            let mut fragment = String::new();
            self.check(nix_flake_reference_and_fragment_from_string(
                self.ctx,
                self.fetch_settings,
                self.flake_settings,
                flags,
                installable.as_ptr().cast(),
                installable.len(),
                &mut reference,
                collect_string,
                (&mut fragment as *mut String).cast(),
            ))?;
            let lock_flags = nix_flake_lock_flags_new(self.ctx, self.flake_settings);
            let result = self.nonnull(lock_flags).and_then(|lock_flags| {
                self.check(nix_flake_lock_flags_set_mode_virtual(self.ctx, lock_flags))?;
                let locked = self.nonnull(nix_flake_lock(
                    self.ctx,
                    self.fetch_settings,
                    self.flake_settings,
                    self.state,
                    lock_flags,
                    reference,
                ))?;
                let result = self.drv_path(locked, &fragment);
                nix_locked_flake_free(locked);
                result
            });
            if !lock_flags.is_null() {
                nix_flake_lock_flags_free(lock_flags);
            }
            nix_flake_reference_free(reference);
            result
        }
    }

    unsafe fn drv_path(
        &mut self,
        locked: *mut nix_locked_flake,
        fragment: &str,
    ) -> Result<String, String> {
        unsafe {
            let path = attr_path(fragment)?;
            let mut value = self.nonnull(nix_locked_flake_get_output_attrs(
                self.ctx,
                self.flake_settings,
                self.state,
                locked,
            ))?;
            let mut names = path.iter().map(String::as_str).collect::<Vec<_>>();
            names.push("drvPath");
            for name in names {
                let c = cstring(name)?;
                let next = nix_get_attr_byname(self.ctx, value, self.state, c.as_ptr());
                nix_value_decref(self.ctx, value);
                value = self
                    .nonnull(next)
                    .map_err(|e| format!("while selecting '{name}': {e}"))?;
            }
            let drv = read_string(self.ctx, value).ok_or_else(|| self.error());
            nix_value_decref(self.ctx, value);
            drv
        }
    }
}

fn attr_path(fragment: &str) -> Result<Vec<String>, String> {
    if fragment.is_empty() {
        return Err("the installable needs an attribute path after '#'".into());
    }
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    for c in fragment.chars() {
        match c {
            '"' => quoted = !quoted,
            '.' if !quoted => parts.push(std::mem::take(&mut current)),
            c => current.push(c),
        }
    }
    if quoted {
        return Err(format!("unbalanced quote in attribute path '{fragment}'"));
    }
    parts.push(current);
    if parts.iter().any(String::is_empty) {
        return Err(format!("empty attribute name in '{fragment}'"));
    }
    Ok(parts)
}

fn socket_path() -> PathBuf {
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

fn handle(ev: &mut Evaluator, stream: UnixStream) -> Result<bool, String> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let mut reader = BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);
    let mut line = String::new();
    reader.read_line(&mut line).map_err(|e| e.to_string())?;
    let line = line.trim_end_matches('\n');
    let mut fields = line.splitn(3, '\t');
    let reply = match (fields.next(), fields.next(), fields.next()) {
        (Some("quit"), _, _) => {
            let _ = (&stream).write_all(b"ok\tbye\n");
            return Ok(false);
        }
        (Some("eval"), Some(cwd), Some(installable)) => {
            let started = Instant::now();
            let result = ev.eval(cwd, installable);
            eprintln!(
                "penix-evald: {installable} in {:.3} s: {}",
                started.elapsed().as_secs_f64(),
                if result.is_ok() { "ok" } else { "error" }
            );
            match result {
                Ok(drv) => format!("ok\t{drv}\n"),
                Err(e) => format!("err\t{}\n", e.replace('\n', "\u{1f}")),
            }
        }
        _ => format!("err\tunknown request '{line}'\n"),
    };
    (&stream)
        .write_all(reply.as_bytes())
        .map_err(|e| e.to_string())?;
    Ok(true)
}

fn serve(socket: &Path) -> Result<(), String> {
    if socket.exists() {
        if UnixStream::connect(socket).is_ok() {
            return Err(format!(
                "an evaluator is already listening on {}",
                socket.display()
            ));
        }
        std::fs::remove_file(socket).map_err(|e| format!("{}: {e}", socket.display()))?;
    }
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    let mut config = std::env::var("NIX_CONFIG").unwrap_or_default();
    config.push_str(&format!("\npure-eval = true\neval-cores = {cores}\n"));
    unsafe { std::env::set_var("NIX_CONFIG", config) };
    let mut ev = Evaluator::new()?;
    let listener = UnixListener::bind(socket).map_err(|e| format!("{}: {e}", socket.display()))?;
    std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o600))
        .map_err(|e| format!("{}: {e}", socket.display()))?;
    LAST_ACTIVITY.store(now_secs(), Ordering::SeqCst);
    let watched = socket.to_owned();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_secs(60));
            if now_secs().saturating_sub(LAST_ACTIVITY.load(Ordering::SeqCst)) > IDLE_EXIT.as_secs()
            {
                let _ = std::fs::remove_file(&watched);
                std::process::exit(0);
            }
        }
    });
    eprintln!("penix-evald: listening on {}", socket.display());
    for stream in listener.incoming() {
        LAST_ACTIVITY.store(now_secs(), Ordering::SeqCst);
        let keep_going = match stream {
            Ok(stream) => handle(&mut ev, stream).unwrap_or_else(|e| {
                eprintln!("penix-evald: {e}");
                true
            }),
            Err(e) => {
                eprintln!("penix-evald: accept: {e}");
                true
            }
        };
        LAST_ACTIVITY.store(now_secs(), Ordering::SeqCst);
        if !keep_going {
            break;
        }
    }
    let _ = std::fs::remove_file(socket);
    Ok(())
}

fn connect_or_spawn(socket: &Path) -> Result<UnixStream, String> {
    if let Ok(stream) = UnixStream::connect(socket) {
        return Ok(stream);
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let log_path = socket.with_extension("log");
    let log =
        std::fs::File::create(&log_path).map_err(|e| format!("{}: {e}", log_path.display()))?;
    let mut command = Command::new(exe);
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

fn request(socket: &Path, line: &str) -> Result<String, String> {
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

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["eval", installable] => std::env::current_dir()
            .map_err(|e| e.to_string())
            .and_then(|cwd| {
                let cwd = cwd.to_string_lossy();
                request(&socket_path(), &format!("eval\t{cwd}\t{installable}\n"))
            })
            .map(|drv| println!("{drv}")),
        ["serve"] => serve(&socket_path()),
        ["serve", socket] => serve(Path::new(socket)),
        ["stop"] => {
            let alive = UnixStream::connect(socket_path()).is_ok();
            if alive {
                request(&socket_path(), "quit\n").map(|_| ())
            } else {
                Ok(())
            }
        }
        _ => {
            eprint!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("penix-evald: {e}");
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::attr_path;

    #[test]
    fn attr_path_splits_on_dots_outside_quotes_and_rejects_empty_names() {
        assert_eq!(
            attr_path("nixosConfigurations.\"my.host\".config").unwrap(),
            ["nixosConfigurations", "my.host", "config"]
        );
        assert!(attr_path("").is_err());
        assert!(attr_path("a..b").is_err());
        assert!(attr_path("a.\"b").is_err());
    }
}
