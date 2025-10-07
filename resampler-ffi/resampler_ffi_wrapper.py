"""
resampler_ffi_wrapper.py

High-level Python wrapper around the `resampler-ffi` shared library
using ctypes.

Single-buffer processing:
    with Resampler(in_rate, out_rate) as r:
        out = r.process(samples)
        out += r.flush()
        
Streaming processing via an iterable of chunks:
    with Resampler(in_rate, out_rate) as r:
        for out_chunk in r.process_stream(chunk_iterable):
            sink.write(out_chunk)
        final = r.flush()

All FFI resources (handles, error strings) are safely freed
when the object is closed or when the context exits.
"""
from typing import Iterable, Generator, Optional
import ctypes
from pathlib import Path
import sys
import numpy as np

# ---- Load the shared library ----
if sys.platform.startswith("win"):
    LIB_NAME = "resampler_ffi.dll"
elif sys.platform == "darwin":
    LIB_NAME = "libresampler_ffi.dylib"
else:  # Linux and others
    LIB_NAME = "libresampler_ffi.so"

LIB_PATH = Path(__file__).parent.parent / "target" / "debug" / LIB_NAME
LIB = ctypes.CDLL(LIB_PATH)

# --- Function prototypes ---
c_int = ctypes.c_int
c_uint = ctypes.c_uint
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

# ---- Helpers ----
def _free_reason(ptr):
    """Free a C string returned by the FFI (e.g. the reason pointer) (safe with NULL)."""
    if ptr: 
        LIB.resampler_free_cstr(ptr)

def _raise_on_error(code, reason_ptr):
    """Raise RuntimeError with reason (and free it) if rc != 0."""
    if code == 0:
        return
    reason = None
    if reason_ptr and reason_ptr.value:
        reason = reason_ptr.value.decode("utf-8", errors="replace")
    _free_reason(reason_ptr.value if reason_ptr and reason_ptr.value else None)
    raise RuntimeError(f"FFI call failed (code={code}): {reason or '<no reason>'}")

# ---- Wrapper class ----
class Resampler:
    """
    Python wrapper for the FFI resampler.

    Usage (single buffer):
        with Resampler(in_rate=48000, out_rate=16000) as r:
            out = r.process(samples)
            out += r.flush()

    Usage (streaming):
        with Resampler(in_rate=48000, out_rate=16000) as r:
            for out_chunk in r.process_stream(chunk_iterable):
                sink.write(out_chunk)
            final = r.flush()
    """
    def __init__(self, in_rate: int, out_rate: int, chunk_size: int = 0):
        self.in_rate = in_rate
        self.out_rate = out_rate
        self._handle = None
        self._create(in_rate, out_rate, chunk_size)

    def _create(self, in_rate, out_rate, chunk_size):
        reason = c_char_p()
        handle = LIB.resampler_create(
            c_uint(in_rate),
            c_uint(out_rate),
            c_size_t(chunk_size),
            ctypes.byref(reason),
        )
        if not handle:
            err = reason.value.decode("utf-8") if reason and reason.value else "<no reason>"
            _free_reason(reason.value if reason and reason.value else None)
            raise RuntimeError(f"resampler_create failed: {err}")
        self._handle = handle

    def __enter__(self):
        return self

    def __exit__(self, exc_type, exc, tb):
        self.close()

    def close(self):
        if self._handle:
            LIB.resampler_destroy(self._handle)
            self._handle = None

    def __del__(self):
        self.close()

    def setup(self, in_rate: int, out_rate: int, chunk_size: int = 0):
        """Reconfigure the resampler."""
        reason = c_char_p()
        rc = LIB.resampler_setup(
            self._handle,
            c_uint(in_rate),
            c_uint(out_rate),
            c_size_t(chunk_size),
            ctypes.byref(reason),
        )
        _raise_on_error(rc, reason)

    def process(self, samples: np.ndarray) -> np.ndarray:
        """Resample one buffer of float32 mono samples."""
        if samples.dtype != np.float32:
            samples = samples.astype(np.float32)
        samples = np.ascontiguousarray(samples)

        in_ptr = samples.ctypes.data_as(ctypes.POINTER(c_float))
        in_len = samples.size

        est_out = int(np.ceil(in_len * (self.out_rate / self.in_rate))) + 64
        out_buf = (c_float * est_out)()
        out_len = c_size_t()
        reason = c_char_p()

        rc = LIB.resampler_process(
            self._handle,
            in_ptr, in_len,
            out_buf, est_out,
            ctypes.byref(out_len),
            ctypes.byref(reason),
        )

        if rc == 2:  # buffer too small → reallocate
            required = out_len.value
            out_buf = (c_float * required)()
            out_len = c_size_t()
            rc = LIB.resampler_process(
                self._handle,
                in_ptr, in_len,
                out_buf, required,
                ctypes.byref(out_len),
                ctypes.byref(reason),
            )

        _raise_on_error(rc, reason)
        return np.frombuffer(out_buf, dtype=np.float32, count=out_len.value).copy()

    def flush(self) -> np.ndarray:
        """Flush any buffered samples."""
        est_out = 256
        out_buf = (c_float * est_out)()
        out_len = c_size_t()
        reason = c_char_p()

        rc = LIB.resampler_flush(
            self._handle,
            out_buf,
            est_out,
            ctypes.byref(out_len),
            ctypes.byref(reason),
        )

        if rc == 2:
            required = out_len.value
            out_buf = (c_float * required)()
            out_len = c_size_t()
            rc = LIB.resampler_flush(
                self._handle,
                out_buf,
                required,
                ctypes.byref(out_len),
                ctypes.byref(reason),
            )

        _raise_on_error(rc, reason)
        return np.frombuffer(out_buf, dtype=np.float32, count=out_len.value).copy()

    def process_stream(
        self, chunks: Iterable[np.ndarray], flush_at_end: bool = True
    ) -> Generator[np.ndarray, None, Optional[np.ndarray]]:
        """
        Process an iterable of numpy arrays (e.g., chunks from a stream).

        Example:
            with Resampler(48000, 16000) as r:
                for out_chunk in r.process_stream(read_audio_chunks()):
                    sink.write(out_chunk)
        """
        for chunk in chunks:
            yield self.process(chunk)
        if flush_at_end:
            remaining = self.flush()
            if remaining.size > 0:
                yield remaining
