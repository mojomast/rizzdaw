use std::path::Path;
use std::process::Command;

use hound::{SampleFormat, WavSpec, WavWriter};
use serde_json::Value;

fn run(files: &[&Path], code: i32) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_rizzdaw-cli"))
        .arg("align")
        .args(files)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(code), "{output:?}");
    assert!(output.stderr.is_empty());
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["ok"], code == 0);
    if code != 0 {
        assert!(json.get("correction_ms").is_none());
        assert!(!json["error"]["message"].as_str().unwrap().is_empty());
    }
    json
}

fn float_wav(path: &Path, rate: u32, samples: impl Iterator<Item = f32>) {
    let mut file = WavWriter::create(
        path,
        WavSpec {
            sample_rate: rate,
            channels: 1,
            bits_per_sample: 32,
            sample_format: SampleFormat::Float,
        },
    )
    .unwrap();
    for x in samples {
        file.write_sample(x).unwrap();
    }
    file.finalize().unwrap();
}

#[test]
fn stereo_pcm_and_inverted_mono_float_report_signed_ms_without_writing() {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir()).unwrap();
    let a = dir.path().join("source hit.wav");
    let b = dir.path().join("return.wav");
    float_wav(
        &b,
        48000,
        (0..8192).map(|i| if i == 1600 { -0.3 } else { 0. }),
    );
    for bits in [8, 16, 24, 32] {
        let mut file = WavWriter::create(
            &a,
            WavSpec {
                sample_rate: 48000,
                channels: 2,
                bits_per_sample: bits,
                sample_format: SampleFormat::Int,
            },
        )
        .unwrap();
        for i in 0..8192 {
            file.write_sample(0i32).unwrap();
            file.write_sample(if i == 1000 { 1i32 << (bits - 2) } else { 0 })
                .unwrap();
        }
        file.finalize().unwrap();
        let before = std::fs::read(&a).unwrap();
        let report = run(&[&a, &b], 0);
        assert_eq!(report["sample_rate"], 48000);
        assert_eq!(report["lag_frames"], 600);
        assert_eq!(report["lag_ms"], 12.5);
        assert_eq!(report["correction_ms"], -12.5);
        assert_eq!(report["inverted"], true);
        assert!(report["confidence"].as_f64().unwrap() > 0.9999);
        assert_eq!(std::fs::read(&a).unwrap(), before);
    }
    let reverse = run(&[&b, &a], 0);
    assert_eq!(reverse["lag_frames"], -600);
    assert_eq!(reverse["correction_ms"], 12.5);
}

#[test]
fn early_same_polarity_pair_reports_positive_offset_without_inverting() {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir()).unwrap();
    let reference = dir.path().join("reference.wav");
    let early = dir.path().join("early.wav");
    float_wav(
        &reference,
        48000,
        (0..4096).map(|i| if i == 1000 { 0.4 } else { 0. }),
    );
    float_wav(
        &early,
        48000,
        (0..4096).map(|i| if i == 760 { 0.4 } else { 0. }),
    );
    let before = (
        std::fs::read(&reference).unwrap(),
        std::fs::read(&early).unwrap(),
    );
    let report = run(&[&reference, &early], 0);
    assert_eq!(report["lag_frames"], -240);
    assert_eq!(report["lag_ms"], -5.0);
    assert_eq!(report["correction_ms"], 5.0);
    assert_eq!(report["inverted"], false);
    assert!(report["confidence"].as_f64().unwrap() > 0.9999);
    assert_eq!(
        before,
        (
            std::fs::read(&reference).unwrap(),
            std::fs::read(&early).unwrap()
        )
    );
}

#[test]
fn structured_errors_for_invalid_files_and_unusable_signals() {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir()).unwrap();
    let a = dir.path().join("a.wav");
    let b = dir.path().join("b.wav");
    assert_eq!(run(&[&a], 64)["error"]["code"], "usage");
    let error = |code| assert_eq!(run(&[&a, &b], 4)["error"]["code"], code);
    error("unreadable");
    let cue = || (0..4000).map(|i| if i == 123 { 0.5 } else { 0. });
    float_wav(&a, 8000, cue());
    float_wav(&b, 44100, cue());
    error("rate_mismatch");
    float_wav(&b, 8000, cue().take(255));
    error("too_short");
    float_wav(&b, 8000, cue().chain([f32::NAN]));
    error("invalid_sample");
    float_wav(&b, 8000, std::iter::repeat_n(0., 16000).chain(cue()));
    error("silence"); // cue starts after the two-second cap
    float_wav(&b, 8000, cue());
    let mut data = std::fs::read(&b).unwrap();
    std::fs::write(&b, &data[..data.len() - 1]).unwrap();
    error("invalid_wav");
    data[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
    std::fs::write(&b, &data).unwrap();
    error("invalid_wav");
}
