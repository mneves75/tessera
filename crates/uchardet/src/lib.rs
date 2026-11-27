//! Notepad++'s charset detector: the uchardet copy it vendors in `PowerEditor/src/uchardet`
//! (v8.9.9), compiled from `upstream/` with the `nsSMState` and `<cstdint>` corrections the
//! portability ledger records (ADR 0014).
//!
//! This crate answers only what uchardet answers. What Notepad++ does with the answer, ignoring
//! TIS-620 and mapping the name to a code page through `EncodingMapper`
//! (`FileManager::detectCodepage`, `Buffer.cpp:1934-1945`), belongs to `npp_core` (ENC-LOAD-1).

use std::ffi::{CStr, c_char, c_int, c_void};

unsafe extern "C" {
    fn uchardet_new() -> *mut c_void;
    fn uchardet_delete(ud: *mut c_void);
    fn uchardet_handle_data(ud: *mut c_void, data: *const c_char, len: usize) -> c_int;
    fn uchardet_data_end(ud: *mut c_void);
    fn uchardet_get_charset(ud: *mut c_void) -> *const c_char;
}

/// Deletes the detector on every path out of [`detect`].
struct Detector(*mut c_void);

impl Drop for Detector {
    fn drop(&mut self) {
        // SAFETY: `self.0` came from `uchardet_new` and is deleted exactly once, here.
        unsafe { uchardet_delete(self.0) }
    }
}

/// The charset name uchardet reports for `bytes`, as `FileManager::detectCodepage` reads it
/// (`Buffer.cpp:1937-1940`): one `uchardet_handle_data` call over the whole slice, then
/// `uchardet_data_end`. `None` is uchardet's empty answer, given for pure ASCII and when no prober
/// is confident (`uchardet.h`).
///
/// Notepad++ only ever passes the first load block (`blockSize`, `Buffer.cpp:56`); uchardet reads
/// the length as 32 bits (`uchardet.cpp`, `(PRUint32)len`), so a slice of 4 GiB or more is cut
/// exactly as upstream would cut it.
pub fn detect(bytes: &[u8]) -> Option<String> {
    // SAFETY: `uchardet_new` allocates with throwing `new`, so it never returns null. A
    // `std::bad_alloc` escaping uchardet is outside this binding's contract (ADR 0014), as it is
    // for Notepad++'s `detectCodepage`.
    let detector = Detector(unsafe { uchardet_new() });
    // SAFETY: the handle is live until `detector` drops; `bytes` is valid for `bytes.len()` bytes
    // and uchardet only reads it during the call. A non-zero return means a prober allocation
    // failed (`nsUniversalDetector.cpp:161-176`; throwing `new` makes it unreachable), and
    // `detectCodepage` ignores the return value too.
    unsafe {
        uchardet_handle_data(detector.0, bytes.as_ptr().cast(), bytes.len());
        uchardet_data_end(detector.0);
    }
    // SAFETY: `uchardet_get_charset` returns the detector's own NUL-terminated `std::string`
    // buffer, valid until the detector changes or is deleted; it is copied before either happens.
    let name = unsafe { CStr::from_ptr(uchardet_get_charset(detector.0)) }
        .to_string_lossy()
        .into_owned();
    (!name.is_empty()).then_some(name)
}
