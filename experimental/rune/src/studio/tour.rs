//! First-run guided tour: a short sequence of dismissible hint cards in the
//! spirit of Ableton's lessons — content that teaches, never a gate. Every
//! card is keyboard reachable (Enter advances, Esc dismisses), the whole tour
//! is skippable in one action, completion persists in layout.json, and Help →
//! Quick tour brings it back at any time. Experienced musicians never have to
//! see it twice.

use super::{Palette, Studio};
use rune::{Cx, El, Tx, el};

pub struct Step {
    pub title: &'static str,
    pub body: &'static str,
    pub keys: &'static str,
}

pub const STEPS: &[Step] = &[
    Step {
        title: "Play and stop",
        body: "Space starts and stops playback from anywhere.
Ctrl+Home returns to the start of the song.",
        keys: "Space",
    },
    Step {
        title: "The arrangement",
        body: "Clips live on tracks, left to right in time.
Drag to move, drag edges to trim,
double-click a clip to edit its notes.",
        keys: "",
    },
    Step {
        title: "Tracks",
        body: "Ctrl+T adds a track. Click a track header
to select it; right-click for duplication,
freezing and more.",
        keys: "Ctrl+T",
    },
    Step {
        title: "Notes and drums",
        body: "Ctrl+5 opens the piano roll, Ctrl+6 the drums.
Click-drag writes notes; velocities drag
vertically.",
        keys: "Ctrl+5 · Ctrl+6",
    },
    Step {
        title: "Forge instruments",
        body: "Select a track and open Forge from the browser
to design instruments, then print them
straight onto the timeline.",
        keys: "",
    },
    Step {
        title: "Mixer and effects",
        body: "Ctrl+2 mixes, Ctrl+3 edits the device chain.
Add reverbs, delays and dynamics from
ADD TO CHAIN.",
        keys: "Ctrl+2 · Ctrl+3",
    },
    Step {
        title: "Automation",
        body: "The automation page records parameter
movements during playback. Every knob
can move with the song.",
        keys: "",
    },
    Step {
        title: "Save and export",
        body: "Ctrl+S saves in place — a timestamped backup
is written beside the project every time.
Ctrl+8 renders a finished WAV.",
        keys: "Ctrl+S · Ctrl+8",
    },
];

pub struct State {
    pub step: usize,
}

impl State {
    pub fn new() -> Self {
        Self { step: 0 }
    }

    pub fn advance(&mut self) -> bool {
        if self.step + 1 < STEPS.len() {
            self.step += 1;
            true
        } else {
            false
        }
    }
}

impl Default for State {
    fn default() -> Self {
        Self::new()
    }
}

/// Dismiss and remember. Completion and skipping are the same flag — the tour
/// is never forced twice; Help → Quick tour always brings it back.
pub fn dismiss(s: &mut Studio) {
    s.tour = None;
    s.layout.tour_done = true;
    s.layout.mark();
}

pub fn view(s: &Studio, p: &Palette, w: f32, h: f32, _cx: &mut Cx<Studio>) -> El {
    let u = p.scale;
    let Some(state) = &s.tour else {
        return el();
    };
    let step = &STEPS[state.step.min(STEPS.len() - 1)];
    let card_w = 460. * u;
    let card_h = 214. * u;
    let x = (w - card_w) / 2.;
    let y = h - card_h - 120. * u;

    let mut card = el()
        .key("tour-card")
        .role("dialog")
        .label(format!(
            "Quick tour, step {} of {}: {}",
            state.step + 1,
            STEPS.len(),
            step.title
        ))
        .size(card_w, card_h)
        .fill(p.panel)
        .radius(8. * u)
        .border(1., p.accent)
        .child(
            p.label(
                format!("{} / {}", state.step + 1, STEPS.len()),
                12.,
                550.,
                p.dim,
            )
            .absolute(18. * u, 14. * u),
        )
        .child(
            p.label(step.title, 20., 700., p.accent)
                .absolute(18. * u, 34. * u),
        )
        .child(
            p.label(super::commands::shortcut(step.body), 13.5, 500., p.ink)
                .absolute(18. * u, 66. * u),
        );

    if !step.keys.is_empty() {
        card = card.child(
            p.label(super::commands::shortcut(step.keys), 12., 600., p.dim)
                .absolute(18. * u, card_h - 66. * u),
        );
    }

    let last = state.step + 1 == STEPS.len();
    card = card.child(
        el().key("tour-next")
            .role("button")
            .label(if last {
                "Finish the tour"
            } else {
                "Next tour step"
            })
            .focusable(true)
            .focus_ring(2., 1., p.accent)
            .autofocus()
            .size(120. * u, 30. * u)
            .center()
            .radius(4. * u)
            .fill(p.accent)
            .on_press(|s: &mut Studio, _tx: &mut Tx| {
                let advance = s.tour.as_mut().is_some_and(|t| t.advance());
                if !advance {
                    dismiss(s);
                }
            })
            .child(p.label(if last { "Finish" } else { "Next" }, 13., 650., p.bg))
            .absolute(card_w - 138. * u, card_h - 44. * u),
    );
    card = card.child(
        el().key("tour-skip")
            .role("button")
            .label("Skip the rest of the tour")
            .focusable(true)
            .focus_ring(2., 1., p.accent)
            .size(88. * u, 30. * u)
            .center()
            .radius(4. * u)
            .fill(p.panel)
            .hover_fill(p.bg)
            .on_press(|s: &mut Studio, _tx: &mut Tx| dismiss(s))
            .child(p.label("Skip tour", 13., 550., p.dim))
            .absolute(18. * u, card_h - 44. * u),
    );

    // The tour floats over the studio without dimming it — the musician
    // should watch the real interface, not a blackout.
    el().absolute(0., 0.)
        .size(w, h)
        .key("tour-overlay")
        .child(card.absolute(x, y.max(40. * u)))
}

#[cfg(test)]
mod tests {
    use crate::{Score, Studio, view};
    use rune::{Env, Runtime};

    fn studio() -> Studio {
        let manifest = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let source = manifest.join("../../examples/afterglow/Afterglow-Mix.rizz.json");
        Studio::new(Score::load(&source, true).expect("demo loads"))
    }

    #[test]
    fn tour_advances_through_every_step_and_persists_completion() {
        let mut s = studio();
        s.tour = Some(crate::tour::State::new());
        let mut rt = Runtime::new(s, view, (1280., 800.), Env::new(true, 1.));
        rt.frame(0.);
        assert!(rt.find("tour-overlay").is_some(), "tour must render");
        let mut clicks = 0;
        while rt.state.tour.is_some() && clicks < 20 {
            rt.click("tour-next");
            rt.frame(0.016);
            clicks += 1;
        }
        assert_eq!(clicks, crate::tour::STEPS.len(), "one click per step");
        assert!(rt.state.tour.is_none(), "tour completes");
        assert!(rt.state.layout.tour_done, "completion persists in layout");
    }

    #[test]
    fn tour_skip_dismisses_and_persists() {
        let mut s = studio();
        s.tour = Some(crate::tour::State::new());
        let mut rt = Runtime::new(s, view, (1280., 800.), Env::new(true, 1.));
        rt.frame(0.);
        rt.click("tour-skip");
        rt.frame(0.016);
        assert!(rt.state.tour.is_none());
        assert!(rt.state.layout.tour_done, "skipping is never punished");
    }
}
