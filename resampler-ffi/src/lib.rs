//! resampler-ffi
//!
//! C-compatible thin wrapper around `resampler-core::Resampler`.
//!
//! API summary (C semantics):
//!  - `resampler_create(in_rate, out_rate, chunk_size, &reason) -> handle`
//!      Allocate and return an opaque handle, or NULL on error. On error
//!      `reason` is set to a newly allocated C string (caller must free).
//!  - `resampler_setup(handle, in_rate, out_rate, chunk_size, &reason) -> int`
//!      Reconfigure an existing handle. Returns 0 on success, non-zero on error.
//!  - `resampler_process(handle, in_ptr, in_len, out_ptr, out_capacity, &out_len, &reason) -> int`
//!      Process input floats and write output into `out_ptr`. If out_capacity
//!      is too small the function returns non-zero and sets `out_len` to the
//!      required length.
//!  - `resampler_flush(handle, out_ptr, out_capacity, &out_len, &reason) -> int`
//!      Flush remaining buffered data.
//!  - `resampler_destroy(handle)` - free the handle.
//!  - `resampler_free_cstr(ptr)` - free a C string returned in `reason`.
//!
//! Error codes:
//!  0 = success
//!  1 = general error (see reason)
//!  2 = buffer too small (out_len set to required capacity)
//!  3 = invalid argument / null handle
//!
//! Safety: callers must ensure pointers passed in are valid; this wrapper
//! does appropriate checks and returns errors instead of panicking.

use std::ffi::CString;
use std::ffi::CStr;
use std::os::raw::{c_char, c_int};
use std::ptr;
use std::slice;

use resampler_core::Resampler;

/// Opaque handle type for C callers.
#[repr(C)]
pub struct ResamplerHandle {
    inner: *mut Resampler,
}

impl ResamplerHandle {
    fn from_box(b: Box<Resampler>) -> *mut ResamplerHandle {
        // Box the handle wrapper separately so caller sees an opaque pointer
        let h = Box::new(ResamplerHandle {
            inner: Box::into_raw(b),
        });
        Box::into_raw(h)
    }

    unsafe fn into_boxed_inner(handle: *mut ResamplerHandle) -> Option<Box<Resampler>> {
        if handle.is_null() {
            return None;
        }
        // Reconstruct the Box<ResamplerHandle> temporarily to access inner
        // but don't free the outer handle itself here.
        let outer_ref = &mut *handle;
        if outer_ref.inner.is_null() {
            return None;
        }
        // Create a Box from inner pointer (but do not free the outer handle
        // so we leak nothing). We'll copy the Resampler out by reconstructing
        // a Box and then forgetting it after use if we want to keep it.
        Some(Box::from_raw(outer_ref.inner))
    }

    unsafe fn restore_boxed_inner(handle: *mut ResamplerHandle, boxed_inner: Box<Resampler>) {
        // Put the boxed inner back into the outer handle and forget our local Box
        let outer_ref = &mut *handle;
        outer_ref.inner = Box::into_raw(boxed_inner);
    }
}

/// Create a newly allocated resampler instance.
/// On error returns NULL and sets `reason_out` (if non-NULL) to a newly allocated C string.
/// Caller must free the reason string with `resampler_free_cstr`.
///
/// `chunk_size` may be 0 to use the default.
#[no_mangle]
pub extern "C" fn resampler_create(
    in_rate: u32,
    out_rate: u32,
    chunk_size: usize,
    reason_out: *mut *mut c_char,
) -> *mut ResamplerHandle {
    // Helper to set reason and return null
    fn set_reason_and_null(reason_out: *mut *mut c_char, msg: String) -> *mut ResamplerHandle {
        if !reason_out.is_null() {
            let c = CString::new(msg).unwrap_or_else(|_| CString::new("internal error").unwrap());
            unsafe {
                // transfer ownership to caller
                *reason_out = c.into_raw();
            }
        }
        ptr::null_mut()
    }

    let chunk = if chunk_size == 0 { None } else { Some(chunk_size) };
    match Resampler::new(in_rate, out_rate, chunk) {
        Ok(r) => {
            let boxed = Box::new(r);
            ResamplerHandle::from_box(boxed)
        }
        Err(e) => set_reason_and_null(reason_out, format!("{}", e)),
    }
}

/// Destroy a handle previously returned by `resampler_create`.
#[no_mangle]
pub extern "C" fn resampler_destroy(handle: *mut ResamplerHandle) {
    if handle.is_null() {
        return;
    }
    unsafe {
        // Reconstruct and drop the outer handle
        let boxed_outer = Box::from_raw(handle);
        // Reconstruct and drop the inner Resampler if present
        if !boxed_outer.inner.is_null() {
            let _inner = Box::from_raw(boxed_outer.inner);
            // drops here
        }
        // boxed_outer drops here
    }
}

/// Free a C string previously returned as a reason. Safe to call with NULL.
#[no_mangle]
pub extern "C" fn resampler_free_cstr(ptr: *mut c_char) {
    if ptr.is_null() {
        return;
    }
    unsafe {
        // Recreate CString and drop it
        let _ = CString::from_raw(ptr);
    }
}

/// Helper to convert ResamplerError -> (code, message)
fn err_to_code_and_msg(e: resampler_core::ResamplerError) -> (c_int, String) {
    // General mapping; you can extend codes if needed
    (1, format!("{}", e))
}

/// Setup / reconfigure an existing handle.
/// Returns 0 on success, non-zero on error. On error `reason_out` is set (if non-null).
#[no_mangle]
pub extern "C" fn resampler_setup(
    handle: *mut ResamplerHandle,
    in_rate: u32,
    out_rate: u32,
    chunk_size: usize,
    reason_out: *mut *mut c_char,
) -> c_int {
    if handle.is_null() {
        if !reason_out.is_null() {
            let c = CString::new("null handle passed to resampler_setup").unwrap();
            unsafe {
                *reason_out = c.into_raw();
            }
        }
        return 3;
    }
    // Reconstruct boxed inner, call setup, then restore
    unsafe {
        match ResamplerHandle::into_boxed_inner(handle) {
            None => {
                if !reason_out.is_null() {
                    let c = CString::new("invalid handle internal pointer").unwrap();
                    *reason_out = c.into_raw();
                }
                return 3;
            }
            Some(mut boxed_inner) => {
                let chunk = if chunk_size == 0 { None } else { Some(chunk_size) };
                match boxed_inner.setup(in_rate, out_rate, chunk) {
                    Ok(()) => {
                        // restore boxed inner
                        ResamplerHandle::restore_boxed_inner(handle, boxed_inner);
                        return 0;
                    }
                    Err(e) => {
                        // restore boxed inner before returning
                        ResamplerHandle::restore_boxed_inner(handle, boxed_inner);
                        if !reason_out.is_null() {
                            let c = CString::new(format!("{}", e)).unwrap_or_else(|_| CString::new("error").unwrap());
                            *reason_out = c.into_raw();
                        }
                        return err_to_code_and_msg(e).0;
                    }
                }
            }
        }
    }
}

/// Process a buffer of input float32 samples.
/// - `in_ptr` points to `in_len` float32 samples (mono).
/// - `out_ptr` points to preallocated float32 buffer of capacity `out_capacity`.
/// - `out_len` is set to the number of output samples written (on success) or
///   the required number of samples (on buffer-too-small error).
/// - On error, returns non-zero and sets `reason_out` if provided.
///
/// Return codes:
/// 0 => success
/// 1 => general error (reason_out set)
/// 2 => out buffer too small (out_len set to required size; reason_out optionally provided)
/// 3 => invalid argument (null handle)
#[no_mangle]
pub extern "C" fn resampler_process(
    handle: *mut ResamplerHandle,
    in_ptr: *const f32,
    in_len: usize,
    out_ptr: *mut f32,
    out_capacity: usize,
    out_len: *mut usize,
    reason_out: *mut *mut c_char,
) -> c_int {
    // Validate args
    if handle.is_null() {
        if !reason_out.is_null() {
            let c = CString::new("null handle passed to resampler_process").unwrap();
            unsafe { *reason_out = c.into_raw(); }
        }
        return 3;
    }
    if in_ptr.is_null() {
        if !reason_out.is_null() {
            let c = CString::new("null input pointer").unwrap();
            unsafe { *reason_out = c.into_raw(); }
        }
        return 3;
    }
    if out_len.is_null() {
        if !reason_out.is_null() {
            let c = CString::new("null out_len pointer").unwrap();
            unsafe { *reason_out = c.into_raw(); }
        }
        return 3;
    }
    // Safe to create input slice
    let input = unsafe { slice::from_raw_parts(in_ptr, in_len) };

    // Extract boxed inner, call process, then restore
    unsafe {
        match ResamplerHandle::into_boxed_inner(handle) {
            None => {
                if !reason_out.is_null() {
                    let c = CString::new("invalid handle internal pointer").unwrap();
                    *reason_out = c.into_raw();
                }
                return 3;
            }
            Some(mut boxed_inner) => {
                match boxed_inner.process(input) {
                    Ok(output) => {
                        let required = output.len();
                        if required > out_capacity {
                            // write required size and error
                            *out_len = required;
                            // restore inner
                            ResamplerHandle::restore_boxed_inner(handle, boxed_inner);
                            if !reason_out.is_null() {
                                let c = CString::new(format!("output buffer too small: need {}", required)).unwrap();
                                *reason_out = c.into_raw();
                            }
                            return 2;
                        }
                        // copy output into out_ptr
                        if !out_ptr.is_null() && out_capacity > 0 {
                            ptr::copy_nonoverlapping(output.as_ptr(), out_ptr, required);
                        }
                        *out_len = required;
                        // restore boxed inner and return success
                        ResamplerHandle::restore_boxed_inner(handle, boxed_inner);
                        return 0;
                    }
                    Err(e) => {
                        // restore inner
                        ResamplerHandle::restore_boxed_inner(handle, boxed_inner);
                        if !reason_out.is_null() {
                            let c = CString::new(format!("{}", e)).unwrap_or_else(|_| CString::new("error").unwrap());
                            *reason_out = c.into_raw();
                        }
                        return err_to_code_and_msg(e).0;
                    }
                }
            }
        }
    }
}

/// Flush internal state and return any remaining resampled samples.
/// Same semantics as `resampler_process` for the output buffer handling.
#[no_mangle]
pub extern "C" fn resampler_flush(
    handle: *mut ResamplerHandle,
    out_ptr: *mut f32,
    out_capacity: usize,
    out_len: *mut usize,
    reason_out: *mut *mut c_char,
) -> c_int {
    if handle.is_null() {
        if !reason_out.is_null() {
            let c = CString::new("null handle passed to resampler_flush").unwrap();
            unsafe { *reason_out = c.into_raw(); }
        }
        return 3;
    }
    if out_len.is_null() {
        if !reason_out.is_null() {
            let c = CString::new("null out_len pointer").unwrap();
            unsafe { *reason_out = c.into_raw(); }
        }
        return 3;
    }

    unsafe {
        match ResamplerHandle::into_boxed_inner(handle) {
            None => {
                if !reason_out.is_null() {
                    let c = CString::new("invalid handle internal pointer").unwrap();
                    *reason_out = c.into_raw();
                }
                return 3;
            }
            Some(mut boxed_inner) => {
                match boxed_inner.flush() {
                    Ok(output) => {
                        let required = output.len();
                        if required > out_capacity {
                            *out_len = required;
                            ResamplerHandle::restore_boxed_inner(handle, boxed_inner);
                            if !reason_out.is_null() {
                                let c = CString::new(format!("output buffer too small: need {}", required)).unwrap();
                                *reason_out = c.into_raw();
                            }
                            return 2;
                        }
                        if !out_ptr.is_null() && out_capacity > 0 {
                            ptr::copy_nonoverlapping(output.as_ptr(), out_ptr, required);
                        }
                        *out_len = required;
                        // After flush we may want to reset internal state or leave as-is.
                        // Here we leave the object configured but with cleared leftovers (as per core flush).
                        ResamplerHandle::restore_boxed_inner(handle, boxed_inner);
                        return 0;
                    }
                    Err(e) => {
                        ResamplerHandle::restore_boxed_inner(handle, boxed_inner);
                        if !reason_out.is_null() {
                            let c = CString::new(format!("{}", e)).unwrap_or_else(|_| CString::new("error").unwrap());
                            *reason_out = c.into_raw();
                        }
                        return err_to_code_and_msg(e).0;
                    }
                }
            }
        }
    }
}
