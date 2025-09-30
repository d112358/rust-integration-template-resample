use std::path::Path;
use resampler_core::Resampler;

fn main() {
    let in_path = Path::new("data/plan.wav");
    let out_path = Path::new("data/plan_11025_main.wav");
    let out_rate: u32 = 11025;

    // Open the input WAV
    let mut reader = hound::WavReader::open(in_path).expect("failed to open input wav");
    let spec = reader.spec();
    assert_eq!(spec.channels, 1, "test assumes mono wav file");
    let samples: Vec<f32> = reader
        .samples::<i16>()
        .map(|s| s.unwrap() as f32 / i16::MAX as f32)
        .collect();

    // Resample
    let mut resampler = Resampler::new(spec.sample_rate, out_rate).unwrap();
    let out_samples = resampler.process(&samples).unwrap();

    // Write output WAV (16-bit PCM mono)
    let out_spec = hound::WavSpec {
        channels: 1,
        sample_rate: out_rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(out_path, out_spec).unwrap();
    for s in out_samples {
        let scaled = (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
        writer.write_sample(scaled).unwrap();
    }
    writer.finalize().unwrap();
    println!("Resampled {:?} -> {:?}", in_path, out_path);
}
