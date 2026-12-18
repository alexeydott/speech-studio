//! Tiny C ABI contract fixture only. Never loads weights or uses a GPU.
use std::{
    ffi::{c_char, CStr},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
};
static LOADED: AtomicUsize = AtomicUsize::new(0);
static FREED: AtomicUsize = AtomicUsize::new(0);
pub struct State {
    mode: i32,
    fail: bool,
    stopped: AtomicBool,
}
#[no_mangle]
pub extern "C" fn fixture_loaded() -> usize {
    LOADED.load(SeqCst)
}
#[no_mangle]
pub extern "C" fn fixture_freed() -> usize {
    FREED.load(SeqCst)
}
#[no_mangle]
pub extern "C" fn drama_version() -> *const c_char {
    b"fixture\0".as_ptr().cast()
}
#[no_mangle]
pub extern "C" fn drama_last_error() -> *const c_char {
    b"test setter failed\0".as_ptr().cast()
}
#[no_mangle]
pub extern "C" fn drama_sample_rate() -> u32 {
    24000
}
#[no_mangle]
pub unsafe extern "C" fn drama_load(dir: *const c_char, _: u32, _: u32) -> *mut State {
    LOADED.fetch_add(1, SeqCst);
    Box::into_raw(Box::new(State {
        mode: 0,
        fail: CStr::from_ptr(dir).to_bytes() == b"bad-setter",
        stopped: AtomicBool::new(false),
    }))
}
#[cfg(has_setter)]
#[no_mangle]
pub unsafe extern "C" fn drama_set_ru_ipa_compat(p: *mut State, on: i32) -> i32 {
    if (*p).fail {
        return 1;
    }
    (*p).mode = on;
    0
}
#[no_mangle]
pub unsafe extern "C" fn drama_free(p: *mut State) {
    FREED.fetch_add(1, SeqCst);
    drop(Box::from_raw(p));
}
#[no_mangle]
pub unsafe extern "C" fn drama_cancel(p: *mut State) {
    (*p).stopped.store(true, SeqCst);
}
#[no_mangle]
pub unsafe extern "C" fn drama_speak(
    p: *mut State,
    _: *const c_char,
    _: *const c_char,
    _: *const c_char,
    _: *const std::ffi::c_void,
    out: *mut *mut f32,
    len: *mut usize,
) -> i32 {
    if (*p).stopped.swap(false, SeqCst) {
        return 2;
    }
    *out = Box::into_raw(Box::new(((*p).mode + 1) as f32));
    *len = 1;
    0
}
#[no_mangle]
pub unsafe extern "C" fn drama_free_audio(p: *mut f32, _: usize) {
    drop(Box::from_raw(p));
}
