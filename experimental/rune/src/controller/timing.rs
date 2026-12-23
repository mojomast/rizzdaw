//! Read-only WAV timing review. Uses the existing engine comparator and never
//! writes either file, changes the project or applies a recording offset.
//!
//! Applying the proposed offset needs capture support Rune does not have yet:
//! `controller::record::Settings` has no offset field and the shared capture
//! adapter leaves `Preferences.offset_ms` at its default 0. The interface and
//! receipt required from RE2/Astra before any apply path is added are recorded
//! in `docs/rune/u19-wav-timing.md`.

use std::path::Path;

use rizz_engine::alignment::{Alignment, align_wavs};

/// Largest magnitude of a future-take recording offset, in milliseconds.
/// Mirrors the Classic recorder's manual and timing-check bound.
pub const MAX_OFFSET_MS: i32 = 1000;

/// Read-only timing report for two existing WAV files. Positive lag means the
/// recorded cue arrived after the reference cue; `inverted` means the recorded
/// cue has opposite polarity. This is advice only: nothing here applies it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Report {
    pub alignment: Alignment,
}

impl Report {
    /// Compare the first two seconds of two same-rate WAVs. Reads both files
    /// and never writes them. Call on a worker thread: this performs file I/O
    /// and correlation analysis.
    pub fn measure(reference: &Path, recorded: &Path) -> Result<Self, String> {
        align_wavs(reference, recorded)
            .map(|alignment| Self { alignment })
            .map_err(|error| error.to_string())
    }

    /// Proposed offset for future takes recorded with zero prior offset,
    /// rounded to whole milliseconds and clamped like the Classic recorder.
    /// Never applied or persisted by this module.
    pub fn proposed_offset_ms(&self) -> i32 {
        (self.alignment.correction_ms().round() as i32).clamp(-MAX_OFFSET_MS, MAX_OFFSET_MS)
    }

    /// Signed direction and magnitude of the measured lag.
    pub fn timing_text(&self) -> String {
        let ms = self.alignment.lag_ms();
        match self.alignment.lag_frames.cmp(&0) {
            std::cmp::Ordering::Greater => format!("{ms:.2} ms late"),
            std::cmp::Ordering::Less => format!("{:.2} ms early", -ms),
            std::cmp::Ordering::Equal => "on time".to_owned(),
        }
    }

    /// Polarity of the recorded cue relative to the reference cue.
    pub fn polarity_text(&self) -> &'static str {
        if self.alignment.inverted {
            "inverted polarity"
        } else {
            "same polarity"
        }
    }

    /// One-line result for the Studio review surface.
    pub fn summary(&self) -> String {
        format!(
            "Recording is {} · {:.0}% match · {}",
            self.timing_text(),
            self.alignment.confidence * 100.,
            self.polarity_text()
        )
    }

    /// Exact measured frames/rate plus the unapplied proposed offset.
    pub fn detail(&self) -> String {
        format!(
            "{:+} frames at {} Hz · proposed future-take offset {:+} ms (not applied)",
            self.alignment.lag_frames,
            self.alignment.sample_rate,
            self.proposed_offset_ms()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hound::{SampleFormat, WavSpec, WavWriter};
    use std::fs;
    use std::path::PathBuf;

    fn wav(path: &std::path::Path, rate: u32, hit: usize, amplitude: f32) {
        let mut file = WavWriter::create(
            path,
            WavSpec {
                channels: 1,
                sample_rate: rate,
                bits_per_sample: 32,
                sample_format: SampleFormat::Float,
            },
        )
        .unwrap();
        for i in 0..8_192 {
            file.write_sample(if i == hit { amplitude } else { 0. })
                .unwrap();
        }
        file.finalize().unwrap();
    }

    fn scratch(tag: &str) -> (rizzdaw_cli::Staging, PathBuf, PathBuf) {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir()).unwrap();
        let reference = dir.path().join(format!("{tag}-reference.wav"));
        let recorded = dir.path().join(format!("{tag}-recorded.wav"));
        (dir, reference, recorded)
    }

    #[test]
    fn generated_wavs_report_known_lag_inverted_polarity_and_do_not_write() {
        // 48 kHz: reference impulse at frame 1000, recorded inverted impulse
        // at frame 1600. Expected lag +600 frames = +12.5 ms; correction
        // -12.5 ms rounds to -13 ms on the whole-ms control.
        let (_dir, reference, recorded) = scratch("u19-inverted");
        wav(&reference, 48_000, 1_000, 0.25);
        wav(&recorded, 48_000, 1_600, -0.25);
        let before = (fs::read(&reference).unwrap(), fs::read(&recorded).unwrap());
        let report = Report::measure(&reference, &recorded).unwrap();
        assert_eq!(report.alignment.lag_frames, 600);
        assert_eq!(report.alignment.sample_rate, 48_000);
        assert_eq!(report.alignment.lag_ms(), 12.5);
        assert_eq!(report.alignment.correction_ms(), -12.5);
        assert_eq!(report.proposed_offset_ms(), -13);
        assert!(report.alignment.inverted);
        assert!(report.alignment.confidence > 0.9999);
        assert_eq!(report.timing_text(), "12.50 ms late");
        assert_eq!(report.polarity_text(), "inverted polarity");
        assert_eq!(
            report.summary(),
            "Recording is 12.50 ms late · 100% match · inverted polarity"
        );
        assert_eq!(
            report.detail(),
            "+600 frames at 48000 Hz · proposed future-take offset -13 ms (not applied)"
        );
        assert_eq!(
            before,
            (fs::read(&reference).unwrap(), fs::read(&recorded).unwrap())
        );

        let reverse = Report::measure(&recorded, &reference).unwrap();
        assert_eq!(reverse.alignment.lag_frames, -600);
        assert_eq!(reverse.alignment.correction_ms(), 12.5);
        assert_eq!(reverse.proposed_offset_ms(), 13);
        assert!(reverse.alignment.inverted);
        assert_eq!(reverse.timing_text(), "12.50 ms early");
    }

    #[test]
    fn generated_same_polarity_early_cue_reports_negative_lag_and_positive_offset() {
        // 48 kHz: recorded impulse at frame 520, 480 frames (10 ms) before
        // the reference impulse at frame 1000. Lag is -480 frames = -10 ms,
        // correction +10 ms, same polarity.
        let (_dir, reference, recorded) = scratch("u19-same");
        wav(&reference, 48_000, 1_000, 0.3);
        wav(&recorded, 48_000, 520, 0.3);
        let report = Report::measure(&reference, &recorded).unwrap();
        assert_eq!(report.alignment.lag_frames, -480);
        assert_eq!(report.alignment.lag_ms(), -10.0);
        assert_eq!(report.alignment.correction_ms(), 10.0);
        assert_eq!(report.proposed_offset_ms(), 10);
        assert!(!report.alignment.inverted);
        assert!(report.alignment.confidence > 0.9999);
        assert_eq!(report.timing_text(), "10.00 ms early");
        assert_eq!(report.polarity_text(), "same polarity");
        assert_eq!(
            report.detail(),
            "-480 frames at 48000 Hz · proposed future-take offset +10 ms (not applied)"
        );
    }

    #[test]
    fn mismatched_rates_are_refused_without_a_report_or_file_change() {
        let (_dir, reference, recorded) = scratch("u19-refused");
        wav(&reference, 48_000, 1_000, 0.3);
        wav(&recorded, 44_100, 1_000, 0.3);
        let before = (fs::read(&reference).unwrap(), fs::read(&recorded).unwrap());
        let error = Report::measure(&reference, &recorded).unwrap_err();
        assert!(error.contains("sample rates differ"), "{error}");
        assert_eq!(
            before,
            (fs::read(&reference).unwrap(), fs::read(&recorded).unwrap())
        );
    }
}
