//! resampler-core
//!
//! A small, portable resampler implementation.
//!
//! The goal is to provide a clean, dependency-free public API that
//! callers (FFI, PyO3, server, CLI, etc.) can use. The implementation
//! uses a simple linear interpolator by default (no external crates).
//! When built with the optional feature `rubato`, it proxies to the
//! `rubato` crate for higher quality resampling.
//!
//! Public API:
//! - `Resampler::new(in_rate, out_rate)` — create / configure a resampler
//! - `Resampler::setup(in_rate, out_rate)` — reconfigure an existing resampler
//! - `Resampler::process(&[f32]) -> Vec<f32>` — process an arbitrary-sized buffer
//! - `Resampler::reset()` — reset internal state (useful for stream boundaries)

#![deny(missing_docs)]

#[cfg(feature = "rubato")]
extern crate rubato;

use std::fmt;
use hound;

/// Errors returned by the core resampler API.
#[derive(Debug, thiserror::Error)]
pub enum ResamplerError {
    /// Invalid sample rate (zero or negative)
    #[error("invalid sample rate: {0}")]
    InvalidSampleRate(i32),

    /// Invalid chunk size (smaller than 16)
    #[error("invalid chunk size: {0}")]
    InvalidChunkSize(i32),

    /// Internal processing error
    #[error("processing error: {0}")]
    ProcessingError(String),

    /// File error (for WAV read/write helpers)
    #[error("file error: {0}")]
    FileError(String),
}

/// Result type used by the resampler crate.
pub type Result<T> = std::result::Result<T, ResamplerError>;

/// Main resampler type. It encapsulates configuration and state needed
/// to resample a mono float32 stream. If you need multichannel support,
/// call `process` per channel or wrap this struct.
pub struct Resampler {
    in_rate: u32,
    out_rate: u32,
    chunk_size: usize, // Process input in chunks of this size
    ratio: f64, // Precomputed ratio out/in
    t: f64, // Fractional position in input buffer at which output sample is taken.

    // When feature "rubato" is enabled we keep an optional boxed high-quality resampler behind the scenes.
    #[cfg(feature = "rubato")]
    inner_rubato: Option<rubato::SincFixedIn<f32>>,

    // Add a buffer to store leftover samples from the previous call to `process`.
    leftover: Vec<f32>,
}

impl fmt::Debug for Resampler {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Resampler")
            .field("in_rate", &self.in_rate)
            .field("out_rate", &self.out_rate)
            .field("chunk_size", &self.chunk_size)
            .field("ratio", &self.ratio)
            .field("t", &self.t)
            .finish()
    }
}

impl Resampler {
    /// Create a new `Resampler` configured for `in_rate` -> `out_rate`.
    /// Returns an error if sample rates are zero.
    pub fn new(in_rate: u32, out_rate: u32, chunk_size: Option<usize>) -> Result<Self> {
        if in_rate == 0 {
            return Err(ResamplerError::InvalidSampleRate(in_rate as i32));
        }
        if out_rate == 0 {
            return Err(ResamplerError::InvalidSampleRate(out_rate as i32));
        }
        let chunk_size = chunk_size.unwrap_or(1024); // default chunk size
        if chunk_size < 16 {
            return Err(ResamplerError::InvalidChunkSize(chunk_size as i32));
        }
        
        let ratio = out_rate as f64 / in_rate as f64;

        #[cfg(feature = "rubato")]
        {
            // Create a rubato sinc-based resampler for higher quality.
            // We'll configure it as fixed-in sinc resampler that accepts frames
            // of arbitrary length by buffering internally when necessary.
            use rubato::{SincInterpolationParameters, SincFixedIn, WindowFunction};

            let params = SincInterpolationParameters {
                sinc_len: 64,
                f_cutoff: 0.95,
                interpolation: rubato::SincInterpolationType::Linear,
                oversampling_factor: 256,
                window: WindowFunction::BlackmanHarris2,
            };
            const RUBATO_MAX_RELATIVE_RATIO: f64 = 10.0; // relative to the ratio provided to new()

            // 1 channel (mono), maximum chunk size will be chosen at runtime.
            let inner = SincFixedIn::<f32>::new(
                ratio,
                RUBATO_MAX_RELATIVE_RATIO,
                params,
                chunk_size, // number of input frames per call: small default
                1,   // channels
            )
            .map_err(|e| ResamplerError::ProcessingError(format!("rubato init: {}", e)))?;

            Ok(Self {
                in_rate,
                out_rate,
                t: 0.0,
                ratio,
                inner_rubato: Some(inner),
                chunk_size,
                leftover: Vec::new(),
            })
        }

        #[cfg(not(feature = "rubato"))]
        {
            Ok(Self {
                in_rate,
                out_rate,
                t: 0.0,
                ratio,
                chunk_size,
                leftover: Vec::new(),
            })
        }
    }

    /// Reconfigure the resampler for a new input/output sample rate.
    /// This resets internal streaming state.
    pub fn setup(&mut self, in_rate: u32, out_rate: u32, chunk_size: Option<usize>) -> Result<()> {
        if in_rate == 0 {
            return Err(ResamplerError::InvalidSampleRate(in_rate as i32));
        }
        if out_rate == 0 {
            return Err(ResamplerError::InvalidSampleRate(out_rate as i32));
        }
        let chunk_size = chunk_size.unwrap_or(1024); // default chunk size
        if chunk_size < 16 {
            return Err(ResamplerError::InvalidSampleRate(in_rate as i32));
        }
        
        self.in_rate = in_rate;
        self.out_rate = out_rate;
        self.chunk_size = chunk_size;
        self.ratio = out_rate as f64 / in_rate as f64;
        self.t = 0.0;
        self.leftover.clear();

        #[cfg(feature = "rubato")]
        {
            // Re-initialize rubato inner resampler.
            use rubato::{SincInterpolationParameters, SincFixedIn, WindowFunction};

            let params = SincInterpolationParameters {
                sinc_len: 64,
                f_cutoff: 0.95,
                interpolation: rubato::SincInterpolationType::Linear,
                oversampling_factor: 256,
                window: WindowFunction::BlackmanHarris2,
            };

            let inner = SincFixedIn::<f32>::new(
                self.ratio,
                10.0,
                params,
                self.chunk_size,
                1,
            )
            .map_err(|e| ResamplerError::ProcessingError(format!("rubato init: {}", e)))?;

            self.inner_rubato = Some(inner);
        }

        Ok(())
    }

    /// Reset streaming state (e.g. when starting a new stream or after a discontinuity).
    pub fn reset(&mut self) {
        self.t = 0.0;
        self.leftover.clear();

        #[cfg(feature = "rubato")]
        {
            use rubato::Resampler;
            if let Some(ref mut r) = self.inner_rubato {
                r.reset();
            }
        }
    }

    /// Return the configured input sample rate.
    pub fn in_rate(&self) -> u32 {
        self.in_rate
    }

    /// Return the configured output sample rate.
    pub fn out_rate(&self) -> u32 {
        self.out_rate
    }

    /// Process an input buffer of arbitrary length (mono, f32 samples) and
    /// return a `Vec<f32>` containing the resampled output.
    ///
    /// This function is safe to call repeatedly with successive chunks of a
    /// stream; internal state will ensure continuity across buffer boundaries.
    pub fn process(&mut self, input: &[f32]) -> Result<Vec<f32>> {
        
        // If input is empty, return empty output.
        if input.is_empty() {
            return Ok(Vec::new());
        }
        // Prepend leftover samples to the input buffer
        let mut full_input = self.leftover.clone();
        full_input.extend_from_slice(input);

        // Estimate output size and pre-allocate
        let est_len = ((input.len() as f64) * self.ratio).ceil() as usize + 2;
        let mut out_buf = Vec::with_capacity(est_len);
        
        // Process in chunks
        self.leftover.clear();
        for chunk in full_input.chunks(self.chunk_size) {
            // TODO: Add flush mechanism
            if chunk.len() >= self.chunk_size {
                let output = self.process_chunk(chunk)?;
                out_buf.extend_from_slice(&output);
            } else {
                self.leftover.extend_from_slice(chunk);
            }
        }

        Ok(out_buf)
    }

    /// Flush any leftover samples. This can be called after the final
    /// call to `process` to ensure all input has been consumed.
    /// Returns any remaining output samples.
    pub fn flush(&mut self) -> Result<Vec<f32>> {
        if self.leftover.is_empty() {
            return Ok(Vec::new());
        }

        // Estimate output size
        let est_len = ((self.leftover.len() as f64) * self.ratio).ceil() as usize;

        // If leftover is smaller than chunk size, pad with zeros.
        let mut full_input = self.leftover.clone();
        if full_input.len() < self.chunk_size {
            let to_add = self.chunk_size - full_input.len();
            full_input.extend(std::iter::repeat(0.0).take(to_add));
        }

        // Process and trim to estimated length
        let output = self.process_chunk(&full_input)?;
        let output = if output.len() > est_len {
            output[..est_len].to_vec()
        } else {
            output
        };

        // Update state and return
        self.leftover.clear();
        self.t = 0.0;
        Ok(output)
    }

    /// Process a single chunk of input samples. This is an internal helper.
    /// The chunk should be of length chunk_size. If it's shorter, the partial
    /// chunk is retained in `self.leftover` for the next call to `process`.
    /// 
    /// Returns the resampled output for this chunk.
    fn process_chunk(&mut self, input: &[f32]) -> Result<Vec<f32>> {
        // Verify chunk size
        if input.len() != self.chunk_size {
            return Err(ResamplerError::ProcessingError(format!(
                "process_chunk expects chunk of size {}, got {}",
                self.chunk_size,
                input.len()
            )));
        }

        #[cfg(feature = "rubato")]
        {
            use rubato::Resampler;

            // If rubato feature enabled, use high-quality resampling.
            if let Some(ref mut inner) = self.inner_rubato {
                // rubato expects Vec<Vec<f32>> where outer vec indexes channels.
                // we provide 1 channel.
                let in_frames: Vec<Vec<f32>> = vec![input.to_vec()];
                let out = inner
                    .process(&in_frames, None)
                    .map_err(|e| ResamplerError::ProcessingError(format!("rubato process: {}", e)))?;
                // out is Vec<Vec<f32>> with channels; we return the first channel.
                if out.is_empty() {
                    return Ok(Vec::new());
                }
                return Ok(out.into_iter().next().unwrap());
            }
        }

        // Fallback: crude linear interpolator
        // Estimate how many output samples we'll need to allocate.
        let est_len = ((input.len() as f64) * self.ratio).ceil() as usize + 2;
        let mut out_buf = Vec::with_capacity(est_len);

        // The algorithm iterates one *output* sample at a time, producing 
        // output samples at positions t_out that map to fractional positions 
        // in the input buffer: pos = t_out / ratio.
        // `self.t` is used to track the fractional read position relative to
        // the first sample of the provided input buffer.
        let mut pos = self.t; // fractional index into `input`, 0.0..(input.len())
        while (pos / 1.0) < (input.len() as f64) {
            // fractional pos might be >= input.len() at the end; break if so.
            if pos >= input.len() as f64 {
                break;
            }

            // integer and fractional part of pos
            let idx_signed = pos.floor() as isize;
            let idx = pos.floor() as usize;
            let frac = pos - (idx as f64);
            
            // samples to the left and right of the fractional index
            let left = if idx_signed >= 0 {input[idx]} else {input[0]};
            let right = if idx + 1 < input.len() {input[idx + 1]} else {input[idx]};

            // interpolate between left and right samples
            let interp_sample = (1.0 - frac as f32) * left + (frac as f32) * right;

            out_buf.push(interp_sample);

            // Advance output time by 1 / ratio input samples.
            pos += 1.0 / self.ratio;
        }

        // Save state for next buffer. We want `self.t` to represent the fractional
        // read position relative to the *next* buffer's start. Compute how far
        // we advanced into the input buffer.
        let advanced = pos; // fractional samples consumed from this input
        self.t = advanced - (input.len() as f64); // positive or negative

        Ok(out_buf)
    }
}

/// Helper function to read WAV file into f32 samples in [-1.0, 1.0].
/// Supports mono or stereo input:
/// - mono → returned as-is
/// - stereo → averaged down to mono
/// Supports 8, 16, 24, 32-bit integer PCM and 32-bit float PCM.
pub fn read_wav_mono_f32(path: &std::path::Path) -> Result<(Vec<f32>, u32)> {
    let mut reader = hound::WavReader::open(path)
        .map_err(|e| ResamplerError::FileError(format!("failed to open wav: {}", e)))?;
    let spec = reader.spec();

    if spec.channels != 1 && spec.channels != 2 {
        return Err(ResamplerError::FileError(format!(
            "unsupported channel count: {}, only mono or stereo supported",
            spec.channels
        )));
    }

    // Helper closure to fold stereo → mono
    let stereo_fold = |samples: Vec<(f32, f32)>| -> Vec<f32> {
        samples.into_iter().map(|(l, r)| 0.5 * (l + r)).collect()
    };

    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Int => {
            match spec.bits_per_sample {
                8 => {
                    if spec.channels == 1 {
                        reader
                            .samples::<i8>()
                            .map(|s| s.unwrap() as f32 / 128.0)
                            .collect()
                    } else {
                        let capacity = reader.len() as usize / 2;
                        let mut it = reader.samples::<i8>();
                        let mut v = Vec::with_capacity(capacity);
                        while let (Some(Ok(l)), Some(Ok(r))) = (it.next(), it.next()) {
                            v.push((l as f32 / 128.0, r as f32 / 128.0));
                        }
                        stereo_fold(v)
                    }
                }
                16 => {
                    if spec.channels == 1 {
                        reader
                            .samples::<i16>()
                            .map(|s| s.unwrap() as f32 / i16::MAX as f32)
                            .collect()
                    } else {
                        let capacity = reader.len() as usize / 2;
                        let mut it = reader.samples::<i16>();
                        let mut v = Vec::with_capacity(capacity);
                        while let (Some(Ok(l)), Some(Ok(r))) = (it.next(), it.next()) {
                            v.push((l as f32 / i16::MAX as f32, r as f32 / i16::MAX as f32));
                        }
                        stereo_fold(v)
                    }
                }
                24 => {
                    if spec.channels == 1 {
                        reader
                            .samples::<i32>() // hound promotes 24-bit to i32
                            .map(|s| s.unwrap() as f32 / (1 << 23) as f32)
                            .collect()
                    } else {
                        let capacity = reader.len() as usize / 2;
                        let mut it = reader.samples::<i32>();
                        let mut v = Vec::with_capacity(capacity);
                        while let (Some(Ok(l)), Some(Ok(r))) = (it.next(), it.next()) {
                            v.push((
                                l as f32 / (1 << 23) as f32,
                                r as f32 / (1 << 23) as f32,
                            ));
                        }
                        stereo_fold(v)
                    }
                }
                32 => {
                    if spec.channels == 1 {
                        reader
                            .samples::<i32>()
                            .map(|s| s.unwrap() as f32 / i32::MAX as f32)
                            .collect()
                    } else {
                        let capacity = reader.len() as usize / 2;
                        let mut it = reader.samples::<i32>();
                        let mut v = Vec::with_capacity(capacity);
                        while let (Some(Ok(l)), Some(Ok(r))) = (it.next(), it.next()) {
                            v.push((
                                l as f32 / i32::MAX as f32,
                                r as f32 / i32::MAX as f32,
                            ));
                        }
                        stereo_fold(v)
                    }
                }
                other => {
                    return Err(ResamplerError::FileError(format!(
                        "unsupported integer bits_per_sample: {}",
                        other
                    )));
                }
            }
        }
        hound::SampleFormat::Float => {
            if spec.bits_per_sample != 32 {
                return Err(ResamplerError::FileError(format!(
                    "unsupported float bits_per_sample: {}",
                    spec.bits_per_sample
                )));
            }
            if spec.channels == 1 {
                reader.samples::<f32>().map(|s| s.unwrap()).collect()
            } else {
                let capacity = reader.len() as usize / 2;
                let mut it = reader.samples::<f32>();
                let mut v = Vec::with_capacity(capacity);
                while let (Some(Ok(l)), Some(Ok(r))) = (it.next(), it.next()) {
                    v.push((l, r));
                }
                stereo_fold(v)
            }
        }
    };

    Ok((samples, spec.sample_rate))
}

/// Helper function to write mono WAV file
pub fn write_wav_mono_f32(path: &std::path::Path, samples: &[f32], sample_rate: u32) -> Result<()> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(path, spec)
        .map_err(|e| ResamplerError::FileError(format!("failed to create wav: {}", e)))?;
    for &s in samples {
        let scaled = (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
        writer.write_sample(scaled)
            .map_err(|e| ResamplerError::FileError(format!("failed to write sample: {}", e)))?;
    }
    writer.finalize()
        .map_err(|e| ResamplerError::FileError(format!("failed to finalize wav: {}", e)))?;
    Ok(())
}

/// Helper function to generate a sine wave buffer
pub fn generate_sine_wave(freq: f32, sample_rate: u32, duration_secs: f32) -> Vec<f32> {
    let n_samples = (sample_rate as f32 * duration_secs) as usize;
    let mut buf = Vec::with_capacity(n_samples);
    for i in 0..n_samples {
        let t = i as f32 / sample_rate as f32;
        buf.push((2.0 * std::f32::consts::PI * freq * t).sin());
    }
    buf
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn create_and_resample_down() {
        // Create a 100 Hz sine sampled at 48000 Hz for 4800 samples (100 ms)
        let (in_rate, out_rate) = (48000, 16000);
        let buf = generate_sine_wave(100.0, in_rate, 0.1);
        assert_eq!(buf.len(), 4800);
        
        // Process using the resampler
        let mut r = Resampler::new(in_rate, out_rate, None).unwrap();
        let mut out = r.process(&buf).unwrap();
        out.extend_from_slice(&r.flush().unwrap());
        
        // Check expected length
        let expected_len = (buf.len() as f64 * r.ratio).round() as usize;
        println!("Downsampled {} -> {}, expected ~{}", buf.len(), out.len(), expected_len);
        assert!(((out.len() as i32 - expected_len as i32).abs() < 20));
    }

    #[test]
    fn create_and_resample_up() {        
        // Create a 100 Hz sine sampled at 16000 Hz for 1600 samples (100 ms)
        let (in_rate, out_rate) = (16000, 48000);
        let buf = generate_sine_wave(100.0, in_rate, 0.1);
        assert_eq!(buf.len(), 1600);
        
        // Process using the resampler
        let mut r = Resampler::new(in_rate, out_rate, None).unwrap();
        let mut out = r.process(&buf).unwrap();
        out.extend_from_slice(&r.flush().unwrap());

        // Check expected length
        let expected_len = (buf.len() as f64 * r.ratio).round() as usize;
        println!("Upsampled {} -> {}, expected ~{}", buf.len(), out.len(), expected_len);
        assert!((out.len() as i32 - expected_len as i32).abs() < 200);
    }
        
    #[test]
    fn load_and_resample_to_11025() {
        // Test parameters
        let in_path = Path::new("../data/plan.wav");
        let out_path = Path::new("../data/plan_11025_test.wav");
        let out_rate: u32 = 11025;

        // Read input WAV
        let (samples, in_rate) = read_wav_mono_f32(in_path).unwrap();
        println!("Loaded {:?}, {} samples at {} Hz", in_path, samples.len(), in_rate);

        // Resample
        let mut r = Resampler::new(in_rate, out_rate, None).unwrap();
        let mut out_samples = r.process(&samples).unwrap();
        out_samples.extend_from_slice(&r.flush().unwrap());

        // Write output WAV
        write_wav_mono_f32(out_path, &out_samples, out_rate).unwrap();
        println!("Resampled {:?} -> {:?}", in_path, out_path);
    }

    #[test]
    fn continuity_between_multiple_process_calls() {
        // Create a 17 Hz sine sampled at 8000 Hz for 8000 samples (1 second)
        let (in_rate, out_rate) = (8000, 5000);
        let input = generate_sine_wave(17.0 , in_rate, 1.0);
        assert_eq!(input.len(), 8000);
        
        // Process all at once
        let mut r = Resampler::new(in_rate, out_rate, Some(512)).unwrap();
        let mut out_all = r.process(&input).unwrap();
        out_all.extend_from_slice(&r.flush().unwrap());
        
        // Process in chunks of 800 samples
        r.reset();
        let est_len = ((input.len() as f64) * r.ratio).ceil() as usize + 2;
        let mut out_buf_800 = Vec::with_capacity(est_len);
        for chunk in input.chunks(800) {
            let out = r.process(chunk).unwrap();
            out_buf_800.extend_from_slice(&out);
        }
        out_buf_800.extend_from_slice(&r.flush().unwrap());

        // Process in chunks of 700 samples
        r.reset();
        let mut out_buf_700 = Vec::with_capacity(est_len);
        for chunk in input.chunks(700) {
            let out = r.process(chunk).unwrap();
            out_buf_700.extend_from_slice(&out);
        }
        out_buf_700.extend_from_slice(&r.flush().unwrap());

        // Compare results
        let tol = 1e-5;
        assert_eq!(out_all.len(), out_buf_800.len());
        assert_eq!(out_all.len(), out_buf_700.len());
        for i in 0..out_all.len() {
            let v_all = out_all[i];
            let v_800 = out_buf_800[i];
            let v_700 = out_buf_700[i];
            assert!((v_all - v_800).abs() < tol, "mismatch at {}: {} vs {}", i, v_all, v_800);
            assert!((v_all - v_700).abs() < tol, "mismatch at {}: {} vs {}", i, v_all, v_700);
        }
    }

    #[test]
    fn load_all_wav_variants_and_compare() {
        use std::fs;
        use std::path::Path;

        let base_path = Path::new("../data/plan.wav");
        let (baseline, sr) = read_wav_mono_f32(base_path).unwrap();
        assert!(!baseline.is_empty());

        let test_dir = Path::new("../data/wav_variants");
        assert!(test_dir.exists(), "wav_variants directory missing, run gen_wav_variants.py first");

        // Collect all files matching plan_* pattern
        let mut entries: Vec<_> = fs::read_dir(test_dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.file_name().unwrap().to_string_lossy().starts_with("plan_"))
            .collect();

        entries.sort();

        for path in entries {
            let filename = path.file_name().unwrap().to_string_lossy();
            println!("Testing {:?}", filename);

            let (samples, rate) = read_wav_mono_f32(&path).unwrap();
            assert_eq!(rate, sr, "Sample rate mismatch for {:?}", filename);

            // All should have the same number of *frames* as baseline
            assert_eq!(samples.len(), baseline.len(), "Length mismatch for {:?}", filename);

            // Compare samples with tolerance (higher for 8-bit/24-bit due to quantization)
            let tol = if filename.contains("8bit") {
                0.05
            } else if filename.contains("24bit") {
                1e-3
            } else {
                1e-4
            };

            for (i, (&a, &b)) in baseline.iter().zip(samples.iter()).enumerate() {
                if (a - b).abs() > tol {
                    panic!(
                        "Sample mismatch in {:?} at index {}: baseline={} vs read={} (tol={})",
                        filename, i, a, b, tol
                    );
                }
            }
        }
    }

}
