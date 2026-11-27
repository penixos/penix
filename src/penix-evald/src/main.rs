mod client;
mod ffi;

use std::ffi::{CStr, CString, c_char, c_uint, c_void};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::process::ExitCode;
use std::ptr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use client::{request, socket_path};
use ffi::*;

const USAGE: &str = "\
usage: penix-evald <command>

  eval INSTALLABLE   print the .drv path of a flake attribute, evaluated by the
                     resident evaluator (started on demand)
  serve [SOCKET]     run the resident evaluator in the foreground
  stop               stop the resident evaluator

The evaluator keeps one evaluation state alive, so values shared with
`builtins.penixShare KEY VALUE` (unchanged flake inputs, PenixOS's package
set) are evaluated once and reused by later evaluations.
";

const IDLE_EXIT: Duration = Duration::from_secs(30 * 60);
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
            let scratch = nix_c_context_create();
            let msg = nix_err_msg(scratch, self.ctx, ptr::null_mut());
            let text = if msg.is_null() {
                "unknown Nix error".to_owned()
            } else {
                CStr::from_ptr(msg).to_string_lossy().into_owned()
            };
            nix_c_context_free(scratch);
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
                if next.is_null() {
                    let error = self.error();
                    nix_value_decref(self.ctx, value);
                    return Err(format!("while selecting '{name}': {error}"));
                }
                nix_value_decref(self.ctx, value);
                value = next;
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

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["eval", installable] => client::eval(installable).map(|drv| println!("{drv}")),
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
