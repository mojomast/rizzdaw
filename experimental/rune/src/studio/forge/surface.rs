//! Mode changes address the open draft. They never reopen its source,
//! submit a print, or transfer a sounding note to another controller.
use super::{
    ControlSection, Studio, Target, Tokens, control_edit_active, dock, editor, fx, playable,
};
use rizzdaw_rune::design::{CAPTION, SECTION};
use rune::{El, Tx, col, row, spacer, text};

const MODE_HEIGHT: f32 = 38.;

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Play,
    Shape,
    Design,
}

pub(super) fn available(s: &Studio, target: Target) -> bool {
    s.forge
        .editor
        .as_ref()
        .is_some_and(|e| e.writable(s, target) && !e.compare.comparing())
        && s.forge.picker.is_none()
        && !control_edit_active(s)
        && s.forge.controls.matrix_remove_down.is_none()
        && !s.performance_take.active()
}

/// A section jump only changes the sound cursor. The same guard applies to
/// the filter preview, the shortcuts and the mode switches.
pub(super) fn show_section(s: &mut Studio, tx: &mut Tx, target: Target, section: ControlSection) {
    if s.forge.playable || !available(s, target) {
        return;
    }
    if let Some(e) = &mut s.forge.editor {
        e.page = editor::Page::Sound;
        s.forge.controls.group = section as usize;
        s.forge.controls.anchor = 0;
        dock::focus(s, tx, "forge-tab-Sound");
        tx.scroll_into_view("forge-deep-prev-group");
    }
}

fn choose(s: &mut Studio, tx: &mut Tx, target: Target, mode: Mode) {
    if !available(s, target) {
        return;
    }
    super::keybed::switch_mode(s, mode == Mode::Play);
    match mode {
        Mode::Play => {
            if let Some(e) = &mut s.forge.editor {
                e.page = editor::Page::Sound;
            }
            dock::focus(s, tx, "forge-play-filter1.cutoff");
        }
        Mode::Shape => show_section(s, tx, target, ControlSection::Envelope1),
        Mode::Design => show_section(s, tx, target, ControlSection::Oscillator1),
    }
}

fn mode_hint(s: &Studio, e: &editor::Editor, current: Mode, w: f32) -> &'static str {
    if e.compare.comparing() {
        "Leave Compare to change modes"
    } else if e.submitted {
        "Rendering · controls locked"
    } else if !e.current(s) {
        "Source changed · reopen to edit"
    } else if e.dirty() {
        "Draft · Apply to save changes"
    } else {
        match current {
            Mode::Play if w >= 880. => {
                "Drag to adjust   ·   Shift for fine changes   ·   Enter to type a value"
            }
            Mode::Play => "Keyboard and performance controls",
            Mode::Shape => "Drag envelope points · select the filter to edit it",
            Mode::Design => "Modulation links sources to sound controls",
        }
    }
}

pub(super) fn view(s: &Studio, e: &editor::Editor, t: Tokens, w: f32, h: f32) -> El {
    // Mode buttons and the key strip are part of the same roving toolbar
    // as the patch controls. Only the enclosing dock owns the Tab stop.
    let fallback = if s.forge.playable {
        "forge-play-filter1.cutoff"
    } else {
        e.page.key()
    };
    let dock = dock::Dock::new(s, fallback, t.accent);
    let panel = instrument(s, e, t, w, h, &dock);
    let panel = if dock.enabled() {
        let root = dock.finish(col().key(dock::ROOT).size(w, h).child(panel));
        root.focusable(s.forge.playable || !e.pedal_entry || s.forge.dock_cursor.is_some())
    } else {
        panel
    };
    super::keybed::bind(panel)
}

fn instrument(s: &Studio, e: &editor::Editor, t: Tokens, w: f32, h: f32, dock: &dock::Dock) -> El {
    let content = |height| playable::view(s, e, t, w, height, dock);
    if w < 334. || h < 222. {
        return content(h);
    }
    let current = if s.forge.playable {
        Mode::Play
    } else if e.page == editor::Page::Sound
        && (super::adsr::envelope_number(s.forge.controls.group).is_some()
            || super::fresponse::filter_number(s.forge.controls.group).is_some())
    {
        Mode::Shape
    } else {
        Mode::Design
    };
    let target = e.draft.target();
    let session = s.session_id;
    let enabled = available(s, target);
    // Match the pedal's wordmark. At the minimum shell width keep all
    // three targets on one line and drop only the smaller prefix.
    let mut brand = row().key("instrument-identity").gap(6.).center_y();
    if w >= 420. {
        brand = brand.child(text("RIZZ").font(CAPTION).color(t.secondary));
    }
    let brand = brand
        .child(text("FORGE").font(SECTION).color(t.accent))
        .help(e.title(s));
    let segment_width = if w >= 760. { 96. } else { 76. };
    let mut modes = row()
        .key("instrument-modes")
        .role("group")
        .label("Forge instrument mode")
        .h(34.)
        .px(3.)
        .center_y()
        .gap(2.)
        .fill(t.raised)
        .radius(t.panel_radius)
        .border(1., t.stroke);
    for (mode, key, label, help) in [
        (
            Mode::Play,
            "instrument-play",
            "PLAY",
            "Play keys and adjust performance controls",
        ),
        (
            Mode::Shape,
            "instrument-shape",
            "SHAPE",
            "Edit amplitude, envelope and filter response",
        ),
        (
            Mode::Design,
            "instrument-design",
            "DESIGN",
            "Edit oscillators and modulation routing",
        ),
    ] {
        let selected = current == mode;
        let face = fx::button(t, key, label, segment_width, selected, enabled, |_| {})
            .h(28.)
            .radius(t.control_radius.min(5.))
            .role("switch")
            .checked(selected)
            .help(help)
            .press_on_return();
        modes = modes.child(if enabled {
            dock.button(face, key, move |s, tx| {
                if session == s.session_id && (!selected || mode == Mode::Play) {
                    choose(s, tx, target, mode);
                }
            })
        } else {
            face
        });
    }
    let mut rail = row()
        .key("instrument-mode-bar")
        .size(w, MODE_HEIGHT)
        .px(8.)
        .gap(12.)
        .center_y()
        .fill(t.background)
        .child(brand)
        .child(modes);
    // Use the hint space for direct jumps. Keep the arrangement dock's
    // single keyboard stop and the full group pager on smaller surfaces.
    if current != Mode::Play
        && w >= 984.
        && !s.forge_docked()
        && !e.compare.comparing()
        && e.writable(s, target)
    {
        use ControlSection::*;
        let sections: &[_] = if current == Mode::Shape {
            &[
                (Envelope1, "envelopes", "Envelopes", 98.),
                (Filter1, "filter1", "Filter A", 82.),
                (Filter2, "filter2", "Filter B", 82.),
            ]
        } else {
            &[
                (Voice, "voice", "Voice", 60.),
                (Oscillator1, "osc1", "Osc A", 66.),
                (Oscillator2, "osc2", "Osc B", 66.),
                (Lfo1, "lfo1", "LFO 1", 58.),
                (Lfo2, "lfo2", "LFO 2", 58.),
                (Lfo3, "lfo3", "LFO 3", 58.),
                (Lfo4, "lfo4", "LFO 4", 58.),
                (Macros, "macros", "Macros", 72.),
            ]
        };
        let mut links = row().key("forge-sections").gap(4.).center_y();
        for &(section, key, name, width) in sections {
            let selected = e.page == editor::Page::Sound
                && if section == Envelope1 {
                    super::adsr::envelope_number(s.forge.controls.group).is_some()
                } else {
                    s.forge.controls.group == section as usize
                };
            links = links.child(
                fx::button(
                    t,
                    format!("forge-section-{key}"),
                    name,
                    width,
                    selected,
                    enabled,
                    |_| {},
                )
                .h(26.)
                .press_on_return()
                .help(section.accessibility_caption())
                .on_press(move |s: &mut Studio, tx: &mut Tx| {
                    if session == s.session_id && !selected {
                        show_section(s, tx, target, section);
                    }
                }),
            );
        }
        rail = rail.child(spacer()).child(links);
    } else if w >= 620. {
        let hint = mode_hint(s, e, current, w);
        rail = rail.child(spacer()).child(
            text(hint)
                .key("instrument-mode-hint")
                .font(CAPTION)
                .color(t.secondary)
                .min_w(0.)
                .truncate()
                .help_when_truncated(hint),
        );
    }
    // In Design and Shape use the editor toolbar when it has room.
    if w >= 550. && (current == Mode::Play || w < 860.) {
        if w < 620. {
            rail = rail.child(spacer());
        }
        rail = rail.child(super::preset_save::button(s, e, t, Some(dock)));
    }
    col()
        .key("instrument-shell")
        .size(w, h)
        .child(rail)
        .child(content(h - MODE_HEIGHT))
}
