#!/usr/bin/env python3
"""
Generate multiple audio files (different formats and channel variants)
from a single reference file (e.g. plan.wav).

These can be used to test the Symphonia-based loader in resampler-cli/audio.rs.
"""

# -------------------------------------------------------------
# IMPORTS
# -------------------------------------------------------------
from pathlib import Path
import numpy as np
import soundfile as sf
try:
    from pydub import AudioSegment
except ImportError:
    print("⚠️  Missing 'audioop' module — installing 'audioop-lts' is recommended:")
    print("    pip install audioop-lts")
    print("    (required for PyDub on Python 3.13+)")

# -------------------------------------------------------------
# CONFIG
# -------------------------------------------------------------
in_path = Path("data/plan.wav")          # reference audio file (16-bit mono)
out_dir = Path("data/audio_formats")    # where all variants will be written
out_dir.mkdir(exist_ok=True)

# -------------------------------------------------------------
# LOAD REFERENCE
# -------------------------------------------------------------
data, sr = sf.read(in_path, dtype="float32")
print(f"Loaded reference: {in_path} ({len(data)} samples @ {sr} Hz)")

# For simplicity, ensure data is mono (take channel 0 if needed)
if data.ndim > 1:
    data = data[:, 0]

# Helper: make stereo by duplicating channel
def make_stereo(mono):
    return np.stack([mono, mono], axis=1)

# -------------------------------------------------------------
# DEFINE TARGET VARIANTS
# -------------------------------------------------------------
formats = [
    ("wav", "PCM_16"),  # baseline WAV 16-bit
    ("wav", "PCM_24"),  # 24-bit WAV
    ("wav", "FLOAT"),   # 32-bit float WAV
    ("flac", None),
    ("ogg", None),      # Vorbis
    ("mp3", None),
]

# -------------------------------------------------------------
# GENERATE VARIANTS
# -------------------------------------------------------------
for fmt, subtype in formats:
    for ch in ["mono", "stereo"]:
        # Prepare data
        samples = data if ch == "mono" else make_stereo(data)

        # WAV/FLAC/Others via soundfile if supported
        out_file = out_dir / f"plan_{ch}.{fmt}"
        if fmt == "wav" or fmt == "flac":
            sf.write(out_file, samples, sr, subtype=subtype or "PCM_16")
            print(f"Wrote {out_file}")
        else:
            # For compressed formats, use pydub (requires ffmpeg installed)
            tmp_wav = out_dir / "tmp.wav"
            sf.write(tmp_wav, samples, sr, subtype="PCM_16")
            audio = AudioSegment.from_wav(tmp_wav)
            audio.export(out_file, format=fmt)
            tmp_wav.unlink(missing_ok=True)
            print(f"Wrote {out_file}")

print("\n✅ Generated all variants in", out_dir.resolve())
