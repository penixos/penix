#[allow(dead_code)]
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
    answers: std::collections::HashMap<(String, Mode, String), Resolved>,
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
                answers: std::collections::HashMap::new(),
            };
            ev.check(nix_libutil_init(ctx))?;
            ev.check(nix_libstore_init(ctx))?;
            ev.check(nix_libexpr_init(ctx))?;
            let key = cstring("extra-experimental-features")?;
            let value = cstring("nix-command flakes")?;
            ev.check(nix_setting_set(ctx, key.as_ptr(), value.as_ptr()))?;

            let daemon = cstring("daemon")?;
            ev.store = nix_store_open(ctx, daemon.as_ptr(), ptr::null_mut());
            if ev.store.is_null() {
                nix_clear_err(ctx);
                ev.store = ev.nonnull(nix_store_open(ctx, ptr::null(), ptr::null_mut()))?;
            }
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
        self.with_flake(
            cwd,
            installable,
            Lock::Virtual,
            |ev, outputs, fragment, _| unsafe {
                let mut names = attr_path(fragment)?;
                names.push("drvPath".to_owned());
                let value = ev.select(outputs, &names)?;
                let drv = read_string(ev.ctx, value).ok_or_else(|| ev.error());
                nix_value_decref(ev.ctx, value);
                drv
            },
        )
    }

    fn resolve(&mut self, cwd: &str, mode: Mode, installable: &str) -> Result<Resolved, String> {
        let system = self.setting("system")?;
        self.with_flake(
            cwd,
            installable,
            Lock::Check,
            |ev, outputs, fragment, fingerprint| unsafe {
                let key = fingerprint.map(|fp| (fp, mode, fragment.to_owned()));
                if let Some(answer) = key.as_ref().and_then(|key| ev.answers.get(key))
                    && ev.still_valid(answer)
                {
                    return Ok(answer.clone());
                }
                let Some(value) = ev.find(outputs, &candidates(fragment, &system)?)? else {
                    return Ok(Resolved::Pass("no such flake output attribute".into()));
                };
                let result = match mode {
                    Mode::Build => ev.build_target(value),
                    Mode::Raw => ev.coerce_to_string(value).map(Resolved::Raw),
                };
                nix_value_decref(ev.ctx, value);
                if let (Some(key), Ok(answer @ (Resolved::Build { .. } | Resolved::Raw(_)))) =
                    (key, &result)
                {
                    ev.answers.insert(key, answer.clone());
                }
                result
            },
        )
    }

    fn still_valid(&self, answer: &Resolved) -> bool {
        let Resolved::Build { drv, .. } = answer else {
            return true;
        };
        let Ok(drv) = cstring(drv) else {
            return false;
        };
        unsafe {
            let path = nix_store_parse_path(self.ctx, self.store, drv.as_ptr());
            if path.is_null() {
                nix_clear_err(self.ctx);
                return false;
            }
            let valid = nix_store_is_valid_path(self.ctx, self.store, path);
            nix_store_path_free(path);
            nix_clear_err(self.ctx);
            valid
        }
    }

    fn setting(&self, key: &str) -> Result<String, String> {
        let key = cstring(key)?;
        let mut out = String::new();
        self.check(unsafe {
            nix_setting_get(
                self.ctx,
                key.as_ptr(),
                collect_string,
                (&mut out as *mut String).cast(),
            )
        })?;
        Ok(out)
    }

    fn with_flake<T>(
        &mut self,
        cwd: &str,
        installable: &str,
        lock: Lock,
        f: impl FnOnce(&mut Self, *mut nix_value, &str, Option<String>) -> Result<T, String>,
    ) -> Result<T, String> {
        unsafe {
            let flags = self.nonnull(nix_flake_reference_parse_flags_new(
                self.ctx,
                self.flake_settings,
            ))?;
            let result = self.with_flake_flags(flags, cwd, installable, lock, f);
            nix_flake_reference_parse_flags_free(flags);
            result
        }
    }

    unsafe fn with_flake_flags<T>(
        &mut self,
        flags: *mut nix_flake_reference_parse_flags,
        cwd: &str,
        installable: &str,
        lock: Lock,
        f: impl FnOnce(&mut Self, *mut nix_value, &str, Option<String>) -> Result<T, String>,
    ) -> Result<T, String> {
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
                self.check(match lock {
                    Lock::Virtual => nix_flake_lock_flags_set_mode_virtual(self.ctx, lock_flags),
                    Lock::Check => nix_flake_lock_flags_set_mode_check(self.ctx, lock_flags),
                })?;
                let locked = self.nonnull(nix_flake_lock(
                    self.ctx,
                    self.fetch_settings,
                    self.flake_settings,
                    self.state,
                    lock_flags,
                    reference,
                ))?;
                let outputs = self.nonnull(nix_locked_flake_get_output_attrs(
                    self.ctx,
                    self.flake_settings,
                    self.state,
                    locked,
                ));
                let result = outputs.and_then(|outputs| {
                    let mut fingerprint = String::new();
                    let known = nix_locked_flake_get_fingerprint(
                        self.ctx,
                        self.fetch_settings,
                        self.state,
                        locked,
                        collect_string,
                        (&mut fingerprint as *mut String).cast(),
                    ) == NIX_OK;
                    if !known {
                        nix_clear_err(self.ctx);
                    }
                    let result = f(self, outputs, &fragment, known.then_some(fingerprint));
                    nix_value_decref(self.ctx, outputs);
                    result
                });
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

    unsafe fn attr(&mut self, value: *mut nix_value, name: &str) -> Result<*mut nix_value, String> {
        let c = cstring(name)?;
        let next = unsafe { nix_get_attr_byname(self.ctx, value, self.state, c.as_ptr()) };
        if next.is_null() {
            Err(format!("while selecting '{name}': {}", self.error()))
        } else {
            Ok(next)
        }
    }

    unsafe fn has_attr(&mut self, value: *mut nix_value, name: &str) -> Result<bool, String> {
        let c = cstring(name)?;
        unsafe {
            self.check(nix_value_force(self.ctx, self.state, value))?;
            if nix_get_type(self.ctx, value) != NIX_TYPE_ATTRS {
                return Ok(false);
            }
            let present = nix_has_attr_byname(self.ctx, value, self.state, c.as_ptr());
            self.check(NIX_OK)?;
            Ok(present)
        }
    }

    unsafe fn select(
        &mut self,
        root: *mut nix_value,
        path: &[String],
    ) -> Result<*mut nix_value, String> {
        unsafe {
            let mut value = root;
            for name in path {
                let next = self.attr(value, name);
                if value != root {
                    nix_value_decref(self.ctx, value);
                }
                value = next?;
            }
            if value == root {
                return Err("empty attribute path".into());
            }
            Ok(value)
        }
    }

    unsafe fn find(
        &mut self,
        outputs: *mut nix_value,
        candidates: &[Vec<String>],
    ) -> Result<Option<*mut nix_value>, String> {
        unsafe {
            'candidate: for path in candidates {
                let mut value = outputs;
                for name in path {
                    let present = self.has_attr(value, name);
                    let next = match present {
                        Ok(true) => self.attr(value, name),
                        Ok(false) => {
                            if value != outputs {
                                nix_value_decref(self.ctx, value);
                            }
                            continue 'candidate;
                        }
                        Err(e) => Err(e),
                    };
                    if value != outputs {
                        nix_value_decref(self.ctx, value);
                    }
                    value = next?;
                }
                if value != outputs {
                    return Ok(Some(value));
                }
            }
            Ok(None)
        }
    }

    unsafe fn string_attr(
        &mut self,
        value: *mut nix_value,
        name: &str,
    ) -> Result<Option<String>, String> {
        unsafe {
            if !self.has_attr(value, name)? {
                return Ok(None);
            }
            let attr = self.attr(value, name)?;
            let forced = self.check(nix_value_force(self.ctx, self.state, attr));
            let result = forced.and_then(|()| {
                if nix_get_type(self.ctx, attr) == NIX_TYPE_STRING {
                    read_string(self.ctx, attr)
                        .map(Some)
                        .ok_or_else(|| self.error())
                } else {
                    Ok(None)
                }
            });
            nix_value_decref(self.ctx, attr);
            result
        }
    }

    unsafe fn build_target(&mut self, value: *mut nix_value) -> Result<Resolved, String> {
        unsafe {
            if self.string_attr(value, "type")?.as_deref() != Some("derivation") {
                return Ok(Resolved::Pass("not a derivation".into()));
            }
            let Some(drv) = self.string_attr(value, "drvPath")? else {
                return Ok(Resolved::Pass("drvPath is not a string".into()));
            };
            let mut outputs = std::collections::BTreeSet::new();
            if self.has_attr(value, "outputSpecified")? {
                let specified = self.attr(value, "outputSpecified")?;
                let forced = self.check(nix_value_force(self.ctx, self.state, specified));
                let is_true = forced.map(|()| {
                    nix_get_type(self.ctx, specified) == NIX_TYPE_BOOL
                        && nix_get_bool(self.ctx, specified)
                });
                nix_value_decref(self.ctx, specified);
                if is_true? && let Some(name) = self.string_attr(value, "outputName")? {
                    outputs.insert(name);
                }
            } else if self.has_attr(value, "meta")? {
                let meta = self.attr(value, "meta")?;
                let listed = self.string_list_attr(meta, "outputsToInstall");
                nix_value_decref(self.ctx, meta);
                if let Some(names) = listed? {
                    outputs.extend(names);
                }
            }
            if outputs.is_empty() {
                outputs.insert("out".to_owned());
            }
            Ok(Resolved::Build {
                drv,
                outputs: outputs.into_iter().collect(),
            })
        }
    }

    unsafe fn string_list_attr(
        &mut self,
        value: *mut nix_value,
        name: &str,
    ) -> Result<Option<Vec<String>>, String> {
        unsafe {
            if !self.has_attr(value, name)? {
                return Ok(None);
            }
            let list = self.attr(value, name)?;
            let result = self.string_list(list);
            nix_value_decref(self.ctx, list);
            result.map(Some)
        }
    }

    unsafe fn string_list(&mut self, list: *mut nix_value) -> Result<Vec<String>, String> {
        unsafe {
            self.check(nix_value_force(self.ctx, self.state, list))?;
            if nix_get_type(self.ctx, list) != NIX_TYPE_LIST {
                return Err("expected a list of strings".into());
            }
            let size = nix_get_list_size(self.ctx, list);
            let mut names = Vec::new();
            for ix in 0..size {
                let item = self.nonnull(nix_get_list_byidx(self.ctx, list, self.state, ix))?;
                let forced = self.check(nix_value_force(self.ctx, self.state, item));
                let name = forced.and_then(|()| {
                    if nix_get_type(self.ctx, item) == NIX_TYPE_STRING {
                        read_string(self.ctx, item).ok_or_else(|| self.error())
                    } else {
                        Err("expected a list of strings".into())
                    }
                });
                nix_value_decref(self.ctx, item);
                names.push(name?);
            }
            Ok(names)
        }
    }

    unsafe fn coerce_to_string(&mut self, value: *mut nix_value) -> Result<String, String> {
        unsafe {
            let f = self.nonnull(nix_alloc_value(self.ctx, self.state))?;
            let out = self.nonnull(nix_alloc_value(self.ctx, self.state));
            let result = out.and_then(|out| {
                let expr = cstring("v: \"${v}\"")?;
                let base = cstring("/")?;
                let r = self
                    .check(nix_expr_eval_from_string(
                        self.ctx,
                        self.state,
                        expr.as_ptr(),
                        base.as_ptr(),
                        f,
                    ))
                    .and_then(|()| self.check(nix_value_call(self.ctx, self.state, f, value, out)))
                    .and_then(|()| self.check(nix_value_force(self.ctx, self.state, out)))
                    .and_then(|()| read_string(self.ctx, out).ok_or_else(|| self.error()));
                nix_value_decref(self.ctx, out);
                r
            });
            nix_value_decref(self.ctx, f);
            result
        }
    }
}

#[derive(Clone, Copy)]
enum Lock {
    Virtual,
    Check,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Mode {
    Build,
    Raw,
}

#[derive(Clone)]
enum Resolved {
    Build { drv: String, outputs: Vec<String> },
    Raw(String),
    Pass(String),
}

fn candidates(fragment: &str, system: &str) -> Result<Vec<Vec<String>>, String> {
    let attr_paths = if fragment.is_empty() {
        vec![
            format!("packages.{system}.default"),
            format!("defaultPackage.{system}"),
        ]
    } else {
        vec![fragment.to_owned()]
    };
    let strings = match attr_paths.as_slice() {
        [only] if only.starts_with('.') => vec![only[1..].to_owned()],
        _ => [
            format!("packages.{system}."),
            format!("legacyPackages.{system}."),
        ]
        .iter()
        .map(|prefix| format!("{prefix}{}", attr_paths[0]))
        .chain(attr_paths.iter().cloned())
        .collect(),
    };
    strings.iter().map(|s| attr_path(s)).collect()
}

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\t', "\\t")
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

fn config_files() -> Vec<std::path::PathBuf> {
    let mut files = vec![
        "/etc/nix/nix.conf".into(),
        "/etc/nix/nix.custom.conf".into(),
    ];
    if let Some(dir) = std::env::var_os("NIX_CONF_DIR") {
        files.push(Path::new(&dir).join("nix.conf"));
    }
    if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME") {
        files.push(Path::new(&dir).join("nix/nix.conf"));
    } else if let Some(home) = std::env::var_os("HOME") {
        files.push(Path::new(&home).join(".config/nix/nix.conf"));
    }
    files
}

fn config_stamp() -> Vec<Option<SystemTime>> {
    config_files()
        .iter()
        .map(|file| std::fs::metadata(file).and_then(|m| m.modified()).ok())
        .collect()
}

fn handle(
    ev: &mut Evaluator,
    stamp: &[Option<SystemTime>],
    stream: UnixStream,
) -> Result<bool, String> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let mut reader = BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);
    let mut line = String::new();
    reader.read_line(&mut line).map_err(|e| e.to_string())?;
    let line = line.trim_end_matches('\n');
    let fields: Vec<&str> = line.splitn(4, '\t').collect();
    let mut keep_going = true;
    let reply = match fields.as_slice() {
        ["quit"] => {
            let _ = (&stream).write_all(b"ok\tbye\n");
            return Ok(false);
        }
        ["eval", cwd, installable] => {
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
        ["resolve", ..] if config_stamp() != stamp => {
            keep_going = false;
            "ok\tpass\tthe Nix configuration changed\n".to_owned()
        }
        ["resolve", cwd, mode, installable] => {
            let mode = match *mode {
                "build" => Mode::Build,
                _ => Mode::Raw,
            };
            let started = Instant::now();
            let result = ev.resolve(cwd, mode, installable);
            eprintln!(
                "penix-evald: resolve {installable} in {:.3} s",
                started.elapsed().as_secs_f64()
            );
            match result {
                Ok(Resolved::Build { drv, outputs }) => {
                    format!("ok\tbuild\t{drv}\t{}\n", outputs.join(","))
                }
                Ok(Resolved::Raw(value)) => format!("ok\traw\t{}\n", escape(&value)),
                Ok(Resolved::Pass(reason)) => format!("ok\tpass\t{}\n", escape(&reason)),
                Err(e) => format!("ok\tpass\t{}\n", escape(&e)),
            }
        }
        _ => format!("err\tunknown request '{line}'\n"),
    };
    (&stream)
        .write_all(reply.as_bytes())
        .map_err(|e| e.to_string())?;
    Ok(keep_going)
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
    let stamp = config_stamp();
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
                unsafe { libc::_exit(0) };
            }
        }
    });
    eprintln!("penix-evald: listening on {}", socket.display());
    for stream in listener.incoming() {
        LAST_ACTIVITY.store(now_secs(), Ordering::SeqCst);
        let keep_going = match stream {
            Ok(stream) => handle(&mut ev, &stamp, stream).unwrap_or_else(|e| {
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
    unsafe { libc::_exit(0) }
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
