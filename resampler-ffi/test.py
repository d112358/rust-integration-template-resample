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
import sys
import numpy as np
import soundfile as sf
from resampler_ffi_wrapper import Resampler

# Parse command line arguments
if len(sys.argv) == 4:
    input_path = sys.argv[1]
    output_path = sys.argv[2]
    out_rate = int(sys.argv[3])
else:
    print("Usage: python test.py <input_path> <output_path> <output_rate>")
    sys.exit(1)

# Read into mono float32 array
in_data, in_rate = sf.read(input_path, dtype='float32')
if in_data.ndim > 1:
    in_data = in_data.mean(axis=1)
in_data = np.ascontiguousarray(in_data, dtype=np.float32)
print(f"Loaded {input_path}: {len(in_data)} samples @ {in_rate} Hz")

# Resample
with Resampler(in_rate, out_rate) as r:
    out_data = r.process(in_data)
    flush_data = r.flush()
    out_data = np.concatenate([out_data, flush_data])
print(f"Resampled to {len(out_data)} samples @ {out_rate} Hz")

# Write output WAV as PCM 16
sf.write(output_path, out_data, out_rate, subtype="PCM_16")
print(f"Wrote {output_path}")
