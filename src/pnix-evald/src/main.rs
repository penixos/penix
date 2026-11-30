#[allow(dead_code)]
mod client;
mod ffi;
mod store;

use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_uint, c_void};
use std::io::{BufRead, BufReader, Write};
use std::os::fd::FromRawFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::process::ExitCode;
use std::ptr;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use client::{request, socket_path};
use ffi::*;

const USAGE: &str = "\
usage: pnix-evald <command>

  eval INSTALLABLE   print the .drv path of a flake attribute, evaluated by the
                     resident evaluator (started on demand)
  serve [SOCKET]     run the resident evaluator in the foreground
  stop               stop the resident evaluator

The evaluator keeps one evaluation state alive, so values shared with
`builtins.pnixShare KEY VALUE` (unchanged flake inputs, PnixOS's package
set) are evaluated once and reused by later evaluations.
";

const IDLE_EXIT: Duration = Duration::from_secs(5 * 60);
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
    answers: HashMap<(String, Mode, String), Resolved>,
    /// Answers that may hold for other revisions of their flake, with what
    /// they were computed from (nix_locked_flake_pnix_deps), newest first.
    kept: store::Store,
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
                answers: HashMap::new(),
                kept: store::Store::new(&client::settings_fingerprint()),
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
            ev.check(nix_eval_state_pnix_record_reads(ctx, ev.state))?;
            Ok(ev)
        }
    }

    fn eval(&mut self, cwd: &str, installable: &str) -> Result<String, String> {
        self.with_flake(
            cwd,
            installable,
            Lock::Virtual,
            &[],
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

    /// Resolves installables of one command. Those of the same flake are
    /// resolved together: one lock, and their derivations evaluated in
    /// parallel. Always one answer per installable.
    fn resolve_many(
        &mut self,
        cwd: &str,
        mode: Mode,
        overrides: &[(String, String)],
        installables: &[String],
    ) -> Vec<Resolved> {
        let mut answers: Vec<Option<Resolved>> = vec![None; installables.len()];
        let mut groups: Vec<(&str, Vec<usize>)> = Vec::new();
        for (i, installable) in installables.iter().enumerate() {
            let flake = installable
                .split_once('#')
                .map_or(installable.as_str(), |(f, _)| f);
            match groups.iter_mut().find(|(f, _)| *f == flake) {
                Some((_, members)) => members.push(i),
                None => groups.push((flake, vec![i])),
            }
        }
        for (_, members) in groups {
            let fragments: Result<Vec<String>, String> = members
                .iter()
                .map(|&i| self.fragment(cwd, &installables[i]))
                .collect();
            let group = fragments.and_then(|fragments| {
                self.resolve_group(cwd, mode, overrides, &installables[members[0]], &fragments)
            });
            match group {
                Ok(group) => {
                    for (&i, answer) in members.iter().zip(group) {
                        answers[i] = Some(answer);
                    }
                }
                Err(e) => {
                    for &i in &members {
                        answers[i] = Some(Resolved::Pass(e.clone()));
                    }
                }
            }
        }
        answers
            .into_iter()
            .map(|a| a.unwrap_or_else(|| Resolved::Pass("unresolved".into())))
            .collect()
    }

    fn fragment(&self, cwd: &str, installable: &str) -> Result<String, String> {
        unsafe {
            let flags = self.nonnull(nix_flake_reference_parse_flags_new(
                self.ctx,
                self.flake_settings,
            ))?;
            let result = self
                .check(nix_flake_reference_parse_flags_set_base_directory(
                    self.ctx,
                    flags,
                    cwd.as_ptr().cast(),
                    cwd.len(),
                ))
                .and_then(|()| {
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
                    nix_flake_reference_free(reference);
                    Ok(fragment)
                });
            nix_flake_reference_parse_flags_free(flags);
            result
        }
    }

    fn resolve_group(
        &mut self,
        cwd: &str,
        mode: Mode,
        overrides: &[(String, String)],
        installable: &str,
        fragments: &[String],
    ) -> Result<Vec<Resolved>, String> {
        let system = self.setting("system")?;
        self.with_flake(
            cwd,
            installable,
            Lock::Check,
            overrides,
            |ev, outputs, _, flake| unsafe {
                let pass = |reason: &str| {
                    fragments
                        .iter()
                        .map(|_| Resolved::Pass(reason.into()))
                        .collect()
                };
                if flake.nix_config {
                    return Ok(pass("the flake declares nixConfig"));
                }
                if ev.has_attr(outputs, "schemas")? {
                    return Ok(pass("the flake declares its own schemas"));
                }
                let paths: Vec<Vec<Vec<String>>> = fragments
                    .iter()
                    .map(|fragment| candidates(fragment, &system, mode.role()))
                    .collect::<Result<_, _>>()?;
                let keys: Vec<String> = paths.iter().map(|p| format!("{p:?}")).collect();
                let mut answers: Vec<Option<Resolved>> = vec![None; fragments.len()];
                let mut fresh = Vec::new();
                let mut held: HashMap<Rc<str>, bool> = HashMap::new();
                let stored = matches!(mode, Mode::Build | Mode::Develop);
                for (i, key) in keys.iter().enumerate() {
                    if let Some(fp) = &flake.fingerprint {
                        let remembered = ev.answers.get(&(fp.clone(), mode, key.clone())).cloned();
                        let kept = stored
                            .then(|| ev.kept.exact(fp, mode.name(), key))
                            .flatten()
                            .and_then(|line| decode(&line));
                        if let Some(answer) = remembered.or(kept)
                            && ev.still_valid(&answer)
                        {
                            answers[i] = Some(answer);
                            continue;
                        }
                    }
                    if !stored {
                        continue;
                    }
                    let candidates: Vec<(Rc<str>, Resolved)> = ev
                        .kept
                        .reusable(mode.name(), key)
                        .into_iter()
                        .filter_map(|(deps, line)| Some((Rc::from(deps), decode(&line)?)))
                        .collect();
                    for (deps, answer) in candidates {
                        let holds = match held.get(&deps) {
                            Some(&holds) => holds,
                            None => {
                                let holds = ev.deps_hold(flake.locked, &deps);
                                held.insert(deps.clone(), holds);
                                holds
                            }
                        };
                        if holds && ev.still_valid(&answer) {
                            if let Some(fp) = &flake.fingerprint {
                                ev.kept.put_exact(fp, mode.name(), key, &encode(&answer));
                            }
                            answers[i] = Some(answer);
                            break;
                        }
                    }
                }
                let mut found = Vec::new();
                let mut used = vec![0u32; fragments.len()];
                for (i, path) in paths.iter().enumerate() {
                    if answers[i].is_some() {
                        continue;
                    }
                    nix_pnix_deps_take();
                    let selected = ev.find(outputs, path)?;
                    used[i] = nix_pnix_deps_take();
                    match selected {
                        Some((value, schema)) => found.push((i, value, schema)),
                        None => {
                            answers[i] =
                                Some(Resolved::Pass("no such flake output attribute".into()))
                        }
                    }
                }
                if found.len() > 1 && matches!(mode, Mode::Build) {
                    ev.force_drv_paths(found.iter().map(|(_, value, _)| *value));
                }
                for (i, value, schema) in found {
                    nix_pnix_deps_take();
                    let result = match mode {
                        Mode::Build => ev.build_target(value),
                        Mode::Raw => ev.coerce_to_string(value).map(Resolved::Raw),
                        Mode::Json => ev.json_of(value),
                        Mode::Develop => ev.develop_target(value),
                        Mode::Run => {
                            ev.run_target(value, matches!(schema.as_str(), "apps" | "defaultApp"))
                        }
                    };
                    nix_value_decref(ev.ctx, value);
                    used[i] = nix_pnix_deps_unite(used[i], nix_pnix_deps_take());
                    let answer = result.unwrap_or_else(Resolved::Pass);
                    if matches!(
                        answer,
                        Resolved::Build { .. } | Resolved::Raw(_) | Resolved::Run { .. }
                    ) {
                        fresh.push(i);
                    }
                    answers[i] = Some(answer);
                }
                for i in fresh {
                    let deps: Option<Rc<str>> = if stored {
                        ev.deps(flake.locked, used[i]).ok().map(Rc::from)
                    } else {
                        None
                    };
                    if let (Some(dir), Some(deps)) =
                        (std::env::var_os("PNIX_EVALD_DEPS_DIR"), &deps)
                    {
                        let _ = std::fs::write(
                            Path::new(&dir).join(format!("{}-{i}.json", now_secs())),
                            deps.as_bytes(),
                        );
                    }
                    let answer = answers[i].clone().expect("answered");
                    let is_build = matches!(answer, Resolved::Build { .. });
                    if let Some(fp) = &flake.fingerprint {
                        if stored && is_build {
                            ev.kept
                                .put_exact(fp, mode.name(), &keys[i], &encode(&answer));
                        } else {
                            ev.answers
                                .insert((fp.clone(), mode, keys[i].clone()), answer.clone());
                        }
                    }
                    if let (Some(deps), true) = (&deps, is_build) {
                        ev.kept
                            .put_reusable(mode.name(), &keys[i], deps, &encode(&answer));
                    }
                }
                Ok(answers.into_iter().map(|a| a.expect("answered")).collect())
            },
        )
    }

    /// Starts evaluating the derivations of several targets at once.
    unsafe fn force_drv_paths(&mut self, values: impl Iterator<Item = *mut nix_value>) {
        unsafe {
            let mut drv_paths = Vec::new();
            for value in values {
                if let Ok(true) = self.has_attr(value, "drvPath")
                    && let Ok(attr) = self.attr(value, "drvPath")
                {
                    drv_paths.push(attr);
                }
            }
            if nix_values_force_parallel(
                self.ctx,
                self.state,
                drv_paths.as_mut_ptr(),
                drv_paths.len(),
            ) != NIX_OK
            {
                nix_clear_err(self.ctx);
            }
            for attr in drv_paths {
                nix_value_decref(self.ctx, attr);
            }
        }
    }

    /// What an answer was computed from: the reads, whole trees and
    /// metadata among the events of the dependency set it used.
    fn deps(&self, locked: *mut nix_locked_flake, used: u32) -> Result<String, String> {
        let mut out = String::new();
        self.check(unsafe {
            nix_locked_flake_pnix_deps_of(
                self.ctx,
                self.fetch_settings,
                self.state,
                locked,
                used,
                collect_string,
                (&mut out as *mut String).cast(),
            )
        })?;
        Ok(out)
    }

    fn deps_hold(&self, locked: *mut nix_locked_flake, deps: &str) -> bool {
        let Ok(deps) = cstring(deps) else {
            return false;
        };
        let mut holds = false;
        let rc = unsafe {
            nix_locked_flake_pnix_deps_hold(
                self.ctx,
                self.fetch_settings,
                self.state,
                locked,
                deps.as_ptr(),
                &mut holds,
            )
        };
        if rc != NIX_OK {
            unsafe { nix_clear_err(self.ctx) };
            return false;
        }
        holds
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
        overrides: &[(String, String)],
        f: impl FnOnce(&mut Self, *mut nix_value, &str, FlakeInfo) -> Result<T, String>,
    ) -> Result<T, String> {
        unsafe {
            let flags = self.nonnull(nix_flake_reference_parse_flags_new(
                self.ctx,
                self.flake_settings,
            ))?;
            let result = self.with_flake_flags(flags, cwd, installable, lock, overrides, f);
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
        overrides: &[(String, String)],
        f: impl FnOnce(&mut Self, *mut nix_value, &str, FlakeInfo) -> Result<T, String>,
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
                for (input, flake) in overrides {
                    let mut reference: *mut nix_flake_reference = ptr::null_mut();
                    let mut fragment = String::new();
                    self.check(nix_flake_reference_and_fragment_from_string(
                        self.ctx,
                        self.fetch_settings,
                        self.flake_settings,
                        flags,
                        flake.as_ptr().cast(),
                        flake.len(),
                        &mut reference,
                        collect_string,
                        (&mut fragment as *mut String).cast(),
                    ))?;
                    let input = cstring(input)?;
                    let added = self.check(nix_flake_lock_flags_add_input_override(
                        self.ctx,
                        lock_flags,
                        input.as_ptr(),
                        reference,
                    ));
                    nix_flake_reference_free(reference);
                    added?;
                }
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
                    let mut flake_nix = String::new();
                    let nix_config = if nix_locked_flake_read_path(
                        self.ctx,
                        locked,
                        c"flake.nix".as_ptr(),
                        collect_string,
                        (&mut flake_nix as *mut String).cast(),
                    ) == NIX_OK
                    {
                        flake_nix.contains("nixConfig")
                    } else {
                        nix_clear_err(self.ctx);
                        true
                    };
                    let info = FlakeInfo {
                        fingerprint: known.then_some(fingerprint),
                        nix_config,
                        locked,
                    };
                    let result = f(self, outputs, &fragment, info);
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
    ) -> Result<Option<(*mut nix_value, String)>, String> {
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
                    return Ok(Some((value, path[0].clone())));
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

    unsafe fn apply_to_string(
        &mut self,
        expr: &str,
        value: *mut nix_value,
    ) -> Result<String, String> {
        unsafe {
            let f = self.nonnull(nix_alloc_value(self.ctx, self.state))?;
            let out = self.nonnull(nix_alloc_value(self.ctx, self.state));
            let result = out.and_then(|out| {
                let expr = cstring(expr)?;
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

    /// `nix eval INSTALLABLE [--apply EXPR]` without --raw or --json: the value
    /// as Nix prints it, for the values whose printing is simple enough to
    /// match exactly (booleans, integers, null, strings); anything else passes.
    fn print(
        &mut self,
        cwd: &str,
        installable: &str,
        apply: Option<&str>,
    ) -> Result<Resolved, String> {
        let system = self.setting("system")?;
        self.with_flake(
            cwd,
            installable,
            Lock::Check,
            &[],
            |ev, outputs, fragment, flake| unsafe {
                if flake.nix_config {
                    return Ok(Resolved::Pass("the flake declares nixConfig".into()));
                }
                if ev.has_attr(outputs, "schemas")? {
                    return Ok(Resolved::Pass("the flake declares its own schemas".into()));
                }
                let Some((value, _)) =
                    ev.find(outputs, &candidates(fragment, &system, Role::Build)?)?
                else {
                    return Ok(Resolved::Pass("no such flake output attribute".into()));
                };
                let printed = match apply {
                    None => ev.printed(value),
                    Some(expr) => ev.applied(expr, cwd, value).and_then(|result| {
                        let printed = ev.printed(result);
                        nix_value_decref(ev.ctx, result);
                        printed
                    }),
                };
                nix_value_decref(ev.ctx, value);
                Ok(printed?.map_or_else(
                    || Resolved::Pass("a value only nix eval prints".into()),
                    Resolved::Raw,
                ))
            },
        )
    }

    /// `expr` (parsed relative to `cwd`, as `nix eval --apply` does) applied
    /// to `value`.
    unsafe fn applied(
        &mut self,
        expr: &str,
        cwd: &str,
        value: *mut nix_value,
    ) -> Result<*mut nix_value, String> {
        unsafe {
            let f = self.nonnull(nix_alloc_value(self.ctx, self.state))?;
            let out = self.nonnull(nix_alloc_value(self.ctx, self.state));
            let result = out.and_then(|out| {
                let expr = cstring(expr)?;
                let base = cstring(cwd)?;
                self.check(nix_expr_eval_from_string(
                    self.ctx,
                    self.state,
                    expr.as_ptr(),
                    base.as_ptr(),
                    f,
                ))
                .and_then(|()| self.check(nix_value_call(self.ctx, self.state, f, value, out)))
                .map(|()| out)
                .inspect_err(|_| {
                    nix_value_decref(self.ctx, out);
                })
            });
            nix_value_decref(self.ctx, f);
            result
        }
    }

    /// The value as `nix eval` prints it, if it is a boolean, an integer, null
    /// or a string.
    unsafe fn printed(&mut self, value: *mut nix_value) -> Result<Option<String>, String> {
        unsafe {
            self.check(nix_value_force(self.ctx, self.state, value))?;
            Ok(match nix_get_type(self.ctx, value) {
                NIX_TYPE_BOOL => Some(
                    if nix_get_bool(self.ctx, value) {
                        "true"
                    } else {
                        "false"
                    }
                    .to_owned(),
                ),
                NIX_TYPE_INT => Some(nix_get_int(self.ctx, value).to_string()),
                NIX_TYPE_NULL => Some("null".to_owned()),
                NIX_TYPE_STRING => {
                    let s = read_string(self.ctx, value).ok_or_else(|| self.error())?;
                    (!s.contains('\u{fffd}')).then(|| literal_string(&s))
                }
                _ => None,
            })
        }
    }

    unsafe fn json_of(&mut self, value: *mut nix_value) -> Result<Resolved, String> {
        const EXPR: &str = r#"v:
          let
            hasPath = x:
              if builtins.isPath x then true
              else if builtins.isList x then builtins.any hasPath x
              else if builtins.isAttrs x then
                (if x ? __toString then false
                 else if x ? outPath then hasPath x.outPath
                 else builtins.any hasPath (builtins.attrValues x))
              else false;
          in if hasPath v then "" else "1" + builtins.toJSON v"#;
        let json = unsafe { self.apply_to_string(EXPR, value)? };
        Ok(match json.strip_prefix('1') {
            Some(json) => Resolved::Raw(json.to_owned()),
            None => Resolved::Pass("the value contains paths".into()),
        })
    }

    unsafe fn develop_target(&mut self, value: *mut nix_value) -> Result<Resolved, String> {
        unsafe {
            if self.string_attr(value, "type")?.as_deref() != Some("derivation") {
                return Ok(Resolved::Pass("not a derivation".into()));
            }
            match self.string_attr(value, "drvPath")? {
                Some(drv) => Ok(Resolved::Build {
                    drv,
                    outputs: Vec::new(),
                }),
                None => Ok(Resolved::Pass("drvPath is not a string".into())),
            }
        }
    }

    unsafe fn run_target(&mut self, value: *mut nix_value, app: bool) -> Result<Resolved, String> {
        const APP: &str = r#"v:
          if (v.type or null) != "app" then "" else
          let
            context = builtins.getContext v.program;
            paths = builtins.concatLists (builtins.attrValues (builtins.mapAttrs (path: info:
              (if info.path or false then [ path ] else [ ])
              ++ (if info.allOutputs or false then [ "${path}^*" ] else [ ])
              ++ map (output: "${path}^${output}") (info.outputs or [ ])) context));
          in builtins.concatStringsSep "
" ([ (builtins.unsafeDiscardStringContext v.program) ] ++ paths)"#;
        const PACKAGE: &str = r#"v:
          if (v.type or null) != "derivation" then "" else
          let
            main = if v ? meta && v.meta ? mainProgram then v.meta.mainProgram
              else if v ? pname then v.pname
              else (builtins.parseDrvName v.name).name;
          in builtins.concatStringsSep "
" [
            (builtins.unsafeDiscardStringContext "${v.outPath}/bin/${main}")
            "${builtins.unsafeDiscardStringContext v.drvPath}^${v.outputName}"
          ]"#;
        let text = unsafe { self.apply_to_string(if app { APP } else { PACKAGE }, value)? };
        let mut lines = text.lines();
        match lines.next() {
            Some(program) if program.starts_with("/nix/store/") => Ok(Resolved::Run {
                program: program.to_owned(),
                context: lines.map(str::to_owned).collect(),
            }),
            _ => Ok(Resolved::Pass(
                "not an app or derivation in the store".into(),
            )),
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
    Json,
    Develop,
    Run,
}

#[derive(Clone, Copy, PartialEq)]
enum Role {
    Build,
    Run,
    Develop,
}

impl Mode {
    fn name(self) -> &'static str {
        match self {
            Mode::Build => "build",
            Mode::Raw => "raw",
            Mode::Json => "json",
            Mode::Develop => "develop",
            Mode::Run => "run",
        }
    }

    fn role(self) -> Role {
        match self {
            Mode::Build | Mode::Raw | Mode::Json => Role::Build,
            Mode::Develop => Role::Develop,
            Mode::Run => Role::Run,
        }
    }
}

struct FlakeInfo {
    fingerprint: Option<String>,
    nix_config: bool,
    locked: *mut nix_locked_flake,
}

#[derive(Clone)]
enum Resolved {
    Build {
        drv: String,
        outputs: Vec<String>,
    },
    Raw(String),
    Run {
        program: String,
        context: Vec<String>,
    },
    Pass(String),
}

const SCHEMAS: &[(&str, &[Role], Option<&str>)] = &[
    ("apps", &[Role::Run], Some("default")),
    ("defaultApp", &[Role::Run], Some("")),
    ("devShells", &[Role::Develop], Some("default")),
    ("devShell", &[Role::Develop], Some("")),
    (
        "packages",
        &[Role::Build, Role::Run, Role::Develop],
        Some("default"),
    ),
    (
        "defaultPackage",
        &[Role::Build, Role::Run, Role::Develop],
        Some(""),
    ),
    (
        "legacyPackages",
        &[Role::Build, Role::Run, Role::Develop],
        None,
    ),
];

fn candidates(fragment: &str, system: &str, role: Role) -> Result<Vec<Vec<String>>, String> {
    if let Some(absolute) = fragment.strip_prefix('.') {
        return Ok(vec![attr_path(absolute)?]);
    }
    let parsed = if fragment.is_empty() {
        Vec::new()
    } else {
        attr_path(fragment)?
    };
    let mut paths = Vec::new();
    for (schema, roles, default) in SCHEMAS {
        if !roles.contains(&role) {
            continue;
        }
        let base = vec![(*schema).to_owned(), system.to_owned()];
        if parsed.is_empty() {
            if let Some(default) = default {
                let mut path = base;
                if !default.is_empty() {
                    path.push((*default).to_owned());
                }
                paths.push(path);
            }
        } else {
            let mut path = base;
            path.extend(parsed.iter().cloned());
            paths.push(path);
        }
    }
    if !parsed.is_empty() {
        paths.push(parsed);
    }
    Ok(paths)
}

/// A string as Nix prints it (printLiteralString): quoted, with `"`, `\\`,
/// newlines, returns, tabs and `${` escaped.
fn literal_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '$' if chars.peek() == Some(&'{') => out.push_str("\\$"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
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
    own_settings: &str,
    stream: UnixStream,
) -> Result<bool, String> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let mut reader = BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);
    let mut line = String::new();
    reader.read_line(&mut line).map_err(|e| e.to_string())?;
    let line = line.trim_end_matches('\n');
    let fields: Vec<&str> = line.split('\t').collect();
    let mut keep_going = true;
    let reply = match fields.as_slice() {
        ["quit"] => {
            let _ = (&stream).write_all(b"ok\tbye\n");
            return Ok(false);
        }
        ["eval", cwd, installable @ ..] => {
            let installable = &installable.join("\t");
            let started = Instant::now();
            let result = ev.eval(cwd, installable);
            eprintln!(
                "pnix-evald: {installable} in {:.3} s: {}",
                started.elapsed().as_secs_f64(),
                if result.is_ok() { "ok" } else { "error" }
            );
            match result {
                Ok(drv) => format!("ok\t{drv}\n"),
                Err(e) => format!("err\t{}\n", e.replace('\n', "\u{1f}")),
            }
        }
        [request @ ("resolve" | "resolve2"), cwd, mode, rest @ ..] => {
            let mode = match *mode {
                "build" => Mode::Build,
                "json" => Mode::Json,
                "develop" => Mode::Develop,
                "run" => Mode::Run,
                _ => Mode::Raw,
            };
            let (settings, rest) = if *request == "resolve" {
                (None, rest)
            } else {
                (rest.first().copied(), rest.get(1..).unwrap_or_default())
            };
            let (overrides, installables): (Vec<(String, String)>, Vec<String>) =
                if *request == "resolve" {
                    (Vec::new(), vec![rest.join("\t")])
                } else {
                    let count: usize = rest
                        .first()
                        .and_then(|n| n.parse().ok())
                        .unwrap_or(usize::MAX);
                    let rest = rest.get(1..).unwrap_or_default();
                    if count == usize::MAX || rest.len() < 2 * count {
                        return send(&stream, format!("err\tmalformed request '{line}'\n"), true);
                    }
                    let (pairs, installables) = rest.split_at(2 * count);
                    (
                        pairs
                            .chunks(2)
                            .map(|pair| (pair[0].to_owned(), pair[1].to_owned()))
                            .collect(),
                        installables.iter().map(|&i| i.to_owned()).collect(),
                    )
                };
            let started = Instant::now();
            let answers = if config_stamp() != stamp {
                keep_going = false;
                installables
                    .iter()
                    .map(|_| Resolved::Pass("the Nix configuration changed".into()))
                    .collect()
            } else if settings.is_some_and(|s| s != own_settings) {
                installables
                    .iter()
                    .map(|_| Resolved::Pass("the evaluator runs with other Nix settings".into()))
                    .collect()
            } else {
                ev.resolve_many(cwd, mode, &overrides, &installables)
            };
            eprintln!(
                "pnix-evald: resolve {} in {:.3} s",
                installables.join(" "),
                started.elapsed().as_secs_f64()
            );
            answers
                .iter()
                .map(|answer| format!("ok\t{}\n", encode(answer)))
                .collect()
        }
        ["print", cwd, settings, installable, apply] => {
            let answer = if config_stamp() != stamp {
                keep_going = false;
                Resolved::Pass("the Nix configuration changed".into())
            } else if *settings != own_settings {
                Resolved::Pass("the evaluator runs with other Nix settings".into())
            } else {
                let apply = (!apply.is_empty()).then_some(*apply);
                let started = Instant::now();
                let answer = ev
                    .print(cwd, installable, apply)
                    .unwrap_or_else(Resolved::Pass);
                eprintln!(
                    "pnix-evald: print {installable} in {:.3} s: {}",
                    started.elapsed().as_secs_f64(),
                    if matches!(answer, Resolved::Raw(_)) {
                        "printed"
                    } else {
                        "passed"
                    }
                );
                answer
            };
            format!("ok\t{}\n", encode(&answer))
        }
        _ => format!("err\tunknown request '{line}'\n"),
    };
    send(&stream, reply, keep_going)
}

fn send(stream: &UnixStream, text: String, keep_going: bool) -> Result<bool, String> {
    let mut stream = stream;
    stream
        .write_all(text.as_bytes())
        .map_err(|e| e.to_string())?;
    Ok(keep_going)
}

/// The answer `encode` wrote, if it is one that is kept on disk.
fn decode(line: &str) -> Option<Resolved> {
    match client::Resolved::decode(line) {
        client::Resolved::Build { drv, outputs } => Some(Resolved::Build {
            drv,
            outputs: outputs.split(',').map(str::to_owned).collect(),
        }),
        _ => None,
    }
}

fn encode(answer: &Resolved) -> String {
    match answer {
        Resolved::Build { drv, outputs } => format!("build\t{drv}\t{}", outputs.join(",")),
        Resolved::Raw(value) => format!("raw\t{}", escape(value)),
        Resolved::Run { program, context } => {
            format!("run\t{}\t{}", escape(program), escape(&context.join("\n")))
        }
        Resolved::Pass(reason) => format!("pass\t{}", escape(reason)),
    }
}

/// The listening socket systemd passed (socket activation), if any.
fn activated_listener() -> Option<UnixListener> {
    let pid: u32 = std::env::var("LISTEN_PID").ok()?.parse().ok()?;
    let fds: u32 = std::env::var("LISTEN_FDS").ok()?.parse().ok()?;
    if pid != std::process::id() || fds != 1 {
        return None;
    }
    unsafe {
        std::env::remove_var("LISTEN_PID");
        std::env::remove_var("LISTEN_FDS");
        std::env::remove_var("LISTEN_FDNAMES");
    }
    Some(unsafe { UnixListener::from_raw_fd(3) })
}

/// This process's resident memory, in bytes.
#[cfg(target_os = "linux")]
fn resident_bytes() -> Option<u64> {
    let statm = std::fs::read_to_string("/proc/self/statm").ok()?;
    let pages: u64 = statm.split_whitespace().nth(1)?.parse().ok()?;
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    Some(pages * u64::try_from(page).ok()?)
}

#[cfg(target_os = "macos")]
fn resident_bytes() -> Option<u64> {
    let mut info: libc::proc_taskinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_taskinfo>() as libc::c_int;
    let n = unsafe {
        libc::proc_pidinfo(
            std::process::id() as libc::c_int,
            libc::PROC_PIDTASKINFO,
            0,
            (&mut info as *mut libc::proc_taskinfo).cast(),
            size,
        )
    };
    (n == size).then_some(info.pti_resident_size)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn resident_bytes() -> Option<u64> {
    None
}

/// Collects garbage, returning freed memory to the system, and returns the
/// bytes the evaluator's heap still holds. Nix sizes its heap up front and
/// hardly collects during an evaluation, so most of what is resident after a
/// request is that request's garbage.
fn collect_garbage() -> Option<u64> {
    let symbol = |name: &std::ffi::CStr| unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
    let force_unmap = symbol(c"GC_set_force_unmap_on_gcollect");
    if !force_unmap.is_null() {
        let force_unmap: extern "C" fn(libc::c_int) = unsafe { std::mem::transmute(force_unmap) };
        force_unmap(1);
    }
    unsafe { ffi::nix_gc_now() };
    let heap_size = symbol(c"GC_get_heap_size");
    let free_bytes = symbol(c"GC_get_free_bytes");
    if heap_size.is_null() || free_bytes.is_null() {
        return None;
    }
    let heap_size: extern "C" fn() -> usize = unsafe { std::mem::transmute(heap_size) };
    let free_bytes: extern "C" fn() -> usize = unsafe { std::mem::transmute(free_bytes) };
    u64::try_from(heap_size().saturating_sub(free_bytes())).ok()
}

/// How large an evaluator may stay between requests: PNIX_EVALD_MAX_RESIDENT_MIB,
/// or a quarter of the machine's memory, between 2 and 4 GiB. Above it, the
/// evaluator collects garbage once it has answered, and exits only if what it
/// still holds is above it too; answers it kept are on disk.
fn resident_limit() -> u64 {
    const GIB: u64 = 1 << 30;
    if let Some(mib) = std::env::var("PNIX_EVALD_MAX_RESIDENT_MIB")
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
    {
        return mib << 20;
    }
    let pages = unsafe { libc::sysconf(libc::_SC_PHYS_PAGES) };
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    let total = u64::try_from(pages).unwrap_or(0) * u64::try_from(page).unwrap_or(0);
    (total / 4).clamp(2 * GIB, 4 * GIB)
}

fn serve(socket: &Path) -> Result<(), String> {
    let activated = activated_listener();
    if activated.is_none() && socket.exists() {
        if UnixStream::connect(socket).is_ok() {
            return Err(format!(
                "an evaluator is already listening on {}",
                socket.display()
            ));
        }
        std::fs::remove_file(socket).map_err(|e| format!("{}: {e}", socket.display()))?;
    }
    let own_settings = client::settings_fingerprint();
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    let mut config = std::env::var("NIX_CONFIG").unwrap_or_default();
    config.push_str(&format!("\npure-eval = true\neval-cores = {cores}\n"));
    unsafe { std::env::set_var("NIX_CONFIG", config) };
    let stamp = config_stamp();
    let mut ev = Evaluator::new()?;
    let owns_socket = activated.is_none();
    let listener = match activated {
        Some(listener) => listener,
        None => {
            let listener =
                UnixListener::bind(socket).map_err(|e| format!("{}: {e}", socket.display()))?;
            std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o600))
                .map_err(|e| format!("{}: {e}", socket.display()))?;
            listener
        }
    };
    let idle_exit = std::env::var("PNIX_EVALD_IDLE_EXIT")
        .ok()
        .and_then(|s| s.parse().ok())
        .map_or(IDLE_EXIT, Duration::from_secs);
    let limit = resident_limit();
    LAST_ACTIVITY.store(now_secs(), Ordering::SeqCst);
    let watched = socket.to_owned();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_secs(60));
            if now_secs().saturating_sub(LAST_ACTIVITY.load(Ordering::SeqCst)) > idle_exit.as_secs()
            {
                if owns_socket {
                    let _ = std::fs::remove_file(&watched);
                }
                unsafe { libc::_exit(0) };
            }
        }
    });
    eprintln!("pnix-evald: listening on {}", socket.display());
    for stream in listener.incoming() {
        LAST_ACTIVITY.store(now_secs(), Ordering::SeqCst);
        let keep_going = match stream {
            Ok(stream) => handle(&mut ev, &stamp, &own_settings, stream).unwrap_or_else(|e| {
                eprintln!("pnix-evald: {e}");
                true
            }),
            Err(e) => {
                eprintln!("pnix-evald: accept: {e}");
                true
            }
        };
        LAST_ACTIVITY.store(now_secs(), Ordering::SeqCst);
        if !keep_going {
            break;
        }
        if resident_bytes().is_some_and(|bytes| bytes > limit) {
            let live = collect_garbage();
            if live.is_none_or(|bytes| bytes > limit) {
                eprintln!(
                    "pnix-evald: above {} MiB after collecting garbage, exiting",
                    limit >> 20
                );
                break;
            }
            eprintln!(
                "pnix-evald: collected garbage; {} MiB in use, {} MiB resident",
                live.unwrap_or(0) >> 20,
                resident_bytes().unwrap_or(0) >> 20
            );
        }
    }
    if owns_socket {
        let _ = std::fs::remove_file(socket);
    }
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
            eprintln!("pnix-evald: {e}");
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
