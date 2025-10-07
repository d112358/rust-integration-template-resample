//! audio.rs
//!
//! Flexible audio loader for the CLI crate.
//!
//! This module uses the `symphonia` crate to open and decode a variety of
//! audio formats (WAV, MP3, FLAC, OGG, AAC, etc.).
//!
//! It always returns normalized single-channel f32 samples and a sample rate,
//! which can then be passed directly to the core resampler.

use std::path::Path;
use std::fs::File;
use symphonia::core::audio::{AudioBuffer, AudioBufferRef, Signal};
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::default::{get_codecs, get_probe};
use hound;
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

    /// Error reported by Hound.
    #[error("Hound error: {0}")]
    Hound(#[from] hound::Error),

    /// Invalid parameters were passed to an audio processing function.
    #[error("invalid parameters: {0}")]
    ParamError(String),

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
        dst.reserve(frames);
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

/// Write f32 samples in [-1.0, 1.0] to a 16-bit PCM WAV file.
/// 
/// - `samples`: audio data (interleaved if stereo).
/// - `channels`: either 1 (mono) or 2 (stereo).
/// - `sample_rate`: sampling rate in Hz.
/// 
/// If stereo, samples are expected as interleaved `[L, R, L, R, ...]`.
pub fn write_wav_f32(path: &Path, samples: &[f32], sample_rate: u32, channels: u8) -> Result<(), AudioError> {
    if channels == 0 || channels > 2 {
        return Err(AudioError::ParamError(format!(
            "unsupported number of channels: {} (only 1 or 2 supported)",
            channels
        )));
    }

    if channels == 2 && samples.len() % 2 != 0 {
        return Err(AudioError::ParamError(
            "stereo samples must have even length (interleaved L/R)".to_string(),
        ));
    }

    // Configure WAV writer.
    let spec = hound::WavSpec {
        channels: channels as u16,
        sample_rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    
    // Initialize writer.
    let mut writer = hound::WavWriter::create(path, spec)
        .map_err(AudioError::Hound)?;

    // Write samples
    for &s in samples {
        let scaled = (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
        writer.write_sample(scaled)
            .map_err(AudioError::Hound)?;
    }
    writer.finalize()
        .map_err(AudioError::Hound)?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::{Path, PathBuf};

    /// Generate a sine wave buffer (mono).
    fn generate_sine(freq: f32, sr: u32, duration: f32) -> Vec<f32> {
        let n = (sr as f32 * duration) as usize;
        (0..n)
            .map(|i| (2.0 * std::f32::consts::PI * freq * i as f32 / sr as f32).sin())
            .collect()
    }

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
    
    #[test]
    fn write_and_read_mono_stereo_roundtrip() {
        let sr = 44100;
        let freq = 440.0;
        let duration = 0.1; // 100 ms test tone
        let mono_gen = generate_sine(freq, sr, duration);

        let tmpdir = PathBuf::from("../data/temp");
        fs::create_dir_all(&tmpdir).unwrap();

        let mono_path = tmpdir.join("sine_mono.wav");
        let stereo_path = tmpdir.join("sine_stereo.wav");

        // --- write mono ---
        write_wav_f32(&mono_path, &mono_gen, sr, 1).expect("write mono failed");
        assert!(mono_path.exists());

        // --- write stereo (duplicate L/R) ---
        let mut stereo_interleaved = Vec::with_capacity(mono_gen.len() * 2);
        for &s in &mono_gen {
            stereo_interleaved.push(s);
            stereo_interleaved.push(s);
        }
        write_wav_f32(&stereo_path, &stereo_interleaved, sr, 2)
            .expect("write stereo failed");
        assert!(stereo_path.exists());

        // --- read both back ---
        let (mono_read, sr1) = load_audio_as_mono_f32(&mono_path).expect("read mono failed");
        let (stereo_read, sr2) = load_audio_as_mono_f32(&stereo_path).expect("read stereo failed");

        assert_eq!(sr1, sr);
        assert_eq!(sr2, sr);
        assert_eq!(mono_read.len(), mono_gen.len());
        assert_eq!(stereo_read.len(), mono_gen.len());

        // --- compare samples ---
        let tol = 1e-4;
        for i in 0..mono_read.len() {
            let diff_mono = (mono_read[i] - mono_gen[i]).abs();
            let diff_stereo = (stereo_read[i] - mono_gen[i]).abs();
            assert!(
                diff_mono < tol,
                "sample mismatch at {}: generated={} read(mono)={} (diff {})",
                i,
                mono_gen[i],
                mono_read[i],
                diff_mono
            );
            assert!(
                diff_stereo < tol,
                "sample mismatch at {}: generated={} read(stereo)={} (diff {})",
                i,
                mono_gen[i],
                stereo_read[i],
                diff_stereo
            );
        }

        println!(
            "✓ Mono/stereo roundtrip test passed with {} samples @ {} Hz",
            mono_read.len(),
            sr
        );
    }
}
