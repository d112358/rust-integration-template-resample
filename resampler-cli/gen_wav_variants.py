#!/usr/bin/env python3
import soundfile as sf
import numpy as np
from pathlib import Path

# Input mono file (16-bit PCM)
in_path = Path("data/plan.wav")
data, samplerate = sf.read(in_path, dtype="float32")  # normalize to [-1,1] float32

out_dir = Path("data/wav_variants")
out_dir.mkdir(exist_ok=True)

# Helper: make stereo by duplicating channel
def make_stereo(mono: np.ndarray) -> np.ndarray:
    return np.stack([mono, mono], axis=1)

# Define formats
formats = [
    ("PCM_U8", "subtype", "PCM_U8", 8),
    ("PCM_16", "subtype", "PCM_16", 16),
    ("PCM_24", "subtype", "PCM_24", 24),
    ("PCM_32", "subtype", "PCM_32", 32),
    ("FLOAT", "subtype", "FLOAT", 32),
]

# Write out mono and stereo in all formats
for name, _, subtype, bits in formats:
    # Mono
    mono_file = out_dir / f"plan_{bits}bit_{name}_mono.wav"
    sf.write(mono_file, data, samplerate, subtype=subtype)
    print("Wrote", mono_file)

    # Stereo (duplicate channel)
    stereo = make_stereo(data)
    stereo_file = out_dir / f"plan_{bits}bit_{name}_stereo.wav"
    sf.write(stereo_file, stereo, samplerate, subtype=subtype)
    print("Wrote", stereo_file)
