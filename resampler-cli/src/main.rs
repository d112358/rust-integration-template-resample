use std::path::PathBuf;
use clap::Parser;
use anyhow::Context;
use resampler_core::Resampler;
mod audio;

#[derive(Parser)]
#[command(author, version, about = "Resample an audio file using the core resampler crate.")]
struct Args {
    /// Input file path
    input: PathBuf,
    /// Output file path
    output: PathBuf,
    /// Output sample rate
    out_rate: u32,
    
}

/// Main entry point for the CLI application.
fn main() -> anyhow::Result<()> {
    // Parse arguments
    let args = Args::parse();

    // Load
    let (in_samples, in_rate) = audio::load_audio_as_mono_f32(&args.input)
        .with_context(|| format!("Failed to load input file {:?}", args.input))?;
    println!("Loaded {} samples at {} Hz", in_samples.len(), in_rate);
    
    // Resample
    let mut resampler = Resampler::new(in_rate, args.out_rate, None)
        .context("Failed to create resampler")?;
    let mut out_samples = resampler
        .process(&in_samples)
        .context("Failed to process audio samples")?;
    out_samples.extend_from_slice(
        &resampler
            .flush()
            .context("Failed to flush remaining resampler samples")?,
    );
    println!("Resampled to {} samples at {} Hz", out_samples.len(), args.out_rate);

    // Save
    audio::write_wav_f32(&args.output, &out_samples, args.out_rate, 1)
        .with_context(|| format!("Failed to write output file {:?}", args.output))?;
    println!("Resampled {:?} -> {:?}", args.input, args.output);

    Ok(())
}