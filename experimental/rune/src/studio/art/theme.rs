//! Process-local preview for Studio chrome. Set RIZZ_STUDIO_THEME to
//! studio-dark, midnight, graphite, high-contrast or light-studio before
//! launch. A valid preview overrides the saved choice without replacing it.
//! Without either, the selected Direction and accent remain untouched.

use super::Palette;
use rizzdaw_rune::design::{Accent, Tokens, accent_override};
use rune::Color;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

// Mirror the process-wide accent for shared windows, without I/O during paint.
static SAVED: AtomicU8 = AtomicU8::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Theme {
    StudioDark,
    Midnight,
    Graphite,
    HighContrast,
    LightStudio,
}

impl Theme {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        THEMES
            .iter()
            .find(|(id, _)| *id == value.trim())
            .map(|&(_, theme)| theme)
    }

    pub(crate) fn id(self) -> &'static str {
        THEMES[self as usize].0
    }

    // Keep the Direction's radii and spacing. Tracks are the signal inks:
    // waveform, MIDI notes and automation, independent of document colours.
    // Accent doubles as selection and focus, ok/warning/danger as the meter,
    // playhead and invalid-entry roles respectively.
    fn tokens(self, base: Tokens, accent: Option<Accent>) -> Tokens {
        let (surfaces, ink, signals, status) = match self {
            Self::StudioDark => (
                [0x0b0d12, 0x12151c, 0x1a1e27, 0x353e50],
                [0xe6e9ef, 0xb3bfd4, 0x76e1da],
                [0x78dbe6, 0xd0afff, 0xff99b6],
                [0x3ddc97, 0xffb547, 0xff8598],
            ),
            Self::Midnight => (
                [0x080c20, 0x101833, 0x1a2548, 0x303d61],
                [0xf0f4ff, 0xbcc5ea, 0xc3abff],
                [0x89ceff, 0xe6adff, 0xffa4cb],
                [0x66e5c3, 0xffd17f, 0xff92a6],
            ),
            Self::Graphite => (
                [0x151412, 0x1d1c1a, 0x2a2926, 0x41403c],
                [0xf8f5ed, 0xccc6b9, 0xffbd8a],
                [0xbcd9c3, 0xf4c692, 0xbecbfa],
                [0x97dfa4, 0xffd071, 0xff988a],
            ),
            Self::HighContrast => (
                [0x000000, 0x080808, 0x141414, 0x303030],
                [0xffffff, 0xe3e3e3, 0x00ffff],
                [0x7bffff, 0xffadff, 0xfff892],
                [0x68ff8c, 0xffff00, 0xffacac],
            ),
            Self::LightStudio => (
                [0xf4f7fc, 0xffffff, 0xe8eef6, 0xc2cfde],
                [0x14243a, 0x3c4e66, 0x005960],
                [0x00597d, 0x593990, 0x832c6a],
                [0x006137, 0x723e00, 0x9c1931],
            ),
        };
        let [background, panel, raised, stroke] = surfaces.map(Color::srgb);
        let [text, secondary, authored] = ink.map(Color::srgb);
        let [ok, warning, danger] = status.map(Color::srgb);
        // Swatches were designed for dark paper. Honour them only when they
        // also work on this theme's densest control surface.
        let accent = accent
            .map(Accent::color)
            .filter(|&c| contrast(c, stroke) >= if self == Self::HighContrast { 7. } else { 4.5 })
            .unwrap_or(authored);
        Tokens {
            background,
            panel,
            raised,
            stroke,
            text,
            secondary,
            accent,
            tracks: signals.map(Color::srgb),
            ok,
            warning,
            danger,
            ..base
        }
    }
}

// Rune already stores linear-light components; do not decode sRGB twice.
fn contrast(a: Color, b: Color) -> f32 {
    let (a, b) = (a.luminance(), b.luminance());
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

const THEMES: [(&str, Theme); 5] = [
    ("studio-dark", Theme::StudioDark),
    ("midnight", Theme::Midnight),
    ("graphite", Theme::Graphite),
    ("high-contrast", Theme::HighContrast),
    ("light-studio", Theme::LightStudio),
];

pub(crate) fn set_saved(theme: Option<Theme>) {
    SAVED.store(theme.map_or(0, |t| t as u8 + 1), Ordering::Relaxed);
}

pub(crate) fn environment() -> Option<Theme> {
    static CHOICE: OnceLock<Option<Theme>> = OnceLock::new();
    *CHOICE.get_or_init(|| {
        std::env::var("RIZZ_STUDIO_THEME")
            .ok()
            .and_then(|v| Theme::parse(&v))
    })
}

fn effective(preview: Option<Theme>, saved: u8) -> Option<Theme> {
    preview.or_else(|| {
        THEMES
            .get(usize::from(saved.checked_sub(1)?))
            .map(|&(_, theme)| theme)
    })
}

impl Palette {
    /// Only opt in at an owned surface boundary. Editors with their own colour
    /// systems keep the original palette, even inside a themed Compose frame.
    pub(crate) fn preview(&self) -> Self {
        self.with_theme(
            effective(environment(), SAVED.load(Ordering::Relaxed)),
            accent_override(),
        )
    }

    fn with_theme(&self, choice: Option<Theme>, accent: Option<Accent>) -> Self {
        let Some(theme) = choice else {
            return Self { ..*self };
        };
        let t = theme.tokens(self.tokens, accent);
        Self {
            bg: t.background,
            panel: t.panel,
            grid: t.stroke,
            ink: t.text,
            dim: t.secondary,
            accent: t.accent,
            tokens: t,
            theme: choice,
            ..*self
        }
    }

    pub(super) fn signal(&self, midi: bool, fallback: Color) -> Color {
        if self.theme.is_some() {
            self.tokens.tracks[usize::from(midi)]
        } else {
            fallback
        }
    }

    pub(super) fn control_hover(&self) -> Color {
        let weight = if self.theme == Some(Theme::HighContrast) {
            0.06
        } else {
            0.1
        };
        self.grid.mix(self.ink, weight)
    }

    pub(super) fn note_alpha_floor(&self) -> f32 {
        // A translucent dark note on pale paper needs more coverage than
        // a light note on dark paper to maintain 3:1 graphical contrast.
        if self.theme == Some(Theme::LightStudio) {
            0.85
        } else {
            0.6
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::art::Style;

    #[test]
    fn preview_wins_without_changing_saved_selection() {
        assert_eq!(effective(None, 0), None);
        for (name, theme) in THEMES {
            assert_eq!(theme.id(), name);
            let saved = theme as u8 + 1;
            assert_eq!(
                effective(Some(Theme::Graphite), saved),
                Some(Theme::Graphite)
            );
            assert_eq!(effective(Theme::parse("unknown"), saved), Some(theme));
        }
    }

    #[test]
    fn preview_is_optional_and_keeps_style_geometry() {
        for style in [Style::Precision, Style::Instrument, Style::Minimal] {
            let base = Palette::new(style, 1800., 1100., 2.);
            for invalid in ["", "dark", "midnight-extra"] {
                let p = base.with_theme(Theme::parse(invalid), Some(Accent::Rose));
                assert_eq!(p.theme, None);
                assert_eq!([p.bg, p.accent, p.dim], [base.bg, base.accent, base.dim]);
            }
            for (name, theme) in THEMES {
                let p = base.with_theme(Theme::parse(name), None);
                assert_eq!(p.theme, Some(theme));
                assert_eq!(p.sidebar(), base.sidebar());
                assert_eq!(p.scale, base.scale);
                assert_eq!(p.device_scale, base.device_scale);
                assert_eq!(p.tokens.panel_radius, base.tokens.panel_radius);
                assert_eq!(p.tokens.control_radius, base.tokens.control_radius);
                assert_eq!(p.tokens.inset, base.tokens.inset);
                assert_eq!(
                    p.ink.luminance() < p.bg.luminance(),
                    theme == Theme::LightStudio
                );
            }
        }
    }

    #[test]
    fn readable_labels_signals_and_states_with_every_accent() {
        let base = Palette::new(Style::Precision, 1440., 860., 1.);
        for (name, theme) in THEMES {
            let floor = if theme == Theme::HighContrast {
                7.
            } else {
                4.5
            };
            for accent in std::iter::once(None).chain(Accent::ALL.map(Some)) {
                let p = base.with_theme(Some(theme), accent);
                let t = p.tokens;
                let check = |ink: Color, paper: Color| {
                    let ratio = contrast(ink, paper);
                    assert!(
                        ratio >= floor,
                        "{name}/{accent:?}: {} on {}: {ratio}",
                        ink.hex(),
                        paper.hex()
                    );
                };
                for paper in [p.bg, p.panel, t.raised, p.grid] {
                    for ink in [p.ink, p.dim, p.accent, t.ok, t.warning, t.danger]
                        .into_iter()
                        .chain(t.tracks)
                    {
                        check(ink, paper);
                    }
                }
                check(p.ink, p.control_hover());
                check(p.bg, p.accent); // active button and drop flag
                check(p.bg, p.ink); // active hover
                let quiet = p.grid.mix(p.signal(true, p.bg), p.note_alpha_floor());
                assert!(contrast(quiet, p.grid) >= 3.);
            }
        }
    }
}
