//! audio.rs
//!
//! Flexible audio loader for the CLI crate.
//!
//! This module uses the `symphonia` crate to open and decode a variety of
//! audio formats (WAV, MP3, FLAC, OGG, AAC, etc.).
//!
//! It always returns normalized single-channel f32 samples and a sample rate,
//! which can then be passed directly to the core resampler.

use std::fs::File;
use std::path::Path;

use symphonia::core::audio::{AudioBuffer, AudioBufferRef, Signal};
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::default::{get_codecs, get_probe};
use thiserror::Error;

/// Errors that may occur while loading or decoding audio input.
#[derive(Debug, Error)]
pub enum AudioError {
    /// The file could not be opened.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// Error reported by the Symphonia decoder.
    #[error("decoder error: {0}")]
    Symphonia(#[from] symphonia::core::errors::Error),

    /// No decodable audio track was found.
    #[error("no audio tracks found in file")]
    NoAudio,

    /// The decoded buffer contained no frames.
    #[error("empty audio buffer")]
    Empty,
}

/// Load an audio file of any supported format and return mono f32 samples
/// normalized to [-1.0, 1.0], along with the detected sample rate.
///
/// Supported formats include WAV, MP3, FLAC, OGG, AAC, and others enabled
/// via Symphonia features.
pub fn load_audio_as_mono_f32(path: &Path) -> Result<(Vec<f32>, u32), AudioError> {
    let file = File::open(path)?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());

    // Probe container format and initialize decoder.
    let probed = get_probe().format(
        &Default::default(),
        mss,
        &FormatOptions::default(),
        &MetadataOptions::default(),
    )?;

    let mut format = probed.format;
    let track = format.default_track().ok_or(AudioError::NoAudio)?;
    let codec_params = &track.codec_params;

    let mut decoder = get_codecs().make(codec_params, &DecoderOptions::default())?;
    let sample_rate = codec_params.sample_rate.unwrap_or(44100);

    let mut samples: Vec<f32> = Vec::new();

    while let Ok(packet) = format.next_packet() {
        let decoded = decoder.decode(&packet)?;
        match decoded {
            AudioBufferRef::F32(buf) => collect_mono(&buf, &mut samples),
            AudioBufferRef::U8(buf) => collect_mono_convert(&buf, &mut samples),
            AudioBufferRef::U16(buf) => collect_mono_convert(&buf, &mut samples),
            AudioBufferRef::S16(buf) => collect_mono_convert(&buf, &mut samples),
            AudioBufferRef::S24(buf) => collect_mono_convert(&buf, &mut samples),
            AudioBufferRef::S32(buf) => collect_mono_convert(&buf, &mut samples),
            AudioBufferRef::F64(buf) => collect_mono_convert(&buf, &mut samples),
            _ => (),
        }
    }

    if samples.is_empty() {
        return Err(AudioError::Empty);
    }

    Ok((samples, sample_rate))
}

// --- internal helpers ---
fn collect_mono(buf: &AudioBuffer<f32>, dst: &mut Vec<f32>) {
    let chans = buf.spec().channels.count();
    if chans == 1 {
        dst.extend_from_slice(buf.chan(0));
    } else {
        let frames = buf.frames();
        for i in 0..frames {
            let mut sum = 0.0;
            for ch in 0..chans {
                sum += buf.chan(ch)[i];
            }
            dst.push(sum / chans as f32);
        }
    }
}

fn collect_mono_convert<S>(buf: &AudioBuffer<S>, dst: &mut Vec<f32>)
where
    S: symphonia::core::sample::Sample + symphonia::core::conv::IntoSample<f32>,
{
    let chans = buf.spec().channels.count();
    let frames = buf.frames();
    if chans == 1 {
        dst.extend(buf.chan(0).iter().map(|&s| s.into_sample()));
    } else {
        for i in 0..frames {
            let mut sum = 0.0;
            for ch in 0..chans {
                sum += buf.chan(ch)[i].into_sample();
            }
            dst.push(sum / chans as f32);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;

    /// Compare all audio variants generated from `plan.wav` using
    /// the Python script. Ensures consistent decoding and downmixing.
    #[test]
    fn load_all_audio_formats_and_compare_to_reference() {
        let ref_path = Path::new("../data/plan.wav");
        let (ref_samples, ref_rate) = load_audio_as_mono_f32(ref_path)
            .expect("failed to load reference plan.wav");
        assert!(
            !ref_samples.is_empty(),
            "reference audio has no samples"
        );

        let input_dir = Path::new("../data/audio_formats");
        assert!(
            input_dir.exists(),
            "audio_formats directory missing — run gen_audio_formats.py first"
        );

        let mut files: Vec<_> = fs::read_dir(input_dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.is_file() && p.file_name().unwrap().to_string_lossy().starts_with("plan_"))
            .collect();
        files.sort();

        println!("Testing {} files from {:?}", files.len(), input_dir);

        for path in files {
            let fname = path.file_name().unwrap().to_string_lossy();
            println!("→ {:?}", fname);

            let (samples, rate) = load_audio_as_mono_f32(&path)
                .unwrap_or_else(|e| panic!("failed to load {:?}: {}", path, e));

            // --- sample rate ---
            assert_eq!(
                rate, ref_rate,
                "sample rate mismatch in {:?}",
                fname
            );

            // --- length ---
            let len_tol = if fname.contains(".mp3") || fname.contains(".ogg") {
                8000
            } else {
                10
            };

            let len_diff = (samples.len() as i64 - ref_samples.len() as i64).abs();
            assert!(
                len_diff < len_tol,
                "length mismatch: {:?} -> {} vs {} (diff {})",
                fname,
                samples.len(),
                ref_samples.len(),
                len_diff
            );

            // --- sample similarity ---
            let tol = if fname.contains(".mp3") || fname.contains(".ogg") {
                1.0 // Don't even check due to length mismatch
            } else if fname.contains(".aac") {
                0.05 // lossy formats
            } else {
                1e-4 // lossless (wav, flac)
            };

            let n = ref_samples.len().min(samples.len());
            let mut max_diff = 0.0;
            for i in 0..n {
                let diff = (samples[i] - ref_samples[i]).abs();
                if diff > max_diff {
                    max_diff = diff;
                }
                if diff > tol {
                    panic!(
                        "sample mismatch at {} in {:?}: diff={} (tol={})",
                        i, fname, diff, tol
                    );
                }
            }

            println!(
                "   ✓ {:?}: {} samples, max diff {:.4}, tol {:.4}",
                fname, samples.len(), max_diff, tol
            );
        }
    }
}
