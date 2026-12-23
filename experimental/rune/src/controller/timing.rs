//! WAV timing review and explicit future-take offset apply. Uses the existing
//! engine comparator and never writes either WAV file, edits the project,
//! changes existing takes or touches audio state. Apply replaces only the
//! future-take capture offset in [`Settings`] after source and range checks.
//!
//! The controller-side additive contract (`Settings.offset_ms` and
//! [`Report::apply_with`]) and the Studio preference/persistence boundary are
//! recorded in `docs/changes/CR-draft-U19.md`.

use std::path::{Path, PathBuf};

use rizz_core::document::Blake3Hex;
use rizz_engine::alignment::{Alignment, align_wavs};

pub use super::record::MAX_OFFSET_MS;
use super::record::Settings;

/// Identity of one reviewed WAV file. Content hash and byte length let Apply
/// refuse a file that was replaced, edited, truncated or removed after the
/// report was produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceStamp {
    path: PathBuf,
    bytes: u64,
    hash: Blake3Hex,
}

impl SourceStamp {
    fn capture(path: &Path, role: &str) -> Result<Self, String> {
        let meta = match std::fs::metadata(path) {
            Ok(meta) if meta.is_file() && meta.len() > 0 => meta,
            _ => {
                return Err(format!(
                    "The {role} WAV is missing or empty. Choose a complete WAV file."
                ));
            }
        };
        let hash = rizz_media::hash_file(path)
            .map_err(|_| format!("Could not read the {role} WAV. Choose a readable WAV file."))?;
        Ok(Self {
            path: path.to_path_buf(),
            bytes: meta.len(),
            hash: rizz_media::to_hex(&hash),
        })
    }

    fn verify(&self, role: &str) -> Result<(), String> {
        let current = Self::capture(&self.path, role)?;
        if current.bytes != self.bytes || current.hash != self.hash {
            return Err(format!(
                "The {role} WAV changed since the timing review. Measure again."
            ));
        }
        Ok(())
    }

    /// Path of the reviewed WAV.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// Future-take offset replaced by a successful Apply. Replacing is absolute:
/// the new offset is never added to the previous offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Applied {
    pub previous_ms: i32,
    pub offset_ms: i32,
}

/// Timing report for two existing WAV files, bound to the exact file content
/// that was measured. Positive lag means the recorded cue arrived after the
/// reference cue; `inverted` means the recorded cue has opposite polarity.
/// Measuring alone is advice only: nothing is applied until the caller invokes
/// [`Report::apply_with`].
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub alignment: Alignment,
    reference: SourceStamp,
    recorded: SourceStamp,
}

impl Report {
    /// Compare the first two seconds of two same-rate WAVs. Reads and hashes
    /// both files and never writes them. Call on a worker thread: this
    /// performs file I/O and correlation analysis.
    pub fn measure(reference: &Path, recorded: &Path) -> Result<Self, String> {
        let reference_stamp = SourceStamp::capture(reference, "reference")?;
        let recorded_stamp = SourceStamp::capture(recorded, "recorded")?;
        let alignment = align_wavs(reference, recorded).map_err(|error| error.to_string())?;
        // Refuse a report whose inputs changed while the worker was reading
        // them, so Apply can trust the stamps captured before alignment.
        reference_stamp.verify("reference")?;
        recorded_stamp.verify("recorded")?;
        Ok(Self {
            alignment,
            reference: reference_stamp,
            recorded: recorded_stamp,
        })
    }

    /// Proposed offset for future takes recorded with zero prior offset,
    /// rounded to whole milliseconds and clamped like the Classic recorder.
    /// Never applied or persisted by this method.
    pub fn proposed_offset_ms(&self) -> i32 {
        (self.alignment.correction_ms().round() as i32).clamp(-MAX_OFFSET_MS, MAX_OFFSET_MS)
    }

    /// Path of the reviewed reference WAV.
    pub fn reference_path(&self) -> &Path {
        self.reference.path()
    }

    /// Path of the reviewed recorded WAV.
    pub fn recorded_path(&self) -> &Path {
        self.recorded.path()
    }

    /// Re-hash both reviewed WAVs and refuse missing, empty, changed or
    /// replaced files. Reads files only; never writes them.
    pub fn verify_sources(&self) -> Result<(), String> {
        self.reference.verify("reference")?;
        self.recorded.verify("recorded")
    }

    /// Apply this report's proposed offset to future-take capture settings.
    ///
    /// The target is `settings.offset_ms` only: existing takes, clips, media,
    /// WAV files, engine/audio state and undo history are never touched, so
    /// this does not create an undo/redo entry. Both sources are re-verified,
    /// the ±1000 ms bound is checked, then `persist` receives the replacement
    /// offset. `settings` changes only after `persist` returns `Ok`, so a
    /// stale report or failed persistence leaves every setting untouched.
    pub fn apply_with(
        &self,
        settings: &mut Settings,
        persist: impl FnOnce(i32) -> Result<(), String>,
    ) -> Result<Applied, String> {
        self.verify_sources()?;
        let offset_ms = self.proposed_offset_ms();
        Settings::validate_offset(offset_ms)?;
        let previous_ms = settings.offset_ms;
        persist(offset_ms)?;
        settings.offset_ms = offset_ms;
        Ok(Applied {
            previous_ms,
            offset_ms,
        })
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
        assert_eq!(report.reference_path(), reference.as_path());
        assert_eq!(report.recorded_path(), recorded.as_path());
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

    #[test]
    fn proposed_offset_rounds_and_clamps_to_classic_bounds() {
        let stamp = SourceStamp {
            path: PathBuf::new(),
            bytes: 0,
            hash: Blake3Hex::new("00".repeat(32)).unwrap(),
        };
        let report = |lag_frames: i32, sample_rate: u32| Report {
            alignment: Alignment {
                lag_frames,
                sample_rate,
                confidence: 1.,
                inverted: false,
            },
            reference: stamp.clone(),
            recorded: stamp.clone(),
        };
        // Whole-ms rounding and ±1000 ms clamp, independent of the engine's
        // own ±1 s OutOfRange guard.
        assert_eq!(report(600, 48_000).proposed_offset_ms(), -13);
        assert_eq!(report(-600, 48_000).proposed_offset_ms(), 13);
        assert_eq!(report(48_000, 48_000).proposed_offset_ms(), -1000);
        assert_eq!(report(-48_000, 48_000).proposed_offset_ms(), 1000);
        assert_eq!(report(60_000, 48_000).proposed_offset_ms(), -1000);
        assert_eq!(report(-60_000, 48_000).proposed_offset_ms(), 1000);
    }

    #[test]
    fn apply_replaces_offset_never_adds_and_leaves_files_unchanged() {
        let (_dir, reference, recorded) = scratch("u19-apply");
        wav(&reference, 48_000, 1_000, 0.25);
        wav(&recorded, 48_000, 1_600, -0.25);
        let before = (fs::read(&reference).unwrap(), fs::read(&recorded).unwrap());
        let report = Report::measure(&reference, &recorded).unwrap();
        // A pre-existing 7 ms offset is replaced by -13 ms, never added to -6.
        let mut settings = Settings {
            offset_ms: 7,
            ..Default::default()
        };
        let mut persisted = None;
        let applied = report
            .apply_with(&mut settings, |offset_ms| {
                persisted = Some(offset_ms);
                Ok(())
            })
            .unwrap();
        assert_eq!(persisted, Some(-13));
        assert_eq!(
            applied,
            Applied {
                previous_ms: 7,
                offset_ms: -13
            }
        );
        assert_eq!(settings.offset_ms, -13);
        assert_eq!(
            before,
            (fs::read(&reference).unwrap(), fs::read(&recorded).unwrap())
        );
    }

    #[test]
    fn apply_refuses_stale_source_and_persist_failure_without_mutation() {
        let (_dir, reference, recorded) = scratch("u19-stale");
        wav(&reference, 48_000, 1_000, 0.25);
        wav(&recorded, 48_000, 1_600, -0.25);
        let report = Report::measure(&reference, &recorded).unwrap();
        let mut settings = Settings {
            offset_ms: 7,
            ..Default::default()
        };

        let mut persisted = false;
        let error = report
            .apply_with(&mut settings, |_| {
                persisted = true;
                Err("disk full".into())
            })
            .unwrap_err();
        assert!(error.contains("disk full"), "{error}");
        assert!(persisted);
        assert_eq!(settings.offset_ms, 7);

        // Replace the recorded WAV with a same-length WAV whose cue moved.
        wav(&recorded, 48_000, 1_500, -0.25);
        let changed_bytes = fs::read(&recorded).unwrap();
        let mut called = false;
        let error = report
            .apply_with(&mut settings, |_| {
                called = true;
                Ok(())
            })
            .unwrap_err();
        assert!(error.contains("changed since the timing review"), "{error}");
        assert!(!called);
        assert_eq!(settings.offset_ms, 7);
        assert_eq!(fs::read(&recorded).unwrap(), changed_bytes);
    }

    #[test]
    fn apply_refuses_a_deleted_source_without_mutation() {
        let (_dir, reference, recorded) = scratch("u19-missing");
        wav(&reference, 48_000, 1_000, 0.25);
        wav(&recorded, 48_000, 1_600, -0.25);
        let report = Report::measure(&reference, &recorded).unwrap();
        fs::remove_file(&reference).unwrap();
        let mut settings = Settings {
            offset_ms: 7,
            ..Default::default()
        };
        let mut called = false;
        let error = report
            .apply_with(&mut settings, |_| {
                called = true;
                Ok(())
            })
            .unwrap_err();
        assert!(error.contains("missing"), "{error}");
        assert!(!called);
        assert_eq!(settings.offset_ms, 7);
    }
}
