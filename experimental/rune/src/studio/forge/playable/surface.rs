//! Play layout and the instrument keyboard. The editor owns the compiled cycles; the shared keybed
//! owns all performance gestures, including releases outside the visible octave.
use super::{BODY, Dock, Draft, SCALARS, Studio, editor::Editor, knob_column, prepare_sources};
use crate::forge::keybed;
use rizz_vm::forge::{
    keybed::{Keybed, KeybedHoldState},
    touch::audition_note_name,
};
use rizzdaw_rune::design::{Accent, LABEL, SECTION, Tokens};
use rune::{El, col, el, row, text};

const GROUP_GAP: f32 = 8.;
const GROUP_TITLE: f32 = 24.;
// Name, exact-entry slot, two gaps and room for the focus outline.
const DIAL_LABELS: f32 = 56.;
const KEY_PAD: f32 = 8.;
const KEYBOARD_MIN: f32 = 752.;
const SOURCES: [(usize, &str, &str); 2] = [
    (1, "Oscillator A", "osc1.table"),
    (2, "Oscillator B", "osc2.table"),
];

pub(super) struct Layout {
    pub width: f32,
    pub height: f32,
    pub pad: f32,
    pub gap: f32,
    pub bar: f32,
    pub body: f32,
    keys: f32,
    waves: f32,
    controls: f32,
}

impl Layout {
    pub fn new(w: f32, h: f32, picker: bool, expanded: bool) -> Self {
        let (pad, gap, bar) = if h >= 600. {
            (12., 12., 40.)
        } else if h >= 460. {
            (8., 8., 32.)
        } else {
            (8., 4., 32.)
        };
        // Each cell must fit the longest physical readout and its exact editor.
        let width = w.max(2. * pad + 7. * 104. + 3. * GROUP_GAP);
        let keys = keybed::required_height(width - 2. * (pad + KEY_PAD), expanded);
        let fixed = 2. * pad + bar + 2. * gap + keys;
        let body = (h - fixed).max(if picker { 144. } else { 108. });
        // In a short arrangement dock keep the knobs and keyboard close
        // together. Add both cycles as soon as they have room for a plot.
        let (controls, waves) = if body >= 108. + gap + 48. {
            let preferred = ((body * 0.44 + 40.) / 4.).floor() * 4.;
            let controls = preferred.min(228.).clamp(108., body - gap - 48.);
            (controls, body - gap - controls)
        } else {
            (body, 0.)
        };
        Self {
            width,
            height: fixed + body,
            pad,
            gap,
            bar,
            body,
            keys,
            waves,
            controls,
        }
    }

    pub fn inner(&self) -> f32 {
        self.width - 2. * self.pad
    }

    fn cell(&self) -> f32 {
        (self.inner() - 3. * GROUP_GAP) / SCALARS.len() as f32
    }

    fn heading(&self) -> f32 {
        // A short dock gives the 64-point dial and exact entry priority.
        if self.controls >= GROUP_TITLE + DIAL_LABELS + 64. {
            GROUP_TITLE
        } else {
            0.
        }
    }

    fn knob(&self) -> f32 {
        let room = (self.controls - self.heading() - DIAL_LABELS)
            .min(self.cell() - 16.)
            .min(116.);
        (room / 4.).floor() * 4.
    }

    // Keep the sound's two source names available when there is no room
    // for the compiled cycles. Reading the draft does not start a bank job.
    pub fn source_summary(&self, draft: &Draft, t: Tokens) -> Option<El> {
        if self.waves > 0. || self.inner() < 960. {
            return None;
        }
        let summary = source_names(draft);
        Some(
            text(summary.clone())
                .key("forge-play-source-summary")
                .font(LABEL)
                .color(source_ink(t))
                .min_w(0.)
                .truncate()
                .help_when_truncated(summary),
        )
    }

    pub fn controls(&self, s: &Studio, e: &Editor, t: Tokens, dock: &Dock) -> El {
        let mut groups = row()
            .key("forge-play-knobs")
            .role("group")
            .label("Performance controls")
            .size(self.inner(), self.controls)
            .gap(GROUP_GAP);
        // Pair cutoffs, wavetable positions and mixer levels in host order.
        for (keys, (group, title, accent)) in SCALARS.chunks(2).zip([
            ("filters", "FILTERS", t.accent),
            ("waves", "WAVETABLE", source_ink(t)),
            ("levels", "MIX", t.accent),
            ("glide", "PITCH", t.accent),
        ]) {
            let width = self.cell() * keys.len() as f32;
            let mut panel = col()
                .key(format!("forge-play-{group}-group"))
                .role("group")
                .label(title)
                .size(width, self.controls)
                .fill(t.raised)
                .radius(t.panel_radius);
            if self.heading() > 0. {
                panel = panel.child(
                    row()
                        .key(format!("forge-play-{group}-heading"))
                        .size(width, self.heading())
                        .center_y()
                        .px(12.)
                        .gap(8.)
                        .child(text(title).font(LABEL).color(accent))
                        .child(el().grow(1.).h(1.).fill(t.stroke).a11y_hidden()),
                );
            }
            let mut pair = row().size(width, self.controls - self.heading()).center_y();
            for &key in keys {
                pair = pair.child(knob_column(
                    s,
                    e,
                    Tokens { accent, ..t },
                    key,
                    self.knob(),
                    self.cell(),
                    dock,
                ));
            }
            groups = groups.child(panel.child(pair));
        }
        groups
    }

    pub fn instrument(&self, e: &Editor, t: Tokens, knobs: El) -> El {
        // Keep the focused controls under one parent as collapsing the
        // keyboard makes room for the oscillator plots.
        let body = col().size(self.inner(), self.body).gap(self.gap);
        if self.waves == 0. {
            return body.child(knobs);
        }
        let width = (self.inner() - GROUP_GAP) * 0.5;
        let mut sources = row()
            .key("forge-play-oscillators")
            .size(self.inner(), self.waves)
            .gap(GROUP_GAP);
        for (n, title, key) in SOURCES {
            let table = e.draft.value(key).unwrap_or_default();
            let table = table.as_str().unwrap_or("Unknown table");
            let tall = self.waves >= 100.;
            let pad = if tall { 12. } else { 4. };
            let rail = (width * 0.24).clamp(104., 176.);
            let ink = source_ink(t);
            let plot = e.viz.waveform(
                &e.draft,
                n,
                Tokens { accent: ink, ..t },
                (width - rail - 36., self.waves - 2. * pad),
            );
            let rail = col()
                .w(rail)
                .gap(4.)
                .child(text(title).font(BODY).color(ink))
                .child(
                    text(table.to_owned())
                        .font(if tall { SECTION } else { BODY })
                        .color(t.text)
                        .truncate()
                        .help_when_truncated(table.to_owned()),
                );
            let source = row()
                .key(format!("forge-play-osc{n}"))
                .size(width, self.waves)
                .fill(t.background)
                .radius(t.panel_radius)
                .center_y()
                .gap(12.)
                .px(12.)
                .child(request_table(rail, e, n, table))
                .child(plot);
            sources = sources.child(source);
        }
        body.child(sources).child(knobs)
    }

    pub fn keyboard(&self, s: &Studio, e: &Editor, t: Tokens, dock: &Dock) -> El {
        keyboard(s, e, t, self.inner(), self.keys, dock)
    }
}

fn keyboard(s: &Studio, e: &Editor, t: Tokens, width: f32, height: f32, dock: &Dock) -> El {
    let notes = if keybed::eligible(s) {
        note_feedback(e.keybed.model(), |pitch| crate::midiin::key_state(s, pitch))
    } else {
        None
    };
    row()
        .key("forge-play-keyboard")
        .role("group")
        .label("Performance keyboard")
        .size(width, height)
        .min_w(width)
        .min_h(height)
        .px(KEY_PAD)
        .fill(t.background)
        .radius(t.panel_radius)
        .child(keybed::view(s, e, t, width - 2. * KEY_PAD, notes, dock))
}

/// Shape and Design share one editing viewport. Keep the keyboard outside
/// the scrolling controls so scrolling to a route never buries its keys.
pub(super) fn editing(s: &Studio, e: &Editor, t: Tokens, w: f32, h: f32, dock: &Dock) -> El {
    // A printed patch has no monitor. Leave the dock's single keyboard
    // stop and the full editor height to the draft and its Audition action.
    if s.forge_docked()
        && !e.keybed.expanded(false)
        && !s.song.doc().tracks().iter().any(|track| {
            track.id() == e.draft.target().track && crate::forge::model::live_midi(track)
        })
    {
        return super::editor::panel_view(s, e, t, w, h, dock);
    }
    let width = w.max(KEYBOARD_MIN);
    let keys = keybed::required_height(width - 2. * KEY_PAD, e.keybed.expanded(false));
    let editor_height = (h - keys).max(108.);
    let strip = keyboard(s, e, t, width, keys, dock);
    let strip = if width > w {
        row().size(w, keys).min_h(keys).scroll_x().child(strip)
    } else {
        strip
    };
    col()
        .key("forge-edit-with-keys")
        .size(w, h)
        .scroll(rune::ScrollSpec::default())
        .child(super::editor::panel_view(s, e, t, w, editor_height, dock).min_h(editor_height))
        .child(strip)
}

fn source_ink(t: Tokens) -> rune::Color {
    Accent::Violet.color().mix(t.secondary, 0.2)
}

fn source_names(draft: &Draft) -> String {
    let [a, b] = SOURCES.map(|(_, _, key)| draft.value(key).unwrap_or_default());
    format!(
        "A  {}    /    B  {}",
        a.as_str().unwrap_or("Unknown table"),
        b.as_str().unwrap_or("Unknown table")
    )
}

// Forge poll reaps both workers. Mount a request only while idle; if a
// recipe changes mid-bake the idle transition remounts the latest request.
// Position changes reuse the bank without touching the deep editor's pager.
fn request_table(rail: El, e: &Editor, n: usize, table: &str) -> El {
    if e.viz.waiting() {
        return rail;
    }
    let target = e.draft.target();
    rail.key(format!("forge-play-bank-{n}-{table}"))
        .on_mount(move |s: &mut Studio, tx| {
            if s.forge
                .editor
                .as_ref()
                .is_some_and(|editor| editor.draft.target() == target && !editor.viz.waiting())
                && prepare_sources(s)
            {
                tx.wake_after(std::time::Duration::from_millis(16));
            }
        })
}

/// Summarize pitches, never owners: a typing key, pointer and MIDI channel
/// can all hold the same pitch independently. Keep pedal releases separate.
fn note_feedback(keys: &Keybed, midi: impl Fn(u8) -> (bool, bool)) -> Option<String> {
    let mut state = [(false, false); 128];
    for note in keys.holds() {
        let flags = &mut state[usize::from(note.key)];
        match note.state {
            KeybedHoldState::Held => flags.0 = true,
            KeybedHoldState::Sustained => flags.1 = true,
        }
    }
    let mut held = Vec::new();
    let mut sustained = Vec::new();
    for (pitch, (down, pedal)) in state.into_iter().enumerate() {
        let pitch = pitch as u8;
        let (midi_down, midi_pedal) = midi(pitch);
        if down || midi_down {
            held.push(audition_note_name(pitch));
        }
        if pedal || midi_pedal {
            sustained.push(audition_note_name(pitch));
        }
    }
    let mut parts = Vec::new();
    if !held.is_empty() {
        parts.push(format!("Held   {}", held.join("  ")));
    }
    if !sustained.is_empty() {
        parts.push(format!("Sustained   {}", sustained.join("  ")));
    }
    (!parts.is_empty()).then(|| parts.join("    ·    "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rizz_vm::forge::keybed::KeybedPhysicalKey;

    #[test]
    fn collapse_returns_the_keys_and_status_space_to_the_instrument() {
        for (w, h) in [(1024., 387.), (1440., 711.)] {
            let closed = Layout::new(w, h, false, false);
            let open = Layout::new(w, h, false, true);
            assert_eq!((closed.width, closed.height, closed.keys), (w, h, 40.));
            assert_eq!(closed.body - open.body, 146.);
            assert!(closed.waves >= 48.);
            assert!(closed.knob() >= open.knob());
        }
        let dock = Layout::new(768., 264., false, false);
        assert_eq!(dock.height, 264.);
        assert!(dock.inner() >= KEYBOARD_MIN);
    }

    #[test]
    fn compact_play_fits_both_sources_and_all_keys() {
        // Available panel heights when no mode rail is reserved.
        let compact = Layout::new(1024., 425., false, true);
        assert_eq!((compact.width, compact.height), (1024., 425.));
        assert!(compact.waves >= 48. && compact.knob() >= 64.);
        assert_eq!(compact.keys, 186.);
        assert_eq!(compact.cell() * 7. + 24., 1008.);
        let full = Layout::new(1440., 749., false, true);
        assert!(full.knob() >= 100. && full.waves >= 200.);
        assert_eq!(full.height, 749.);
    }

    #[test]
    fn play_groups_fit_below_the_mode_strip_at_both_review_sizes() {
        // 124 points of chrome, 38 for the modes, 27 for the footer.
        for (width, height, controls, waves, dial) in [
            (1024., 387., 145., 0., 64.),
            (1440., 711., 228., 197., 116.),
        ] {
            let layout = Layout::new(width, height, false, true);
            assert_eq!((layout.width, layout.height), (width, height));
            assert_eq!((layout.controls, layout.waves), (controls, waves));
            assert_eq!((layout.heading(), layout.knob()), (24., dial));
            assert_eq!(layout.keys, 186.);
            // Opening the browser must not push the performance strip down.
            let picker = Layout::new(width, height, true, true);
            assert_eq!(
                (picker.height, picker.keys, picker.body),
                (height, 186., layout.body)
            );
        }
    }

    #[test]
    fn compact_source_names_follow_the_draft_in_oscillator_order() {
        use rizz_core::{DeviceId, TrackId};
        use rizz_vm::forge::Target;
        use rizzdaw_rune::design::Direction;
        use serde_json::json;
        let mut draft = Draft::new(
            Target {
                track: TrackId::new(),
                slot: DeviceId::new(),
                revision: 1,
            },
            json!({"version":1, "set":{"osc1.table":"Felt Tooth", "osc2.table":"Basic"}}),
        )
        .unwrap();
        let t = Direction::Precision.tokens();
        assert!(
            Layout::new(1024., 387., false, true)
                .source_summary(&draft, t)
                .is_some()
        );
        assert!(
            Layout::new(1440., 711., false, true)
                .source_summary(&draft, t)
                .is_none()
        );
        assert!(
            Layout::new(768., 387., false, true)
                .source_summary(&draft, t)
                .is_none()
        );
        assert_eq!(source_names(&draft), "A  Felt Tooth    /    B  Basic");
        draft.set("osc2.table", json!("Quiet Nave")).unwrap();
        assert_eq!(source_names(&draft), "A  Felt Tooth    /    B  Quiet Nave");
    }

    #[test]
    fn short_dock_keeps_the_first_key_center_reachable() {
        let dock = Layout::new(1440., 264., false, true);
        assert_eq!(dock.waves, 0.);
        assert_eq!(dock.heading(), 0.);
        assert!(dock.knob() >= 52.);
        assert!(dock.pad + dock.bar + dock.gap * 2. + dock.body + 46. + 58. < 264.);
    }

    #[test]
    fn mixed_holds_share_pitch_labels_and_keep_pedal_feedback() {
        let mut keys = Keybed::default();
        let silent = |_: u8| (false, false);
        assert_eq!(note_feedback(&keys, silent), None);
        keys.press_physical(KeybedPhysicalKey::A).unwrap();
        assert_eq!(
            note_feedback(&keys, |p| (p == 60, false)).as_deref(),
            Some("Held   C4")
        );
        let _ = keys.set_pedal(true);
        let _ = keys.release_physical(KeybedPhysicalKey::A);
        assert_eq!(
            note_feedback(&keys, |p| (p == 64, false)).as_deref(),
            Some("Held   E4    ·    Sustained   C4")
        );
        let _ = keys.set_pedal(false);
        assert_eq!(note_feedback(&keys, silent), None);
    }
}
