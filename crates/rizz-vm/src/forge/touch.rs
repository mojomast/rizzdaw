//! Host-neutral Forge note-audition touch contract.
//!
//! This module models velocity selection, hold/release lifetime and bounded
//! soft/hard comparison intent. It never mutates a patch draft, performs DSP,
//! schedules audio or pretends that the standalone editor owns playback. Hosts
//! consume the emitted intents, map hold tokens to their note/event identities,
//! own timing, input routing, focus lifetime, undo and publication, and must
//! either implement a compare as one bounded soft-then-hard phrase or reject it
//! whole. Coordinates are y-down logical points before host scale.

use super::control::LogicalRect;
use serde::Serialize;
use std::collections::BTreeMap;

pub const AUDITION_DEFAULT_KEY: u8 = 60;
pub const AUDITION_DEFAULT_VELOCITY: u8 = 100;
pub const AUDITION_SOFT_VELOCITY: u8 = 48;
pub const AUDITION_HARD_VELOCITY: u8 = 104;

pub const AUDITION_TOUCH_MINIMUM_WIDTH: f32 = 280.;
pub const AUDITION_TOUCH_COMPACT_WIDTH: f32 = 560.;
pub const AUDITION_TOUCH_STATUS_HEIGHT: f32 = 18.;
pub const AUDITION_TOUCH_SPACING: f32 = 6.;
pub const AUDITION_TOUCH_ITEM_SPACING: f32 = 8.;

/// Stable token for one open hold. The model creates the token; hosts map it
/// to their event/lane identity and use it for exactly one matching release.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(transparent)]
pub struct AuditionHoldToken(pub u64);

/// Host-consumable note audition intent. Compare carries one `key` field for
/// both strokes, so the soft/hard comparison cannot diverge in pitch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum AuditionIntent {
    NoteOn {
        token: AuditionHoldToken,
        key: u8,
        velocity: u8,
    },
    NoteOff {
        token: AuditionHoldToken,
    },
    /// Atomic bounded request: audition soft then hard at the same pitch.
    /// Timing and both note-offs are host-owned; no hold token stays open.
    CompareVelocities {
        key: u8,
        soft_velocity: u8,
        hard_velocity: u8,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct HeldAuditionNote {
    pub token: AuditionHoldToken,
    pub key: u8,
    pub velocity: u8,
}

fn valid_key(key: u8) -> Result<(), String> {
    if key <= 127 {
        Ok(())
    } else {
        Err("Forge audition key must be in 0..=127".into())
    }
}

fn valid_velocity(velocity: u8) -> Result<(), String> {
    if (1..=127).contains(&velocity) {
        Ok(())
    } else {
        Err("Forge audition velocity must be in 1..=127".into())
    }
}

/// Editor-local touch state. Selection changes are not document edits and are
/// intentionally outside undo. Open holds live only for the host-visible
/// editor session; blur/close must release them before host state is dropped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuditionTouch {
    key: u8,
    velocity: u8,
    next_token: u64,
    holds: BTreeMap<AuditionHoldToken, HeldAuditionNote>,
}

impl Default for AuditionTouch {
    fn default() -> Self {
        Self {
            key: AUDITION_DEFAULT_KEY,
            velocity: AUDITION_DEFAULT_VELOCITY,
            next_token: 1,
            holds: BTreeMap::new(),
        }
    }
}

impl AuditionTouch {
    pub fn key(&self) -> u8 {
        self.key
    }

    pub fn velocity(&self) -> u8 {
        self.velocity
    }

    pub fn holds(&self) -> impl Iterator<Item = &HeldAuditionNote> {
        self.holds.values()
    }

    pub fn held_count(&self) -> usize {
        self.holds.len()
    }

    pub fn is_held(&self, token: AuditionHoldToken) -> bool {
        self.holds.contains_key(&token)
    }

    pub fn select_key(&mut self, key: u8) -> Result<(), String> {
        valid_key(key)?;
        self.key = key;
        Ok(())
    }

    pub fn select_velocity(&mut self, velocity: u8) -> Result<(), String> {
        valid_velocity(velocity)?;
        self.velocity = velocity;
        Ok(())
    }

    pub fn select_soft_velocity(&mut self) {
        self.velocity = AUDITION_SOFT_VELOCITY;
    }

    pub fn select_hard_velocity(&mut self) {
        self.velocity = AUDITION_HARD_VELOCITY;
    }

    /// Open a new hold using the currently selected key and velocity. Each
    /// press gets a fresh token, including repeated presses at the same pitch,
    /// so overlapping host notes can be released independently.
    pub fn press(&mut self) -> (AuditionHoldToken, Vec<AuditionIntent>) {
        let mut token = AuditionHoldToken(self.next_token);
        while token.0 == 0 || self.holds.contains_key(&token) {
            self.next_token = self.next_token.wrapping_add(1);
            token = AuditionHoldToken(self.next_token);
        }
        self.next_token = self.next_token.wrapping_add(1);
        if self.next_token == 0 {
            self.next_token = 1;
        }
        let held = HeldAuditionNote {
            token,
            key: self.key,
            velocity: self.velocity,
        };
        self.holds.insert(token, held);
        (
            token,
            vec![AuditionIntent::NoteOn {
                token,
                key: held.key,
                velocity: held.velocity,
            }],
        )
    }

    /// Select and press one key. This is editor-local selection plus a new
    /// hold token; it is not a patch or document mutation.
    pub fn press_key(
        &mut self,
        key: u8,
    ) -> Result<(AuditionHoldToken, Vec<AuditionIntent>), String> {
        self.select_key(key)?;
        Ok(self.press())
    }

    /// Release one open hold. Unknown or already-released tokens are a no-op
    /// so host blur/race cleanup cannot emit duplicate note-offs.
    pub fn release(&mut self, token: AuditionHoldToken) -> Vec<AuditionIntent> {
        if self.holds.remove(&token).is_some() {
            vec![AuditionIntent::NoteOff { token }]
        } else {
            Vec::new()
        }
    }

    /// Release every open hold in deterministic token order. Hosts route this
    /// from focus loss, page/editor close, visibility loss or component teardown.
    pub fn release_all(&mut self) -> Vec<AuditionIntent> {
        let tokens: Vec<_> = self.holds.keys().copied().collect();
        tokens
            .into_iter()
            .filter_map(|token| {
                self.holds
                    .remove(&token)
                    .map(|_| AuditionIntent::NoteOff { token })
            })
            .collect()
    }

    pub fn blur(&mut self) -> Vec<AuditionIntent> {
        self.release_all()
    }

    pub fn close(&mut self) -> Vec<AuditionIntent> {
        self.release_all()
    }

    /// Bounded soft/hard comparison at the currently selected pitch. The one
    /// key field structurally keeps both sides at an identical pitch.
    pub fn compare(&self) -> AuditionIntent {
        AuditionIntent::CompareVelocities {
            key: self.key,
            soft_velocity: AUDITION_SOFT_VELOCITY,
            hard_velocity: AUDITION_HARD_VELOCITY,
        }
    }
}

pub fn audition_intent_summary(intent: &AuditionIntent) -> String {
    match *intent {
        AuditionIntent::NoteOn {
            token,
            key,
            velocity,
        } => format!(
            "note on {} velocity {} token {}",
            audition_note_name(key),
            velocity,
            token.0
        ),
        AuditionIntent::NoteOff { token } => format!("note off token {}", token.0),
        AuditionIntent::CompareVelocities {
            key,
            soft_velocity,
            hard_velocity,
        } => format!(
            "compare {} soft {} then hard {}",
            audition_note_name(key),
            soft_velocity,
            hard_velocity
        ),
    }
}

pub fn audition_note_name(key: u8) -> String {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    let octave = key / 12;
    format!("{}{}", NAMES[(key % 12) as usize], octave as i16 - 1)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum AuditionControlKind {
    Key,
    Velocity,
    Soft,
    Hard,
    Hold,
    Compare,
}

const CONTROL_ORDER: [AuditionControlKind; 6] = [
    AuditionControlKind::Key,
    AuditionControlKind::Velocity,
    AuditionControlKind::Soft,
    AuditionControlKind::Hard,
    AuditionControlKind::Hold,
    AuditionControlKind::Compare,
];

fn control_size(kind: AuditionControlKind, compact: bool) -> (f32, f32) {
    match (kind, compact) {
        (AuditionControlKind::Key, true) => (88., 36.),
        (AuditionControlKind::Key, false) => (104., 40.),
        (AuditionControlKind::Velocity, true) => (104., 36.),
        (AuditionControlKind::Velocity, false) => (130., 40.),
        (AuditionControlKind::Soft, true) | (AuditionControlKind::Hard, true) => (72., 36.),
        (AuditionControlKind::Soft, false) | (AuditionControlKind::Hard, false) => (72., 40.),
        (AuditionControlKind::Hold, true) => (128., 44.),
        (AuditionControlKind::Hold, false) => (144., 48.),
        (AuditionControlKind::Compare, true) => (148., 36.),
        (AuditionControlKind::Compare, false) => (168., 40.),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct AuditionControlFrame {
    pub kind: AuditionControlKind,
    pub bounds: LogicalRect,
    pub row: usize,
    pub focus_order: usize,
}

/// Deterministic wrapping geometry for the touch/audition section. Hit
/// targets never shrink; narrow surfaces wrap and hosts scroll or allocate
/// the required logical height.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AuditionTouchFrame {
    pub width: f32,
    pub height: f32,
    pub required_height: f32,
    pub compact: bool,
    pub controls: Vec<AuditionControlFrame>,
    pub status_bounds: LogicalRect,
}

fn frame_layout(width: f32, compact: bool) -> (f32, Vec<AuditionControlFrame>, LogicalRect) {
    let mut x = 0.;
    let mut y = 0.;
    let mut row = 0;
    let mut row_height = 0.;
    let mut controls = Vec::new();
    for (index, kind) in CONTROL_ORDER.into_iter().enumerate() {
        let (control_width, control_height) = control_size(kind, compact);
        if x > 0. && x + control_width > width + 0.01 {
            y += row_height + AUDITION_TOUCH_SPACING;
            x = 0.;
            row_height = 0.;
            row += 1;
        }
        controls.push(AuditionControlFrame {
            kind,
            bounds: LogicalRect::new(x, y, control_width, control_height),
            row,
            focus_order: index + 1,
        });
        x += control_width + AUDITION_TOUCH_ITEM_SPACING;
        row_height = row_height.max(control_height);
    }
    let controls_end = y + row_height;
    let status_y = controls_end + AUDITION_TOUCH_SPACING;
    let status = LogicalRect::new(0., status_y, width, AUDITION_TOUCH_STATUS_HEIGHT);
    (status_y + AUDITION_TOUCH_STATUS_HEIGHT, controls, status)
}

pub fn audition_touch_required_height(width: f32) -> Result<f32, String> {
    if !width.is_finite() {
        return Err("Forge audition geometry must be finite".into());
    }
    if width < AUDITION_TOUCH_MINIMUM_WIDTH {
        return Err(format!(
            "Forge audition width must be at least {AUDITION_TOUCH_MINIMUM_WIDTH} logical points"
        ));
    }
    Ok(frame_layout(width, width < AUDITION_TOUCH_COMPACT_WIDTH).0)
}

pub fn audition_touch_frame(width: f32, height: f32) -> Result<AuditionTouchFrame, String> {
    if !height.is_finite() {
        return Err("Forge audition geometry must be finite".into());
    }
    let required_height = audition_touch_required_height(width)?;
    if height < required_height {
        return Err(format!(
            "Forge audition height must be at least {required_height} logical points"
        ));
    }
    let compact = width < AUDITION_TOUCH_COMPACT_WIDTH;
    let (_, controls, status_bounds) = frame_layout(width, compact);
    Ok(AuditionTouchFrame {
        width,
        height,
        required_height,
        compact,
        controls,
        status_bounds,
    })
}

fn overlaps(a: LogicalRect, b: LogicalRect) -> bool {
    a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
}

pub fn audition_touch_hit_geometry_valid(frame: &AuditionTouchFrame) -> bool {
    frame.controls.iter().all(|control| {
        control.bounds.width > 0.
            && control.bounds.height > 0.
            && control.bounds.x >= 0.
            && control.bounds.y >= 0.
            && control.bounds.right() <= frame.width + 0.01
            && control.bounds.bottom() <= frame.required_height + 0.01
    }) && !frame.controls.iter().enumerate().any(|(index, control)| {
        frame.controls[index + 1..]
            .iter()
            .any(|other| overlaps(control.bounds, other.bounds))
    })
}

pub fn audition_touch_focus_order_valid(frame: &AuditionTouchFrame) -> bool {
    let mut order: Vec<_> = frame
        .controls
        .iter()
        .map(|control| control.focus_order)
        .collect();
    order.sort_unstable();
    order == (1..=frame.controls.len()).collect::<Vec<_>>()
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AuditionControlView {
    pub kind: AuditionControlKind,
    pub label: String,
    pub value_text: String,
    pub selected: bool,
    pub enabled: bool,
    pub accessibility_label: String,
    pub accessibility_value: String,
    pub accessibility_help: String,
    pub bounds: LogicalRect,
    pub focus_order: usize,
}

/// Complete host-neutral touch/audition presentation state.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AuditionTouchView {
    pub title: String,
    pub frame: AuditionTouchFrame,
    pub key_control: AuditionControlView,
    pub velocity_control: AuditionControlView,
    pub soft_control: AuditionControlView,
    pub hard_control: AuditionControlView,
    pub hold_control: AuditionControlView,
    pub compare_control: AuditionControlView,
    pub held_count: usize,
    pub held_summary: String,
    pub status_text: String,
    pub accessibility_status: String,
}

fn frame_control(
    frame: &AuditionTouchFrame,
    kind: AuditionControlKind,
) -> Result<&AuditionControlFrame, String> {
    frame
        .controls
        .iter()
        .find(|control| control.kind == kind)
        .ok_or_else(|| format!("missing Forge audition frame control {kind:?}"))
}

fn control_view(
    touch: &AuditionTouch,
    frame: &AuditionTouchFrame,
    kind: AuditionControlKind,
) -> Result<AuditionControlView, String> {
    let item = frame_control(frame, kind)?;
    let key_name = audition_note_name(touch.key());
    let (label, value, selected, help) = match kind {
        AuditionControlKind::Key => (
            "Pitch".to_owned(),
            format!("{key_name} · {}", touch.key()),
            false,
            "Select the pitch used by subsequent audition holds and the soft/hard comparison.".to_owned(),
        ),
        AuditionControlKind::Velocity => (
            "Velocity".to_owned(),
            touch.velocity().to_string(),
            false,
            "Select the velocity used by subsequent audition holds in the range 1 to 127.".to_owned(),
        ),
        AuditionControlKind::Soft => (
            "Soft".to_owned(),
            AUDITION_SOFT_VELOCITY.to_string(),
            touch.velocity() == AUDITION_SOFT_VELOCITY,
            format!("Select soft audition velocity {AUDITION_SOFT_VELOCITY} for subsequent holds."),
        ),
        AuditionControlKind::Hard => (
            "Hard".to_owned(),
            AUDITION_HARD_VELOCITY.to_string(),
            touch.velocity() == AUDITION_HARD_VELOCITY,
            format!("Select hard audition velocity {AUDITION_HARD_VELOCITY} for subsequent holds."),
        ),
        AuditionControlKind::Hold => (
            format!("Hold {key_name}"),
            format!("velocity {}", touch.velocity()),
            touch.held_count() > 0,
            "Press and hold to emit one note-on intent; release emits the matching note-off. Window blur or close releases every open hold.".to_owned(),
        ),
        AuditionControlKind::Compare => (
            "Compare".to_owned(),
            format!("{AUDITION_SOFT_VELOCITY} then {AUDITION_HARD_VELOCITY}"),
            false,
            format!("Request one bounded soft-velocity-{AUDITION_SOFT_VELOCITY} then hard-velocity-{AUDITION_HARD_VELOCITY} comparison at {key_name}; both strokes use the same pitch."),
        ),
    };
    let accessibility_label = match kind {
        AuditionControlKind::Hold => format!("Audition hold {key_name}"),
        AuditionControlKind::Compare => {
            format!("Compare soft and hard audition velocity at {key_name}")
        }
        _ => format!("Audition {}", label.to_lowercase()),
    };
    Ok(AuditionControlView {
        kind,
        label,
        value_text: value.clone(),
        selected,
        enabled: true,
        accessibility_label,
        accessibility_value: value,
        accessibility_help: help,
        bounds: item.bounds,
        focus_order: item.focus_order,
    })
}

pub fn audition_touch_view(
    touch: &AuditionTouch,
    width: f32,
    height: f32,
) -> Result<AuditionTouchView, String> {
    let frame = audition_touch_frame(width, height)?;
    let held: Vec<_> = touch.holds().collect();
    let held_summary = if held.is_empty() {
        "No held audition notes".into()
    } else {
        held.iter()
            .map(|note| {
                format!(
                    "{} velocity {} token {}",
                    audition_note_name(note.key),
                    note.velocity,
                    note.token.0
                )
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    let status_text = if held.is_empty() {
        format!(
            "Ready · {} · velocity {}",
            audition_note_name(touch.key()),
            touch.velocity()
        )
    } else {
        format!("{} held · {}", held.len(), held_summary)
    };
    Ok(AuditionTouchView {
        title: "TOUCH / AUDITION".into(),
        key_control: control_view(touch, &frame, AuditionControlKind::Key)?,
        velocity_control: control_view(touch, &frame, AuditionControlKind::Velocity)?,
        soft_control: control_view(touch, &frame, AuditionControlKind::Soft)?,
        hard_control: control_view(touch, &frame, AuditionControlKind::Hard)?,
        hold_control: control_view(touch, &frame, AuditionControlKind::Hold)?,
        compare_control: control_view(touch, &frame, AuditionControlKind::Compare)?,
        held_count: held.len(),
        held_summary,
        accessibility_status: format!(
            "Forge audition touch. {status_text}. Compare uses velocity {AUDITION_SOFT_VELOCITY} then {AUDITION_HARD_VELOCITY} at {}.",
            audition_note_name(touch.key())
        ),
        status_text,
        frame,
    })
}
