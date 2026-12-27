//! On-demand analysis of the native trimmed region, never in paint or playback.
//! The controller limits input to 3M frames. Keep only enough positions for
//! the rack, but count every attack and reject overflow as a whole.
use rizz_media::DecodedBuffer;
use std::ops::Range;

#[derive(Clone, Copy)]
pub(super) enum Sensitivity {
    Low,
    Medium,
    High,
}

impl Sensitivity {
    pub(super) fn next(self) -> Self {
        match self {
            Self::Low => Self::Medium,
            Self::Medium => Self::High,
            Self::High => Self::Low,
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Low => "Sens low",
            Self::Medium => "Sens med",
            Self::High => "Sens high",
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Settings {
    pub sensitivity: Sensitivity,
    pub gap_ms: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            sensitivity: Sensitivity::Medium,
            gap_ms: 80,
        }
    }
}

pub(super) struct Analysis {
    count: usize,
    pub cuts: Option<[usize; 17]>,
    hits: [usize; 15],
}

impl Analysis {
    pub(super) fn is_hit(&self, frame: usize) -> bool {
        self.hits[..self.count.min(15)].contains(&frame)
    }

    pub(super) fn summary(&self) -> String {
        match self.count {
            0 => "0 hits · try higher sensitivity".into(),
            n if n > 15 => format!("{n} hits > 15 cuts (16 pads) · widen gap"),
            n if self.cuts.is_none() => format!("{n} hits · slice > 187,500 frames · trim region"),
            n => format!("Preview · {n} hits + {} fills · 16 pads", 15 - n),
        }
    }
}

// Preserve each attack and both trim edges. Give extra pads to the widest
// remaining intervals, then subdivide each interval evenly in native frames.
fn distribute(trim: Range<usize>, hits: &[usize]) -> Option<[usize; 17]> {
    let mut edges = [trim.start; 17];
    edges[1..=hits.len()].copy_from_slice(hits);
    edges[hits.len() + 1] = trim.end;
    let spans = &edges[..hits.len() + 2];
    let mut parts = [1; 16];
    for _ in hits.len()..15 {
        let (i, _) = spans
            .windows(2)
            .enumerate()
            .max_by_key(|(i, ab)| (ab[1] - ab[0]).div_ceil(parts[*i]))?;
        parts[i] += 1;
    }
    let mut cuts = [trim.start; 17];
    let mut pos = 0;
    for (ab, n) in spans.windows(2).zip(parts) {
        let width = ab[1] - ab[0];
        if width.div_ceil(n) > 187_500 {
            return None;
        }
        for j in 1..=n {
            pos += 1;
            cuts[pos] = ab[0] + width * j / n;
        }
    }
    Some(cuts)
}

pub(super) fn analyze(
    audio: &DecodedBuffer,
    offset: usize,
    trim: Range<usize>,
    settings: Settings,
) -> Analysis {
    let rate = audio.sample_rate() as usize;
    let block = (rate / 500).max(1);
    let gap = (rate * settings.gap_ms).div_ceil(1000);
    let (floor, ratio) = match settings.sensitivity {
        Sensitivity::Low => (0.08, 2.),
        Sensitivity::Medium => (0.025, 1.5),
        Sensitivity::High => (0.006, 1.2),
    };
    let mut result = Analysis {
        count: 0,
        hits: [0; 15],
        cuts: None,
    };
    let mut next = trim.start + 1;
    let mut envelope = [0_f32; 2];
    for start in trim.clone().step_by(block) {
        let end = (start + block).min(trim.end);
        let mut onset = end;
        // Independent ~2 ms peak followers: a loud sustain on one side must
        // not mask a quiet strike on the other. Release ~30 ms. Locate the
        // leading edge inside the window rather than cutting at its peak.
        for (ch, held) in envelope.iter_mut().enumerate().take(audio.num_channels()) {
            let pcm = &audio.channel(ch)[offset + start..offset + end];
            let peak = pcm.iter().fold(0_f32, |p, v| p.max(v.abs()));
            if peak > *held * ratio + floor {
                let threshold = *held + (peak - *held) * 0.2;
                if let Some(i) = pcm.iter().position(|v| v.abs() >= threshold)
                    && start + i >= next
                {
                    onset = onset.min(start + i);
                }
            }
            *held = peak.max(*held * 0.94);
        }
        if onset < end {
            if let Some(hit) = result.hits.get_mut(result.count) {
                *hit = onset;
            }
            result.count += 1;
            next = onset + gap;
        }
    }
    if (1..=15).contains(&result.count) {
        result.cuts = distribute(trim, &result.hits[..result.count]);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn right_only_hit_under_loud_left_sustain_is_region_relative() {
        let mut right = vec![0.; 24_100];
        right[100] = 1.; // before the manual trim
        right[6_103] = -0.05;
        right[24_000] = 1.; // exclusive end
        let pcm = DecodedBuffer::new(vec![vec![0.8; right.len()], right], 48_000).unwrap();
        let result = analyze(&pcm, 100, 111..23_900, Settings::default());
        assert_eq!(result.count, 1);
        assert!(result.is_hit(6_003));
        let cuts = result.cuts.unwrap();
        assert_eq!((cuts[0], cuts[16]), (111, 23_900));
        assert!(cuts.contains(&6_003));
        assert!(cuts.windows(2).all(|ab| ab[0] < ab[1]));
        let low = Settings {
            sensitivity: Sensitivity::Low,
            ..Settings::default()
        };
        assert_eq!(analyze(&pcm, 100, 111..23_900, low).count, 0);
    }

    #[test]
    fn separation_is_in_native_frames_and_overflow_never_applies_a_prefix() {
        let mut mono = vec![0.; 20_000];
        for i in 1..=19 {
            mono[i * 1000] = 1.;
        }
        let pcm = DecodedBuffer::new(vec![mono], 10_000).unwrap();
        let mut settings = Settings {
            gap_ms: 100,
            ..Settings::default()
        };
        let dense = analyze(&pcm, 0, 0..20_000, settings);
        assert_eq!(dense.count, 19);
        assert!(dense.cuts.is_none());
        let exact = analyze(&pcm, 0, 0..16_000, settings);
        assert_eq!(exact.count, 15);
        assert_eq!(exact.cuts.unwrap(), std::array::from_fn(|i| i * 1_000));
        settings.gap_ms = 101;
        let sparse = analyze(&pcm, 0, 0..20_000, settings);
        assert_eq!(sparse.count, 10);
        assert!(sparse.cuts.unwrap().contains(&19_000));
    }
}
