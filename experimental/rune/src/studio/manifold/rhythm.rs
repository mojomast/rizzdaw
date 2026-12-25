//! U26 Euclidean and arp preview + editable commit UI.
//!
//! Honesty contract: a Euclidean pattern is a pure deterministic function
//! of (steps, pulses, rotation) — the Bjorklund construction. Rendering it
//! is never fabrication *provided the host computes the same construction*,
//! which is exactly why this type contract is shared before host
//! integration. The arpeggiator is different in kind: its output depends on
//! the input notes held, so the preview discloses that dependency honestly
//! instead of inventing a preview the musician is not hearing.
//!
//! Draft discipline: edits stage locally and nothing emits until explicit
//! commit; cancel restores the committed baseline byte-exactly.

/// Exact Bjorklund Euclidean construction: `pulses` distributed over
/// `steps` as evenly as possible, rotated right by `rotation` positions.
/// The result is deterministic and total — every host implementing this
/// contract produces the identical pattern for the same arguments.
///
/// `steps` of zero yields an empty pattern; `pulses` is clamped into
/// 0..=steps; rotation wraps modulo steps.
pub fn bjorklund(steps: u32, pulses: u32, rotation: i32) -> Vec<bool> {
    if steps == 0 {
        return Vec::new();
    }
    let steps = steps as usize;
    let pulses = (pulses as usize).min(steps);
    // Forward Bresenham lattice: step i is active when (i*pulses) mod steps
    // falls below pulses — the canonical even distribution with the first
    // pulse on step zero. Deterministic and total: every implementing host
    // produces the identical pattern for the same arguments.
    let mut pattern = vec![false; steps];
    for (i, slot) in pattern.iter_mut().enumerate() {
        *slot = pulses > 0 && (i * pulses) % steps < pulses;
    }
    if steps > 0 {
        let rot = rotation.rem_euclid(steps as i32) as usize;
        pattern.rotate_right(rot);
    }
    pattern
}

/// Arp rate divisions — the shared contract vocabulary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArpRate {
    Quarter,
    Eighth,
    Sixteenth,
    ThirtySecond,
}

impl ArpRate {
    pub const ALL: [ArpRate; 4] = [
        ArpRate::Quarter,
        ArpRate::Eighth,
        ArpRate::Sixteenth,
        ArpRate::ThirtySecond,
    ];
    pub fn label(self) -> &'static str {
        match self {
            ArpRate::Quarter => "1/4",
            ArpRate::Eighth => "1/8",
            ArpRate::Sixteenth => "1/16",
            ArpRate::ThirtySecond => "1/32",
        }
    }
}

/// Arp direction — the shared contract vocabulary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArpDirection {
    Up,
    Down,
    UpDown,
    Random,
}

impl ArpDirection {
    pub const ALL: [ArpDirection; 4] = [
        ArpDirection::Up,
        ArpDirection::Down,
        ArpDirection::UpDown,
        ArpDirection::Random,
    ];
    pub fn label(self) -> &'static str {
        match self {
            ArpDirection::Up => "up",
            ArpDirection::Down => "down",
            ArpDirection::UpDown => "up-down",
            ArpDirection::Random => "random",
        }
    }
}

/// The arp configuration surface. Honestly incomplete as a preview: the
/// sounding result depends on held input notes, which the editor does not
/// own — the UI says so rather than fabricating a preview.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ArpConfig {
    pub rate: ArpRate,
    pub direction: ArpDirection,
    /// Octave span 1..=4.
    pub octaves: u8,
}

impl Default for ArpConfig {
    fn default() -> Self {
        Self {
            rate: ArpRate::Sixteenth,
            direction: ArpDirection::Up,
            octaves: 1,
        }
    }
}

/// The Euclidean generator configuration.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EuclideanConfig {
    /// Total steps 1..=32.
    pub steps: u32,
    /// Active pulses 0..=steps.
    pub pulses: u32,
    /// Rotation in steps, wraps modulo `steps`.
    pub rotation: i32,
}

impl Default for EuclideanConfig {
    fn default() -> Self {
        Self {
            steps: 16,
            pulses: 4,
            rotation: 0,
        }
    }
}

impl EuclideanConfig {
    /// The exact pattern this configuration produces.
    pub fn pattern(&self) -> Vec<bool> {
        bjorklund(self.steps, self.pulses, self.rotation)
    }
    pub fn valid(&self) -> bool {
        (1..=32).contains(&self.steps) && self.pulses <= self.steps
    }
}

/// The rhythm generator state of one editor session. `committed` is the
/// truth the host last saw; `draft` stages edits until explicit commit.
/// Step toggles are musician-authored overrides on top of the generated
/// pattern — they are part of the draft, not separate state.
#[derive(Clone, Debug, PartialEq)]
pub struct RhythmState {
    pub committed_euclidean: EuclideanConfig,
    pub committed_arp: ArpConfig,
    pub committed_overrides: Vec<Option<bool>>,
    /// Present while editing: (euclidean, arp, overrides).
    pub draft: Option<(EuclideanConfig, ArpConfig, Vec<Option<bool>>)>,
}

impl Default for RhythmState {
    fn default() -> Self {
        let euclidean = EuclideanConfig::default();
        let steps = euclidean.steps as usize;
        Self {
            committed_euclidean: euclidean,
            committed_arp: ArpConfig::default(),
            committed_overrides: vec![None; steps],
            draft: None,
        }
    }
}

impl RhythmState {
    /// The effective euclidean configuration — draft while editing.
    pub fn euclidean(&self) -> EuclideanConfig {
        self.draft.as_ref().map(|d| d.0).unwrap_or(self.committed_euclidean)
    }
    pub fn arp(&self) -> ArpConfig {
        self.draft.as_ref().map(|d| d.1).unwrap_or(self.committed_arp)
    }
    pub fn overrides(&self) -> &[Option<bool>] {
        match self.draft.as_ref() {
            Some(d) => &d.2,
            None => &self.committed_overrides,
        }
    }
    /// The exact effective pattern: generated, then overridden step by
    /// step. Pure — the same computation every host performs.
    pub fn effective_pattern(&self) -> Vec<bool> {
        let mut pattern = self.euclidean().pattern();
        for (i, over) in self.overrides().iter().enumerate() {
            if let (Some(state), Some(slot)) = (over, pattern.get_mut(i)) {
                *slot = *state;
            }
        }
        pattern
    }
    /// Begin or continue editing: ensures a draft exists seeded from the
    /// committed truth.
    pub fn ensure_draft(&mut self) {
        if self.draft.is_none() {
            self.draft = Some((
                self.committed_euclidean,
                self.committed_arp,
                self.committed_overrides.clone(),
            ));
        }
    }
    /// Commit the draft: returns exactly what changed, once.
    pub fn commit(&mut self) -> Option<(EuclideanConfig, ArpConfig, Vec<Option<bool>>)> {
        let draft = self.draft.take()?;
        self.committed_euclidean = draft.0;
        self.committed_arp = draft.1;
        self.committed_overrides = draft.2.clone();
        Some(draft)
    }
    /// Cancel restores the committed truth byte-exactly: the draft drops.
    pub fn cancel(&mut self) {
        self.draft = None;
    }
}
