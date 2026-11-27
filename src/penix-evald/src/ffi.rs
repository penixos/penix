#![allow(non_camel_case_types)]

use std::ffi::{c_char, c_int, c_uint, c_void};

macro_rules! opaque {
    ($($name:ident),*) => {
        $(#[repr(C)] pub struct $name { _private: [u8; 0] })*
    };
}

opaque!(
    nix_c_context,
    Store,
    EvalState,
    nix_value,
    PrimOp,
    nix_eval_state_builder,
    nix_fetchers_settings,
    nix_flake_settings,
    nix_flake_reference_parse_flags,
    nix_flake_reference,
    nix_flake_lock_flags,
    nix_locked_flake
);

pub type nix_err = c_int;
pub const NIX_OK: nix_err = 0;

pub type nix_get_string_callback =
    unsafe extern "C" fn(start: *const c_char, n: c_uint, user_data: *mut c_void);

pub type PrimOpFun = unsafe extern "C" fn(
    user_data: *mut c_void,
    context: *mut nix_c_context,
    state: *mut EvalState,
    args: *mut *mut nix_value,
    ret: *mut nix_value,
);

unsafe extern "C" {
    pub fn nix_c_context_create() -> *mut nix_c_context;
    pub fn nix_err_msg(
        context: *mut nix_c_context,
        read: *const nix_c_context,
        n: *mut c_uint,
    ) -> *const c_char;
    pub fn nix_clear_err(context: *mut nix_c_context);

    pub fn nix_libutil_init(context: *mut nix_c_context) -> nix_err;
    pub fn nix_libstore_init(context: *mut nix_c_context) -> nix_err;
    pub fn nix_libexpr_init(context: *mut nix_c_context) -> nix_err;
    pub fn nix_setting_set(
        context: *mut nix_c_context,
        key: *const c_char,
        value: *const c_char,
    ) -> nix_err;

    pub fn nix_store_open(
        context: *mut nix_c_context,
        uri: *const c_char,
        params: *mut *mut *const c_char,
    ) -> *mut Store;

    pub fn nix_eval_state_builder_new(
        context: *mut nix_c_context,
        store: *mut Store,
    ) -> *mut nix_eval_state_builder;
    pub fn nix_eval_state_builder_load(
        context: *mut nix_c_context,
        builder: *mut nix_eval_state_builder,
    ) -> nix_err;
    pub fn nix_eval_state_build(
        context: *mut nix_c_context,
        builder: *mut nix_eval_state_builder,
    ) -> *mut EvalState;

    pub fn nix_alloc_primop(
        context: *mut nix_c_context,
        fun: PrimOpFun,
        arity: c_int,
        name: *const c_char,
        args: *mut *const c_char,
        doc: *const c_char,
        user_data: *mut c_void,
    ) -> *mut PrimOp;
    pub fn nix_register_primop(context: *mut nix_c_context, primop: *mut PrimOp) -> nix_err;

    pub fn nix_value_force(
        context: *mut nix_c_context,
        state: *mut EvalState,
        value: *mut nix_value,
    ) -> nix_err;
    pub fn nix_value_incref(context: *mut nix_c_context, value: *mut nix_value) -> nix_err;
    pub fn nix_value_decref(context: *mut nix_c_context, value: *mut nix_value) -> nix_err;
    pub fn nix_copy_value(
        context: *mut nix_c_context,
        value: *mut nix_value,
        source: *const nix_value,
    ) -> nix_err;
    pub fn nix_get_string(
        context: *mut nix_c_context,
        value: *const nix_value,
        callback: nix_get_string_callback,
        user_data: *mut c_void,
    ) -> nix_err;
    pub fn nix_get_attr_byname(
        context: *mut nix_c_context,
        value: *const nix_value,
        state: *mut EvalState,
        name: *const c_char,
    ) -> *mut nix_value;

    pub fn nix_fetchers_settings_new(context: *mut nix_c_context) -> *mut nix_fetchers_settings;
    pub fn nix_flake_settings_new(context: *mut nix_c_context) -> *mut nix_flake_settings;
    pub fn nix_flake_settings_add_to_eval_state_builder(
        context: *mut nix_c_context,
        settings: *mut nix_flake_settings,
        builder: *mut nix_eval_state_builder,
    ) -> nix_err;
    pub fn nix_flake_reference_parse_flags_new(
        context: *mut nix_c_context,
        settings: *mut nix_flake_settings,
    ) -> *mut nix_flake_reference_parse_flags;
    pub fn nix_flake_reference_parse_flags_free(flags: *mut nix_flake_reference_parse_flags);
    pub fn nix_flake_reference_parse_flags_set_base_directory(
        context: *mut nix_c_context,
        flags: *mut nix_flake_reference_parse_flags,
        base_directory: *const c_char,
        base_directory_len: usize,
    ) -> nix_err;
    pub fn nix_flake_reference_and_fragment_from_string(
        context: *mut nix_c_context,
        fetch_settings: *mut nix_fetchers_settings,
        flake_settings: *mut nix_flake_settings,
        parse_flags: *mut nix_flake_reference_parse_flags,
        str: *const c_char,
        str_len: usize,
        flake_reference_out: *mut *mut nix_flake_reference,
        fragment_callback: nix_get_string_callback,
        fragment_callback_user_data: *mut c_void,
    ) -> nix_err;
    pub fn nix_flake_reference_free(reference: *mut nix_flake_reference);
    pub fn nix_flake_lock_flags_new(
        context: *mut nix_c_context,
        settings: *mut nix_flake_settings,
    ) -> *mut nix_flake_lock_flags;
    pub fn nix_flake_lock_flags_free(flags: *mut nix_flake_lock_flags);
    pub fn nix_flake_lock_flags_set_mode_virtual(
        context: *mut nix_c_context,
        flags: *mut nix_flake_lock_flags,
    ) -> nix_err;
    pub fn nix_flake_lock(
        context: *mut nix_c_context,
        fetch_settings: *mut nix_fetchers_settings,
        flake_settings: *mut nix_flake_settings,
        eval_state: *mut EvalState,
        flags: *mut nix_flake_lock_flags,
        reference: *mut nix_flake_reference,
    ) -> *mut nix_locked_flake;
    pub fn nix_locked_flake_free(locked: *mut nix_locked_flake);
    pub fn nix_locked_flake_get_output_attrs(
        context: *mut nix_c_context,
        settings: *mut nix_flake_settings,
        eval_state: *mut EvalState,
        locked: *mut nix_locked_flake,
    ) -> *mut nix_value;
}
