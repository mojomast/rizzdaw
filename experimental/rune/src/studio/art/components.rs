//! Studio buttons share one interaction target. The canvas is decorative;
//! focus, help, the accessible name and the action all belong to the button.

use super::{Palette, Studio, Style, theme::ButtonLook};
use rizzdaw_rune::design::CommandStyle;
use rune::{Color, El, LineCap::Round, Shape, canvas, el, text};

const ICON: f32 = 20.;

// Existing control/control_tx callers share these stable identities across
// compact and full layouts. Never infer a tab from a translated caption.
fn command_style(key: &str) -> CommandStyle {
    match key {
        "bottom-tab-editor"
        | "bottom-tab-mixer"
        | "bottom-tab-devices"
        | "arrange-sounds"
        | "arrange-slice"
        | "arrange-input"
        | "detail"
        | "sampler-view-strip"
        | "sampler-view-bank"
        | "drum-toggle"
        | "drum-paint"
        | "sounds-favourites"
        | "sounds-recent"
        | "browser-mode-Files"
        | "browser-mode-Library"
        | "browser-mode-Project"
        | "browser-mode-Forge" => CommandStyle::Tab,
        _ if key
            .strip_prefix("notes-grid-")
            .or_else(|| key.strip_prefix("notes-new-bars-"))
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit())) =>
        {
            CommandStyle::Tab
        }
        "tracks-up"
        | "tracks-down"
        | "zoom-in"
        | "zoom-out"
        | "arrange-clear"
        | "arrange-zoom"
        | "arrange-loop"
        | "back-arrange"
        | "bottom-zoom"
        | "bottom-float"
        | "bottom-close"
        | "project-open-path"
        | "project-save-path"
        | "notes-prev-bar"
        | "notes-next-bar"
        | "notes-down"
        | "notes-up"
        | "notes-pitch-in"
        | "notes-pitch-out"
        | "inline-sampler-undo"
        | "sampler-snap"
        | "sampler-even"
        | "inline-sampler-snap"
        | "inline-sampler-even"
        | "sounds-prev"
        | "sounds-next" => CommandStyle::Tertiary,
        _ => CommandStyle::Secondary,
    }
}

// Use the same 20-point coordinate system as transport. Only whole symbols
// on small controls qualify; embedded signs and shortcut text remain text.
fn command_mark(label: &str, ink: Color) -> Option<Shape> {
    let shape = Shape::new();
    let mark = match label {
        "+" | "−" | "-" => {
            let bar = shape.segment([4., 10.], [16., 10.], 2., Round, ink);
            if label == "+" {
                bar.segment([10., 4.], [10., 16.], 2., Round, ink)
            } else {
                bar
            }
        }
        "×" => shape.segment([5., 5.], [15., 15.], 2., Round, ink).segment(
            [5., 15.],
            [15., 5.],
            2.,
            Round,
            ink,
        ),
        "‹" | "›" => {
            let d = if label == "‹" { -2.5 } else { 2.5 };
            shape.stroke_with(
                [[10. - d, 5.], [10. + d, 10.], [10. - d, 15.]],
                false,
                2.,
                Round,
                ink,
            )
        }
        "↑" | "↓" => {
            let d = if label == "↑" { -1. } else { 1. };
            let tip = 10. + d * 7.;
            shape
                .segment([10., 10. - d * 7.], [10., tip], 2., Round, ink)
                .stroke_with(
                    [[5., 10. + d * 2.], [10., tip], [15., 10. + d * 2.]],
                    false,
                    2.,
                    Round,
                    ink,
                )
        }
        "❏" => shape
            .stroke_with(
                [[5., 7.], [3., 7.], [3., 17.], [13., 17.], [13., 15.]],
                false,
                1.8,
                Round,
                ink,
            )
            .stroke_with(
                [[7., 3.], [17., 3.], [17., 13.], [7., 13.]],
                true,
                1.8,
                Round,
                ink,
            ),
        "⤢" => shape
            .segment([4., 16.], [16., 4.], 1.8, Round, ink)
            .stroke_with([[4., 10.], [4., 16.], [10., 16.]], false, 1.8, Round, ink)
            .stroke_with([[10., 4.], [16., 4.], [16., 10.]], false, 1.8, Round, ink),
        "↻" => shape
            .stroke_with(
                [
                    [16., 12.],
                    [14., 15.5],
                    [10., 17.],
                    [5.5, 15.],
                    [3.5, 10.],
                    [5.5, 5.],
                    [10., 3.],
                    [14., 4.5],
                    [16.5, 8.],
                ],
                false,
                1.8,
                Round,
                ink,
            )
            .stroke_with([[11.5, 8.], [16.5, 8.], [16.5, 3.]], false, 1.8, Round, ink),
        _ => return None,
    };
    Some(mark.view_box(ICON, ICON))
}

fn transport_mark(icon: &str, active: bool, ink: Color) -> Option<Shape> {
    let shape = Shape::new();
    let mark = match icon {
        "play" if active => shape
            .rounded_rect([4.5, 3.5, 4., 13.], 1., ink)
            .rounded_rect([11.5, 3.5, 4., 13.], 1., ink),
        // Nested strokes fill the wedge without a font or a raster mask.
        "play" => shape
            .stroke_with([[6., 4.], [16.5, 10.], [6., 16.]], true, 2.4, Round, ink)
            .stroke_with([[8., 7.5], [12.3, 10.], [8., 12.5]], true, 3.1, Round, ink),
        "stop" => shape.rounded_rect([4., 4., 12., 12.], 1.5, ink),
        "record" => shape.rounded_rect([3., 3., 14., 14.], 7., ink),
        "home" => shape
            .rounded_rect([2.5, 3., 2.5, 14.], 1., ink)
            .stroke_with([[16., 4.], [7.5, 10.], [16., 16.]], true, 2.2, Round, ink)
            .stroke_with(
                [[14.3, 7.5], [11., 10.], [14.3, 12.5]],
                true,
                2.9,
                Round,
                ink,
            ),
        "loop" => {
            let mut arrows = shape;
            for side in [1., -1.] {
                let point = |x: f32, y: f32| [10. + side * x, 10. + side * y];
                arrows = arrows
                    .stroke_with(
                        [
                            point(-7., 0.),
                            point(-7., -3.),
                            point(-5., -5.),
                            point(5., -5.),
                        ],
                        false,
                        2.,
                        Round,
                        ink,
                    )
                    .stroke_with(
                        [point(2.5, -7.5), point(5., -5.), point(2.5, -2.5)],
                        false,
                        2.,
                        Round,
                        ink,
                    );
            }
            arrows
        }
        // Leave a break in the casing for the metronome arm.
        "click" => shape
            .stroke_with(
                [
                    [13., 6.],
                    [12., 3.],
                    [8., 3.],
                    [3.5, 17.],
                    [16.5, 17.],
                    [15., 12.5],
                ],
                false,
                1.8,
                Round,
                ink,
            )
            .segment([9., 13.], [17., 5.], 1.8, Round, ink)
            .segment([13.5, 6.5], [15.5, 8.5], 2., Round, ink),
        _ => return None,
    };
    Some(mark.view_box(ICON, ICON))
}

impl Palette {
    fn button_face(
        &self,
        key: &str,
        label: &str,
        width: f32,
        look: ButtonLook,
        action: impl Fn(&mut Studio) + 'static,
    ) -> El {
        let u = self.scale;
        let radius = if self.style == Style::Minimal {
            0.
        } else {
            self.tokens.control_radius.min(6.) * u
        };
        let face = el()
            .key(key.to_owned())
            .role("button")
            .label(label.to_owned())
            .size(width * u, 28. * u)
            .center()
            .radius(radius)
            .border(1., look.border)
            .fill(look.fill);
        let Some(feedback) = look.feedback else {
            return face.disabled(true).focusable(false);
        };
        self.tokens
            .interactive(face)
            .focus_ring(2. * u, u, feedback.focus)
            .hover_fill(feedback.hover_fill)
            .hover_border(feedback.hover_border)
            .press_border(feedback.press_border)
            .press_scale(0.97)
            .on_press(move |s: &mut Studio, tx: &mut rune::Tx| {
                let before = (s.first, s.zoom, s.left);
                action(s);
                if before != (s.first, s.zoom, s.left) {
                    tx.instant();
                }
            })
    }

    /// Callers owning a shortcut can opt into Return independently.
    pub(crate) fn text_button(
        &self,
        key: &str,
        label: &str,
        width: f32,
        active: bool,
        enabled: bool,
        action: impl Fn(&mut Studio) + 'static,
    ) -> El {
        self.command_button(
            command_style(key),
            (key, label),
            width,
            active,
            enabled,
            action,
        )
    }

    /// New strips can choose the treatment directly:
    /// `p.command_button(CommandStyle::Tab, (key, title), width, selected, enabled, action)`.
    /// Pass availability here so disabled controls have no handler. Keep any
    /// roving focus, checked state or Return binding on the owning surface.
    pub(crate) fn command_button(
        &self,
        style: CommandStyle,
        (key, label): (&str, &str),
        width: f32,
        active: bool,
        enabled: bool,
        action: impl Fn(&mut Studio) + 'static,
    ) -> El {
        let u = self.scale;
        let look = self.command_look(style, active, enabled);
        let selected = active && enabled;
        let ink = look.ink;
        let mut face = self.button_face(key, label, width, look, action);
        if width <= 40.
            && let Some(mark) = command_mark(label, ink)
        {
            let size = width.min(16.) * u;
            face = face.child(canvas(mark).size(size, size).a11y_hidden());
        } else {
            let caption = text(label.to_owned())
                .font(style.font(label, u, selected))
                .color(ink)
                .truncate()
                .help_when_truncated(label.to_owned());
            face = face.px(self.toolbar_gap(width <= 64.)).child(caption);
        }
        if selected && style == CommandStyle::Tab {
            let inset = (width * 0.2).min(14.);
            face = face.child(
                el().size((width - 2. * inset) * u, 2. * u)
                    .absolute(inset * u, 23. * u)
                    .radius(u)
                    .fill(ink)
                    .a11y_hidden(),
            );
        }
        face
    }

    pub(crate) fn transport_button(
        &self,
        key: &'static str,
        label: &'static str,
        icon: &'static str,
        active: bool,
        action: impl Fn(&mut Studio) + 'static,
    ) -> El {
        self.transport_button_enabled(key, label, icon, active, true, action)
    }

    /// Resolve availability before drawing so a disabled mark loses its
    /// signal colour as well as its keyboard and pointer actions.
    pub(crate) fn transport_button_enabled(
        &self,
        key: &'static str,
        label: &'static str,
        icon: &'static str,
        active: bool,
        enabled: bool,
        action: impl Fn(&mut Studio) + 'static,
    ) -> El {
        let signal = match icon {
            "record" => Some(self.record_ink()),
            "play" => Some(self.accent),
            _ => None,
        };
        let look = self.button_look(active, enabled, signal);
        let size = ICON * self.scale;
        let face = if let Some(mark) = transport_mark(icon, active, look.ink) {
            self.button_face(key, label, 32., look, action)
                .child(canvas(mark).size(size, size).a11y_hidden())
        } else {
            self.text_button(key, label, 32., active, enabled, action)
        };
        let face = match icon {
            "loop" | "click" => face.role("switch").checked(active),
            _ => face,
        };
        let face = face.help(label);
        if enabled {
            face.press_on_return()
        } else {
            face
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_styles_preserve_primary_actions_and_unknown_keys() {
        for key in [
            "bottom-tab-mixer",
            "arrange-sounds",
            "sampler-view-bank",
            "notes-grid-240",
            "notes-new-bars-4",
        ] {
            assert_eq!(command_style(key), CommandStyle::Tab);
        }
        for key in [
            "tracks-up",
            "zoom-out",
            "bottom-close",
            "inline-sampler-undo",
        ] {
            assert_eq!(command_style(key), CommandStyle::Tertiary);
        }
        for key in [
            "arrange-midi-take",
            "sounds-add",
            "notes-grid-reset",
            "apply",
        ] {
            assert_eq!(command_style(key), CommandStyle::Secondary);
        }
    }

    #[test]
    fn command_marks_do_not_replace_shortcuts_or_numeric_captions() {
        let mut marks = Vec::new();
        for label in ["+", "−", "×", "‹", "›", "↑", "↓", "↻", "❏", "⤢"] {
            let mark = command_mark(label, Color::WHITE).unwrap();
            assert!(!marks.contains(&mark), "duplicate {label}");
            marks.push(mark);
        }
        for label in ["01", "–", "−10", "+ MIDI", "↑ Oct", "Ctrl+K", "A"] {
            assert!(command_mark(label, Color::WHITE).is_none(), "{label}");
        }
    }

    #[test]
    fn disabled_commands_keep_names_and_bounds_without_tab_stops() {
        // Disabled faces install no Studio actions. Mount just those faces
        // without creating a session, loading media or starting a transport.
        for (width, height, scale) in [(1024., 576., 1.), (2160., 1290., 1.5)] {
            let mut rt = rune::Runtime::new(
                (),
                |_: &(), cx: &mut rune::Cx<()>| {
                    let (w, h) = cx.window_size();
                    let p = Palette::new(Style::Precision, w, h, 1.);
                    rune::row()
                        .child(p.text_button("apply", "Apply", 108., true, false, |_| {}))
                        .child(p.text_button("zoom-out", "Zoom out", 87., false, false, |_| {}))
                        .child(p.text_button("notes-grid-240", "1/16", 48., true, false, |_| {}))
                        .child(p.text_button("tempo-up", "+", 34., false, false, |_| {}))
                        .child(p.transport_button_enabled(
                            "play",
                            "Play",
                            "play",
                            false,
                            false,
                            |_| {},
                        ))
                },
                (width, height),
                rune::Env::new(true, 1.),
            );
            rt.frame(0.);
            let elements = rt.elements();
            for (key, label, w) in [
                ("apply", "Apply", 108.),
                ("zoom-out", "Zoom out", 87.),
                ("notes-grid-240", "1/16", 48.),
                ("tempo-up", "+", 34.),
                ("play", "Play", 32.),
            ] {
                let button = elements
                    .iter()
                    .find(|e| e.key.as_deref() == Some(key))
                    .unwrap();
                assert!(button.disabled && !button.focusable);
                assert_eq!(button.label.as_deref(), Some(label));
                assert_eq!([button.rect[2], button.rect[3]], [w * scale, 28. * scale]);
            }
        }
    }

    #[test]
    fn transport_marks_are_distinct_and_play_becomes_pause() {
        let mut marks = Vec::new();
        for icon in ["play", "stop", "record", "home", "loop", "click"] {
            let mark = transport_mark(icon, false, Color::WHITE).unwrap();
            assert!(!marks.contains(&mark), "duplicate {icon}");
            marks.push(mark);
        }
        let pause = transport_mark("play", true, Color::WHITE).unwrap();
        assert!(!marks.contains(&pause));
        assert!(transport_mark("unknown", false, Color::WHITE).is_none());
    }
}
