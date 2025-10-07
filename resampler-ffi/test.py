"""
ffi_example.py

Example usage of the resampler-ffi C API via ctypes.

This script:
 - loads an input WAV (any format supported by soundfile)
 - creates a resampler
 - processes the input buffer (handles buffer-too-small by reallocating)
 - flushes remaining samples
 - writes the resampled WAV

Adjust LIB_PATH to point to your compiled shared library.
"""
import ctypes
from pathlib import Path
import sys
import numpy as np
import soundfile as sf

# ---- Load the shared library ----
if sys.platform.startswith("win"):
    LIB_NAME = "resampler_ffi.dll"
elif sys.platform == "darwin":
    LIB_NAME = "libresampler_ffi.dylib"
else:  # Linux and others
    LIB_NAME = "libresampler_ffi.so"

LIB_PATH = Path(__file__).parent.parent / "target" / "debug" / LIB_NAME
LIB = ctypes.CDLL(LIB_PATH)

# --- Define function signatures ---
c_int = ctypes.c_int
c_size_t = ctypes.c_size_t
c_float = ctypes.c_float
c_char_p = ctypes.c_char_p
c_void_p = ctypes.c_void_p

# resampler_create(in_rate: u32, out_rate: u32, chunk_size: usize, reason_out: *mut *mut c_char) -> *mut ResamplerHandle
LIB.resampler_create.argtypes = [ctypes.c_uint, ctypes.c_uint, c_size_t, ctypes.POINTER(c_char_p)]
LIB.resampler_create.restype = c_void_p

# resampler_destroy(handle)
LIB.resampler_destroy.argtypes = [c_void_p]
LIB.resampler_destroy.restype = None

# resampler_free_cstr(ptr)
LIB.resampler_free_cstr.argtypes = [c_char_p]
LIB.resampler_free_cstr.restype = None

# resampler_setup(handle, in_rate, out_rate, chunk_size, reason_out) -> int
LIB.resampler_setup.argtypes = [c_void_p, ctypes.c_uint, ctypes.c_uint, c_size_t, ctypes.POINTER(c_char_p)]
LIB.resampler_setup.restype = c_int

# resampler_process(handle, in_ptr, in_len, out_ptr, out_capacity, out_len_ptr, reason_out) -> int
LIB.resampler_process.argtypes = [
    c_void_p,
    ctypes.POINTER(c_float), c_size_t,
    ctypes.POINTER(c_float), c_size_t,
    ctypes.POINTER(c_size_t),
    ctypes.POINTER(c_char_p),
]
LIB.resampler_process.restype = c_int

# resampler_flush(handle, out_ptr, out_capacity, out_len_ptr, reason_out) -> int
LIB.resampler_flush.argtypes = [c_void_p, ctypes.POINTER(c_float), c_size_t, ctypes.POINTER(c_size_t), ctypes.POINTER(c_char_p)]
LIB.resampler_flush.restype = c_int

# ---- Utility helpers ----
def free_reason(ptr):
    """Free a C string returned by the FFI (safe with NULL)."""
    if not ptr:
        return
    LIB.resampler_free_cstr(ptr)

def ensure_success(rc, reason_ptr):
    """Raise RuntimeError with reason (and free it) if rc != 0."""
    if rc == 0:
        return
    reason = None
    if reason_ptr and reason_ptr.value:
        reason = reason_ptr.value.decode('utf-8', errors='replace')
    free_reason(reason_ptr.value if reason_ptr and reason_ptr.value else None)
    raise RuntimeError(f"FFI call failed (code={rc}): {reason or '<no reason>'}")


# ---- Main flow ----
def main(in_wav: str, out_wav: str, out_rate: int):
    # 1) Load input WAV as float32 mono using soundfile
    data, in_rate = sf.read(in_wav, dtype='float32')
    # If stereo, downmix to mono by averaging channels
    if data.ndim > 1:
        data = data.mean(axis=1)
    # Ensure contiguous float32 numpy array
    data = np.ascontiguousarray(data, dtype=np.float32)
    print(f"Loaded {in_wav}: {len(data)} samples @ {in_rate} Hz")

    # 2) Create resampler handle
    reason_ptr = c_char_p()  # will receive pointer to allocated C string on error
    chunk_size = 0  # 0 => let core choose default
    handle = LIB.resampler_create(in_rate, out_rate, chunk_size, ctypes.byref(reason_ptr))
    if not handle:
        # creation failed, extract reason and raise
        reason = None
        if reason_ptr and reason_ptr.value:
            reason = reason_ptr.value.decode('utf-8', errors='replace')
        free_reason(reason_ptr.value if reason_ptr and reason_ptr.value else None)
        raise RuntimeError("resampler_create failed: " + (reason or "<no reason>"))
    print("resampler_create -> OK (handle {})".format(handle))

    # Use try/finally to ensure resources are freed
    try:
        # 3) Optional: call resampler_setup to demonstrate usage (same as creation)
        # (Uncomment if you want to reconfigure an existing handle)
        # setup_reason = c_char_p()
        # rc = lib.resampler_setup(handle, in_rate, out_rate, chunk_size, ctypes.byref(setup_reason))
        # if rc != 0:
        #     r = setup_reason.value.decode() if setup_reason and setup_reason.value else "<no reason>"
        #     free_reason(setup_reason.value if setup_reason and setup_reason.value else None)
        #     raise RuntimeError(f"resampler_setup failed: {r}")

        # 4) Process input buffer
        in_arr = (c_float * data.size).from_buffer_copy(data)
        in_ptr = ctypes.cast(in_arr, ctypes.POINTER(c_float))
        in_len = data.size

        # Estimate output size conservatively: input_len * (out_rate / in_rate) + margin
        est_out = int(np.ceil(in_len * (out_rate / in_rate))) + 64

        # Allocate output buffer as ctypes array
        out_buf = (c_float * est_out)()
        out_ptr = ctypes.cast(out_buf, ctypes.POINTER(c_float))
        out_capacity = est_out
        out_len_ptr = c_size_t()
        reason_ptr2 = c_char_p()

        rc = LIB.resampler_process(
            handle,
            in_ptr, in_len,
            out_ptr, out_capacity,
            ctypes.byref(out_len_ptr),
            ctypes.byref(reason_ptr2),
        )

        if rc == 2:
            # buffer too small — out_len_ptr contains required size
            required = out_len_ptr.value
            print(f"Output buffer too small: need {required}, reallocating")
            out_buf = (c_float * required)()
            out_ptr = ctypes.cast(out_buf, ctypes.POINTER(c_float))
            out_capacity = required
            out_len_ptr = c_size_t()
            # retry
            rc = LIB.resampler_process(
                handle,
                in_ptr, in_len,
                out_ptr, out_capacity,
                ctypes.byref(out_len_ptr),
                ctypes.byref(reason_ptr2),
            )

        if rc != 0:
            reason = reason_ptr2.value.decode('utf-8') if reason_ptr2 and reason_ptr2.value else "<no reason>"
            free_reason(reason_ptr2.value if reason_ptr2 and reason_ptr2.value else None)
            raise RuntimeError(f"resampler_process failed (rc={rc}): {reason}")

        out_len = out_len_ptr.value
        print(f"resampler_process -> wrote {out_len} samples")

        # Convert output to numpy array
        out_np = np.frombuffer(out_buf, dtype=np.float32, count=out_len).copy()

        # 5) Flush remaining samples
        flush_len_ptr = c_size_t()
        reason_ptr3 = c_char_p()
        # estimate small flush buffer; if too small, API will tell required size
        flush_est = 256
        flush_buf = (c_float * flush_est)()
        rc = LIB.resampler_flush(handle, ctypes.cast(flush_buf, ctypes.POINTER(c_float)), flush_est, ctypes.byref(flush_len_ptr), ctypes.byref(reason_ptr3))
        if rc == 2:
            required = flush_len_ptr.value
            print(f"Flush buffer too small: need {required}, reallocating")
            flush_buf = (c_float * required)()
            flush_len_ptr = c_size_t()
            rc = LIB.resampler_flush(handle, ctypes.cast(flush_buf, ctypes.POINTER(c_float)), required, ctypes.byref(flush_len_ptr), ctypes.byref(reason_ptr3))

        if rc != 0:
            reason = reason_ptr3.value.decode('utf-8') if reason_ptr3 and reason_ptr3.value else "<no reason>"
            free_reason(reason_ptr3.value if reason_ptr3 and reason_ptr3.value else None)
            raise RuntimeError(f"resampler_flush failed (rc={rc}): {reason}")

        flush_len = flush_len_ptr.value
        if flush_len > 0:
            flush_np = np.frombuffer(flush_buf, dtype=np.float32, count=flush_len).copy()
            out_np = np.concatenate([out_np, flush_np])
        print(f"Flush -> got {flush_len} samples; total output {out_np.size}")

        # 6) Save output file
        sf.write(out_wav, out_np, out_rate, subtype="PCM_16")
        print(f"Wrote resampled file: {out_wav}")

    finally:
        # Cleanup: destroy handle and free any reason strings still outstanding
        if handle:
            LIB.resampler_destroy(handle)
        # reason_ptr, reason_ptr2, reason_ptr3 freed after use above (if set)

# ---- Main entry point ----
if __name__ == "__main__":
    # Ensure shared lib exists
    if not Path(LIB_PATH).exists():
        print("Shared lib not found at", LIB_PATH, file=sys.stderr)
        sys.exit(1)
        
    # Parse command line arguments
    if len(sys.argv) == 4:
        input_path = sys.argv[1]
        output_path = sys.argv[2]
        out_rate = int(sys.argv[3])
    else:
        print("Usage: python test.py <input_path> <output_path> <output_rate>")
        sys.exit(1)

    # Run main
    main(input_path, output_path, out_rate)