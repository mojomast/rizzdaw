//! Host-neutral Forge playable keybed contract.
//!
//! The keybed is editor-local audition input, not patch state: octave,
//! velocity and sustain-pedal selections never dirty a draft, never enter undo
//! and never publish a document edit. The model owns black/white key geometry,
//! note ownership, held/sustained voice state, token lifetime and validation.
//! Hosts own pixels, input routing, focus chrome, scrolling, voice playback,
//! timing and publication. Coordinates are y-down logical points before host
//! scale.

use super::control::{LogicalPoint, LogicalRect};
use super::touch::{AUDITION_DEFAULT_VELOCITY, audition_note_name};
use serde::Serialize;
use std::collections::BTreeMap;

pub const KEYBED_DEFAULT_OCTAVE: i8 = 4;
pub const KEYBED_MIN_OCTAVE: i8 = -1;
pub const KEYBED_MAX_OCTAVE: i8 = 9;
pub const KEYBED_MINIMUM_WIDTH: f32 = 280.;
pub const KEYBED_COMPACT_WIDTH: f32 = 560.;
pub const KEYBED_CONTROL_SPACING: f32 = 8.;
pub const KEYBED_SECTION_SPACING: f32 = 6.;
pub const KEYBED_STATUS_HEIGHT: f32 = 18.;

/// Stable token for one open keybed hold. Hosts map it to one voice/event and
/// use it for exactly one matching release.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(transparent)]
pub struct KeybedHoldToken(pub u64);

/// Owner identity for one hold. Pointer ids are host/session scoped stable
/// integers; physical keys use the canonical performance-key identity. Two
/// owners may hold the same pitch independently.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub enum KeybedOwner {
    Pointer(u64),
    Physical(KeybedPhysicalKey),
}

/// Canonical physical performance keys. The layout is the common two-row
/// piano mapping: lower letters are white keys and upper letters are the
/// corresponding black keys, extending into the next octave.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub enum KeybedPhysicalKey {
    A,
    W,
    S,
    E,
    D,
    F,
    T,
    G,
    Y,
    H,
    U,
    J,
    K,
    O,
    L,
    P,
    Semicolon,
}

impl KeybedPhysicalKey {
    pub fn semitone_offset(self) -> i16 {
        match self {
            Self::A => 0,
            Self::W => 1,
            Self::S => 2,
            Self::E => 3,
            Self::D => 4,
            Self::F => 5,
            Self::T => 6,
            Self::G => 7,
            Self::Y => 8,
            Self::H => 9,
            Self::U => 10,
            Self::J => 11,
            Self::K => 12,
            Self::O => 13,
            Self::L => 14,
            Self::P => 15,
            Self::Semicolon => 16,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Semicolon => ";",
            Self::A => "A",
            Self::W => "W",
            Self::S => "S",
            Self::E => "E",
            Self::D => "D",
            Self::F => "F",
            Self::T => "T",
            Self::G => "G",
            Self::Y => "Y",
            Self::H => "H",
            Self::U => "U",
            Self::J => "J",
            Self::K => "K",
            Self::O => "O",
            Self::L => "L",
            Self::P => "P",
        }
    }
}

/// Pointer buttons accepted by the keybed contract. Only `Primary` can begin,
/// continue or normally end a pointer hold. Cancellation/loss always releases
/// regardless of button because no button identity can be trusted there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum KeybedPointerButton {
    Primary,
    Secondary,
    Middle,
    Back,
    Extra,
}

/// Host-consumable keybed voice intent. This is deliberately outside patch
/// edits and undo. Timing, voice allocation and all note-offs are host-owned.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum KeybedIntent {
    NoteOn {
        token: KeybedHoldToken,
        owner: KeybedOwner,
        key: u8,
        velocity: u8,
    },
    NoteOff {
        token: KeybedHoldToken,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum KeybedHoldState {
    /// The source owner is still actively holding this key.
    Held,
    /// The source owner released the key while the pedal was down; the host
    /// voice remains open until pedal release or explicit loss cleanup.
    Sustained,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct HeldKeybedNote {
    pub token: KeybedHoldToken,
    pub owner: KeybedOwner,
    pub key: u8,
    pub velocity: u8,
    pub state: KeybedHoldState,
}

fn valid_key(key: u8) -> Result<(), String> {
    if key <= 127 {
        Ok(())
    } else {
        Err("Forge keybed key must be in 0..=127".into())
    }
}

fn valid_velocity(velocity: u8) -> Result<(), String> {
    if (1..=127).contains(&velocity) {
        Ok(())
    } else {
        Err("Forge keybed velocity must be in 1..=127".into())
    }
}

fn valid_octave(octave: i8) -> Result<(), String> {
    if (KEYBED_MIN_OCTAVE..=KEYBED_MAX_OCTAVE).contains(&octave) {
        Ok(())
    } else {
        Err(format!(
            "Forge keybed octave must be in {KEYBED_MIN_OCTAVE}..={KEYBED_MAX_OCTAVE}"
        ))
    }
}

fn base_key(octave: i8) -> i16 {
    (i16::from(octave) + 1) * 12
}

/// Editor-local keybed state. Reopening or losing host visibility must use
/// [`Keybed::blur`] or [`Keybed::close`] so every exact token receives one
/// matching release before host state disappears.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Keybed {
    octave: i8,
    velocity: u8,
    pedal: bool,
    next_token: u64,
    holds: BTreeMap<KeybedHoldToken, HeldKeybedNote>,
}

impl Default for Keybed {
    fn default() -> Self {
        Self {
            octave: KEYBED_DEFAULT_OCTAVE,
            velocity: AUDITION_DEFAULT_VELOCITY,
            pedal: false,
            next_token: 1,
            holds: BTreeMap::new(),
        }
    }
}

impl Keybed {
    pub fn octave(&self) -> i8 {
        self.octave
    }

    pub fn velocity(&self) -> u8 {
        self.velocity
    }

    pub fn pedal(&self) -> bool {
        self.pedal
    }

    /// Set the editor-local sustain pedal. Releasing the pedal retires every
    /// sustained token in deterministic token order while actively held notes
    /// remain open. The pedal itself is not a patch/document edit.
    pub fn set_pedal(&mut self, on: bool) -> Vec<KeybedIntent> {
        if self.pedal == on {
            return Vec::new();
        }
        self.pedal = on;
        if on {
            return Vec::new();
        }
        let tokens: Vec<_> = self
            .holds
            .values()
            .filter(|held| held.state == KeybedHoldState::Sustained)
            .map(|held| held.token)
            .collect();
        tokens
            .into_iter()
            .filter_map(|token| {
                self.holds
                    .remove(&token)
                    .map(|_| KeybedIntent::NoteOff { token })
            })
            .collect()
    }

    pub fn holds(&self) -> impl Iterator<Item = &HeldKeybedNote> {
        self.holds.values()
    }

    pub fn held_count(&self) -> usize {
        self.holds.len()
    }

    pub fn active_held_count(&self) -> usize {
        self.holds
            .values()
            .filter(|held| held.state == KeybedHoldState::Held)
            .count()
    }

    pub fn sustained_count(&self) -> usize {
        self.holds
            .values()
            .filter(|held| held.state == KeybedHoldState::Sustained)
            .count()
    }

    pub fn is_held(&self, token: KeybedHoldToken) -> bool {
        self.holds.contains_key(&token)
    }

    pub fn held_for_owner(&self, owner: KeybedOwner) -> Option<&HeldKeybedNote> {
        self.holds.values().find(|held| held.owner == owner)
    }

    pub fn active_held_for_owner(&self, owner: KeybedOwner) -> Option<&HeldKeybedNote> {
        self.holds
            .values()
            .find(|held| held.owner == owner && held.state == KeybedHoldState::Held)
    }

    pub fn select_octave(&mut self, octave: i8) -> Result<(), String> {
        valid_octave(octave)?;
        self.octave = octave;
        Ok(())
    }

    pub fn octave_up(&mut self) -> bool {
        if self.octave == KEYBED_MAX_OCTAVE {
            false
        } else {
            self.octave += 1;
            true
        }
    }

    pub fn octave_down(&mut self) -> bool {
        if self.octave == KEYBED_MIN_OCTAVE {
            false
        } else {
            self.octave -= 1;
            true
        }
    }

    pub fn select_velocity(&mut self, velocity: u8) -> Result<(), String> {
        valid_velocity(velocity)?;
        self.velocity = velocity;
        Ok(())
    }

    /// Step velocity by whole MIDI velocity units, clamping at the valid edge.
    pub fn step_velocity(&mut self, delta: i16) -> bool {
        let next = (i16::from(self.velocity) + delta).clamp(1, 127) as u8;
        let changed = next != self.velocity;
        self.velocity = next;
        changed
    }

    pub fn physical_note(&self, key: KeybedPhysicalKey) -> Result<u8, String> {
        let semitone = base_key(self.octave) + key.semitone_offset();
        if (0..=127).contains(&semitone) {
            Ok(semitone as u8)
        } else {
            Err(format!(
                "Forge physical key {} is outside the MIDI key range at octave {}",
                key.label(),
                self.octave
            ))
        }
    }

    fn next_available_token(&mut self) -> KeybedHoldToken {
        let mut token = KeybedHoldToken(self.next_token);
        while token.0 == 0 || self.holds.contains_key(&token) {
            self.next_token = self.next_token.wrapping_add(1);
            token = KeybedHoldToken(self.next_token);
        }
        self.next_token = self.next_token.wrapping_add(1);
        if self.next_token == 0 {
            self.next_token = 1;
        }
        token
    }

    /// Open or move one owner-specific hold. A repeated press from the same
    /// active owner at the same pitch is a no-op. A press at another pitch
    /// releases that owner's exact old token before opening the new one,
    /// modelling a dragged finger/mouse without letting two active notes share
    /// one owner. With the pedal down that release becomes a sustained voice;
    /// otherwise it emits an immediate note-off. Distinct owners can overlap
    /// the same pitch independently, and sustained voices never block a fresh
    /// retrigger from their original owner.
    pub fn press(&mut self, owner: KeybedOwner, key: u8) -> Result<Vec<KeybedIntent>, String> {
        valid_key(key)?;
        let existing = self
            .holds
            .values()
            .find(|held| held.owner == owner && held.state == KeybedHoldState::Held)
            .map(|held| (held.token, held.key));
        if let Some((_, old_key)) = existing
            && old_key == key
        {
            return Ok(Vec::new());
        }
        let mut intents = Vec::new();
        if let Some((old_token, _)) = existing {
            if self.pedal {
                if let Some(held) = self.holds.get_mut(&old_token) {
                    held.state = KeybedHoldState::Sustained;
                }
            } else {
                self.holds.remove(&old_token);
                intents.push(KeybedIntent::NoteOff { token: old_token });
            }
        }
        let token = self.next_available_token();
        let velocity = self.velocity;
        self.holds.insert(
            token,
            HeldKeybedNote {
                token,
                owner,
                key,
                velocity,
                state: KeybedHoldState::Held,
            },
        );
        intents.push(KeybedIntent::NoteOn {
            token,
            owner,
            key,
            velocity,
        });
        Ok(intents)
    }

    pub fn press_physical(&mut self, key: KeybedPhysicalKey) -> Result<Vec<KeybedIntent>, String> {
        let note = self.physical_note(key)?;
        self.press(KeybedOwner::Physical(key), note)
    }

    /// Primary-filtered pointer down. Non-primary buttons are deliberately
    /// ignored before any ownership or voice intent is created.
    pub fn pointer_down(
        &mut self,
        pointer: u64,
        key: u8,
        button: KeybedPointerButton,
    ) -> Result<Vec<KeybedIntent>, String> {
        if button != KeybedPointerButton::Primary {
            return Ok(Vec::new());
        }
        self.press(KeybedOwner::Pointer(pointer), key)
    }

    /// Move an existing primary pointer owner across the keybed. Unknown
    /// owners are a no-op so hosts can forward global mouse movement without
    /// inventing a hold.
    pub fn pointer_move(&mut self, pointer: u64, key: u8) -> Result<Vec<KeybedIntent>, String> {
        valid_key(key)?;
        if self
            .active_held_for_owner(KeybedOwner::Pointer(pointer))
            .is_none()
        {
            return Ok(Vec::new());
        }
        self.press(KeybedOwner::Pointer(pointer), key)
    }

    /// Release one active exact owner. Unknown, already-released or already
    /// sustained owners are a no-op so blur/race cleanup cannot duplicate
    /// note-offs. With the pedal down a normal release transfers the voice to
    /// sustained state without emitting note-off; pedal-up emits it later.
    pub fn release_owner(&mut self, owner: KeybedOwner) -> Vec<KeybedIntent> {
        let token = self
            .holds
            .values()
            .find(|held| held.owner == owner && held.state == KeybedHoldState::Held)
            .map(|held| held.token);
        let Some(token) = token else {
            return Vec::new();
        };
        if self.pedal {
            if let Some(held) = self.holds.get_mut(&token) {
                held.state = KeybedHoldState::Sustained;
            }
            Vec::new()
        } else if self.holds.remove(&token).is_some() {
            vec![KeybedIntent::NoteOff { token }]
        } else {
            Vec::new()
        }
    }

    /// Abnormal input-route cancellation is not a musical key release: bypass
    /// sustain and retire only the active owner token exactly once. Sustained
    /// voices are intentional pedal state and remain visible until pedal
    /// release, blur or close.
    pub fn cancel_owner(&mut self, owner: KeybedOwner) -> Vec<KeybedIntent> {
        let token = self
            .holds
            .values()
            .find(|held| held.owner == owner && held.state == KeybedHoldState::Held)
            .map(|held| held.token);
        token
            .into_iter()
            .filter_map(|token| {
                self.holds
                    .remove(&token)
                    .map(|_| KeybedIntent::NoteOff { token })
            })
            .collect()
    }

    pub fn release_physical(&mut self, key: KeybedPhysicalKey) -> Vec<KeybedIntent> {
        self.release_owner(KeybedOwner::Physical(key))
    }

    pub fn pointer_up(&mut self, pointer: u64, button: KeybedPointerButton) -> Vec<KeybedIntent> {
        if button != KeybedPointerButton::Primary {
            return Vec::new();
        }
        self.release_owner(KeybedOwner::Pointer(pointer))
    }

    /// Cancellation, focus loss or route loss cannot identify a button. The
    /// exact owner token must still be retired once.
    pub fn pointer_cancel(&mut self, pointer: u64) -> Vec<KeybedIntent> {
        self.cancel_owner(KeybedOwner::Pointer(pointer))
    }

    pub fn release_all(&mut self) -> Vec<KeybedIntent> {
        let tokens: Vec<_> = self.holds.keys().copied().collect();
        tokens
            .into_iter()
            .filter_map(|token| {
                self.holds
                    .remove(&token)
                    .map(|_| KeybedIntent::NoteOff { token })
            })
            .collect()
    }

    pub fn blur(&mut self) -> Vec<KeybedIntent> {
        self.pedal = false;
        self.release_all()
    }

    pub fn close(&mut self) -> Vec<KeybedIntent> {
        self.pedal = false;
        self.release_all()
    }
}

pub fn keybed_intent_summary(intent: &KeybedIntent) -> String {
    match *intent {
        KeybedIntent::NoteOn {
            token,
            owner,
            key,
            velocity,
        } => format!(
            "note on {} velocity {} token {} owner {}",
            audition_note_name(key),
            velocity,
            token.0,
            keybed_owner_summary(owner)
        ),
        KeybedIntent::NoteOff { token } => format!("note off token {}", token.0),
    }
}

pub fn keybed_owner_summary(owner: KeybedOwner) -> String {
    match owner {
        KeybedOwner::Pointer(id) => format!("pointer {id}"),
        KeybedOwner::Physical(key) => format!("physical {}", key.label()),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum KeybedControlKind {
    Octave,
    Velocity,
    Pedal,
}

const CONTROL_ORDER: [KeybedControlKind; 3] = [
    KeybedControlKind::Octave,
    KeybedControlKind::Velocity,
    KeybedControlKind::Pedal,
];

fn control_size(kind: KeybedControlKind, compact: bool) -> (f32, f32) {
    match (kind, compact) {
        (KeybedControlKind::Octave, true) => (104., 36.),
        (KeybedControlKind::Octave, false) => (120., 40.),
        (KeybedControlKind::Velocity, true) => (126., 36.),
        (KeybedControlKind::Velocity, false) => (148., 40.),
        (KeybedControlKind::Pedal, true) => (82., 36.),
        (KeybedControlKind::Pedal, false) => (104., 40.),
    }
}

fn control_height(compact: bool) -> f32 {
    if compact { 36. } else { 40. }
}

fn keyboard_height(compact: bool) -> f32 {
    if compact { 98. } else { 116. }
}

fn visible_octaves(compact: bool) -> usize {
    if compact { 1 } else { 2 }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct KeybedControlFrame {
    pub kind: KeybedControlKind,
    pub bounds: LogicalRect,
    pub focus_order: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct KeybedKeyFrame {
    pub key: u8,
    pub black: bool,
    pub bounds: LogicalRect,
}

/// Deterministic keybed geometry. Black keys are later/topmost hit targets;
/// hit tests intentionally check them before white keys. Keys outside the MIDI
/// range at extreme octave shifts are absent rather than inert-looking targets.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct KeybedFrame {
    pub width: f32,
    pub height: f32,
    pub required_height: f32,
    pub compact: bool,
    pub controls: Vec<KeybedControlFrame>,
    pub keyboard_bounds: LogicalRect,
    pub white_keys: Vec<KeybedKeyFrame>,
    pub black_keys: Vec<KeybedKeyFrame>,
    pub status_bounds: LogicalRect,
}

fn layout_keys(
    width: f32,
    keyboard_y: f32,
    height: f32,
    octave: i8,
    compact: bool,
) -> (Vec<KeybedKeyFrame>, Vec<KeybedKeyFrame>) {
    const WHITE_OFFSETS: [i16; 7] = [0, 2, 4, 5, 7, 9, 11];
    const BLACK_AFTER_WHITE: [(usize, i16); 5] = [(0, 1), (1, 3), (3, 6), (4, 8), (5, 10)];
    let octaves = visible_octaves(compact);
    let white_count = octaves * 7 + 1;
    let white_width = width / white_count as f32;
    let black_width = white_width * 0.62;
    let black_height = height * 0.62;
    let base = base_key(octave);
    let mut white = Vec::new();
    for index in 0..white_count {
        let octave_index = index / 7;
        let white_index = index % 7;
        let semitone = base + octave_index as i16 * 12 + WHITE_OFFSETS[white_index];
        if (0..=127).contains(&semitone) {
            white.push(KeybedKeyFrame {
                key: semitone as u8,
                black: false,
                bounds: LogicalRect::new(
                    index as f32 * white_width,
                    keyboard_y,
                    white_width,
                    height,
                ),
            });
        }
    }
    let mut black = Vec::new();
    for octave_index in 0..octaves {
        for (white_index, offset) in BLACK_AFTER_WHITE {
            let semitone = base + octave_index as i16 * 12 + offset;
            if (0..=127).contains(&semitone) {
                let center = (octave_index * 7 + white_index + 1) as f32 * white_width;
                black.push(KeybedKeyFrame {
                    key: semitone as u8,
                    black: true,
                    bounds: LogicalRect::new(
                        center - black_width * 0.5,
                        keyboard_y,
                        black_width,
                        black_height,
                    ),
                });
            }
        }
    }
    (white, black)
}

fn frame_layout(
    width: f32,
    compact: bool,
    octave: i8,
) -> (
    f32,
    Vec<KeybedControlFrame>,
    LogicalRect,
    Vec<KeybedKeyFrame>,
    Vec<KeybedKeyFrame>,
    LogicalRect,
) {
    let mut x = 0.;
    let mut control_y = 0.;
    let control_h = control_height(compact);
    let mut controls = Vec::new();
    for (index, kind) in CONTROL_ORDER.into_iter().enumerate() {
        let (control_width, _) = control_size(kind, compact);
        if x > 0. && x + control_width > width {
            x = 0.;
            control_y += control_h + KEYBED_CONTROL_SPACING;
        }
        controls.push(KeybedControlFrame {
            kind,
            bounds: LogicalRect::new(x, control_y, control_width, control_h),
            focus_order: index + 1,
        });
        x += control_width + KEYBED_CONTROL_SPACING;
    }
    let keyboard_y = control_y + control_h + KEYBED_SECTION_SPACING;
    let keyboard_h = keyboard_height(compact);
    let (white, black) = layout_keys(width, keyboard_y, keyboard_h, octave, compact);
    let status_y = keyboard_y + keyboard_h + KEYBED_SECTION_SPACING;
    let required = status_y + KEYBED_STATUS_HEIGHT;
    (
        required,
        controls,
        LogicalRect::new(0., keyboard_y, width, keyboard_h),
        white,
        black,
        LogicalRect::new(0., status_y, width, KEYBED_STATUS_HEIGHT),
    )
}

pub fn keybed_required_height(width: f32, octave: i8) -> Result<f32, String> {
    if !width.is_finite() {
        return Err("Forge keybed geometry must be finite".into());
    }
    if width < KEYBED_MINIMUM_WIDTH {
        return Err(format!(
            "Forge keybed width must be at least {KEYBED_MINIMUM_WIDTH} logical points"
        ));
    }
    valid_octave(octave)?;
    Ok(frame_layout(width, width < KEYBED_COMPACT_WIDTH, octave).0)
}

pub fn keybed_frame(width: f32, height: f32, octave: i8) -> Result<KeybedFrame, String> {
    if !height.is_finite() {
        return Err("Forge keybed geometry must be finite".into());
    }
    let required_height = keybed_required_height(width, octave)?;
    if height < required_height {
        return Err(format!(
            "Forge keybed height must be at least {required_height} logical points"
        ));
    }
    let compact = width < KEYBED_COMPACT_WIDTH;
    let (_, controls, keyboard_bounds, white_keys, black_keys, status_bounds) =
        frame_layout(width, compact, octave);
    Ok(KeybedFrame {
        width,
        height,
        required_height,
        compact,
        controls,
        keyboard_bounds,
        white_keys,
        black_keys,
        status_bounds,
    })
}

fn overlaps(a: LogicalRect, b: LogicalRect) -> bool {
    a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
}

pub fn keybed_hit_geometry_valid(frame: &KeybedFrame) -> bool {
    frame.controls.iter().all(|control| {
        control.bounds.width > 0.
            && control.bounds.height > 0.
            && control.bounds.right() <= frame.width + 0.01
    }) && frame.white_keys.iter().all(|key| {
        key.bounds.width > 0.
            && key.bounds.height > 0.
            && key.bounds.right() <= frame.width + 0.01
            && key.bounds.bottom() <= frame.required_height + 0.01
    }) && frame.black_keys.iter().all(|key| {
        key.bounds.width > 0.
            && key.bounds.height > 0.
            && key.bounds.x >= 0.
            && key.bounds.right() <= frame.width + 0.01
    }) && frame.controls.iter().all(|control| {
        !overlaps(control.bounds, frame.keyboard_bounds)
            && !overlaps(control.bounds, frame.status_bounds)
            && frame
                .white_keys
                .iter()
                .chain(&frame.black_keys)
                .all(|key| !overlaps(control.bounds, key.bounds))
    }) && !frame.white_keys.iter().enumerate().any(|(index, key)| {
        frame.white_keys[index + 1..]
            .iter()
            .any(|other| overlaps(key.bounds, other.bounds))
    }) && !frame.black_keys.iter().enumerate().any(|(index, key)| {
        frame.black_keys[index + 1..]
            .iter()
            .any(|other| overlaps(key.bounds, other.bounds))
    })
}

pub fn keybed_focus_order_valid(frame: &KeybedFrame) -> bool {
    frame.controls.len() == CONTROL_ORDER.len()
        && frame.controls.iter().enumerate().all(|(index, control)| {
            control.kind == CONTROL_ORDER[index] && control.focus_order == index + 1
        })
}

/// Hit-test one logical point. Black keys win over overlapping white-key
/// geometry. Returned frames are copied so callers cannot depend on vector
/// ordering or mutate the canonical frame.
pub fn keybed_hit_key(frame: &KeybedFrame, point: LogicalPoint) -> Option<KeybedKeyFrame> {
    frame
        .black_keys
        .iter()
        .copied()
        .find(|key| key.bounds.contains(point))
        .or_else(|| {
            frame
                .white_keys
                .iter()
                .copied()
                .find(|key| key.bounds.contains(point))
        })
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct KeybedControlView {
    pub kind: KeybedControlKind,
    pub label: String,
    pub value_text: String,
    pub enabled: bool,
    pub active: bool,
    pub accessibility_label: String,
    pub accessibility_value: String,
    pub accessibility_help: String,
    pub bounds: LogicalRect,
    pub focus_order: usize,
}

/// Coarse non-color presentation state for one key. `Physical` means at
/// least one owner is actively holding the key; `Latched` means at least one
/// released owner remains sustained by the pedal. `Released` is the inactive
/// key state. Hosts may choose pixels, but must preserve these distinct state
/// encodings rather than relying on fill color alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum KeybedKeyVisualState {
    Released,
    Physical,
    Latched,
    PhysicalAndLatched,
}

/// Non-color marker geometry painted by hosts inside a key. A physical press
/// uses a top press chevron; a latched sustain uses a bottom latch bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum KeybedKeyMarker {
    PhysicalPress,
    Latch,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct KeybedKeyMarkerFrame {
    pub kind: KeybedKeyMarker,
    pub bounds: LogicalRect,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct KeybedKeyView {
    pub key: u8,
    pub black: bool,
    pub note_name: String,
    pub visual_state: KeybedKeyVisualState,
    pub markers: Vec<KeybedKeyMarkerFrame>,
    pub spoken_state_summary: String,
    pub held: bool,
    pub held_count: usize,
    pub active_held_count: usize,
    pub sustained: bool,
    pub sustained_count: usize,
    pub owner_summary: String,
    pub state_summary: String,
    pub accessibility_label: String,
    pub accessibility_help: String,
    pub bounds: LogicalRect,
}

/// Complete host-neutral keybed presentation state.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct KeybedView {
    pub title: String,
    pub frame: KeybedFrame,
    pub octave_control: KeybedControlView,
    pub velocity_control: KeybedControlView,
    pub pedal_control: KeybedControlView,
    pub white_keys: Vec<KeybedKeyView>,
    pub black_keys: Vec<KeybedKeyView>,
    pub held_count: usize,
    pub active_held_count: usize,
    pub sustained_count: usize,
    pub held_summary: String,
    pub status_text: String,
    pub accessibility_status: String,
}

fn frame_control(
    frame: &KeybedFrame,
    kind: KeybedControlKind,
) -> Result<&KeybedControlFrame, String> {
    frame
        .controls
        .iter()
        .find(|control| control.kind == kind)
        .ok_or_else(|| format!("missing Forge keybed frame control {kind:?}"))
}

fn control_view(
    keybed: &Keybed,
    frame: &KeybedFrame,
    kind: KeybedControlKind,
) -> Result<KeybedControlView, String> {
    let item = frame_control(frame, kind)?;
    let (label, value, help) = match kind {
        KeybedControlKind::Octave => (
            "Octave".to_owned(),
            format!("C{}", keybed.octave()),
            "Select the keybed base octave. Z/X step down/up in the reference host; octave changes affect subsequent notes only.".to_owned(),
        ),
        KeybedControlKind::Velocity => (
            "Velocity".to_owned(),
            keybed.velocity().to_string(),
            "Select the velocity used by subsequent keybed notes in the range 1 to 127. C/V step down/up in the reference host.".to_owned(),
        ),
        KeybedControlKind::Pedal => (
            "Pedal".to_owned(),
            if keybed.pedal() { "Down" } else { "Up" }.to_owned(),
            "Hold or toggle the editor-local sustain pedal. Normal key releases become sustained voices while down; pedal-up releases sustained voices while actively held notes remain. In the reference host, Space is momentary pedal when it is not activating a focused control or editing text.".to_owned(),
        ),
    };
    let active = kind == KeybedControlKind::Pedal && keybed.pedal();
    Ok(KeybedControlView {
        kind,
        label: label.clone(),
        value_text: value.clone(),
        enabled: true,
        active,
        accessibility_label: format!("Keybed {}", label.to_lowercase()),
        accessibility_value: value,
        accessibility_help: help,
        bounds: item.bounds,
        focus_order: item.focus_order,
    })
}

fn marker_frames(
    frame: &KeybedKeyFrame,
    physical: bool,
    latched: bool,
) -> Vec<KeybedKeyMarkerFrame> {
    let mut markers = Vec::new();
    if physical {
        let width = (frame.bounds.width - 8.).clamp(6., 12.);
        markers.push(KeybedKeyMarkerFrame {
            kind: KeybedKeyMarker::PhysicalPress,
            bounds: LogicalRect::new(
                frame.bounds.x + (frame.bounds.width - width) * 0.5,
                frame.bounds.y + 3.,
                width,
                5.,
            ),
        });
    }
    if latched {
        markers.push(KeybedKeyMarkerFrame {
            kind: KeybedKeyMarker::Latch,
            bounds: LogicalRect::new(
                frame.bounds.x + 3.,
                frame.bounds.bottom() - 5.,
                (frame.bounds.width - 6.).max(1.),
                2.,
            ),
        });
    }
    markers
}

fn key_view(keybed: &Keybed, frame: KeybedKeyFrame) -> KeybedKeyView {
    let held: Vec<_> = keybed
        .holds()
        .filter(|held| held.key == frame.key)
        .collect();
    let active: Vec<_> = held
        .iter()
        .copied()
        .filter(|held| held.state == KeybedHoldState::Held)
        .collect();
    let sustained: Vec<_> = held
        .iter()
        .copied()
        .filter(|held| held.state == KeybedHoldState::Sustained)
        .collect();
    let note = audition_note_name(frame.key);
    let owners = |items: &[&HeldKeybedNote]| {
        items
            .iter()
            .map(|held| keybed_owner_summary(held.owner))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let owner_summary = owners(&held);
    let active_summary = owners(&active);
    let sustained_summary = owners(&sustained);
    let state_summary = match (active.is_empty(), sustained.is_empty()) {
        (true, true) => String::new(),
        (false, true) => format!("held by {active_summary}"),
        (true, false) => format!("sustained by {sustained_summary}"),
        (false, false) => format!("held by {active_summary}; sustained by {sustained_summary}"),
    };
    let visual_state = match (active.is_empty(), sustained.is_empty()) {
        (true, true) => KeybedKeyVisualState::Released,
        (false, true) => KeybedKeyVisualState::Physical,
        (true, false) => KeybedKeyVisualState::Latched,
        (false, false) => KeybedKeyVisualState::PhysicalAndLatched,
    };
    let spoken_state_summary = match visual_state {
        KeybedKeyVisualState::Released => "released".to_owned(),
        KeybedKeyVisualState::Physical => format!("physically held by {active_summary}"),
        KeybedKeyVisualState::Latched => format!("latched by {sustained_summary}"),
        KeybedKeyVisualState::PhysicalAndLatched => {
            format!("physically held by {active_summary}; latched by {sustained_summary}")
        }
    };
    let color = if frame.black { "Black" } else { "White" };
    let accessibility_label = format!("{color} key {note} {spoken_state_summary}");
    let accessibility_help = if visual_state == KeybedKeyVisualState::Released {
        format!(
            "{note} is released. Hold it at the selected keybed velocity. Pointer input uses only the primary button; blur, close or cancellation releases the exact token."
        )
    } else {
        format!(
            "{note} is {spoken_state_summary}. The exact primary-owner release retires an actively held token; sustained keys retire on pedal-up. Blur or close retires every token exactly once."
        )
    };
    KeybedKeyView {
        key: frame.key,
        black: frame.black,
        note_name: note.clone(),
        visual_state,
        markers: marker_frames(&frame, !active.is_empty(), !sustained.is_empty()),
        spoken_state_summary,
        held: !held.is_empty(),
        held_count: held.len(),
        active_held_count: active.len(),
        sustained: !sustained.is_empty(),
        sustained_count: sustained.len(),
        owner_summary,
        state_summary,
        accessibility_label,
        accessibility_help,
        bounds: frame.bounds,
    }
}

pub fn keybed_view(keybed: &Keybed, width: f32, height: f32) -> Result<KeybedView, String> {
    let frame = keybed_frame(width, height, keybed.octave())?;
    let white_keys = frame
        .white_keys
        .iter()
        .copied()
        .map(|key| key_view(keybed, key))
        .collect();
    let black_keys = frame
        .black_keys
        .iter()
        .copied()
        .map(|key| key_view(keybed, key))
        .collect();
    let held: Vec<_> = keybed.holds().collect();
    let held_summary = if held.is_empty() {
        "No held keybed notes".into()
    } else {
        held.iter()
            .map(|note| {
                format!(
                    "{} velocity {} token {} {} {}",
                    audition_note_name(note.key),
                    note.velocity,
                    note.token.0,
                    match note.state {
                        KeybedHoldState::Held => "held",
                        KeybedHoldState::Sustained => "sustained",
                    },
                    keybed_owner_summary(note.owner)
                )
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    let active_count = keybed.active_held_count();
    let sustained_count = keybed.sustained_count();
    let status_text = if held.is_empty() {
        format!(
            "Ready{} · C{} · velocity {}",
            if keybed.pedal() { " · pedal down" } else { "" },
            keybed.octave(),
            keybed.velocity()
        )
    } else {
        let mut counts = Vec::new();
        if active_count > 0 {
            counts.push(format!("{active_count} held"));
        }
        if sustained_count > 0 {
            counts.push(format!("{sustained_count} sustained"));
        }
        format!("{} · {}", counts.join(", "), held_summary)
    };
    Ok(KeybedView {
        title: "KEYBED".into(),
        octave_control: control_view(keybed, &frame, KeybedControlKind::Octave)?,
        velocity_control: control_view(keybed, &frame, KeybedControlKind::Velocity)?,
        pedal_control: control_view(keybed, &frame, KeybedControlKind::Pedal)?,
        white_keys,
        black_keys,
        held_count: held.len(),
        active_held_count: active_count,
        sustained_count,
        held_summary,
        accessibility_status: format!(
            "Forge keybed. {status_text}. Physical piano keys use A W S E D F T G Y H U J K O L P and semicolon; Z and X change octave, C and V change velocity. Space is momentary sustain pedal when it is not activating a focused control or editing text."
        ),
        status_text,
        frame,
    })
}

/// One held note in the span presentation, with its exact semitone distance
/// from the reference (lowest) note.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct KeybedSpanNote {
    pub key: u8,
    pub name: String,
    /// Exact semitone distance above the reference note; zero for the
    /// reference itself. Integer-exact — keys are whole semitones.
    pub semitones_above_reference: i16,
}

/// Host-neutral span presentation for a held chord. Hosts supply the
/// currently held MIDI keys (runtime performance state, never patch data);
/// the reference note is the lowest held key, matching how musicians read
/// chord voicings. Distances are exact whole semitones — no approximation is
/// possible because keys are discrete. Unison duplicates collapse: the span
/// is over distinct pitches. Empty and single-note states are honest.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct KeybedSpanView {
    pub empty: bool,
    pub single: bool,
    pub reference_key: Option<u8>,
    pub reference_name: Option<String>,
    /// Exact span in semitones from lowest to highest distinct key.
    pub span_semitones: i16,
    pub notes: Vec<KeybedSpanNote>,
    pub text: String,
    pub accessibility_text: String,
}

/// Read-only span presentation for host-supplied held keys.
pub fn keybed_span_view(held_keys: &[u8]) -> KeybedSpanView {
    let mut distinct: Vec<u8> = held_keys.to_vec();
    distinct.sort_unstable();
    distinct.dedup();
    if distinct.is_empty() {
        return KeybedSpanView {
            empty: true,
            single: false,
            reference_key: None,
            reference_name: None,
            span_semitones: 0,
            notes: Vec::new(),
            text: "span · no held notes".into(),
            accessibility_text: "No held notes: the chord span is empty.".into(),
        };
    }
    let reference = distinct[0];
    let reference_name = super::touch::audition_note_name(reference);
    let highest = distinct[distinct.len() - 1];
    let span = i16::from(highest) - i16::from(reference);
    let notes: Vec<KeybedSpanNote> = distinct
        .iter()
        .map(|&key| KeybedSpanNote {
            key,
            name: super::touch::audition_note_name(key),
            semitones_above_reference: i16::from(key) - i16::from(reference),
        })
        .collect();
    let single = distinct.len() == 1;
    let text = if single {
        format!("span · {reference_name} · single note")
    } else {
        format!(
            "span · {} notes · {span} semitones · {reference_name} → {}",
            distinct.len(),
            super::touch::audition_note_name(highest)
        )
    };
    let accessibility_text = if single {
        format!("One held note: {reference_name}, no span.")
    } else {
        let detail = notes
            .iter()
            .map(|note| {
                if note.semitones_above_reference == 0 {
                    format!("{} (reference)", note.name)
                } else {
                    format!(
                        "{} +{} semitones",
                        note.name, note.semitones_above_reference
                    )
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "{} held notes spanning {span} semitones from {reference_name}: {detail}.",
            distinct.len()
        )
    };
    KeybedSpanView {
        empty: false,
        single,
        reference_key: Some(reference),
        reference_name: Some(reference_name),
        span_semitones: span,
        notes,
        text,
        accessibility_text,
    }
}
