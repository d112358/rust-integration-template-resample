use std::path::PathBuf;
use clap::Parser;
use resampler_core::{Resampler, write_wav_mono_f32};
mod audio;

#[derive(Parser)]
struct Args {
    /// Input file path
    input: PathBuf,
    /// Output file path
    output: PathBuf,
    /// Output sample rate
    out_rate: u32,
    
}

/// Main entry point for the CLI application.
fn main() -> Result<(), Box<dyn std::error::Error>> {
    // TODO: add error handling, e.g. using `anyhow` crate for simplicity
    // TODO: Move WAV export to audio.rs

    // Parse arguments
    let args = Args::parse();

    // Load
    let (in_samples, in_rate) = audio::load_audio_as_mono_f32(&args.input)?;
    println!("Loaded {} samples at {} Hz", in_samples.len(), in_rate);
    
    // Resample
    let mut r = Resampler::new(in_rate, args.out_rate, None).unwrap();
    let mut out_samples = r.process(&in_samples).unwrap();
    out_samples.extend_from_slice(&r.flush().unwrap());

    // Save
    write_wav_mono_f32(&args.output, &out_samples, args.out_rate).unwrap();
    println!("Resampled {:?} -> {:?}", args.input, args.output);

    // match resampler_core::convert_image(&args.input, &args.output) {
    //     Ok(_) => println!("Converted {:?} -> {:?}", args.input, args.output),
    //     Err(e) => eprintln!("Error: {}", e),
    // }

    Ok(())
}