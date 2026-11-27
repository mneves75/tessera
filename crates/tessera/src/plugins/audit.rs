use std::ffi::CStr;

use super::Instance;

#[cfg(not(test))]
unsafe extern "C" {
    fn tessera_audit_permission(
        plugin: *const std::ffi::c_char,
        run: u64,
        action: *const std::ffi::c_char,
        count: usize,
    );
}

pub(super) fn record(instance: &Instance, action: &CStr, count: usize) {
    if count == 0 {
        return;
    }
    #[cfg(not(test))]
    if let Ok(id) = std::ffi::CString::new(urlencoding::encode(&instance.0).as_bytes()) {
        // SAFETY: Both strings are NUL-terminated and live through the synchronous C call.
        // The shim passes them to the system log using a constant format string.
        unsafe { tessera_audit_permission(id.as_ptr(), instance.1, action.as_ptr(), count) }
    }
    #[cfg(test)]
    let _ = (instance, action);
}
