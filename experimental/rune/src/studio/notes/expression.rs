//! Selected-note velocity plans. Indices identify notes on the pinned clip;
//! time, not storage order or the current grid, determines the ramp.
use super::MidiNote;
use anyhow::{Context, Result, ensure};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Set,
    Scale,
    Ramp,
}

pub(super) fn uniform(notes: &[MidiNote], group: &[usize]) -> Option<u8> {
    let value = notes.get(*group.first()?)?.velocity;
    group
        .iter()
        .all(|&i| notes.get(i).is_some_and(|n| n.velocity == value))
        .then_some(value)
}

pub(super) fn scale_percent(text: &str) -> Option<u32> {
    let text = text.trim();
    text.strip_suffix('%')
        .unwrap_or(text)
        .parse()
        .ok()
        .filter(|v| (1..=400).contains(v))
}

impl Mode {
    pub(super) fn field(self) -> &'static str {
        match self {
            Self::Set => "notes-velocity-entry",
            Self::Scale | Self::Ramp => "notes-shape-entry",
        }
    }

    pub(super) fn hint(self) -> &'static str {
        match self {
            Self::Set => "Set selected velocity to a whole number from 1–127.",
            Self::Scale => {
                "Velocity % · Enter 1–400, e.g. 80 for 80% of each selected velocity. Clamps to 1–127."
            }
            Self::Ramp => {
                "Velocity ramp · Enter start and end (1–127), e.g. 40 110. Append in or out for a slow or fast start. Chords share a level."
            }
        }
    }

    pub(super) fn plan(
        self,
        notes: &[MidiNote],
        group: &[usize],
        text: &str,
    ) -> Result<Vec<(usize, u8)>> {
        ensure!(!group.is_empty(), "Select notes first");
        ensure!(text.len() <= 24, self.hint());
        let number = |token: &str, max: i64| -> Result<i64> {
            let value = token.parse::<i64>().ok().filter(|v| (1..=max).contains(v));
            value.context(self.hint())
        };
        let note = |i: usize| notes.get(i).context("Selection changed · reopen the entry");
        let mut changes = Vec::with_capacity(group.len());
        match self {
            Self::Set => {
                let value = number(text.trim(), 127)? as u8;
                for &i in group {
                    note(i)?;
                    changes.push((i, value));
                }
            }
            Self::Scale => {
                let percent = i64::from(scale_percent(text).context(self.hint())?);
                for &i in group {
                    let scaled = (i64::from(note(i)?.velocity) * percent + 50) / 100;
                    changes.push((i, scaled.clamp(1, 127) as u8));
                }
            }
            Self::Ramp => {
                let mut fields = text.split_whitespace();
                let a = number(fields.next().context(self.hint())?, 127)?;
                let b = number(fields.next().context(self.hint())?, 127)?;
                let curve = fields.next().unwrap_or("linear");
                ensure!(fields.next().is_none(), self.hint());
                let mut first = note(group[0])?.start;
                let mut last = first;
                for &i in group {
                    let tick = note(i)?.start;
                    first = first.min(tick);
                    last = last.max(tick);
                }
                let span = last - first;
                ensure!(span > 0, "Ramp needs two different attack times");
                // At most 16 bars. Integer weights round once, including for
                // descending curves, and give both endpoints exactly.
                for &i in group {
                    let t = note(i)?.start - first;
                    let (weight, total) = match curve {
                        "linear" => (t, span),
                        "in" => (t * t, span * span),
                        "out" => (t * (2 * span - t), span * span),
                        _ => anyhow::bail!(self.hint()),
                    };
                    let value = (a * (total - weight) + b * weight + total / 2) / total;
                    changes.push((i, value as u8));
                }
            }
        }
        Ok(changes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(start: i64, velocity: u8) -> MidiNote {
        MidiNote {
            start,
            key: 64,
            duration: 100,
            velocity,
        }
    }

    #[test]
    fn curves_use_exact_onsets_including_chords_and_unsorted_attacks() {
        let notes = [note(413, 1), note(13, 50), note(113, 65), note(113, 2)];
        for (text, first, middle, last) in [
            ("20 100", 20, 40, 100),
            ("20 100 in", 20, 25, 100),
            ("20 100 out", 20, 55, 100),
            ("100 20 out", 100, 65, 20),
        ] {
            assert_eq!(
                Mode::Ramp.plan(&notes, &[0, 1, 2, 3], text).unwrap(),
                [(0, last), (1, first), (2, middle), (3, middle)]
            );
        }
        assert!(Mode::Ramp.plan(&notes, &[2, 3], "20 100").is_err());
        for bad in ["0 1", "2 128", "10", "1 2 x", "1 2 in out"] {
            assert!(Mode::Ramp.plan(&notes, &[0, 1], bad).is_err());
        }
        assert_eq!(
            Mode::Scale.plan(&notes, &[0, 2], "50%").unwrap(),
            [(0, 1), (2, 33)]
        );
        assert_eq!(
            Mode::Scale.plan(&notes, &[1, 2], "200").unwrap(),
            [(1, 100), (2, 127)]
        );
        for bad in ["0", "401", "NaN", "-1", "2 3"] {
            assert!(Mode::Scale.plan(&notes, &[0, 1], bad).is_err());
        }
    }
}
