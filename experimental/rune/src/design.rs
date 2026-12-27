//! Studio roles in logical points and linear-light Rune colours.

use rune::{Color, Curve, Easing, El, HelpKey, HelpLook, Shadow, TextStyle, tok::radius};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU8, Ordering};

pub const TITLE: TextStyle = TextStyle::new(22.0, 650.0).lh(28.0);
pub const SECTION: TextStyle = TextStyle::new(16.0, 600.0).lh(20.0);
pub const LABEL: TextStyle = TextStyle::new(13.0, 550.0).lh(16.0);
pub const CAPTION: TextStyle = TextStyle::new(12.0, 450.0).lh(16.0);
pub const NUMBER: TextStyle = TextStyle::new(13.0, 550.0).mono().lh(16.0);
pub const CONTROL_H: f32 = 32.0;
pub const HAIRLINE: f32 = 1.0;

/// Visual emphasis only. The host still owns the role, selection semantics,
/// keyboard stops and shortcuts of each command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandStyle {
    Secondary,
    Tertiary,
    Tab,
}

impl CommandStyle {
    /// Keep a common baseline across a toolbar. Fixed-width digits keep pad
    /// numbers and grid divisions aligned, including when selection changes.
    pub fn font(self, label: &str, scale: f32, emphasized: bool) -> TextStyle {
        let weight = match (self, emphasized) {
            (_, true) => 650.,
            (Self::Secondary, false) => 550.,
            (Self::Tertiary, false) => 480.,
            (Self::Tab, false) => 520.,
        };
        let font = TextStyle::new(12. * scale, weight).lh(16. * scale);
        if command_number(label) {
            font.mono()
        } else if label.chars().count() == 1 {
            TextStyle::new(14. * scale, 650.).lh(18. * scale)
        } else {
            font
        }
    }
}

fn command_number(label: &str) -> bool {
    let digits = match label.strip_prefix("1/") {
        Some(step) => step.strip_suffix('T').unwrap_or(step),
        None => label,
    };
    (1..=3).contains(&digits.len()) && digits.bytes().all(|c| c.is_ascii_digit())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Direction {
    #[default]
    Precision,
    Instrument,
    Technical,
}

/// Curated accent hues, chosen to keep at least WCAG AA contrast on every
/// Direction's dark surfaces. `None` means the Direction's own accent, which
/// preserves the original per-style color authorship.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[repr(u8)]
pub enum Accent {
    Aqua,
    Violet,
    Peach,
    Sky,
    Rose,
    Lime,
}

impl Accent {
    /// The selectable swatches, in menu order. There is deliberately no
    /// "default" swatch here: defaulting is represented by `Option::None`.
    pub const ALL: [Self; 6] = [
        Self::Aqua,
        Self::Violet,
        Self::Peach,
        Self::Sky,
        Self::Rose,
        Self::Lime,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Aqua => "Aqua",
            Self::Violet => "Violet",
            Self::Peach => "Peach",
            Self::Sky => "Sky",
            Self::Rose => "Rose",
            Self::Lime => "Lime",
        }
    }

    pub const fn rgb(self) -> u32 {
        match self {
            Self::Aqua => 0x76e1da,
            Self::Violet => 0xc3abff,
            Self::Peach => 0xffbd8a,
            Self::Sky => 0x9ed4ff,
            Self::Rose => 0xff91bd,
            Self::Lime => 0xc2e39c,
        }
    }

    pub fn color(self) -> Color {
        Color::srgb(self.rgb())
    }
}

// Accent choice is process-wide chrome state rather than document state. An
// atomic index keeps token construction allocation-free and safe to call from
// every window's view pass; the value itself is tiny and immutable once read.
static ACCENT_OVERRIDE: AtomicU8 = AtomicU8::new(0);

/// Select the process-wide accent override. `None` restores each Direction's
/// authored accent. Apply this once at startup from persisted preferences and
/// again whenever the preference changes; all `Direction::tokens()` calls,
/// including those made independently by floating/shared windows, observe it
/// on their next frame.
pub fn set_accent_override(accent: Option<Accent>) {
    let value = accent.map_or(0, |accent| {
        Accent::ALL.iter().position(|a| *a == accent).unwrap_or(0) as u8 + 1
    });
    ACCENT_OVERRIDE.store(value, Ordering::Relaxed);
}

/// The current process-wide accent override.
pub fn accent_override() -> Option<Accent> {
    match ACCENT_OVERRIDE.load(Ordering::Relaxed) {
        0 => None,
        value => Accent::ALL.get(usize::from(value - 1)).copied(),
    }
}

#[derive(Clone, Copy)]
pub struct Tokens {
    pub background: Color,
    pub panel: Color,
    pub raised: Color,
    pub stroke: Color,
    pub text: Color,
    pub secondary: Color,
    pub accent: Color,
    pub tracks: [Color; 3],
    pub ok: Color,
    pub warning: Color,
    pub danger: Color,
    pub panel_radius: f32,
    pub control_radius: f32,
    pub inset: f32,
}

impl Direction {
    pub const ALL: [Self; 3] = [Self::Precision, Self::Instrument, Self::Technical];

    pub fn name(self) -> &'static str {
        match self {
            Self::Precision => "Precision Studio",
            Self::Instrument => "Modern Instrument",
            Self::Technical => "Technical Minimal",
        }
    }

    pub fn tokens(self) -> Tokens {
        self.tokens_with_accent(accent_override())
    }

    /// Token construction with an explicit accent override. Kept separate
    /// from [`Self::tokens`] so tests can verify the application rule without
    /// mutating process-wide state.
    fn tokens_with_accent(self, override_accent: Option<Accent>) -> Tokens {
        let (surface, accent, tracks, panel_radius, control_radius, inset) = match self {
            Self::Precision => (
                // Keep the timeline and transport recessed. The same panel
                // colour backs the toolbar, lane headers and editor surround.
                [0x070e13, 0x15242e, 0x20333e, 0x394957],
                0x76e1da,
                [0x76e1da, 0xc3abff, 0xff99b6],
                radius::MD,
                radius::SM,
                16.0,
            ),
            Self::Instrument => (
                [0x140f19, 0x201927, 0x302539, 0x514058],
                0xffbd8a,
                [0xffbd8a, 0xff91bd, 0xafa7ff],
                16.0,
                radius::LG,
                20.0,
            ),
            Self::Technical => (
                [0x0c1012, 0x12171a, 0x1e2528, 0x414d51],
                0x9ed4ff,
                [0x9ed4ff, 0xc2e39c, 0xffcf91],
                2.0,
                2.0,
                12.0,
            ),
        };
        let [background, panel, raised, stroke] = surface.map(Color::srgb);
        Tokens {
            background,
            panel,
            raised,
            stroke,
            text: Color::srgb(0xf1f7fb),
            secondary: Color::srgb(0xb4c5d2),
            accent: override_accent.map_or_else(|| Color::srgb(accent), Accent::color),
            tracks: tracks.map(Color::srgb),
            ok: Color::srgb(0x3ddc97),
            warning: Color::srgb(0xffb547),
            danger: Color::srgb(0xff647e),
            panel_radius,
            control_radius,
            inset,
        }
    }
}

impl Tokens {
    fn keycap_fill(self) -> Color {
        self.raised.mix(self.accent, 0.06)
    }

    /// Studio tooltip presentation: a compact floating card themed from the
    /// active tokens. Rune's help machinery supplies the robust state machine
    /// (600 ms rest, pointer/press/wheel/key dismissal, skip-delay while moving
    /// across a toolbar, window-edge flipping/clamping and accessibility
    /// exposure); the app only configures its look once per view pass with
    /// `cx.help_look(direction.tokens().help_look())`.
    pub fn help_look(self) -> HelpLook {
        HelpLook::system(true)
            .fill(self.raised)
            .ink(self.text)
            .ring(1.0, self.stroke)
            .radius((self.control_radius * 0.75).max(4.0))
            .padding(8.0, 5.0)
            .font(CAPTION)
            .max_width(Some(320.0))
            .gap(7.0)
            .margin(8.0)
            .delay(0.6)
            .skip_delay(0.35)
            .fade(0.08, 0.05, 0.98)
            .keycaps(self.keycap_fill(), self.accent, CAPTION, false)
            .shadows([Shadow {
                x: 0.0,
                y: 5.0,
                blur: 18.0,
                spread: 0.0,
                color: self.background.alpha(0.48),
                inset: false,
            }])
    }

    /// Keep the inside edge for hover and the outside ring for keyboard focus.
    pub fn interactive(self, element: El) -> El {
        self.pointer_feedback(element.focusable(true))
    }

    /// The same pointer treatment as [`Tokens::interactive`] for an item whose
    /// keyboard focus is owned by a composite ancestor.
    pub fn interactive_roving(self, element: El) -> El {
        self.pointer_feedback(element.focusable(false))
    }

    fn pointer_feedback(self, element: El) -> El {
        element
            .focus_ring(2.0, 1.0, self.text)
            .hover_border(self.secondary)
            .press_border(self.accent)
            .press_scale(0.985)
            .hover_motion(
                Curve::tween(0.12, Easing::EASE_OUT),
                Curve::tween(0.16, Easing::EASE_OUT),
            )
            .press_motion(
                Curve::tween(0.06, Easing::EASE_OUT),
                Curve::tween(0.12, Easing::EASE_OUT),
            )
    }
}

/// Attach a concise functional tooltip to a control.
///
/// Usage for other Studio surfaces:
///
/// ```ignore
/// use rizzdaw_rune::design::{tooltip, tooltip_keys};
///
/// let plain = tooltip(button, "Detach this panel");
/// let with_shortcut = tooltip_keys(button, "Open the command palette", ["Ctrl", "K"]);
/// ```
///
/// The tooltip appears after the pointer has rested for 600 ms, anchors to
/// the control, flips/clamps inside the window, and dismisses when the
/// pointer leaves or on press, scroll or keyboard input. Tooltips take no
/// input themselves. Keep text short and action-oriented; use
/// [`tooltip_keys`] when a real shortcut exists instead of spelling it into
/// the label.
pub fn tooltip(element: El, text: impl Into<String>) -> El {
    element.help(text)
}

/// [`tooltip`] with keycap glyphs for an existing shortcut. Pass keys in
/// pressing order (`["Ctrl", "Shift", "S"]`); do not invent a shortcut label
/// for an action that has no working key binding.
pub fn tooltip_keys<K: Into<HelpKey>>(
    element: El,
    text: impl Into<String>,
    keys: impl IntoIterator<Item = K>,
) -> El {
    element.help(text).help_keys(keys)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_numbers_only_cover_short_values_and_grid_divisions() {
        for label in ["1", "06", "127", "1/4", "1/16T"] {
            assert!(command_number(label), "{label}");
        }
        for label in [
            "",
            "M",
            "1/",
            "1/T",
            "4 × 4 kit",
            "Ctrl+K",
            "2026",
            "1/8 notes",
        ] {
            assert!(!command_number(label), "{label}");
        }
    }

    #[test]
    fn precision_separates_canvas_panel_and_raised_controls() {
        let t = Direction::Precision.tokens_with_accent(None);
        for (front, back) in [(t.panel, t.background), (t.raised, t.panel)] {
            let ratio = (front.luminance() + 0.05) / (back.luminance() + 0.05);
            assert!(
                ratio >= 1.18,
                "{} over {}: {ratio}",
                front.hex(),
                back.hex()
            );
        }
    }

    #[test]
    fn readable_text_on_studio_surfaces_and_inverted_pads() {
        for direction in Direction::ALL {
            let t = direction.tokens();
            for paper in [t.background, t.panel, t.raised] {
                for ink in [t.text, t.secondary, t.accent, t.ok, t.warning, t.danger]
                    .into_iter()
                    .chain(t.tracks)
                {
                    let ratio = (ink.luminance() + 0.05) / (paper.luminance() + 0.05);
                    assert!(
                        ratio >= 4.5,
                        "{direction:?}: {} on {}: {ratio}",
                        ink.hex(),
                        paper.hex()
                    );
                }
            }
        }
    }

    #[test]
    fn every_selectable_accent_stays_readable_on_every_direction() {
        for direction in Direction::ALL {
            for accent in Accent::ALL {
                let t = direction.tokens_with_accent(Some(accent));
                assert_eq!(t.accent, accent.color());
                for paper in [t.background, t.panel, t.raised, t.keycap_fill()] {
                    let ratio = (t.accent.luminance() + 0.05) / (paper.luminance() + 0.05);
                    assert!(
                        ratio >= 4.5,
                        "{direction:?}/{accent:?}: {} on {}: {ratio}",
                        t.accent.hex(),
                        paper.hex()
                    );
                }
            }
        }
    }

    #[test]
    fn no_override_preserves_each_directions_authored_accent() {
        let expected = [0x76e1da, 0xffbd8a, 0x9ed4ff].map(Color::srgb);
        for (direction, accent) in Direction::ALL.into_iter().zip(expected) {
            assert_eq!(
                direction.tokens_with_accent(None).accent,
                accent,
                "{direction:?} keeps its authored accent without an override"
            );
        }
    }

    #[test]
    fn accent_names_and_swatches_are_stable_for_persistence_and_menus() {
        assert_eq!(Accent::ALL.len(), 6);
        assert_eq!(Accent::Aqua.name(), "Aqua");
        assert_eq!(Accent::Violet.rgb(), 0xc3abff);
        for accent in Accent::ALL {
            assert!(Accent::ALL.contains(&accent));
        }
    }
}
