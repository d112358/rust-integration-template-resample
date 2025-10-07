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
from pathlib import Path
import numpy as np
import soundfile as sf
from resampler_ffi_wrapper import Resampler

def read_chunks(path, chunk_size):
    """Chunk generator for streaming example"""
    data, sr = sf.read(path, dtype="float32")
    if data.ndim > 1:
        data = data.mean(axis=1)
    for i in range(0, len(data), chunk_size):
        yield data[i:i+chunk_size], sr

def single_buffer_example(in_path, out_path, out_rate):
    """Example showing single-buffer usage of Resampler class"""
    # Read into mono float32 array
    in_data, in_rate = sf.read(in_path, dtype='float32')
    if in_data.ndim > 1:
        in_data = in_data.mean(axis=1)
    in_data = np.ascontiguousarray(in_data, dtype=np.float32)
    print(f"Loaded {in_path}: {len(in_data)} samples @ {in_rate} Hz")

    # Resample
    with Resampler(in_rate, out_rate) as r:
        out_data = r.process(in_data)
        flush_data = r.flush()
        out_data = np.concatenate([out_data, flush_data])
    print(f"Resampled to {len(out_data)} samples @ {out_rate} Hz")

    # Write output WAV as PCM 16
    sf.write(out_path, out_data, out_rate, subtype="PCM_16")
    print(f"Saved to {out_path}")

def streaming_example(in_path, out_path, out_rate, chunk_size):
    """Example showing streaming usage of Resampler class"""
    # Read into list of mono float32 buffers
    chunks, sr = zip(*[(chunk, rate) for chunk, rate in read_chunks(in_path, chunk_size)])
    in_rate = sr[0]
    total_samples = sum([len(c) for c in chunks])
    print(f"Loaded {in_path}: {len(chunks)} chunks ({total_samples} samples) @ {in_rate} Hz")

    # Resample
    with Resampler(in_rate, out_rate) as r:
        out_parts = []
        for out_chunk in r.process_stream([c for c in chunks]):
            out_parts.append(out_chunk)
        out_data = np.concatenate(out_parts)
    print(f"Resampled to {len(out_parts)} chunks ({len(out_data)} samples) @ {out_rate} Hz")

    sf.write(out_path, out_data, out_rate, subtype="PCM_16")
    print(f"Saved to {out_path}")


# ---- Main entry point ----
if __name__ == "__main__":
    # Parse command line arguments
    if len(sys.argv) == 4:
        input_path = Path(sys.argv[1])
        output_path = Path(sys.argv[2])
        out_rate = int(sys.argv[3])
    else:
        print("Usage: python test.py <input_path> <output_path> <output_rate>")
        sys.exit(1)

    # Run examples
    output_path_streaming = output_path.parent / (output_path.stem + "_streaming" + output_path.suffix)    
    single_buffer_example(input_path, output_path, out_rate)
    streaming_example(input_path, output_path_streaming, out_rate, chunk_size=2048)
