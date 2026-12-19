//! Exact musical periods at the project's 960 PPQ. No callback state.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Feel {
    Straight,
    Dotted,
    Triplet,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Division {
    denominator: u8,
    feel: Feel,
}

impl Division {
    pub const fn new(denominator: u8, feel: Feel) -> Option<Self> {
        if denominator.is_power_of_two() && denominator <= 64 {
            Some(Self { denominator, feel })
        } else {
            None
        }
    }

    pub const fn denominator(self) -> u8 {
        self.denominator
    }
    pub const fn feel(self) -> Feel {
        self.feel
    }

    pub const fn ticks(self) -> i64 {
        let base = 3840 / self.denominator as i64;
        match self.feel {
            Feel::Straight => base,
            Feel::Dotted => base * 3 / 2,
            Feel::Triplet => base * 2 / 3,
        }
    }

    /// First boundary only. For repeated events round each absolute tick
    /// position via the engine time map, never sum rounded frame periods.
    pub fn frames(self, bpm: f64, sample_rate: u32) -> Option<i64> {
        if !(20.0..=999.0).contains(&bpm) || sample_rate == 0 {
            return None;
        }
        Some((self.ticks() as f64 * 60.0 * f64::from(sample_rate) / (bpm * 960.0)).round() as i64)
    }
}

impl std::str::FromStr for Division {
    type Err = ();

    /// Canonical wire form: `1/N`, `1/ND` or `1/NT` with no leading zeroes.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let n = text.strip_prefix("1/").ok_or(())?;
        let (digits, feel) = if let Some(n) = n.strip_suffix('D') {
            (n, Feel::Dotted)
        } else if let Some(n) = n.strip_suffix('T') {
            (n, Feel::Triplet)
        } else {
            (n, Feel::Straight)
        };
        let denominator = digits.parse::<u8>().map_err(|_| ())?;
        if digits != denominator.to_string() {
            return Err(());
        }
        Self::new(denominator, feel).ok_or(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_grid_periods() {
        for (feel, ticks) in [
            (Feel::Straight, [3840, 1920, 960, 480, 240, 120, 60]),
            (Feel::Dotted, [5760, 2880, 1440, 720, 360, 180, 90]),
            (Feel::Triplet, [2560, 1280, 640, 320, 160, 80, 40]),
        ] {
            for (n, expected) in ticks.into_iter().enumerate() {
                let d = Division::new(1 << n, feel).unwrap();
                assert_eq!(d.ticks(), expected);
                assert_eq!(d.frames(120., 48000), Some(expected * 25));
            }
        }
    }

    #[test]
    fn canonical_wire_parsing() {
        assert_eq!(
            "1/8T".parse::<Division>(),
            Division::new(8, Feel::Triplet).ok_or(())
        );
        assert_eq!(
            "1/4D".parse::<Division>(),
            Division::new(4, Feel::Dotted).ok_or(())
        );
        assert_eq!(
            "1/16".parse::<Division>(),
            Division::new(16, Feel::Straight).ok_or(())
        );
        for invalid in ["1/04", "1/3", "1/0", "1/64x", "1/8t", "2/4", ""] {
            assert!(invalid.parse::<Division>().is_err());
        }
    }

    #[test]
    fn timing_and_validation() {
        let t = Division::new(8, Feel::Triplet).unwrap();
        assert_eq!(t.frames(140., 48000), Some(6857));
        assert_eq!(
            Division::new(8, Feel::Dotted).unwrap().frames(120., 44100),
            Some(16538)
        );
        for n in [0, 3, 63, 65, 128] {
            assert!(Division::new(n, Feel::Straight).is_none());
        }
        for bpm in [19.99, 999.01, f64::NAN, f64::INFINITY] {
            assert_eq!(t.frames(bpm, 48000), None);
        }
        assert_eq!(t.frames(120., 0), None);
    }
}
